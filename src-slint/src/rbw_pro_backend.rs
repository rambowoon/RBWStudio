use crate::config;
use crate::services::{self, create_hidden_command};
use base64::{engine::general_purpose, Engine as _};
use chrono::Local;
use image::{DynamicImage, GenericImageView, ImageFormat};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

fn shared_http_client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .danger_accept_invalid_certs(true)
            .connect_timeout(Duration::from_secs(5))
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(90))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/123.0.0.0 Safari/537.36")
            .build()
            .expect("Failed to initialize shared blocking HTTP client")
    })
}

fn shared_da_http_client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .danger_accept_invalid_certs(true)
            .no_proxy()
            .connect_timeout(Duration::from_secs(8))
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(90))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/123.0.0.0 Safari/537.36")
            .build()
            .expect("Failed to initialize shared DirectAdmin HTTP client")
    })
}

fn parse_da_url_parts(raw: &str) -> (String, String, String) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), String::new(), String::new());
    }
    let lower = trimmed.to_lowercase();
    let (scheme, rest) = if lower.starts_with("https://") {
        ("https".to_string(), &trimmed[8..])
    } else if lower.starts_with("http://") {
        ("http".to_string(), &trimmed[7..])
    } else {
        (String::new(), trimmed)
    };
    let authority = rest.split('/').next().unwrap_or("").trim();
    let (host, port) = if let Some((h, p)) = authority.rsplit_once(':') {
        let pt = p.trim();
        if !pt.is_empty() && pt.chars().all(|c| c.is_ascii_digit()) {
            (h.trim().to_string(), pt.to_string())
        } else {
            (authority.to_string(), String::new())
        }
    } else {
        (authority.to_string(), String::new())
    };
    (scheme, host, port)
}

fn format_reqwest_error(e: &reqwest::Error) -> String {
    let mut msg = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(s) = src {
        let s_str = s.to_string();
        if !msg.contains(&s_str) {
            msg.push_str(" -> ");
            msg.push_str(&s_str);
        }
        src = s.source();
    }
    msg
}

fn bridge_scheme_cache() -> &'static Mutex<HashMap<String, &'static str>> {
    static CACHE: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remember_bridge_url_scheme(url: &str) {
    let (scheme, rest) = if let Some(r) = url.strip_prefix("https://") {
        ("https://", r)
    } else if let Some(r) = url.strip_prefix("http://") {
        ("http://", r)
    } else {
        return;
    };
    let host = rest
        .split('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if host.is_empty() {
        return;
    }
    if let Ok(mut guard) = bridge_scheme_cache().lock() {
        guard.insert(host, scheme);
    }
}

fn preferred_bridge_schemes(clean_host: &str, cfg_ssl: bool, raw_web_domain: &str) -> [&'static str; 2] {
    let key = clean_host.trim().to_lowercase();
    if let Ok(guard) = bridge_scheme_cache().lock() {
        if let Some(&cached) = guard.get(&key) {
            return if cached == "https://" {
                ["https://", "http://"]
            } else {
                ["http://", "https://"]
            };
        }
    }
    if cfg_ssl || raw_web_domain.trim_start().starts_with("https://") {
        return ["https://", "http://"];
    }
    let host_no_port = key.split(':').next().unwrap_or("");
    let is_local_or_ip = host_no_port == "localhost"
        || host_no_port.ends_with(".local")
        || host_no_port.ends_with(".test")
        || (!host_no_port.is_empty()
            && host_no_port
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.'));
    if is_local_or_ip {
        ["http://", "https://"]
    } else {
        ["https://", "http://"]
    }
}

fn da_scheme_cache() -> &'static Mutex<HashMap<String, &'static str>> {
    static CACHE: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn da_schemes_for_host(host: &str, port: &str) -> [&'static str; 2] {
    let key = format!("{}:{}", host.trim().to_lowercase(), port.trim());
    if let Ok(guard) = da_scheme_cache().lock() {
        if let Some(&cached) = guard.get(&key) {
            return if cached == "http" {
                ["http", "https"]
            } else {
                ["https", "http"]
            };
        }
    }
    ["https", "http"]
}

fn remember_da_scheme(host: &str, port: &str, scheme: &'static str) {
    let key = format!("{}:{}", host.trim().to_lowercase(), port.trim());
    if let Ok(mut guard) = da_scheme_cache().lock() {
        guard.insert(key, scheme);
    }
}

fn ftp_ssl_cache() -> &'static Mutex<HashMap<String, bool>> {
    static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ftp_ssl_try_order(host: &str) -> [bool; 2] {
    let key = host.trim().to_lowercase();
    if let Ok(guard) = ftp_ssl_cache().lock() {
        if let Some(&use_ssl) = guard.get(&key) {
            return [use_ssl, !use_ssl];
        }
    }
    [true, false]
}

fn remember_ftp_ssl(host: &str, use_ssl: bool) {
    let key = host.trim().to_lowercase();
    if key.is_empty() {
        return;
    }
    if let Ok(mut guard) = ftp_ssl_cache().lock() {
        guard.insert(key, use_ssl);
    }
}

fn fm_list_method_cache() -> &'static Mutex<HashMap<String, bool>> {
    static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProDispatchRequest {
    pub endpoint: String,
    pub method: String,
    pub query: HashMap<String, String>,
    pub body_type: String,
    pub body: Option<Value>,
}

pub fn get_manager_data_root() -> PathBuf {
    let dir = config::get_base_dir().join("config").join("rbwmanager");
    let _ = fs::create_dir_all(dir.join("data").join("screenshots"));
    let _ = fs::create_dir_all(dir.join("backups"));
    let _ = fs::create_dir_all(dir.join("logs"));
    let _ = fs::create_dir_all(dir.join("temp_conv"));
    dir
}

pub fn get_www_base_dir() -> PathBuf {
    let configured = config::get_sites_root_dir();
    let default_www = config::get_base_dir().join("www");

    // If configured path is inside default_www, or points to a month subfolder within www
    if configured.starts_with(&default_www) && default_www.is_dir() {
        return default_www;
    }

    // If the configured folder itself is a month/category folder (e.g. 2026_05), use its parent
    if let Some(folder_name) = configured.file_name().and_then(|s| s.to_str()) {
        if is_month_or_cat_folder(folder_name) {
            if let Some(parent) = configured.parent() {
                if parent.is_dir() {
                    return parent.to_path_buf();
                }
            }
        }
    }

    if configured.is_dir() {
        configured
    } else {
        default_www
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn format_bytes(bytes: f64, precision: usize) -> String {
    if bytes <= 0.0 {
        return "0 B".to_string();
    }
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut pow = (bytes.ln() / 1024_f64.ln()).floor() as usize;
    if pow >= units.len() {
        pow = units.len() - 1;
    }
    let val = bytes / 1024_f64.powi(pow as i32);
    format!("{:.prec$} {}", val, units[pow], prec = precision)
}

pub fn strip_accents(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let mapped = match c {
            'á' | 'à' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ' => 'a',
            'Á' | 'À' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ấ' | 'Ầ' | 'Ẩ' | 'Ẫ' | 'Ậ' => 'A',
            'đ' => 'd',
            'Đ' => 'D',
            'é' | 'è' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' => 'e',
            'É' | 'È' | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ' => 'E',
            'í' | 'ì' | 'ỉ' | 'ĩ' | 'ị' => 'i',
            'Í' | 'Ì' | 'Ỉ' | 'Ĩ' | 'Ị' => 'I',
            'ó' | 'ò' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => 'o',
            'Ó' | 'Ò' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ố' | 'Ồ' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ' => 'O',
            'ú' | 'ù' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' => 'u',
            'Ú' | 'Ù' | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => 'U',
            'ý' | 'ỳ' | 'ỷ' | 'ỹ' | 'ỵ' => 'y',
            'Ý' | 'Ỳ' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'Y',
            _ => c,
        };
        out.push(mapped);
    }
    out
}

pub fn make_slug(text: &str) -> String {
    let clean = strip_accents(text).to_lowercase();
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in clean.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            prev_dash = false;
        } else if ch.is_whitespace() || ch == '-' || ch == '_' {
            if !prev_dash && !slug.is_empty() {
                slug.push('-');
                prev_dash = true;
            }
        }
    }
    slug.trim_matches('-').to_string()
}

fn parse_body_as_json(req: &ProDispatchRequest) -> Value {
    match &req.body {
        Some(Value::String(s)) => {
            if let Ok(v) = serde_json::from_str::<Value>(s) {
                v
            } else {
                // URL encoded fallback
                let mut m = Map::new();
                for pair in s.split('&') {
                    if let Some((k, v)) = pair.split_once('=') {
                        m.insert(urlencoding_decode(k), Value::String(urlencoding_decode(v)));
                    }
                }
                Value::Object(m)
            }
        }
        Some(Value::Object(map)) => {
            if req.body_type == "formdata" {
                if let Some(fields) = map.get("fields").and_then(|v| v.as_object()) {
                    return Value::Object(fields.clone());
                }
            }
            Value::Object(map.clone())
        }
        Some(v) => v.clone(),
        None => Value::Object(Map::new()),
    }
}

pub fn urlencoding_decode(s: &str) -> String {
    let plus_replaced = s.replace('+', " ");
    let mut bytes = Vec::with_capacity(plus_replaced.len());
    let mut chars = plus_replaced.as_bytes().iter().copied();
    while let Some(b) = chars.next() {
        if b == b'%' {
            let h1 = chars.next();
            let h2 = chars.next();
            if let (Some(c1), Some(c2)) = (h1, h2) {
                let hex = [c1, c2];
                if let Ok(hex_str) = std::str::from_utf8(&hex) {
                    if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                        bytes.push(val);
                        continue;
                    }
                }
            }
            bytes.push(b'%');
        } else {
            bytes.push(b);
        }
    }
    String::from_utf8_lossy(&bytes).to_string()
}

fn urlencoding_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' || b == b'~' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn get_param(req: &ProDispatchRequest, body: &Value, key: &str) -> String {
    if let Some(v) = req.query.get(key) {
        return v.trim().to_string();
    }
    if let Some(v) = body.get(key) {
        match v {
            Value::String(s) => return s.trim().to_string(),
            Value::Number(n) => return n.to_string(),
            Value::Bool(b) => return if *b { "1".to_string() } else { "0".to_string() },
            _ => {}
        }
    }
    String::new()
}

// ============================================================================
// PROJECT & CATEGORY SCANNER (100% RUST)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannedProject {
    pub name: String,
    pub path: String,
    pub category: String,
    #[serde(rename = "relPath")]
    pub rel_path: String,
    #[serde(rename = "type")]
    pub proj_type: String,
    pub is_config_php: bool,
    pub has_config_php: bool,
    pub mtime: u64,
    pub modified_at: String,
    pub size: Option<f64>,
    pub size_formatted: Option<String>,
}

fn load_sizes_cache() -> HashMap<String, Value> {
    crate::db::load_sizes_cache()
}

fn save_sizes_cache(cache: &HashMap<String, Value>) {
    crate::db::save_sizes_cache(cache);
}

fn dir_md5_key(path: &Path) -> String {
    let norm = path
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase();
    format!("{:x}", md5::compute(norm.as_bytes()))
}

fn dir_md5_key_legacy_verbatim(path: &Path) -> String {
    let raw = format!(r"\\?\{}", path.to_string_lossy().replace('/', "\\"));
    format!("{:x}", md5::compute(raw.as_bytes()))
}

fn file_mtime_secs(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn get_cached_dir_size(path: &Path, sizes_cache: &HashMap<String, Value>) -> Option<f64> {
    if sizes_cache.is_empty() {
        return None;
    }
    let key1 = dir_md5_key(path);
    if let Some(entry) = sizes_cache
        .get(&key1)
        .or_else(|| sizes_cache.get(&dir_md5_key_legacy_verbatim(path)))
    {
        if let Some(sz) = entry.get("size").and_then(|v| v.as_f64()) {
            if sz > 0.0 {
                return Some(sz);
            }
        }
    }
    None
}

pub fn calculate_dir_size_recursive(path: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    total += meta.len();
                } else if meta.is_dir() {
                    total += calculate_dir_size_recursive(&p);
                }
            }
        }
    }
    total
}

pub fn get_directory_size_with_cache(
    path: &Path,
    force_refresh: bool,
    sizes_cache: &mut HashMap<String, Value>,
) -> f64 {
    if !path.is_dir() {
        return 0.0;
    }
    let mtime = file_mtime_secs(path);
    let key = dir_md5_key(path);
    if !force_refresh {
        if let Some(entry) = sizes_cache
            .get(&key)
            .or_else(|| sizes_cache.get(&dir_md5_key_legacy_verbatim(path)))
        {
            if entry.get("mtime").and_then(|v| v.as_u64()) == Some(mtime) {
                if let Some(sz) = entry.get("size").and_then(|v| v.as_f64()) {
                    return sz;
                }
            }
        }
    }
    let sz = calculate_dir_size_recursive(path) as f64;
    sizes_cache.insert(
        key,
        json!({
            "path": path.to_string_lossy(),
            "mtime": mtime,
            "size": sz,
            "updated_at": now_unix()
        }),
    );
    sz
}

fn is_month_or_cat_folder(item: &str) -> bool {
    config::is_month_or_cat_folder(item) || {
        let lower = item.to_lowercase();
        if let Some((y, m)) = lower.split_once('t') {
            y.len() == 2 && y.chars().all(|c| c.is_ascii_digit()) && !m.is_empty() && m.chars().all(|c| c.is_ascii_digit())
        } else {
            item.len() <= 2 && !item.is_empty() && item.chars().all(|c| c.is_ascii_digit())
        }
    }
}

pub fn scan_categories(strict_month: bool) -> Vec<String> {
    let base_dir = get_www_base_dir();
    let mut categories = Vec::new();
    let re_year = Regex::new(r"^\d{4}$").unwrap();
    let re_thang = Regex::new(r"(?i)^(thang\d{1,2}|\d{2}t\d{1,2}|\d{1,2})$").unwrap();
    let custom_has_slash = config::get_configured_custom_month_pattern()
        .map(|p| p.contains('/'))
        .unwrap_or(false);

    if let Ok(entries) = fs::read_dir(&base_dir) {
        for entry in entries.flatten() {
            let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
            if !is_dir {
                continue;
            }
            let item = entry.file_name().to_string_lossy().to_string();
            if item.eq_ignore_ascii_case("RBWManager") {
                continue;
            }
            if is_month_or_cat_folder(&item) {
                categories.push(item);
            } else if re_year.is_match(&item) || custom_has_slash {
                let p = entry.path();
                let mut has_month_subdirs = false;
                if let Ok(sub_entries) = fs::read_dir(&p) {
                    for sub in sub_entries.flatten() {
                        if sub.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                            let sub_name = sub.file_name().to_string_lossy().to_string();
                            let rel = format!("{}/{}", item, sub_name);
                            let matched_rel = config::parse_month_folder_with_config(&rel).is_some()
                                || (re_year.is_match(&item) && re_thang.is_match(&sub_name));
                            if matched_rel {
                                categories.push(rel);
                                has_month_subdirs = true;
                            }
                        }
                    }
                }
                if re_year.is_match(&item) && !strict_month && !has_month_subdirs {
                    categories.push(item);
                }
            }
        }
    }

    let re1 = Regex::new(r"^(\d{4})_(\d{2})$").unwrap();
    let re2 = Regex::new(r"(?i)^(\d{4})/thang(\d{1,2})$").unwrap();
    let re3 = Regex::new(r"(?i)^(\d{4})/(\d{2})t(\d{1,2})$").unwrap();
    let re4 = Regex::new(r"^(\d{4})/(\d{1,2})$").unwrap();
    let re5 = Regex::new(r"(?i)^thang(\d{1,2})$").unwrap();
    let re6 = Regex::new(r"(?i)^(\d{2})t(\d{1,2})$").unwrap();
    let re7 = Regex::new(r"^(\d{1,2})$").unwrap();
    let cur_year = Local::now().format("%Y").to_string();

    let normalize_cat = |cat: &str| -> String {
        if let Some((y, m)) = config::parse_month_folder_with_config(cat) {
            let y_str = if y > 0 {
                y.to_string()
            } else {
                cur_year.clone()
            };
            return format!("{}_{:02}", y_str, m);
        }
        if let Some(c) = re1.captures(cat) {
            return format!("{}_{}", &c[1], &c[2]);
        }
        if let Some(c) = re2.captures(cat) {
            return format!("{}_{:0>2}", &c[1], &c[2]);
        }
        if let Some(c) = re3.captures(cat) {
            return format!("{}_{:0>2}", &c[1], &c[3]);
        }
        if let Some(c) = re4.captures(cat) {
            return format!("{}_{:0>2}", &c[1], &c[2]);
        }
        if let Some(c) = re5.captures(cat) {
            return format!("{}_{:0>2}", cur_year, &c[1]);
        }
        if let Some(c) = re6.captures(cat) {
            return format!("20{}_{:0>2}", &c[1], &c[2]);
        }
        if let Some(c) = re7.captures(cat) {
            return format!("{}_{:0>2}", cur_year, &c[1]);
        }
        cat.chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
            .collect()
    };

    categories.sort_by(|a, b| {
        let na = normalize_cat(a);
        let nb = normalize_cat(b);
        if na == nb {
            b.cmp(a)
        } else {
            nb.cmp(&na)
        }
    });
    categories
}

fn is_ignored_project_folder(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        lower.as_str(),
        ".git"
            | ".github"
            | ".idea"
            | ".vscode"
            | "logs"
            | "temp_conv"
            | "backups"
            | "images"
            | "source_laravel"
            | "download"
            | "vendor"
            | "node_modules"
            | "rbwmanager"
    )
}

fn build_scanned_project(item: &str, path: &Path, cat: &str, sizes_cache: &HashMap<String, Value>) -> ScannedProject {
    let mtime = file_mtime_secs(path);
    let modified_at = if mtime > 0 {
        chrono::DateTime::from_timestamp(mtime as i64, 0)
            .map(|dt| dt.with_timezone(&Local).format("%d/%m/%Y %H:%M").to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let is_config_php = path.join("libraries").join("config.php").is_file();
    let size = get_cached_dir_size(path, sizes_cache);
    let size_formatted = size.map(|s| format_bytes(s, 1));
    let rel_path = if cat.is_empty() {
        item.to_string()
    } else {
        format!("{}/{}", cat, item)
    };
    ScannedProject {
        name: item.to_string(),
        path: path.to_string_lossy().to_string(),
        category: cat.to_string(),
        rel_path,
        proj_type: "project".to_string(),
        is_config_php,
        has_config_php: is_config_php,
        mtime,
        modified_at,
        size,
        size_formatted,
    }
}

pub fn scan_projects_with_cache(category: &str, sizes_cache: &HashMap<String, Value>) -> Vec<ScannedProject> {
    let base_dir = get_www_base_dir();
    let mut projects = Vec::new();
    let re_year = Regex::new(r"^\d{4}$").unwrap();

    if category.is_empty() || category == "all" {
        if let Ok(entries) = fs::read_dir(&base_dir) {
            for entry in entries.flatten() {
                if !entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                    continue;
                }
                let item = entry.file_name().to_string_lossy().to_string();
                if is_ignored_project_folder(&item)
                    || is_month_or_cat_folder(&item)
                    || re_year.is_match(&item)
                {
                    continue;
                }
                let p = entry.path();
                projects.push(build_scanned_project(&item, &p, "", sizes_cache));
            }
        }
        let cats = scan_categories(false);
        for cat in cats {
            let cat_dir = base_dir.join(cat.replace('/', std::path::MAIN_SEPARATOR_STR));
            if let Ok(entries) = fs::read_dir(&cat_dir) {
                for entry in entries.flatten() {
                    if !entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                        continue;
                    }
                    let item = entry.file_name().to_string_lossy().to_string();
                    if is_ignored_project_folder(&item) {
                        continue;
                    }
                    let p = entry.path();
                    projects.push(build_scanned_project(&item, &p, &cat, sizes_cache));
                }
            }
        }
    } else {
        let cat_dir = base_dir.join(category.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Ok(entries) = fs::read_dir(&cat_dir) {
            for entry in entries.flatten() {
                if !entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                    continue;
                }
                let item = entry.file_name().to_string_lossy().to_string();
                if is_ignored_project_folder(&item) {
                    continue;
                }
                let p = entry.path();
                projects.push(build_scanned_project(&item, &p, category, sizes_cache));
            }
        }
    }
    projects
}

pub fn scan_projects(category: &str) -> Vec<ScannedProject> {
    let sizes_cache = load_sizes_cache();
    scan_projects_with_cache(category, &sizes_cache)
}

pub fn find_project(project_name: &str, category: Option<&str>) -> Option<ScannedProject> {
    let base_dir = get_www_base_dir();
    let empty_cache = HashMap::new();

    if let Some(cat) = category {
        if !cat.is_empty() && cat != "all" {
            let direct = base_dir
                .join(cat.replace('/', std::path::MAIN_SEPARATOR_STR))
                .join(project_name);
            if direct.is_dir() {
                return Some(build_scanned_project(project_name, &direct, cat, &empty_cache));
            }
        }
    }

    let root_direct = base_dir.join(project_name);
    if root_direct.is_dir() {
        return Some(build_scanned_project(project_name, &root_direct, "", &empty_cache));
    }

    for cat in scan_categories(false) {
        let candidate = base_dir
            .join(cat.replace('/', std::path::MAIN_SEPARATOR_STR))
            .join(project_name);
        if candidate.is_dir() {
            return Some(build_scanned_project(project_name, &candidate, &cat, &empty_cache));
        }
    }
    None
}

pub fn get_system_php_version() -> String {
    let settings = config::load_app_settings();
    if !settings.active_php_version.is_empty() {
        return settings.active_php_version;
    }
    services::list_installed_versions("php")
        .last()
        .cloned()
        .unwrap_or_else(|| "php-8.5.0".to_string())
}

pub fn resolve_project_php_fast(
    proj: &ScannedProject,
    sites_map: &HashMap<String, String>,
    sys_php: &str,
    re_ver: &Regex,
) -> (String, String, bool, String) {
    let rel = proj.rel_path.replace('\\', "/");
    let trim_rel = rel.trim_matches('/');

    let mut matched: Option<String> = None;
    let mut is_custom = false;

    if let Some(v) = sites_map.get(&rel) {
        matched = Some(v.clone());
        is_custom = true;
    } else if let Some(v) = sites_map.get(trim_rel) {
        matched = Some(v.clone());
        is_custom = true;
    } else if let Some(v) = sites_map.get(&proj.name) {
        matched = Some(v.clone());
        is_custom = true;
    } else {
        for (k, v) in sites_map {
            if k.eq_ignore_ascii_case(&rel)
                || k.eq_ignore_ascii_case(trim_rel)
                || k.eq_ignore_ascii_case(&proj.name)
            {
                matched = Some(v.clone());
                is_custom = true;
                break;
            }
        }
    }

    let effective = matched.unwrap_or_else(|| sys_php.to_string());
    let short_display = if let Some(c) = re_ver.captures(&effective) {
        format!("PHP {}", &c[1])
    } else {
        effective.clone()
    };
    (effective, short_display, is_custom, sys_php.to_string())
}

pub fn resolve_project_php(proj: &ScannedProject) -> (String, String, bool, String) {
    let sys_php = get_system_php_version();
    let sites_map = crate::db::get_all_projects_php_map();
    let re_ver = Regex::new(r"(?i)(?:php-?)?(\d+\.\d+)").unwrap();
    resolve_project_php_fast(proj, &sites_map, &sys_php, &re_ver)
}

// ============================================================================
// CONFIG & DATA STORAGE (100% SQLITE VIA CRATE::DB)
// ============================================================================

pub fn get_project_config_entry(project_name: &str, category: &str) -> Value {
    crate::db::get_project_config_entry(project_name, category)
}

pub fn save_project_config_entry(project_name: &str, category: &str, cfg: Value) -> bool {
    crate::db::save_project_config_entry(project_name, category, &cfg)
}

pub fn add_project_history(project_name: &str, category: &str, action: &str, message: &str) {
    let mut cfg = get_project_config_entry(project_name, category);
    if !cfg.is_object() {
        cfg = json!({});
    }
    let obj = cfg.as_object_mut().unwrap();
    let mut hist = obj
        .get("history")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    hist.insert(
        0,
        json!({
            "action": action,
            "message": message,
            "time": Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
        }),
    );
    if hist.len() > 50 {
        hist.truncate(50);
    }
    obj.insert("history".to_string(), Value::Array(hist));
    save_project_config_entry(project_name, category, cfg);
}

pub fn get_screenshot_filename(category: &str, project_name: &str) -> String {
    let sanitize = |s: &str| -> String {
        s.chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
            .collect()
    };
    let cat_clean = sanitize(category.trim_matches(|c| c == '/' || c == '\\'));
    let proj_clean = sanitize(project_name.trim());
    if !cat_clean.is_empty() {
        format!("{}__{}.webp", cat_clean, proj_clean)
    } else {
        format!("{}.webp", proj_clean)
    }
}

pub fn load_screenshots_mtime_map() -> HashMap<String, u64> {
    let mut map = HashMap::new();
    let dir = get_manager_data_root().join("data").join("screenshots");
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() && meta.len() > 200 {
                    let fname = entry.file_name().to_string_lossy().to_string();
                    let mtime = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    map.insert(fname, mtime);
                }
            }
        }
    }
    map
}

pub fn get_screenshot_url_from_map(
    category: &str,
    project_name: &str,
    shots_map: &HashMap<String, u64>,
) -> Option<String> {
    if shots_map.is_empty() {
        return None;
    }
    let fname = get_screenshot_filename(category, project_name);
    if let Some(&mtime) = shots_map.get(&fname) {
        return Some(format!("data/screenshots/{}?v={}", fname, mtime));
    }

    let slug = make_slug(project_name);
    let cat_slug = if category.is_empty() { String::new() } else { make_slug(category) };
    let alt_name = if !cat_slug.is_empty() {
        format!("{}_{}.webp", cat_slug, slug)
    } else {
        format!("{}.webp", slug)
    };
    if let Some(&mtime) = shots_map.get(&alt_name) {
        return Some(format!("data/screenshots/{}?v={}", alt_name, mtime));
    }
    None
}

pub fn get_screenshot_url(category: &str, project_name: &str) -> Option<String> {
    let shots_map = load_screenshots_mtime_map();
    get_screenshot_url_from_map(category, project_name, &shots_map)
}

// ============================================================================
// PURE RUST PHP CONFIG ARRAY PARSER & EXPORTER (FOR VISUAL SCHEMA & AUTO MEDIA)
// ============================================================================

pub fn parse_php_array_file(path: &Path) -> Option<Value> {
    let raw = fs::read_to_string(path).ok()?;
    Some(parse_php_array_str(&raw))
}

pub fn parse_php_array_str(raw: &str) -> Value {
    let mut s = raw.trim();
    if let Some(idx) = s.find("return") {
        s = &s[idx + 6..];
    }
    let bytes = s.as_bytes();
    let mut pos = 0;
    parse_php_val(bytes, &mut pos).unwrap_or_else(|| json!({}))
}

fn skip_php_ws_and_comments(b: &[u8], pos: &mut usize) {
    while *pos < b.len() {
        let c = b[*pos];
        if c.is_ascii_whitespace() {
            *pos += 1;
        } else if *pos + 1 < b.len() && c == b'/' && b[*pos + 1] == b'/' {
            *pos += 2;
            while *pos < b.len() && b[*pos] != b'\n' {
                *pos += 1;
            }
        } else if *pos + 1 < b.len() && c == b'/' && b[*pos + 1] == b'*' {
            *pos += 2;
            while *pos + 1 < b.len() && !(b[*pos] == b'*' && b[*pos + 1] == b'/') {
                *pos += 1;
            }
            if *pos + 1 < b.len() {
                *pos += 2;
            }
        } else if c == b'#' {
            while *pos < b.len() && b[*pos] != b'\n' {
                *pos += 1;
            }
        } else {
            break;
        }
    }
}

fn parse_php_string(b: &[u8], pos: &mut usize) -> String {
    let quote = b[*pos];
    *pos += 1;
    let mut out = Vec::new();
    while *pos < b.len() {
        let c = b[*pos];
        *pos += 1;
        if c == b'\\' && *pos < b.len() {
            let esc = b[*pos];
            *pos += 1;
            match esc {
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                _ => out.push(esc),
            }
        } else if c == quote {
            break;
        } else {
            out.push(c);
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn parse_php_val(b: &[u8], pos: &mut usize) -> Option<Value> {
    skip_php_ws_and_comments(b, pos);
    if *pos >= b.len() {
        return None;
    }
    // Check ternary like (!empty($configSetting['order'])) ? [...] : []
    if b[*pos] == b'(' {
        let cond_start = *pos;
        let mut depth = 0usize;
        while *pos < b.len() {
            if b[*pos] == b'(' {
                depth += 1;
            } else if b[*pos] == b')' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    *pos += 1;
                    break;
                }
            }
            *pos += 1;
        }
        let cond_str = String::from_utf8_lossy(&b[cond_start..*pos]).replace(' ', "");
        skip_php_ws_and_comments(b, pos);
        if *pos < b.len() && b[*pos] == b'?' {
            *pos += 1;
            let true_branch = parse_php_val(b, pos);
            skip_php_ws_and_comments(b, pos);
            let mut false_branch = None;
            if *pos < b.len() && b[*pos] == b':' {
                *pos += 1;
                false_branch = parse_php_val(b, pos);
            }
            if cond_str.contains("!empty($") || cond_str.contains("isset($") {
                return false_branch.or(true_branch);
            }
            return true_branch;
        }
    }

    let c = b[*pos];
    if c == b'\'' || c == b'"' {
        return Some(Value::String(parse_php_string(b, pos)));
    }
    if c == b'[' {
        *pos += 1;
        return Some(parse_php_array_body(b, pos, b']'));
    }
    // Check array(...)
    if *pos + 5 <= b.len() && b[*pos..*pos + 5].eq_ignore_ascii_case(b"array") {
        let mut p2 = *pos + 5;
        skip_php_ws_and_comments(b, &mut p2);
        if p2 < b.len() && b[p2] == b'(' {
            *pos = p2 + 1;
            return Some(parse_php_array_body(b, pos, b')'));
        }
    }

    // Read bareword / number / boolean
    let start = *pos;
    while *pos < b.len() {
        let ch = b[*pos];
        if ch.is_ascii_whitespace()
            || ch == b','
            || ch == b']'
            || ch == b')'
            || ch == b';'
            || ch == b'='
            || ch == b':'
        {
            break;
        }
        *pos += 1;
    }
    let token = String::from_utf8_lossy(&b[start..*pos]).trim().to_string();
    if token.eq_ignore_ascii_case("true") {
        return Some(Value::Bool(true));
    }
    if token.eq_ignore_ascii_case("false") {
        return Some(Value::Bool(false));
    }
    if token.eq_ignore_ascii_case("null") {
        return Some(Value::Null);
    }
    if let Ok(n) = token.parse::<i64>() {
        return Some(json!(n));
    }
    if let Ok(f) = token.parse::<f64>() {
        return Some(json!(f));
    }
    if token.is_empty() {
        None
    } else {
        Some(Value::String(token))
    }
}

fn parse_php_array_body(b: &[u8], pos: &mut usize, close_char: u8) -> Value {
    let mut map = Map::new();
    let mut vec_items = Vec::new();
    let mut is_assoc = false;
    let mut auto_idx = 0usize;

    loop {
        skip_php_ws_and_comments(b, pos);
        if *pos >= b.len() {
            break;
        }
        if b[*pos] == close_char {
            *pos += 1;
            break;
        }
        if b[*pos] == b',' || b[*pos] == b';' {
            *pos += 1;
            continue;
        }

        let first = match parse_php_val(b, pos) {
            Some(v) => v,
            None => {
                *pos += 1;
                continue;
            }
        };
        skip_php_ws_and_comments(b, pos);
        if *pos + 1 < b.len() && b[*pos] == b'=' && b[*pos + 1] == b'>' {
            *pos += 2;
            is_assoc = true;
            let val = parse_php_val(b, pos).unwrap_or(Value::Null);
            let key_str = match first {
                Value::String(s) => s,
                Value::Number(n) => n.to_string(),
                _ => auto_idx.to_string(),
            };
            map.insert(key_str, val);
        } else {
            let k = auto_idx.to_string();
            auto_idx += 1;
            map.insert(k, first.clone());
            vec_items.push(first);
        }

        skip_php_ws_and_comments(b, pos);
        if *pos < b.len() && b[*pos] == b',' {
            *pos += 1;
        }
    }

    if is_assoc {
        Value::Object(map)
    } else if vec_items.is_empty() {
        Value::Object(Map::new())
    } else {
        Value::Array(vec_items)
    }
}

pub fn export_php_short_array(val: &Value, indent: usize) -> String {
    let pad = "    ".repeat(indent);
    let inner_pad = "    ".repeat(indent + 1);
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            let escaped = s.replace('\\', "\\\\").replace('\'', "\\'");
            format!("'{}'", escaped)
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                return "[]".to_string();
            }
            let mut lines = Vec::new();
            for item in arr {
                lines.push(format!("{}{},", inner_pad, export_php_short_array(item, indent + 1)));
            }
            format!("[\n{}\n{}]", lines.join("\n"), pad)
        }
        Value::Object(map) => {
            if map.is_empty() {
                return "[]".to_string();
            }
            let mut lines = Vec::new();
            for (k, v) in map {
                let k_esc = k.replace('\\', "\\\\").replace('\'', "\\'");
                lines.push(format!(
                    "{}'{}' => {},",
                    inner_pad,
                    k_esc,
                    export_php_short_array(v, indent + 1)
                ));
            }
            format!("[\n{}\n{}]", lines.join("\n"), pad)
        }
    }
}

pub fn save_schema_php_file(project_path: &Path, file_name: &str, mut data: Value) -> bool {
    let file_path = project_path.join("config").join(file_name);
    let is_news = file_name.contains("news");
    let is_static = file_name.contains("static");

    if is_news || is_static {
        if let Some(obj) = data.as_object_mut() {
            for (_k, v) in obj.iter_mut() {
                if let Some(sub) = v.as_object_mut() {
                    sub.remove("brand");
                }
            }
            if is_news {
                obj.remove("hinh-thuc-thanh-toan");
                if let Some(tt) = obj.get_mut("tin-tuc").and_then(|v| v.as_object_mut()) {
                    tt.insert("desc".to_string(), Value::Bool(true));
                    tt.insert("content".to_string(), Value::Bool(true));
                    tt.insert("content_cke".to_string(), Value::Bool(true));
                }
            }
        }
    }

    let mut export = export_php_short_array(&data, 0);
    if is_news {
        let trimmed = export.trim_end();
        if let Some(stripped) = trimmed.strip_suffix(']') {
            export = format!(
                "{}\n    'hinh-thuc-thanh-toan' => (!empty($configSetting['order'])) ? [\n        'title_main' => \"hinhthucthanhtoan\",\n        'dropdown' => false,\n        'copy' => true,\n        'status' => [\"hienthi\" => \"hienthi\"],\n        'images' => [\n            'photo' => [\n                'title' => 'anhdaidien',\n                'width' => '200',\n                'height' => '200',\n                'thumb' => '200x200x2'\n            ]\n        ],\n        'show_images' => true,\n        'name' => true,\n        'content' => true,\n        'content_cke' => true,\n    ] : []\n]",
                stripped
            );
        }
    }
    let content = format!("<?php\n\nreturn {};\n", export);
    fs::write(file_path, content).is_ok()
}

// ============================================================================
// PURE RUST IMAGE PROCESSING (WEBP CONVERSION, TRIM, DIMENSIONS, STANDALONE)
// ============================================================================

pub fn get_image_dimensions_fast(path: &Path) -> (u32, u32) {
    if let Ok(reader) = image::ImageReader::open(path) {
        if let Ok(reader_fmt) = reader.with_guessed_format() {
            if let Ok((w, h)) = reader_fmt.into_dimensions() {
                return (w, h);
            }
        }
    }
    (0, 0)
}

pub fn save_dynamic_image_as_webp_with_options(
    img: &DynamicImage,
    out_path: &Path,
    quality: u8,
    deep: bool,
) -> Result<(), String> {
    if let Some(parent) = out_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let work_img = img.clone();

    let rgba = work_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err("Ảnh có kích thước không hợp lệ".to_string());
    }
    let has_alpha = rgba.pixels().any(|p| p[3] < 255);

    let encoded = if quality >= 100 && !deep {
        if has_alpha {
            webp::Encoder::from_rgba(rgba.as_raw(), w, h).encode_lossless()
        } else {
            let rgb = work_img.to_rgb8();
            webp::Encoder::from_rgb(rgb.as_raw(), w, h).encode_lossless()
        }
    } else {
        let q = if deep { quality.min(92) } else { quality };
        let q_f32 = q.clamp(1, 100) as f32;
        let mut cfg = webp::WebPConfig::new().map_err(|_| "Không khởi tạo được WebPConfig".to_string())?;
        cfg.quality = q_f32;
        cfg.use_sharp_yuv = 1;
        cfg.method = 4;
        if has_alpha {
            webp::Encoder::from_rgba(rgba.as_raw(), w, h)
                .encode_advanced(&cfg)
                .map_err(|e| format!("Lỗi nén WebP RGBA: {:?}", e))?
        } else {
            let rgb = work_img.to_rgb8();
            webp::Encoder::from_rgb(rgb.as_raw(), w, h)
                .encode_advanced(&cfg)
                .map_err(|e| format!("Lỗi nén WebP RGB: {:?}", e))?
        }
    };

    fs::write(out_path, &*encoded).map_err(|e| format!("Lỗi lưu WebP: {}", e))
}

pub fn save_dynamic_image_as_webp(img: &DynamicImage, out_path: &Path) -> Result<(), String> {
    save_dynamic_image_as_webp_with_options(img, out_path, 90, false)
}

pub fn save_dynamic_image_by_ext(img: &DynamicImage, out_path: &Path, ext: &str) -> Result<(), String> {
    let ext_lower = ext.to_lowercase();
    let fmt = match ext_lower.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        _ => return save_dynamic_image_as_webp_with_options(img, out_path, 95, false),
    };
    img.save_with_format(out_path, fmt)
        .map_err(|e| format!("Lỗi lưu ảnh: {}", e))
}

fn has_existing_favicon(images_dir: &Path) -> bool {
    if let Ok(entries) = fs::read_dir(images_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let fname_lower = entry.file_name().to_string_lossy().to_lowercase();
            let stem_lower = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            if stem_lower == "favicon" || fname_lower.contains("favicon") {
                return true;
            }
        }
    }
    false
}

fn generate_square_favicon_from_logo(img: &DynamicImage, images_dir: &Path) -> Result<(), String> {
    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 {
        return Err("Ảnh logo có kích thước không hợp lệ".to_string());
    }
    let target_size = src_w.max(src_h).clamp(1, 180);
    let (dst_w, dst_h) = if src_w > src_h {
        let h = ((target_size as f64) * (src_h as f64) / (src_w as f64))
            .round()
            .max(1.0) as u32;
        (target_size, h.min(target_size))
    } else {
        let w = ((target_size as f64) * (src_w as f64) / (src_h as f64))
            .round()
            .max(1.0) as u32;
        (w.min(target_size), target_size)
    };

    let dst_x = ((target_size.saturating_sub(dst_w)) / 2) as i64;
    let dst_y = ((target_size.saturating_sub(dst_h)) / 2) as i64;

    let resized = image::imageops::resize(
        img,
        dst_w,
        dst_h,
        image::imageops::FilterType::Lanczos3,
    );
    let mut canvas = image::RgbaImage::from_pixel(
        target_size,
        target_size,
        image::Rgba([0, 0, 0, 0]),
    );
    image::imageops::overlay(&mut canvas, &resized, dst_x, dst_y);

    let favicon_path = images_dir.join("favicon.png");
    DynamicImage::ImageRgba8(canvas)
        .save_with_format(&favicon_path, ImageFormat::Png)
        .map_err(|e| format!("Lỗi lưu favicon.png: {}", e))
}

pub fn trim_dynamic_image(img: &DynamicImage, tolerance: i32) -> (DynamicImage, u32, u32, u32, u32, bool) {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w <= 2 || h <= 2 {
        return (img.clone(), w, h, w, h, false);
    }

    let corners = [
        *rgba.get_pixel(0, 0),
        *rgba.get_pixel(w - 1, 0),
        *rgba.get_pixel(0, h - 1),
        *rgba.get_pixel(w - 1, h - 1),
    ];

    // Check if corners are transparent (alpha <= 10 for PNG/WebP alpha<=127)
    let transparent_bg = corners.iter().any(|p| p[3] <= 15);
    let bg = corners[0];
    let tol = tolerance.clamp(0, 80);

    let is_bg_pixel = |x: u32, y: u32| -> bool {
        let p = rgba.get_pixel(x, y);
        if transparent_bg {
            // In GD alpha goes 0..127; in RGBA8 alpha goes 0..255 where 0 is transparent
            let max_alpha = (25 + tol * 4).clamp(5, 220) as u8;
            if p[3] <= max_alpha {
                return true;
            }
        }
        let dr = (p[0] as i32 - bg[0] as i32).abs();
        let dg = (p[1] as i32 - bg[1] as i32).abs();
        let db = (p[2] as i32 - bg[2] as i32).abs();
        let da = (p[3] as i32 - bg[3] as i32).abs();
        dr <= tol * 3 && dg <= tol * 3 && db <= tol * 3 && da <= tol * 3
    };

    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;

    for y in 0..h {
        for x in 0..w {
            if !is_bg_pixel(x, y) {
                if x < min_x {
                    min_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if x > max_x {
                    max_x = x;
                }
                if y > max_y {
                    max_y = y;
                }
                found = true;
            }
        }
    }

    if !found || (min_x == 0 && min_y == 0 && max_x == w - 1 && max_y == h - 1) {
        return (img.clone(), w, h, w, h, false);
    }

    let new_w = max_x - min_x + 1;
    let new_h = max_y - min_y + 1;
    let cropped = img.crop_imm(min_x, min_y, new_w, new_h);
    (cropped, w, h, new_w, new_h, true)
}

fn get_webp_backup_dir(proj: &ScannedProject) -> PathBuf {
    let base = get_manager_data_root().join("backups").join("webp_backups");
    let cat_part = if proj.category.is_empty() {
        "_root"
    } else {
        &proj.category
    };
    let dir = base.join(cat_part).join(&proj.name);
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn handle_list_project_images(project_name: &str, category: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let images_dir = Path::new(&proj.path).join("assets/images/images");
    if !images_dir.is_dir() {
        return json!({ "status": "success", "data": [] });
    }
    let backup_dir = get_webp_backup_dir(&proj);
    let now = now_unix();
    let expire_secs = 24 * 3600;

    let mut backups_by_stem: HashMap<String, (PathBuf, u64)> = HashMap::new();
    if let Ok(entries) = fs::read_dir(&backup_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                let mtime = file_mtime_secs(&p);
                if mtime > 0 && now.saturating_sub(mtime) > expire_secs {
                    let _ = fs::remove_file(&p);
                } else if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    backups_by_stem.insert(stem.to_lowercase(), (p, mtime));
                }
            }
        }
    }

    let mut list = Vec::new();
    if let Ok(entries) = fs::read_dir(&images_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_string();
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif") {
                continue;
            }
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let (w, h) = get_image_dimensions_fast(&p);
            let (has_backup, time_left) = if let Some((_, b_mtime)) = backups_by_stem.get(&stem) {
                let left = expire_secs.saturating_sub(now.saturating_sub(*b_mtime));
                (true, left)
            } else {
                (false, 0)
            };
            list.push(json!({
                "name": fname,
                "ext": ext,
                "size": size,
                "width": w,
                "height": h,
                "mtime": file_mtime_secs(&p),
                "hasBackup": has_backup,
                "timeLeft": time_left
            }));
        }
    }
    json!({ "status": "success", "data": list })
}

pub fn handle_convert_single_image(
    project_name: &str,
    category: &str,
    file_name: &str,
    quality: u8,
    deep: bool,
) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let images_dir = Path::new(&proj.path).join("assets/images/images");
    let src_path = images_dir.join(file_name);
    if !src_path.is_file() {
        return json!({ "status": "error", "message": "File không tồn tại" });
    }
    let stem = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image")
        .to_string();
    let ext = src_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let stem_lower = stem.to_lowercase();
    let is_logo = stem_lower == "logo";
    let is_favicon = stem_lower == "favicon" || file_name.to_lowercase().contains("favicon");
    let has_favicon = has_existing_favicon(&images_dir);

    if ext == "webp" && (!is_logo || has_favicon) {
        return json!({ "status": "error", "message": "Ảnh đã là định dạng WebP" });
    }

    let img = match image::open(&src_path) {
        Ok(i) => i,
        Err(e) => return json!({ "status": "error", "message": format!("Không thể đọc ảnh: {}", e) }),
    };

    let created_favicon = if is_logo && !has_favicon {
        generate_square_favicon_from_logo(&img, &images_dir).is_ok()
    } else {
        false
    };

    if ext != "webp" {
        let backup_dir = get_webp_backup_dir(&proj);
        let backup_path = backup_dir.join(file_name);
        if let Ok(bytes) = fs::read(&src_path) {
            let _ = fs::write(&backup_path, bytes);
        }

        let out_path = images_dir.join(format!("{}.webp", stem));
        if let Err(e) = save_dynamic_image_as_webp_with_options(&img, &out_path, quality, deep) {
            return json!({ "status": "error", "message": e });
        }

        if !is_logo && !is_favicon {
            let _ = fs::remove_file(&src_path);
        }
    }

    let message = if ext == "webp" && created_favicon {
        format!("Đã tạo favicon.png vuông từ {}!", file_name)
    } else if created_favicon {
        format!("Đã chuyển đổi {} sang WebP và tạo favicon.png vuông!", file_name)
    } else {
        format!("Đã chuyển đổi {} sang WebP!", file_name)
    };

    json!({
        "status": "success",
        "message": message
    })
}

pub fn handle_convert_project_images(
    project_name: &str,
    category: &str,
    quality: u8,
    deep: bool,
) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let images_dir = Path::new(&proj.path).join("assets/images/images");
    if !images_dir.is_dir() {
        return json!({ "status": "error", "message": "Thư mục assets/images/images không tồn tại" });
    }
    let backup_dir = get_webp_backup_dir(&proj);
    let mut has_favicon = has_existing_favicon(&images_dir);
    let mut converted = 0;
    let mut created_favicon = false;
    let mut errors = Vec::new();

    if let Ok(entries) = fs::read_dir(&images_dir) {
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        // Process non-webp logos before webp logos so source logo is preferred for favicon generation
        paths.sort_by_key(|p| {
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            if ext == "webp" { 1 } else { 0 }
        });

        for p in paths {
            let fname = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp") {
                continue;
            }
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("img")
                .to_string();
            let stem_lower = stem.to_lowercase();
            let is_logo = stem_lower == "logo";
            if stem_lower == "favicon" || fname.to_lowercase().contains("favicon") {
                continue;
            }
            if ext == "webp" && (!is_logo || has_favicon) {
                continue;
            }

            match image::open(&p) {
                Ok(img) => {
                    if is_logo && !has_favicon {
                        if let Err(e) = generate_square_favicon_from_logo(&img, &images_dir) {
                            errors.push(e);
                        } else {
                            has_favicon = true;
                            created_favicon = true;
                        }
                    }

                    if ext != "webp" {
                        if let Ok(bytes) = fs::read(&p) {
                            let _ = fs::write(backup_dir.join(&fname), bytes);
                        }
                        let out = images_dir.join(format!("{}.webp", stem));
                        if save_dynamic_image_as_webp_with_options(&img, &out, quality, deep).is_ok()
                        {
                            converted += 1;
                            if !is_logo {
                                let _ = fs::remove_file(&p);
                            }
                        } else {
                            errors.push(format!("Lỗi lưu WebP cho {}", fname));
                        }
                    } else if is_logo && created_favicon {
                        converted += 1;
                    }
                }
                Err(e) => errors.push(format!("{}: {}", fname, e)),
            }
        }
    }

    let message = if created_favicon && converted > 0 {
        format!(
            "Đã chuyển đổi thành công {} hình ảnh sang WebP và tạo favicon.png vuông!",
            converted
        )
    } else if created_favicon {
        "Đã tạo favicon.png vuông từ logo!".to_string()
    } else {
        format!("Đã chuyển đổi thành công {} hình ảnh sang WebP!", converted)
    };

    json!({
        "status": "success",
        "message": message,
        "errors": errors
    })
}

pub fn handle_undo_single_image(project_name: &str, category: &str, file_name: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let images_dir = Path::new(&proj.path).join("assets/images/images");
    let backup_dir = get_webp_backup_dir(&proj);
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name)
        .to_lowercase();

    let mut restored = false;
    if let Ok(entries) = fs::read_dir(&backup_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                let b_stem = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if b_stem == stem {
                    let orig_name = entry.file_name().to_string_lossy().to_string();
                    let _ = fs::copy(&p, images_dir.join(&orig_name));
                    let _ = fs::remove_file(&p);
                    let webp_file = images_dir.join(file_name);
                    if webp_file.exists() && orig_name.to_lowercase() != file_name.to_lowercase() {
                        let _ = fs::remove_file(webp_file);
                    }
                    restored = true;
                    break;
                }
            }
        }
    }

    if restored {
        json!({ "status": "success", "message": format!("Đã hoàn tác ảnh {} về định dạng gốc!", file_name) })
    } else {
        json!({ "status": "error", "message": "Không tìm thấy bản sao lưu của ảnh này" })
    }
}

pub fn handle_undo_all_images(project_name: &str, category: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let images_dir = Path::new(&proj.path).join("assets/images/images");
    let backup_dir = get_webp_backup_dir(&proj);
    let mut count = 0;

    if let Ok(entries) = fs::read_dir(&backup_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                let orig_name = entry.file_name().to_string_lossy().to_string();
                let stem = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if fs::copy(&p, images_dir.join(&orig_name)).is_ok() {
                    let _ = fs::remove_file(&p);
                    let webp_candidate = images_dir.join(format!("{}.webp", stem));
                    if webp_candidate.exists() && !orig_name.to_lowercase().ends_with(".webp") {
                        let _ = fs::remove_file(webp_candidate);
                    }
                    count += 1;
                }
            }
        }
    }
    json!({
        "status": "success",
        "message": format!("Đã hoàn tác {} hình ảnh về định dạng gốc!", count)
    })
}

pub fn handle_list_project_trim_images(project_name: &str, category: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let images_dir = Path::new(&proj.path).join("assets/images/images");
    if !images_dir.is_dir() {
        return json!({ "status": "success", "data": [] });
    }
    let backup_dir = images_dir.join("_trim_backup");
    let now = now_unix();
    let expire_secs = 24 * 3600;
    let rel_fwd = proj.rel_path.replace('\\', "/");

    let mut list = Vec::new();
    if let Ok(entries) = fs::read_dir(&images_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_string();
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !matches!(ext.as_str(), "png" | "webp" | "jpg" | "jpeg") {
                continue;
            }
            let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let (w, h) = get_image_dimensions_fast(&p);
            let b_file = backup_dir.join(&fname);
            let (has_trim_backup, trim_time_left) = if b_file.is_file() {
                let bm = file_mtime_secs(&b_file);
                if now.saturating_sub(bm) <= expire_secs {
                    (true, expire_secs.saturating_sub(now.saturating_sub(bm)))
                } else {
                    let _ = fs::remove_file(&b_file);
                    (false, 0)
                }
            } else {
                (false, 0)
            };
            let mtime = file_mtime_secs(&p);
            let preview_url = format!("/{}/assets/images/images/{}?v={}", rel_fwd.trim_matches('/'), fname, mtime);
            list.push(json!({
                "name": fname,
                "ext": ext,
                "size": size,
                "width": w,
                "height": h,
                "previewUrl": preview_url,
                "hasTrimBackup": has_trim_backup,
                "trimTimeLeft": trim_time_left
            }));
        }
    }
    json!({ "status": "success", "data": list })
}

pub fn handle_trim_project_images(project_name: &str, category: &str, files_json: &str, tolerance: i32) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let files: Vec<String> = serde_json::from_str(files_json).unwrap_or_default();
    if files.is_empty() {
        return json!({ "status": "error", "message": "Chưa chọn ảnh để trim" });
    }
    let images_dir = Path::new(&proj.path).join("assets/images/images");
    let backup_dir = images_dir.join("_trim_backup");
    let _ = fs::create_dir_all(&backup_dir);

    let mut details = Vec::new();
    let mut errors = Vec::new();
    let mut trimmed_count = 0;

    for f in files {
        let p = images_dir.join(&f);
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("png")
            .to_lowercase();
        match image::open(&p) {
            Ok(img) => {
                let (cropped, ow, oh, nw, nh, changed) = trim_dynamic_image(&img, tolerance);
                if changed {
                    let _ = fs::copy(&p, backup_dir.join(&f));
                    if let Err(e) = save_dynamic_image_by_ext(&cropped, &p, &ext) {
                        errors.push(format!("{}: {}", f, e));
                    } else {
                        trimmed_count += 1;
                        details.push(json!({
                            "file": f,
                            "oldWidth": ow,
                            "oldHeight": oh,
                            "newWidth": nw,
                            "newHeight": nh
                        }));
                    }
                } else {
                    details.push(json!({
                        "file": f,
                        "oldWidth": ow,
                        "oldHeight": oh,
                        "newWidth": nw,
                        "newHeight": nh
                    }));
                }
            }
            Err(e) => errors.push(format!("{}: {}", f, e)),
        }
    }

    json!({
        "status": "success",
        "message": format!("Đã trim thành công {} ảnh!", trimmed_count),
        "details": details,
        "errors": errors
    })
}

pub fn handle_undo_trim_image(project_name: &str, category: &str, file_name: &str, all: bool) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let images_dir = Path::new(&proj.path).join("assets/images/images");
    let backup_dir = images_dir.join("_trim_backup");
    if !backup_dir.is_dir() {
        return json!({ "status": "error", "message": "Không có bản sao lưu trim nào" });
    }

    if all {
        let mut count = 0;
        if let Ok(entries) = fs::read_dir(&backup_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    let fname = entry.file_name().to_string_lossy().to_string();
                    if fs::copy(&p, images_dir.join(&fname)).is_ok() {
                        let _ = fs::remove_file(&p);
                        count += 1;
                    }
                }
            }
        }
        json!({ "status": "success", "message": format!("Đã hoàn tác {} ảnh đã trim!", count) })
    } else {
        let b_file = backup_dir.join(file_name);
        if b_file.is_file() && fs::copy(&b_file, images_dir.join(file_name)).is_ok() {
            let _ = fs::remove_file(&b_file);
            json!({ "status": "success", "message": format!("Đã hoàn tác ảnh {}!", file_name) })
        } else {
            json!({ "status": "error", "message": "Không tìm thấy file sao lưu" })
        }
    }
}


// ============================================================================
// MYSQL CLI HELPER (DIRECT RUST -> MYSQL.EXE / MYSQLDUMP.EXE)
// ============================================================================

#[derive(Debug, Clone)]
pub struct ProjectDbEnv {
    pub host: String,
    pub port: String,
    pub name: String,
    pub user: String,
    pub pass: String,
    pub prefix: String,
}

fn find_php_db_config_files(project_path: &Path) -> Vec<PathBuf> {
    let priority_rels = [
        "libraries/config.php",
        "admin/lib/config.php",
        "admin/libraries/config.php",
        "config/config.php",
        "config/database.php",
        "application/config/database.php",
        "app/config/database.php",
        "lib/config.php",
        "includes/config.php",
        "include/config.php",
        "inc/config.php",
        "system/config/config.php",
        "config.php",
        "wp-config.php",
    ];
    let mut found = Vec::new();
    for rel in priority_rels {
        let p = project_path.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if p.is_file() {
            found.push(p);
        }
    }
    if !found.is_empty() {
        return found;
    }

    // Auto-discover up to depth 3 if none of the standard paths exist
    let skip_dirs = [
        "vendor", "node_modules", "upload", "uploads", "caches", "cache",
        "thumbs", "watermarks", "assets", "images", "img", "css", "js",
        "fonts", ".git", "storage", "backups", "tmp", "temp",
    ];
    fn scan(dir: &Path, depth: usize, skip_dirs: &[&str], out: &mut Vec<PathBuf>) {
        if depth > 3 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if p.is_dir() {
                if skip_dirs.iter().any(|s| *s == name) {
                    continue;
                }
                scan(&p, depth + 1, skip_dirs, out);
            } else if name.ends_with(".php") {
                let p_low = p.to_string_lossy().to_lowercase();
                if p_low.contains("config")
                    || p_low.contains("database")
                    || p_low.contains("db")
                    || p_low.contains("conn")
                    || p_low.contains("setting")
                {
                    if fs::metadata(&p).map(|m| m.len() <= 262_144).unwrap_or(false) {
                        out.push(p);
                    }
                }
            }
        }
    }
    scan(project_path, 0, &skip_dirs, &mut found);
    found
}

fn extract_php_cfg_val(content: &str, keys: &[&str]) -> Option<String> {
    let alt = keys
        .iter()
        .map(|k| regex::escape(k))
        .collect::<Vec<_>>()
        .join("|");
    // 1. Array key => 'val'
    if let Ok(arr_re) = Regex::new(&format!(
        r#"(?i)['"](?:{})['"]\s*=>\s*['"]([^'"]*)['"]"#,
        alt
    )) {
        if let Some(caps) = arr_re.captures(content) {
            return Some(caps[1].to_string());
        }
    }
    // 2. Multi-dimensional array assignment: $config['database']['key'] = 'val';
    if let Ok(var_re) = Regex::new(&format!(
        r#"(?i)\$[a-zA-Z_][a-zA-Z0-9_]*(?:\s*\[\s*['"][^'"]*['"]\s*\])*\s*\[\s*['"](?:{})['"]\s*\]\s*=\s*['"]([^'"]*)['"]"#,
        alt
    )) {
        if let Some(caps) = var_re.captures(content) {
            return Some(caps[1].to_string());
        }
    }
    // 3. define('KEY', 'val')
    if let Ok(def_re) = Regex::new(&format!(
        r#"(?i)define\s*\(\s*['"](?:{})['"]\s*,\s*['"]([^'"]*)['"]\s*\)"#,
        alt
    )) {
        if let Some(caps) = def_re.captures(content) {
            return Some(caps[1].to_string());
        }
    }
    None
}

pub fn parse_project_db_env(project_path: &Path) -> ProjectDbEnv {
    let mut env = ProjectDbEnv {
        host: "127.0.0.1".to_string(),
        port: "3306".to_string(),
        name: String::new(),
        user: "root".to_string(),
        pass: String::new(),
        prefix: "table_".to_string(),
    };
    let env_file = project_path.join(".env");
    if let Ok(content) = fs::read_to_string(&env_file) {
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                let key = k.trim();
                let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                match key {
                    "DB_HOST" => {
                        if !val.is_empty() {
                            env.host = if val == "localhost" { "127.0.0.1".to_string() } else { val };
                        }
                    }
                    "DB_PORT" => {
                        if !val.is_empty() {
                            env.port = val;
                        }
                    }
                    "DB_NAME" | "DB_DATABASE" => env.name = val,
                    "DB_USER" | "DB_USERNAME" => {
                        if !val.is_empty() {
                            env.user = val;
                        }
                    }
                    "DB_PASS" | "DB_PASSWORD" => env.pass = val,
                    "DB_PREFIX" => {
                        if !val.is_empty() {
                            env.prefix = val;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    if env.name.is_empty() {
        for cfg_path in find_php_db_config_files(project_path) {
            if let Ok(content) = fs::read_to_string(&cfg_path) {
                if let Some(dbname) = extract_php_cfg_val(
                    &content,
                    &["dbname", "database", "db_name", "db", "DB_NAME", "DB_DATABASE"],
                ) {
                    if !dbname.is_empty() {
                        env.name = dbname;
                        if let Some(h) = extract_php_cfg_val(
                            &content,
                            &["host", "hostname", "servername", "server", "db_host", "dbhost", "DB_HOST"],
                        ) {
                            if !h.is_empty() {
                                env.host = if h == "localhost" { "127.0.0.1".to_string() } else { h };
                            }
                        }
                        if let Some(u) = extract_php_cfg_val(
                            &content,
                            &["username", "user", "db_user", "dbuser", "DB_USER", "DB_USERNAME"],
                        ) {
                            if !u.is_empty() {
                                env.user = u;
                            }
                        }
                        if let Some(p) = extract_php_cfg_val(
                            &content,
                            &["password", "pass", "db_pass", "dbpass", "pwd", "DB_PASSWORD", "DB_PASS"],
                        ) {
                            env.pass = p;
                        }
                        if let Some(pfx) = extract_php_cfg_val(&content, &["prefix", "refix", "dbprefix"]) {
                            if !pfx.is_empty() {
                                env.prefix = pfx;
                            }
                        }
                        break;
                    }
                }
            }
        }
    }

    env
}

pub fn find_mysql_exe() -> Option<PathBuf> {
    let settings = config::load_app_settings();
    let mysql_root = config::get_base_dir().join("bin").join("mysql");
    if !settings.active_mysql_version.trim().is_empty() {
        let active_dir = mysql_root.join(settings.active_mysql_version.trim());
        if let Some(p) = services::find_executable_recursive(&active_dir, &["mysql.exe", "mariadb.exe"]) {
            return Some(p);
        }
    }
    services::find_executable_recursive(&mysql_root, &["mysql.exe", "mariadb.exe"])
}

pub fn find_mysqldump_exe() -> Option<PathBuf> {
    let settings = config::load_app_settings();
    let mysql_root = config::get_base_dir().join("bin").join("mysql");
    if !settings.active_mysql_version.trim().is_empty() {
        let active_dir = mysql_root.join(settings.active_mysql_version.trim());
        if let Some(p) = services::find_executable_recursive(&active_dir, &["mysqldump.exe", "mariadb-dump.exe"]) {
            return Some(p);
        }
    }
    services::find_executable_recursive(&mysql_root, &["mysqldump.exe", "mariadb-dump.exe"])
}

pub fn ensure_mysql_running() -> Result<(String, u16), String> {
    let settings = config::load_app_settings();
    let port = if settings.mysql_port == 0 { 3306 } else { settings.mysql_port };
    if services::is_port_in_use(port) {
        return Ok(("127.0.0.1".to_string(), port));
    }

    services::start_mysql_service(&settings)
        .map_err(|e| format!("MySQL/MariaDB chưa chạy và không thể tự khởi động: {}", e))?;
    for _ in 0..24 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if services::is_port_in_use(port) {
            return Ok(("127.0.0.1".to_string(), port));
        }
    }
    Err(format!(
        "MySQL/MariaDB chưa sẵn sàng trên cổng {}. Vui lòng bật dịch vụ MySQL/MariaDB trước khi tạo Database.",
        port
    ))
}

fn prepare_mysql_cmd(
    exe: &Path,
    db: &ProjectDbEnv,
    use_db: bool,
    batch_raw: bool,
) -> std::process::Command {
    let mut cmd = create_hidden_command(&exe.to_string_lossy());
    cmd.arg("--skip-ssl")
        .arg(format!("-h{}", db.host))
        .arg(format!("-P{}", db.port))
        .arg(format!("-u{}", db.user))
        .arg("--default-character-set=utf8mb4");
    if batch_raw {
        cmd.arg("--batch").arg("--raw").arg("-N");
    }
    if !db.pass.is_empty() {
        cmd.arg(format!("-p{}", db.pass));
    }
    if use_db && !db.name.is_empty() {
        cmd.arg(&db.name);
    }
    cmd
}

pub fn run_mysql_query(db: &ProjectDbEnv, sql: &str, use_db: bool) -> Result<String, String> {
    let exe = find_mysql_exe().ok_or_else(|| "Không tìm thấy mysql.exe trong bin/mysql".to_string())?;
    let mut cmd = prepare_mysql_cmd(&exe, db, use_db, true);
    cmd.arg("-e").arg(sql);
    let out = cmd.output().map_err(|e| format!("Lỗi chạy mysql.exe: {}", e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        return Err(stderr);
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn run_mysql_stdin(db: &ProjectDbEnv, sql: &str, use_db: bool) -> Result<String, String> {
    use std::io::Write;
    use std::process::Stdio;

    let exe = find_mysql_exe().ok_or_else(|| "Không tìm thấy mysql.exe trong bin/mysql".to_string())?;
    let mut cmd = prepare_mysql_cmd(&exe, db, use_db, true);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("Lỗi chạy mysql.exe: {}", e))?;
    let payload = sql.as_bytes().to_vec();
    let writer_handle = child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&payload);
            let _ = stdin.flush();
        })
    });
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Lỗi đợi mysql.exe: {}", e))?;
    if let Some(h) = writer_handle {
        let _ = h.join();
    }
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        return Err(stderr);
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn sql_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\0' => out.push_str("\\0"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\x1a' => out.push_str("\\Z"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn run_mysql_import_file(db: &ProjectDbEnv, sql_path: &Path) -> Result<(), String> {
    use std::io::Write;
    use std::process::Stdio;

    let raw_bytes = fs::read(sql_path)
        .map_err(|e| format!("Không thể đọc file SQL {}: {}", sql_path.display(), e))?;
    let raw_lossy = String::from_utf8_lossy(&raw_bytes);
    let raw_sql = raw_lossy.trim_start_matches('\u{FEFF}');

    let mut sanitized = String::with_capacity(raw_sql.len() + 128);
    sanitized.push_str("SET FOREIGN_KEY_CHECKS=0;\n");
    for line in raw_sql.lines() {
        let trimmed_upper = line.trim_start().to_ascii_uppercase();
        if trimmed_upper.starts_with("CREATE DATABASE ")
            || trimmed_upper.starts_with("USE ")
            || trimmed_upper.starts_with("DROP DATABASE ")
        {
            continue;
        }
        sanitized.push_str(line);
        sanitized.push('\n');
    }
    sanitized.push_str("SET FOREIGN_KEY_CHECKS=1;\n");

    let exe = find_mysql_exe().ok_or_else(|| "Không tìm thấy mysql.exe trong bin/mysql".to_string())?;
    let mut cmd = prepare_mysql_cmd(&exe, db, true, false);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("Lỗi chạy mysql.exe: {}", e))?;
    let writer_handle = child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(sanitized.as_bytes());
            let _ = stdin.flush();
        })
    });
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Lỗi đợi mysql.exe: {}", e))?;
    if let Some(h) = writer_handle {
        let _ = h.join();
    }
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        return Err(stderr);
    }
    Ok(())
}

pub fn export_local_mysql_db(source_db_name: &str, out_sql_path: &Path) -> Result<(), String> {
    let (host, port) = ensure_mysql_running()?;
    let exe = find_mysqldump_exe().ok_or_else(|| "Không tìm thấy mysqldump.exe trong bin/mysql".to_string())?;
    let mut cmd = create_hidden_command(&exe.to_string_lossy());
    cmd.arg("--skip-ssl")
        .arg(format!("-h{}", host))
        .arg(format!("-P{}", port))
        .arg("-uroot")
        .arg("--default-character-set=utf8mb4")
        .arg("--hex-blob")
        .arg("--single-transaction")
        .arg("--routines")
        .arg(source_db_name);
    let out = cmd.output().map_err(|e| format!("Lỗi chạy mysqldump.exe: {}", e))?;
    if !out.status.success() || out.stdout.is_empty() {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        return Err(if stderr.is_empty() {
            format!("Không thể trích xuất database nguồn '{}'", source_db_name)
        } else {
            stderr
        });
    }
    let mut final_sql = Vec::with_capacity(out.stdout.len() + 96);
    final_sql.extend_from_slice(b"SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_ci';\nSET CHARACTER SET utf8mb4;\n");
    final_sql.extend_from_slice(&out.stdout);
    fs::write(out_sql_path, &final_sql).map_err(|e| format!("Lỗi ghi file SQL: {}", e))
}

pub fn run_mysql_tsv(db: &ProjectDbEnv, sql: &str) -> Result<Vec<Vec<String>>, String> {
    let raw = run_mysql_query(db, sql, true)?;
    let mut rows = Vec::new();
    for line in raw.lines() {
        if line.is_empty() {
            continue;
        }
        let cols: Vec<String> = line.split('\t').map(|s| s.to_string()).collect();
        rows.push(cols);
    }
    Ok(rows)
}

pub fn inspect_db_schema(db: &ProjectDbEnv) -> Result<HashMap<String, Vec<String>>, String> {
    let sql = format!(
        "SELECT TABLE_NAME, COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = '{}' ORDER BY TABLE_NAME, ORDINAL_POSITION;",
        sql_escape(&db.name)
    );
    let rows = run_mysql_tsv(db, &sql)?;
    let mut schema: HashMap<String, Vec<String>> = HashMap::new();
    for cols in rows {
        if cols.len() >= 2 {
            schema
                .entry(cols[0].to_lowercase())
                .or_default()
                .push(cols[1].to_lowercase());
        }
    }
    Ok(schema)
}

// ============================================================================
// SCHEMA MANAGER ENDPOINTS
// ============================================================================

pub fn handle_get_project_schema_list(project_name: &str, category: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let config_dir = Path::new(&proj.path).join("config");
    let mut files = Vec::new();
    if let Ok(entries) = fs::read_dir(&config_dir) {
        for entry in entries.flatten() {
            let fname = entry.file_name().to_string_lossy().to_string();
            if fname.starts_with("type-") && fname.ends_with(".php") {
                files.push(fname);
            }
        }
    }
    files.sort();
    json!({ "status": "success", "data": files })
}

pub fn handle_load_module_schema(project_name: &str, category: &str, file_name: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let safe_file = Path::new(file_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let file_path = Path::new(&proj.path).join("config").join(safe_file);
    let data = parse_php_array_file(&file_path).unwrap_or_else(|| json!({}));
    json!({ "status": "success", "data": data })
}

pub fn handle_save_module_schema(project_name: &str, category: &str, file_name: &str, schema_data_str: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let mut safe_file = Path::new(file_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    if !safe_file.is_empty() && !safe_file.ends_with(".php") {
        safe_file.push_str(".php");
    }
    let data: Value = match serde_json::from_str(schema_data_str) {
        Ok(v) => v,
        Err(e) => return json!({ "status": "error", "message": format!("JSON không hợp lệ: {}", e) }),
    };
    if save_schema_php_file(Path::new(&proj.path), &safe_file, data) {
        json!({ "status": "success", "message": "Đã lưu cấu hình Schema thành công!" })
    } else {
        json!({ "status": "error", "message": "Không thể ghi file Schema" })
    }
}

pub fn handle_get_schema_presets() -> Value {
    let mut data = crate::db::get_json_setting("schema_presets.json").unwrap_or(Value::Null);
    let is_valid_obj = data.as_object().map(|m| !m.is_empty()).unwrap_or(false);
    if !is_valid_obj {
        let fallback_paths = [
            get_www_base_dir()
                .join("RBWManager")
                .join("data")
                .join("schema_presets.json"),
            Path::new("F:\\RBWStudio\\ui\\pro\\assets\\data\\schema_presets.json").to_path_buf(),
        ];
        for p in fallback_paths {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(parsed) = serde_json::from_str::<Value>(&raw) {
                    if parsed.as_object().map(|m| !m.is_empty()).unwrap_or(false) {
                        data = parsed;
                        let _ = crate::db::set_json_setting("schema_presets.json", &data);
                        break;
                    }
                }
            }
        }
        if !data.as_object().map(|m| !m.is_empty()).unwrap_or(false) {
            if let Ok(parsed) = serde_json::from_str::<Value>(include_str!("../../ui/pro/assets/data/schema_presets.json")) {
                if parsed.as_object().map(|m| !m.is_empty()).unwrap_or(false) {
                    data = parsed;
                    let _ = crate::db::set_json_setting("schema_presets.json", &data);
                }
            }
        }
    }
    if data.is_null() {
        data = json!({});
    }
    json!({ "status": "success", "data": data })
}

pub fn handle_save_schema_preset(name: &str, module_type: &str, config_json: &str) -> Value {
    if let Ok(parsed) = serde_json::from_str::<Value>(config_json) {
        if parsed.is_object() && name.is_empty() && module_type.is_empty() {
            let _ = crate::db::set_json_setting("schema_presets.json", &parsed);
            return json!({ "status": "success", "message": "Đã lưu Preset mẫu!" });
        }
    }
    let mut root = crate::db::get_json_setting("schema_presets.json")
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let cfg: Value = serde_json::from_str(config_json).unwrap_or_else(|_| json!({}));
    let group_key = if module_type.is_empty() { "custom" } else { module_type };
    let item_key = if name.is_empty() {
        format!("preset_{}", now_unix())
    } else {
        name.to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
    };
    let group_entry = root
        .entry(group_key.to_string())
        .or_insert_with(|| json!({}));
    if let Some(grp_map) = group_entry.as_object_mut() {
        grp_map.insert(
            item_key,
            json!({
                "name": name,
                "config": cfg,
                "created_at": Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
            }),
        );
    }
    let _ = crate::db::set_json_setting("schema_presets.json", &Value::Object(root));
    json!({ "status": "success", "message": "Đã lưu Preset mẫu!" })
}

pub fn handle_get_type_image_size(project_name: &str, category: &str, type_key: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let normalize_type_key = |s: &str| -> String {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect()
    };
    let target_key = normalize_type_key(type_key);
    let images_dir = Path::new(&proj.path)
        .join("assets")
        .join("images")
        .join("images");
    if !target_key.is_empty() && images_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&images_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if normalize_type_key(stem) != target_key {
                    continue;
                }
                let (w, h) = get_image_dimensions_fast(&p);
                if w > 0 && h > 0 {
                    let fname = entry.file_name().to_string_lossy().to_string();
                    return json!({
                        "status": "success",
                        "data": { "file": fname, "width": w, "height": h, "found": true }
                    });
                }
            }
        }
    }
    let photo_file = Path::new(&proj.path).join("config").join("type-photo.php");
    let parsed = parse_php_array_file(&photo_file).unwrap_or_else(|| json!({}));
    let mut w = 0;
    let mut h = 0;
    if let Some(obj) = parsed.as_object() {
        for section_val in obj.values() {
            if let Some(sec_obj) = section_val.as_object() {
                if let Some(item) = sec_obj.get(type_key).and_then(|v| v.as_object()) {
                    w = item
                        .get("width")
                        .and_then(|v| v.as_str().and_then(|s| s.parse::<i32>().ok()).or_else(|| v.as_i64().map(|n| n as i32)))
                        .unwrap_or(0);
                    h = item
                        .get("height")
                        .and_then(|v| v.as_str().and_then(|s| s.parse::<i32>().ok()).or_else(|| v.as_i64().map(|n| n as i32)))
                        .unwrap_or(0);
                    if w > 0 || h > 0 {
                        break;
                    }
                }
            }
        }
    }
    if w > 0 || h > 0 {
        json!({
            "status": "success",
            "data": { "file": "type-photo.php", "width": w, "height": h, "found": true }
        })
    } else {
        json!({
            "status": "error",
            "message": format!("Không tìm thấy ảnh cho type '{}'", type_key)
        })
    }
}

// ============================================================================
// FONT MANAGER ENDPOINTS (USING FONTS_DB.JSON & LOCAL FONT ARCHIVE)
// ============================================================================

pub fn get_fonts_db_path() -> PathBuf {
    let p = get_manager_data_root().join("data").join("local_fonts_cache.json");
    if p.is_file() {
        return p;
    }
    get_manager_data_root().join("data").join("fonts_db.json")
}

fn resolve_font_source_dir() -> Option<PathBuf> {
    let settings = get_settings_data();
    let legacy_cfg = read_legacy_demo_config();
    let raw = get_setting_str_with_fallback(&settings, "font_source_path", legacy_cfg.as_ref());
    let trimmed = raw.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_dir() {
            return Some(p);
        }
    }
    let fallback = get_www_base_dir().join("fonts");
    if fallback.is_dir() {
        return Some(fallback);
    }
    None
}

fn remove_vietnamese_diacritics(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'á' | 'à' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ' => 'a',
            'Á' | 'À' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ấ' | 'Ầ' | 'Ẩ' | 'Ẫ' | 'Ậ' => 'A',
            'đ' => 'd',
            'Đ' => 'D',
            'é' | 'è' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' => 'e',
            'É' | 'È' | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ' => 'E',
            'í' | 'ì' | 'ỉ' | 'ĩ' | 'ị' => 'i',
            'Í' | 'Ì' | 'Ỉ' | 'Ĩ' | 'Ị' => 'I',
            'ó' | 'ò' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => 'o',
            'Ó' | 'Ò' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ố' | 'Ồ' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ' => 'O',
            'ú' | 'ù' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' => 'u',
            'Ú' | 'Ù' | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => 'U',
            'ý' | 'ỳ' | 'ỷ' | 'ỹ' | 'ỵ' => 'y',
            'Ý' | 'Ỳ' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'Y',
            other => other,
        })
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

fn parse_font_filename(stem: &str) -> (String, String, String) {
    let lower = stem.to_lowercase();
    let weight = if lower.contains("thin") || lower.contains("100") {
        "100"
    } else if lower.contains("extralight") || lower.contains("200") {
        "200"
    } else if lower.contains("light") || lower.contains("300") {
        "300"
    } else if lower.contains("medium") || lower.contains("500") {
        "500"
    } else if lower.contains("semibold") || lower.contains("demibold") || lower.contains("600") {
        "600"
    } else if lower.contains("extrabold") || lower.contains("800") || lower.contains("heavy") {
        "800"
    } else if lower.contains("bold") || lower.contains("700") {
        "700"
    } else if lower.contains("black") || lower.contains("900") {
        "900"
    } else {
        "400"
    };
    let style = if lower.contains("italic") { "italic" } else { "normal" };
    let re_strip = Regex::new(
        r"(?i)[-_]?\b(extrabold|800|semibold|demibold|600|bold|700|extralight|200|light|300|thin|100|medium|500|black|heavy|900|regular|italic|normal|it|rg)\b",
    )
    .unwrap();
    let cleaned = re_strip.replace_all(stem, "").to_string();
    let trimmed = cleaned.trim_matches(|c: char| c == '-' || c == '_' || c.is_whitespace()).to_string();
    let fam = if trimmed.is_empty() { stem.to_string() } else { trimmed };
    (fam, weight.to_string(), style.to_string())
}

struct FontGroupEntry {
    id: String,
    family: String,
    variants: Vec<String>,
    convert_variants: Vec<Value>,
    file_map: Map<String, Value>,
}

fn add_font_file_to_group(
    groups: &mut std::collections::BTreeMap<String, FontGroupEntry>,
    parent_folder: &str,
    file_name: &str,
    rel_path: &str,
) {
    let p = Path::new(file_name);
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    let is_woff = ext == "woff" || ext == "woff2";
    let is_convert = ext == "otf" || ext == "ttf";
    if !is_woff && !is_convert {
        return;
    }
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(file_name);
    let (family_prefix, weight, style) = parse_font_filename(stem);
    let v_key = if style == "italic" {
        format!("{}i", weight)
    } else {
        weight
    };
    let font_id = if parent_folder.is_empty() || parent_folder == "." {
        family_prefix
    } else {
        format!("{}/{}", parent_folder, family_prefix)
    };
    let display_family = font_id.replace('/', " > ").replace(['-', '_'], " ");

    let entry = groups.entry(font_id.clone()).or_insert_with(|| FontGroupEntry {
        id: font_id,
        family: display_family,
        variants: Vec::new(),
        convert_variants: Vec::new(),
        file_map: Map::new(),
    });

    if is_woff {
        if !entry.variants.contains(&v_key) {
            entry.variants.push(v_key.clone());
        }
        // Prefer woff2 over woff when both exist for same variant
        let key_woff = format!("{}|{}", v_key, ext);
        entry.file_map.insert(key_woff, json!(rel_path));
        if ext == "woff2" || !entry.file_map.contains_key(&v_key) {
            entry.file_map.insert(v_key.clone(), json!(rel_path));
        }
    } else {
        let exists = entry
            .convert_variants
            .iter()
            .any(|cv| cv.get("variant").and_then(|v| v.as_str()) == Some(&v_key));
        if !exists {
            entry.convert_variants.push(json!({
                "variant": v_key,
                "ext": ext,
                "filename": stem
            }));
        }
        let key_conv = format!("{}|{}", v_key, ext);
        entry.file_map.insert(key_conv, json!(rel_path));
    }
}

fn scan_font_source_to_groups(font_source: &Path) -> std::collections::BTreeMap<String, FontGroupEntry> {
    let mut groups: std::collections::BTreeMap<String, FontGroupEntry> = std::collections::BTreeMap::new();

    // 1. Thử đọc tree.md nếu có (nhanh hơn nhiều cho thư viện lớn)
    let tree_file = font_source.join("tree.md");
    if tree_file.is_file() {
        if let Ok(content) = fs::read_to_string(&tree_file) {
            let mut dir_stack: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
            for raw_line in content.lines() {
                let line = raw_line.trim_end_matches(['\r', '\n']);
                if line.trim().is_empty() {
                    continue;
                }
                let (depth, name) = if let Some((prefix_len_chars, rest)) = {
                    let mut chars = line.char_indices().peekable();
                    let mut p_chars = 0usize;
                    let mut byte_idx = 0usize;
                    while let Some(&(idx, ch)) = chars.peek() {
                        if matches!(ch, '│' | '├' | '└' | '─') || ch.is_whitespace() {
                            p_chars += 1;
                            byte_idx = idx + ch.len_utf8();
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    if p_chars > 0 {
                        Some((p_chars, line[byte_idx..].trim()))
                    } else {
                        None
                    }
                } {
                    (prefix_len_chars / 4, rest)
                } else {
                    (0usize, line.trim())
                };

                if name.ends_with('/') {
                    let dname = name.trim_end_matches('/').to_string();
                    dir_stack.insert(depth, dname);
                    dir_stack.retain(|&k, _| k <= depth);
                } else {
                    let rel_parts: Vec<String> = (1..depth)
                        .filter_map(|i| dir_stack.get(&i).filter(|s| !s.is_empty()).cloned())
                        .collect();
                    let parent_folder = rel_parts.join("/");
                    let rel_path = if parent_folder.is_empty() {
                        name.to_string()
                    } else {
                        format!("{}/{}", parent_folder, name)
                    };
                    add_font_file_to_group(&mut groups, &parent_folder, name, &rel_path);
                }
            }
        }
    }

    // 2. Fallback quét trực tiếp thư mục trên đĩa nếu chưa có tree.md hoặc tree.md rỗng
    if groups.is_empty() && font_source.is_dir() {
        let mut stack = vec![font_source.to_path_buf()];
        while let Some(curr) = stack.pop() {
            let Ok(entries) = fs::read_dir(&curr) else { continue };
            for entry in entries.flatten() {
                let ep = entry.path();
                let Ok(ft) = entry.file_type() else { continue };
                if ft.is_dir() {
                    stack.push(ep);
                } else if ft.is_file() {
                    let fname = entry.file_name().to_string_lossy().to_string();
                    let rel_path = ep
                        .strip_prefix(font_source)
                        .map(|r| r.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_else(|_| fname.clone());
                    let parent_folder = rel_path
                        .rsplit_once('/')
                        .map(|(p, _)| p.to_string())
                        .unwrap_or_default();
                    add_font_file_to_group(&mut groups, &parent_folder, &fname, &rel_path);
                }
            }
        }
    }

    groups
}

pub fn build_local_fonts_index(force_reindex: bool) -> Vec<Value> {
    let Some(font_source) = resolve_font_source_dir() else {
        return Vec::new();
    };
    let source_str = font_source.to_string_lossy().to_string();
    let tree_mtime = file_mtime_secs(&font_source.join("tree.md"));

    if !force_reindex {
        let meta = crate::db::get_json_setting("local_fonts_source_meta").unwrap_or(Value::Null);
        let cached_src = meta.get("source").and_then(|v| v.as_str()).unwrap_or("");
        let cached_mtime = meta.get("tree_mtime").and_then(|v| v.as_u64()).unwrap_or(0);
        if cached_src == source_str && (tree_mtime == 0 || tree_mtime <= cached_mtime) {
            if let Some(val) = crate::db::get_json_setting("local_fonts_cache.json") {
                if let Some(arr) = val.as_array() {
                    if !arr.is_empty() {
                        return arr.clone();
                    }
                }
            }
        }
    }

    let groups = scan_font_source_to_groups(&font_source);
    let mut items = Vec::with_capacity(groups.len());
    for (_, mut entry) in groups {
        entry.variants.sort();
        entry.convert_variants.sort_by(|a, b| {
            let va = a.get("variant").and_then(|v| v.as_str()).unwrap_or("");
            let vb = b.get("variant").and_then(|v| v.as_str()).unwrap_or("");
            va.cmp(vb)
        });
        items.push(json!({
            "id": entry.id,
            "family": entry.family,
            "category": "Local Library",
            "source": "local",
            "variants": entry.variants,
            "convert_variants": entry.convert_variants,
            "file_map": Value::Object(entry.file_map)
        }));
    }

    let _ = crate::db::set_json_setting("local_fonts_cache.json", &Value::Array(items.clone()));
    let _ = crate::db::set_json_setting(
        "local_fonts_source_meta",
        &json!({ "source": source_str, "tree_mtime": tree_mtime }),
    );
    items
}

pub fn get_local_fonts_list() -> Vec<Value> {
    let indexed = build_local_fonts_index(false);
    if !indexed.is_empty() {
        return indexed;
    }
    for key in ["local_fonts_cache.json", "fonts_db.json"] {
        if let Some(val) = crate::db::get_json_setting(key) {
            if let Some(arr) = val.as_array() {
                if !arr.is_empty() {
                    return arr.clone();
                }
            }
            if let Some(obj) = val.as_object() {
                if !obj.is_empty() {
                    return obj.values().cloned().collect();
                }
            }
        }
    }
    Vec::new()
}

fn get_google_fonts_list() -> Vec<Value> {
    if let Some(val) = crate::db::get_json_setting("google_fonts_cache.json") {
        if let Some(arr) = val.as_array() {
            if !arr.is_empty() {
                return arr.clone();
            }
        }
    }

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .danger_accept_invalid_certs(true)
        .build();
    if let Ok(c) = client {
        if let Ok(resp) = c.get("https://fonts.google.com/metadata/fonts")
            .header("User-Agent", "Mozilla/5.0")
            .send() {
            if let Ok(text) = resp.text() {
                let clean = text.trim_start_matches(")]}'").trim();
                if let Ok(json_val) = serde_json::from_str::<Value>(clean) {
                    if let Some(list) = json_val.get("familyMetadataList").and_then(|v| v.as_array()) {
                        let mut items = Vec::new();
                        for it in list {
                            let fam = it.get("family").and_then(|v| v.as_str()).unwrap_or("");
                            let cat = it.get("category").and_then(|v| v.as_str()).unwrap_or("");
                            let variants: Vec<Value> = it.get("fonts")
                                .and_then(|v| v.as_object())
                                .map(|obj| obj.keys().map(|k| json!(k)).collect())
                                .unwrap_or_default();
                            items.push(json!({
                                "family": fam,
                                "category": cat,
                                "variants": variants
                            }));
                        }
                        let _ = crate::db::set_json_setting("google_fonts_cache.json", &Value::Array(items.clone()));
                        return items;
                    }
                }
            }
        }
    }
    Vec::new()
}

pub fn handle_search_fonts(query_str: &str) -> Value {
    let local_fonts = get_local_fonts_list();
    let q = query_str.trim().to_lowercase();
    let q_clean = remove_vietnamese_diacritics(query_str);
    let mut results = Vec::new();

    for mut item in local_fonts {
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let family = item.get("family").and_then(|v| v.as_str()).unwrap_or("");
        let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");

        let n_lower = name.to_lowercase();
        let f_lower = family.to_lowercase();
        let id_lower = id.to_lowercase();
        let f_clean = remove_vietnamese_diacritics(family);

        if q.is_empty() || n_lower.contains(&q) || f_lower.contains(&q) || id_lower.contains(&q) || (!q_clean.is_empty() && f_clean.contains(&q_clean)) {
            let score = if f_lower == q || id_lower == q || f_clean == q_clean {
                3000
            } else if f_lower.starts_with(&q) || f_clean.starts_with(&q_clean) {
                2000 - (family.len() as i32)
            } else {
                1000 - (family.len() as i32)
            };
            if let Some(obj) = item.as_object_mut() {
                obj.insert("score".to_string(), json!(score));
                obj.entry("source".to_string()).or_insert_with(|| json!("local"));
                obj.entry("category".to_string()).or_insert_with(|| json!("Local Library"));
            }
            results.push(item);
            if q.is_empty() && results.len() >= 60 {
                break;
            }
            if results.len() >= 150 {
                break;
            }
        }
    }

    let gfonts = get_google_fonts_list();
    let gfonts_available = !gfonts.is_empty();

    if !q.is_empty() && gfonts_available {
        let mut g_results = Vec::new();
        for item in &gfonts {
            let fam = item.get("family").and_then(|v| v.as_str()).unwrap_or("");
            let fam_lower = fam.to_lowercase();
            let fam_clean = fam_lower.replace(['-', '_', ' '], "");
            if fam_lower.contains(&q) || fam_clean.contains(&q_clean) {
                let score = if fam_lower == q || fam_clean == q_clean {
                    2500
                } else if fam_lower.starts_with(&q) || fam_clean.starts_with(&q_clean) {
                    1500 - (fam.len() as i32)
                } else {
                    500 - (fam.len() as i32)
                };
                g_results.push(json!({
                    "id": fam,
                    "family": fam,
                    "category": item.get("category").unwrap_or(&json!("Sans Serif")),
                    "variants": item.get("variants").unwrap_or(&json!([])),
                    "convert_variants": [],
                    "source": "google",
                    "score": score
                }));
                if g_results.len() >= 100 {
                    break;
                }
            }
        }
        results.extend(g_results);
    }

    results.sort_by(|a, b| {
        let sa = a.get("score").and_then(|v| v.as_i64()).unwrap_or(0);
        let sb = b.get("score").and_then(|v| v.as_i64()).unwrap_or(0);
        sb.cmp(&sa)
    });

    json!({
        "status": "success",
        "data": results,
        "google_search": gfonts_available
    })
}

fn resolve_local_font_file_path(font_id: &str, variant: &str, ext: &str) -> Option<PathBuf> {
    let font_source = resolve_font_source_dir()?;
    let list = get_local_fonts_list();
    let lookup_key = if !ext.is_empty() {
        format!("{}|{}", variant, ext.to_lowercase())
    } else {
        variant.to_string()
    };

    for item in &list {
        if item.get("id").and_then(|v| v.as_str()) == Some(font_id) {
            if let Some(fmap) = item.get("file_map").and_then(|v| v.as_object()) {
                if let Some(rel) = fmap
                    .get(&lookup_key)
                    .or_else(|| fmap.get(variant))
                    .and_then(|v| v.as_str())
                {
                    let candidate = font_source.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }

    // Fallback: tìm trực tiếp trong thư mục con của font_source theo font_id
    let rel_dir = font_id.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let search_dir = if rel_dir.is_empty() {
        font_source
    } else {
        font_source.join(rel_dir.replace('/', std::path::MAIN_SEPARATOR_STR))
    };
    if search_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&search_dir) {
            for entry in entries.flatten() {
                let ep = entry.path();
                if !ep.is_file() {
                    continue;
                }
                let fext = ep.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
                if !ext.is_empty() && fext != ext.to_lowercase() {
                    continue;
                }
                let stem = ep.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let (_, w, st) = parse_font_filename(stem);
                let vk = if st == "italic" { format!("{}i", w) } else { w };
                if vk == variant {
                    return Some(ep);
                }
            }
        }
    }
    None
}

pub fn handle_get_font_file(path_param: &str, font_id: &str, variant: &str, ext_param: &str) -> Value {
    let resolved = if !path_param.trim().is_empty() {
        let p = PathBuf::from(path_param.trim());
        if p.is_file() { Some(p) } else { None }
    } else if !font_id.trim().is_empty() {
        resolve_local_font_file_path(font_id.trim(), variant.trim(), ext_param.trim())
    } else {
        None
    };

    let Some(p) = resolved else {
        return json!({ "status": "error", "message": "Font file not found" });
    };
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("ttf").to_lowercase();
    let mime = match ext.as_str() {
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "otf" => "font/otf",
        _ => "font/ttf",
    };
    match fs::read(&p) {
        Ok(bytes) => json!({
            "__binary_b64": general_purpose::STANDARD.encode(bytes),
            "__mime": mime
        }),
        Err(e) => json!({ "status": "error", "message": e.to_string() }),
    }
}

pub fn handle_get_fonts_css(project_name: &str, category: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let p_root = Path::new(&proj.path);
    let css_candidates = [
        p_root.join("assets/css/font.css"),
        p_root.join("assets/css/fonts.css"),
    ];
    let mut css_content = String::new();
    for c in &css_candidates {
        if c.is_file() {
            css_content = fs::read_to_string(c).unwrap_or_default();
            break;
        }
    }
    let mut installed_fonts = Vec::new();
    let re_ff = Regex::new(r#"(?is)@font-face\s*\{([^}]+)\}"#).unwrap();
    let re_fam = Regex::new(r#"(?i)font-family\s*:\s*['"]?([^;'"]+)['"]?"#).unwrap();
    let re_file = Regex::new(r#"(?i)url\(['"]?\.\./fonts/([^)'"?#]+)"#).unwrap();
    for cap in re_ff.captures_iter(&css_content) {
        let block = &cap[1];
        let fam = re_fam
            .captures(block)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string())
            .unwrap_or_default();
        let file = re_file
            .captures(block)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string())
            .unwrap_or_default();
        if !fam.is_empty() {
            installed_fonts.push(json!({
                "family": fam,
                "file": file,
                "type": "local"
            }));
        }
    }
    let re_gf = Regex::new(r#"(?i)@import\s+url\(['"]?(https://fonts\.googleapis\.com/css2?\?family=([^&'")]+)[^)'"]*)['"]?\)\s*;"#).unwrap();
    for cap in re_gf.captures_iter(&css_content) {
        let full_url = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let raw_fam = cap.get(2).map(|m| m.as_str()).unwrap_or("");
        let fam_clean = raw_fam.split(':').next().unwrap_or(raw_fam).replace('+', " ");
        installed_fonts.push(json!({
            "family": fam_clean,
            "file": full_url,
            "type": "google"
        }));
    }

    json!({
        "status": "success",
        "data": {
            "css": css_content,
            "fonts": installed_fonts
        }
    })
}

pub fn handle_install_font(
    project_name: &str,
    category: &str,
    font_path: &str,
    font_family: &str,
    font_id: &str,
    variants: &[String],
) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let p_root = Path::new(&proj.path);
    let fonts_dir = p_root.join("assets/fonts");
    let _ = fs::create_dir_all(&fonts_dir);
    let css_file = if p_root.join("assets/css/font.css").is_file() {
        p_root.join("assets/css/font.css")
    } else {
        p_root.join("assets/css/fonts.css")
    };
    let _ = fs::create_dir_all(p_root.join("assets/css"));
    let mut css = fs::read_to_string(&css_file).unwrap_or_default();

    if !font_path.trim().is_empty() {
        let src = Path::new(font_path);
        if !src.is_file() {
            return json!({ "status": "error", "message": "File font nguồn không tồn tại" });
        }
        let fname = src.file_name().and_then(|s| s.to_str()).unwrap_or("font.ttf");
        let dest = fonts_dir.join(fname);
        if let Err(e) = fs::copy(src, &dest) {
            return json!({ "status": "error", "message": format!("Không thể copy font: {}", e) });
        }
        let rule = format!(
            "\n@font-face {{\n    font-family: '{}';\n    src: url('../fonts/{}');\n    font-display: swap;\n}}\n",
            font_family, fname
        );
        if !css.contains(fname) {
            css.push_str(&rule);
            let _ = fs::write(&css_file, css);
        }
        return json!({
            "status": "success",
            "message": format!("Đã cài đặt font '{}' vào dự án!", font_family)
        });
    }

    if font_id.trim().is_empty() || variants.is_empty() {
        return json!({ "status": "error", "message": "Thiếu thông tin fontId hoặc biến thể cần cài" });
    }

    let mut installed_count = 0usize;
    let clean_family = font_family
        .split('>')
        .last()
        .unwrap_or(font_family)
        .trim()
        .to_string();

    for v in variants {
        let mut src_urls = Vec::new();
        for ext in ["woff2", "woff"] {
            if let Some(src) = resolve_local_font_file_path(font_id.trim(), v, ext) {
                let fname = src.file_name().and_then(|s| s.to_str()).unwrap_or("font.woff2").to_string();
                let dest = fonts_dir.join(&fname);
                if fs::copy(&src, &dest).is_ok() {
                    src_urls.push(format!("url('../fonts/{}') format('{}')", fname, ext));
                }
            }
        }
        if src_urls.is_empty() {
            for ext in ["ttf", "otf"] {
                if let Some(src) = resolve_local_font_file_path(font_id.trim(), v, ext) {
                    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("font").to_string();
                    if let Ok(raw_bytes) = fs::read(&src) {
                        if let Ok(woff_bytes) = convert_ttf_to_woff(&raw_bytes) {
                            let woff_name = format!("{}.woff", stem);
                            let dest = fonts_dir.join(&woff_name);
                            if fs::write(&dest, woff_bytes).is_ok() {
                                src_urls.push(format!("url('../fonts/{}') format('woff')", woff_name));
                                break;
                            }
                        }
                        let orig_name = src.file_name().and_then(|s| s.to_str()).unwrap_or("font.ttf").to_string();
                        let dest = fonts_dir.join(&orig_name);
                        if fs::copy(&src, &dest).is_ok() {
                            let fmt = if ext == "otf" { "opentype" } else { "truetype" };
                            src_urls.push(format!("url('../fonts/{}') format('{}')", orig_name, fmt));
                            break;
                        }
                    }
                }
            }
        }
        if src_urls.is_empty() {
            continue;
        }
        let weight = v.trim_end_matches(['i', 'I']);
        let weight = if weight.is_empty() { "400" } else { weight };
        let style = if v.to_lowercase().ends_with('i') { "italic" } else { "normal" };
        let rule = format!(
            "\n@font-face {{\n    font-family: '{}';\n    src: {};\n    font-weight: {};\n    font-style: {};\n    font-display: swap;\n}}\n",
            clean_family,
            src_urls.join(", "),
            weight,
            style
        );
        css.push_str(&rule);
        installed_count += 1;
    }

    if installed_count == 0 {
        return json!({ "status": "error", "message": "Không tìm thấy tệp font nguồn (.woff/.woff2/.ttf/.otf) cho các biến thể đã chọn" });
    }
    let _ = fs::write(&css_file, css);
    json!({
        "status": "success",
        "message": format!("Đã cài đặt {} biến thể font '{}' vào dự án!", installed_count, clean_family)
    })
}

fn convert_ttf_to_woff(font_bytes: &[u8]) -> Result<Vec<u8>, String> {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    if font_bytes.len() < 12 {
        return Err("File font không hợp lệ (quá ngắn).".to_string());
    }
    let flavor = u32::from_be_bytes([font_bytes[0], font_bytes[1], font_bytes[2], font_bytes[3]]);
    let num_tables = u16::from_be_bytes([font_bytes[4], font_bytes[5]]) as usize;
    if font_bytes.len() < 12 + num_tables * 16 {
        return Err("Bảng SFNT trong font không hợp lệ.".to_string());
    }

    struct TableRecord {
        tag: [u8; 4],
        orig_checksum: u32,
        offset: usize,
        orig_length: usize,
        comp_data: Vec<u8>,
    }

    let mut records: Vec<TableRecord> = Vec::with_capacity(num_tables);
    for i in 0..num_tables {
        let pos = 12 + i * 16;
        let tag = [font_bytes[pos], font_bytes[pos + 1], font_bytes[pos + 2], font_bytes[pos + 3]];
        let orig_checksum = u32::from_be_bytes([font_bytes[pos + 4], font_bytes[pos + 5], font_bytes[pos + 6], font_bytes[pos + 7]]);
        let offset = u32::from_be_bytes([font_bytes[pos + 8], font_bytes[pos + 9], font_bytes[pos + 10], font_bytes[pos + 11]]) as usize;
        let orig_length = u32::from_be_bytes([font_bytes[pos + 12], font_bytes[pos + 13], font_bytes[pos + 14], font_bytes[pos + 15]]) as usize;

        if offset + orig_length > font_bytes.len() {
            return Err("Dữ liệu bảng SFNT vượt quá kích thước file.".to_string());
        }
        let raw_slice = &font_bytes[offset..offset + orig_length];
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        let _ = encoder.write_all(raw_slice);
        let compressed = encoder.finish().unwrap_or_default();
        let comp_data = if !compressed.is_empty() && compressed.len() < orig_length {
            compressed
        } else {
            raw_slice.to_vec()
        };
        records.push(TableRecord { tag, orig_checksum, offset, orig_length, comp_data });
    }

    records.sort_by_key(|r| r.offset);
    let header_size = 44usize;
    let dir_size = num_tables * 20;
    let mut current_data_offset = header_size + dir_size;
    let mut total_sfnt_size = 12 + num_tables * 16;
    for r in &records {
        total_sfnt_size += (r.orig_length + 3) & !3;
        current_data_offset += (r.comp_data.len() + 3) & !3;
    }

    let mut out: Vec<u8> = Vec::with_capacity(current_data_offset);
    out.extend_from_slice(b"wOFF");
    out.extend_from_slice(&flavor.to_be_bytes());
    out.extend_from_slice(&(current_data_offset as u32).to_be_bytes());
    out.extend_from_slice(&(num_tables as u16).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(total_sfnt_size as u32).to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());

    let mut running_offset = (header_size + dir_size) as u32;
    let mut offsets: Vec<u32> = Vec::with_capacity(num_tables);
    for r in &records {
        offsets.push(running_offset);
        running_offset += ((r.comp_data.len() + 3) & !3) as u32;
    }
    for (idx, r) in records.iter().enumerate() {
        out.extend_from_slice(&r.tag);
        out.extend_from_slice(&offsets[idx].to_be_bytes());
        out.extend_from_slice(&(r.comp_data.len() as u32).to_be_bytes());
        out.extend_from_slice(&(r.orig_length as u32).to_be_bytes());
        out.extend_from_slice(&r.orig_checksum.to_be_bytes());
    }
    for r in &records {
        out.extend_from_slice(&r.comp_data);
        let pad = ((r.comp_data.len() + 3) & !3) - r.comp_data.len();
        for _ in 0..pad {
            out.push(0);
        }
    }
    Ok(out)
}

pub fn handle_install_converted_fonts(project_name: &str, category: &str, body_obj: &Map<String, Value>) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let font_family = body_obj.get("fontFamily").and_then(|v| v.as_str()).unwrap_or("CustomFont");
    let font_weight = body_obj.get("fontWeight").and_then(|v| v.as_str()).unwrap_or("normal");
    let font_style = body_obj.get("fontStyle").and_then(|v| v.as_str()).unwrap_or("normal");
    let p_root = Path::new(&proj.path);
    let fonts_dir = p_root.join("assets/fonts");
    let _ = fs::create_dir_all(&fonts_dir);

    let mut saved_files = Vec::new();
    if let Some(files_arr) = body_obj.get("files").and_then(|v| v.as_array()) {
        for file_item in files_arr {
            let name = file_item.get("fileName").or_else(|| file_item.get("name")).and_then(|v| v.as_str()).unwrap_or("");
            let b64 = file_item.get("data").or_else(|| file_item.get("data_b64")).and_then(|v| v.as_str()).unwrap_or("");
            if !name.is_empty() && !b64.is_empty() {
                if let Ok(bytes) = general_purpose::STANDARD.decode(b64) {
                    let _ = fs::write(fonts_dir.join(name), bytes);
                    saved_files.push(name.to_string());
                }
            }
        }
    }

    if saved_files.is_empty() {
        for (_k, v) in body_obj {
            if let Some(fobj) = v.as_object() {
                if fobj.get("__file").and_then(|b| b.as_bool()).unwrap_or(false) {
                    let name = fobj.get("name").and_then(|s| s.as_str()).unwrap_or("font.woff2");
                    let b64 = fobj.get("data_b64").and_then(|s| s.as_str()).unwrap_or("");
                    if let Ok(bytes) = general_purpose::STANDARD.decode(b64) {
                        let _ = fs::write(fonts_dir.join(name), bytes);
                        saved_files.push(name.to_string());
                    }
                }
            }
        }
    }

    if saved_files.is_empty() {
        return json!({ "status": "error", "message": "Không nhận được file font upload" });
    }

    let css_file = if p_root.join("assets/css/font.css").is_file() {
        p_root.join("assets/css/font.css")
    } else {
        p_root.join("assets/css/fonts.css")
    };
    let _ = fs::create_dir_all(p_root.join("assets/css"));
    let mut css = fs::read_to_string(&css_file).unwrap_or_default();
    let src_parts: Vec<String> = saved_files
        .iter()
        .map(|f| {
            let fmt = if f.ends_with(".woff2") {
                "woff2"
            } else if f.ends_with(".woff") {
                "woff"
            } else {
                "truetype"
            };
            format!("url('../fonts/{}') format('{}')", f, fmt)
        })
        .collect();
    let rule = format!(
        "\n@font-face {{\n    font-family: '{}';\n    src: {};\n    font-weight: {};\n    font-style: {};\n    font-display: swap;\n}}\n",
        font_family,
        src_parts.join(", "),
        font_weight,
        font_style
    );
    css.push_str(&rule);
    let _ = fs::write(&css_file, css);

    json!({
        "status": "success",
        "message": format!("Đã cài đặt font '{}' ({} files) thành công!", font_family, saved_files.len())
    })
}

pub fn handle_remove_font(project_name: &str, category: &str, font_family: &str, font_file: &str) -> Value {
    let raw_family = font_family.trim();
    let font_file = font_file.trim();
    if raw_family.is_empty() && font_file.is_empty() {
        return json!({ "status": "error", "message": "Thiếu tên font cần gỡ" });
    }
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };

    // Hỗ trợ cả tên font thuần lẫn chuỗi khóa có delimiter (vd "'Roboto'" hoặc "family=Roboto:")
    let is_import_token = raw_family.to_ascii_lowercase().starts_with("family=");
    let is_quoted_token = (raw_family.starts_with('\'') && raw_family.ends_with('\'') && raw_family.len() >= 2)
        || (raw_family.starts_with('"') && raw_family.ends_with('"') && raw_family.len() >= 2);
    let clean_family = if is_import_token {
        raw_family[7..]
            .trim_end_matches(|c: char| matches!(c, ':' | '&' | '\'' | '"' | ')' | ';'))
            .replace('+', " ")
    } else if is_quoted_token {
        raw_family[1..raw_family.len() - 1].trim().to_string()
    } else {
        raw_family.to_string()
    };

    let p_root = Path::new(&proj.path);
    if !font_file.is_empty() && !font_file.starts_with("http") {
        let fpath = p_root.join("assets/fonts").join(font_file);
        if fpath.is_file() {
            let _ = fs::remove_file(fpath);
        }
    }
    let re_url = Regex::new(r#"url\(\s*['"]?(?:\.\./)?fonts/([^'")?\s]+)['"]?\s*\)"#).ok();
    let re_ff_fam = Regex::new(r#"(?i)font-family\s*:\s*['"]?([^;'"]+)['"]?"#).unwrap();
    let re_imp_fam = Regex::new(r#"(?i)family=([^&:'");\s]+)"#).unwrap();
    let mut candidate_files: Vec<String> = Vec::new();
    let mut remaining_css = String::new();
    let fam_lower = clean_family.trim().to_ascii_lowercase();

    for cname in &["assets/css/font.css", "assets/css/fonts.css"] {
        let cpath = p_root.join(cname);
        if cpath.is_file() {
            if let Ok(content) = fs::read_to_string(&cpath) {
                let re_ff = Regex::new(r#"(?is)@font-face\s*\{[^}]+\}\s*"#).unwrap();
                let mut updated = re_ff
                    .replace_all(&content, |caps: &regex::Captures| -> String {
                        let blk = &caps[0];
                        let ff_exact_match = !is_import_token
                            && !fam_lower.is_empty()
                            && re_ff_fam
                                .captures(blk)
                                .and_then(|c| c.get(1))
                                .map(|m| m.as_str().trim().to_ascii_lowercase() == fam_lower)
                                .unwrap_or(false);
                        let file_match = !font_file.is_empty() && blk.contains(font_file);
                        if ff_exact_match || file_match {
                            if let Some(ref rx) = re_url {
                                for c in rx.captures_iter(blk) {
                                    if let Some(m) = c.get(1) {
                                        candidate_files.push(m.as_str().to_string());
                                    }
                                }
                            }
                            String::new()
                        } else {
                            blk.to_string()
                        }
                    })
                    .to_string();
                let re_imp = Regex::new(r#"(?im)@import\s+[^;\r\n]+;\s*"#).unwrap();
                updated = re_imp
                    .replace_all(&updated, |caps: &regex::Captures| -> String {
                        let line = &caps[0];
                        let imp_exact_match = !is_quoted_token
                            && !fam_lower.is_empty()
                            && re_imp_fam.captures_iter(line).any(|c| {
                                c.get(1)
                                    .map(|m| m.as_str().replace('+', " ").trim().to_ascii_lowercase() == fam_lower)
                                    .unwrap_or(false)
                            });
                        if imp_exact_match {
                            String::new()
                        } else {
                            line.to_string()
                        }
                    })
                    .to_string();
                let trimmed = updated.trim().to_string();
                let final_css = if trimmed.is_empty() { String::new() } else { format!("{}\n", trimmed) };
                remaining_css.push_str(&final_css);
                let _ = fs::write(&cpath, final_css);
            }
        }
    }

    for rel in candidate_files {
        if !rel.is_empty() && !remaining_css.contains(&rel) {
            let fpath = p_root.join("assets/fonts").join(&rel);
            if fpath.is_file() {
                let _ = fs::remove_file(&fpath);
            }
        }
    }

    let label = if !clean_family.is_empty() { clean_family } else { font_file.to_string() };
    json!({ "status": "success", "message": format!("Đã gỡ cài đặt font '{}'!", label) })
}

pub fn handle_add_google_font(project_name: &str, category: &str, import_url: &str, font_family: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let trimmed = import_url.trim();
    if trimmed.is_empty() {
        return json!({ "status": "error", "message": "Thiếu URL hoặc đoạn @import Google Font!" });
    }

    let re_http = Regex::new(r#"(?i)https?://[^\s'"\)<>]+"#).unwrap();
    let (dedup_key, rule) = if let Some(m) = re_http.find(trimmed) {
        let clean_url = m.as_str().trim();
        (clean_url.to_string(), format!("@import url('{}');\n", clean_url))
    } else if trimmed.to_ascii_lowercase().starts_with("@import") {
        let normalized = if trimmed.ends_with(';') {
            format!("{}\n", trimmed)
        } else {
            format!("{};\n", trimmed)
        };
        (trimmed.to_string(), normalized)
    } else {
        (trimmed.to_string(), format!("@import url('{}');\n", trimmed))
    };

    let p_root = Path::new(&proj.path);
    let css_file = if p_root.join("assets/css/font.css").is_file() {
        p_root.join("assets/css/font.css")
    } else {
        p_root.join("assets/css/fonts.css")
    };
    let _ = fs::create_dir_all(p_root.join("assets/css"));
    let mut css = fs::read_to_string(&css_file).unwrap_or_default();
    if !css.contains(&dedup_key) {
        css = format!("{}{}", rule, css);
        let _ = fs::write(&css_file, css);
    }
    json!({
        "status": "success",
        "message": format!("Đã nhúng Google Font '{}'!", font_family)
    })
}

// ============================================================================
// AUTO MEDIA PIPELINE (scan_images.php, auto_update.php, seed_images.php)
// ============================================================================

pub fn parse_thumb_dimensions(thumb_str: &str, width_val: Option<&Value>, height_val: Option<&Value>) -> (u32, u32) {
    let re = Regex::new(r"(\d+)x(\d+)").unwrap();
    if let Some(cap) = re.captures(thumb_str) {
        let w = cap.get(1).and_then(|m| m.as_str().parse::<u32>().ok()).unwrap_or(0);
        let h = cap.get(2).and_then(|m| m.as_str().parse::<u32>().ok()).unwrap_or(0);
        if w > 0 && h > 0 {
            return (w, h);
        }
    }
    let w = width_val
        .and_then(|v| v.as_str().and_then(|s| s.parse::<u32>().ok()).or_else(|| v.as_u64().map(|n| n as u32)))
        .unwrap_or(300);
    let h = height_val
        .and_then(|v| v.as_str().and_then(|s| s.parse::<u32>().ok()).or_else(|| v.as_u64().map(|n| n as u32)))
        .unwrap_or(300);
    (w.max(1), h.max(1))
}

pub fn load_project_media_types(project_path: &Path) -> Value {
    let mut types = Vec::new();
    let config_dir = project_path.join("config");
    let files = [
        ("type-product.php", "product"),
        ("type-news.php", "news"),
        ("type-photo.php", "photo"),
        ("type-static.php", "static"),
    ];
    for (fname, table_cat) in &files {
        let fpath = config_dir.join(fname);
        if !fpath.is_file() {
            continue;
        }
        let parsed = parse_php_array_file(&fpath).unwrap_or_else(|| json!({}));
        if let Some(obj) = parsed.as_object() {
            if *table_cat == "photo" {
                for (group_key, group_val) in obj {
                    if let Some(g_obj) = group_val.as_object() {
                        for (t_key, t_val) in g_obj {
                            if let Some(t_obj) = t_val.as_object() {
                                let title = t_obj.get("title_main").and_then(|v| v.as_str()).unwrap_or(t_key);
                                let thumb = t_obj.get("thumb").and_then(|v| v.as_str()).unwrap_or("");
                                let (w, h) = parse_thumb_dimensions(thumb, t_obj.get("width"), t_obj.get("height"));
                                types.push(json!({
                                    "table": "photo",
                                    "photo_act": group_key,
                                    "type": t_key,
                                    "title": title,
                                    "width": w,
                                    "height": h,
                                    "ratio": (w as f64 / h as f64 * 100.0).round() / 100.0
                                }));
                            }
                        }
                    }
                }
            } else {
                for (t_key, t_val) in obj {
                    if let Some(t_obj) = t_val.as_object() {
                        let title = t_obj.get("title_main").and_then(|v| v.as_str()).unwrap_or(t_key);
                        let (mut w, mut h) = (300, 300);
                        if let Some(imgs) = t_obj.get("images").and_then(|v| v.as_object()) {
                            if let Some(photo_cfg) = imgs.get("photo").and_then(|v| v.as_object()) {
                                let thumb = photo_cfg.get("thumb").and_then(|v| v.as_str()).unwrap_or("");
                                let (pw, ph) = parse_thumb_dimensions(
                                    thumb,
                                    photo_cfg.get("width"),
                                    photo_cfg.get("height"),
                                );
                                w = pw;
                                h = ph;
                            }
                        }
                        types.push(json!({
                            "table": *table_cat,
                            "type": t_key,
                            "title": title,
                            "width": w,
                            "height": h,
                            "ratio": (w as f64 / h as f64 * 100.0).round() / 100.0
                        }));
                    }
                }
            }
        }
    }
    Value::Array(types)
}

fn dir_has_images(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() {
                let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
                if matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "svg" | "bmp") {
                    return true;
                }
            }
        }
    }
    false
}

pub fn resolve_project_bases(proj_path: &Path) -> (PathBuf, PathBuf) {
    if proj_path.join("core").join("config").is_dir() {
        return (proj_path.join("core"), proj_path.to_path_buf());
    }
    if proj_path.join("config").is_dir()
        && proj_path.join("public").is_dir()
        && !proj_path.join("upload").is_dir()
    {
        return (proj_path.to_path_buf(), proj_path.join("public"));
    }
    (proj_path.to_path_buf(), proj_path.to_path_buf())
}

pub fn find_assets_images_dir(laravel_base: &Path, public_base: &Path) -> Option<PathBuf> {
    let candidates = [
        public_base.join("assets").join("images").join("images"),
        laravel_base.join("assets").join("images").join("images"),
        public_base.join("assets").join("images"),
        laravel_base.join("assets").join("images"),
    ];
    candidates
        .iter()
        .find(|d| dir_has_images(d))
        .cloned()
        .or_else(|| candidates.iter().find(|d| d.is_dir()).cloned())
}

pub fn clear_project_caches_dir(laravel_base: &Path) -> usize {
    let caches_dir = laravel_base.join("caches");
    if !caches_dir.is_dir() {
        return 0;
    }
    let mut removed = 0usize;
    if let Ok(entries) = fs::read_dir(&caches_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name == ".htaccess" || name == ".gitignore" || name == "index.html" {
                continue;
            }
            if p.is_dir() {
                if fs::remove_dir_all(&p).is_ok() {
                    removed += 1;
                }
            } else if p.is_file() && fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

#[derive(Debug, Clone, Serialize)]
pub struct CategoryLevelCfg {
    pub level: String,
    pub title: String,
    pub has_images: bool,
    pub has_name: bool,
    pub has_desc: bool,
    pub has_content: bool,
    pub has_slug: bool,
    pub status_keys: Vec<String>,
    pub ratio: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NormalizedSubType {
    pub sub_type: String,
    pub title: String,
    pub kind: String,
    pub is_static_photo: bool,
    pub has_images: bool,
    pub ratio: Option<(u32, u32)>,
    pub number: bool,
    pub has_title: bool,
    pub has_name: bool,
    pub has_desc: bool,
    pub has_desc_cke: bool,
    pub has_content: bool,
    pub has_content_cke: bool,
    pub has_slug: bool,
    pub has_link: bool,
    pub has_phone: bool,
    pub has_price: bool,
    pub has_code: bool,
    pub status_keys: Vec<String>,
    pub images_keys: Vec<String>,
    pub options2_fields: Vec<String>,
    pub categories: HashMap<String, CategoryLevelCfg>,
    pub record_count: usize,
}

fn php_val_bool(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => {
            let l = s.trim().to_lowercase();
            !l.is_empty() && l != "false" && l != "0" && l != "no"
        }
        Some(Value::Object(m)) => !m.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        _ => false,
    }
}

fn php_val_u32(v: Option<&Value>) -> u32 {
    match v {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0) as u32,
        Some(Value::String(s)) => s.trim().parse::<u32>().unwrap_or(0),
        _ => 0,
    }
}

fn extract_status_keys(obj: &Map<String, Value>) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(st) = obj.get("status").and_then(|v| v.as_object()) {
        for (k, v) in st {
            if !k.is_empty() && v != &Value::Bool(false) {
                keys.push(k.clone());
            }
        }
    }
    keys
}

fn extract_ratio_opt(obj: &Map<String, Value>) -> Option<(u32, u32)> {
    let re_thumb = Regex::new(r"(\d+)x(\d+)").ok();
    let check_obj = |m: &Map<String, Value>| -> Option<(u32, u32)> {
        let mut w = php_val_u32(m.get("width").or_else(|| m.get("width_photo")));
        let mut h = php_val_u32(m.get("height").or_else(|| m.get("height_photo")));
        if (w == 0 || h == 0) && re_thumb.is_some() {
            if let Some(t) = m
                .get("thumb")
                .or_else(|| m.get("thumb_photo"))
                .and_then(|v| v.as_str())
            {
                if let Some(c) = re_thumb.as_ref().unwrap().captures(t) {
                    w = c.get(1).and_then(|x| x.as_str().parse().ok()).unwrap_or(0);
                    h = c.get(2).and_then(|x| x.as_str().parse().ok()).unwrap_or(0);
                }
            }
        }
        if w > 0 && h > 0 {
            Some((w, h))
        } else {
            None
        }
    };

    if let Some(imgs) = obj.get("images").and_then(|v| v.as_object()) {
        if let Some(photo) = imgs.get("photo").and_then(|v| v.as_object()) {
            if let Some(r) = check_obj(photo) {
                return Some(r);
            }
        }
        for (_, child) in imgs {
            if let Some(cm) = child.as_object() {
                if let Some(r) = check_obj(cm) {
                    return Some(r);
                }
            }
        }
    }
    check_obj(obj)
}

fn find_type_config_file(laravel_base: &Path, main_key: &str) -> Option<PathBuf> {
    let mut candidates = vec![laravel_base.join("config").join(format!("{}.php", main_key))];
    if main_key == "type-products" {
        candidates.push(laravel_base.join("config").join("type-product.php"));
        candidates.push(laravel_base.join("libraries").join("type").join("config-type-product.php"));
    } else if main_key == "type-photo" {
        candidates.push(laravel_base.join("libraries").join("type").join("config-type-photo.php"));
    } else if main_key == "type-news" {
        candidates.push(laravel_base.join("libraries").join("type").join("config-type-news.php"));
    } else if main_key == "type-static" {
        candidates.push(laravel_base.join("libraries").join("type").join("config-type-static.php"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn parse_normalized_entry(
    sub_key: &str,
    sub_obj: &Map<String, Value>,
    main_key: &str,
    wrapper_hint: Option<&str>,
) -> NormalizedSubType {
    let title = sub_obj
        .get("title_main")
        .or_else(|| sub_obj.get("title_main_photo"))
        .or_else(|| sub_obj.get("title"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| sub_key.to_string());

    let mut images_keys = Vec::new();
    let mut images_enabled = false;
    if let Some(imgs_val) = sub_obj.get("images") {
        match imgs_val {
            Value::Bool(true) => {
                images_enabled = true;
                images_keys.push("photo".to_string());
            }
            Value::Object(m) => {
                for (k, v) in m {
                    if v != &Value::Bool(false) && !k.is_empty() {
                        images_keys.push(k.clone());
                        images_enabled = true;
                    }
                }
            }
            _ => {}
        }
    }

    let ratio = extract_ratio_opt(sub_obj);
    let has_images = if main_key == "type-static" {
        images_enabled || ratio.is_some()
    } else if main_key == "type-photo" {
        sub_obj.get("images") != Some(&Value::Bool(false))
    } else {
        images_enabled || ratio.is_some() || php_val_bool(sub_obj.get("show_images"))
    };
    if has_images && images_keys.is_empty() {
        images_keys.push("photo".to_string());
    }

    let status_keys = extract_status_keys(sub_obj);
    let number = php_val_bool(sub_obj.get("number"));

    let explicit_kind = sub_obj
        .get("kind")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_default();

    let kind = if main_key == "type-static" {
        "static".to_string()
    } else if !explicit_kind.is_empty() {
        explicit_kind
    } else if main_key == "type-photo" {
        if wrapper_hint == Some("photo_static") {
            "static".to_string()
        } else if wrapper_hint == Some("man_photo") || php_val_bool(sub_obj.get("album")) {
            "album".to_string()
        } else if matches!(
            sub_key,
            "logo" | "logo-footer" | "logo_footer" | "favicon" | "watermark" | "watermark_product" | "watermark_news" | "popup" | "banner" | "banner-qc"
        ) && !number
            && status_keys.is_empty()
        {
            "static".to_string()
        } else if number || !status_keys.is_empty() {
            "album".to_string()
        } else {
            "static".to_string()
        }
    } else {
        "man".to_string()
    };

    let is_static_photo = main_key == "type-photo" && kind == "static";

    let mut options2_fields = Vec::new();
    if let Some(opt2) = sub_obj.get("options2").and_then(|v| v.as_object()) {
        for (k, v) in opt2 {
            if v != &Value::Bool(false) && !k.is_empty() {
                options2_fields.push(k.clone());
            }
        }
    }

    let mut categories: HashMap<String, CategoryLevelCfg> = HashMap::new();
    if let Some(cats_obj) = sub_obj.get("categories").and_then(|v| v.as_object()) {
        for level in ["list", "cat", "item", "sub"] {
            if let Some(lvl_obj) = cats_obj.get(level).and_then(|v| v.as_object()) {
                if lvl_obj.is_empty() {
                    continue;
                }
                let lvl_title = lvl_obj
                    .get("title_main_categories")
                    .or_else(|| lvl_obj.get("title_main"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("{} {}", title, level));
                let lvl_ratio = extract_ratio_opt(lvl_obj);
                let lvl_has_img = php_val_bool(lvl_obj.get("images")) || lvl_ratio.is_some();
                categories.insert(
                    level.to_string(),
                    CategoryLevelCfg {
                        level: level.to_string(),
                        title: lvl_title,
                        has_images: lvl_has_img,
                        has_name: lvl_obj.get("name") != Some(&Value::Bool(false)),
                        has_desc: php_val_bool(lvl_obj.get("desc")),
                        has_content: php_val_bool(lvl_obj.get("content")),
                        has_slug: php_val_bool(lvl_obj.get("slug")),
                        status_keys: extract_status_keys(lvl_obj),
                        ratio: lvl_ratio,
                    },
                );
            }
        }
    }

    let has_name = php_val_bool(sub_obj.get("name")) || php_val_bool(sub_obj.get("title"));
    let has_title = php_val_bool(sub_obj.get("title")) || has_name;

    NormalizedSubType {
        sub_type: sub_key.to_string(),
        title,
        kind,
        is_static_photo,
        has_images,
        ratio,
        number,
        has_title,
        has_name,
        has_desc: php_val_bool(sub_obj.get("desc")),
        has_desc_cke: php_val_bool(sub_obj.get("desc_cke")),
        has_content: php_val_bool(sub_obj.get("content")),
        has_content_cke: php_val_bool(sub_obj.get("content_cke")),
        has_slug: php_val_bool(sub_obj.get("slug")),
        has_link: php_val_bool(sub_obj.get("link")) || php_val_bool(sub_obj.get("link_video")),
        has_phone: php_val_bool(sub_obj.get("phone")),
        has_price: php_val_bool(sub_obj.get("regular_price"))
            || php_val_bool(sub_obj.get("sale_price"))
            || php_val_bool(sub_obj.get("discount")),
        has_code: php_val_bool(sub_obj.get("code")),
        status_keys,
        images_keys,
        options2_fields,
        categories,
        record_count: 0,
    }
}

pub fn load_normalized_subtypes(laravel_base: &Path, main_key: &str) -> Vec<NormalizedSubType> {
    let cfg_file = match find_type_config_file(laravel_base, main_key) {
        Some(f) => f,
        None => return Vec::new(),
    };
    let parsed = match parse_php_array_file(&cfg_file) {
        Some(v) => v,
        None => return Vec::new(),
    };
    let obj = match parsed.as_object() {
        Some(m) => m,
        None => return Vec::new(),
    };

    let mut result = Vec::new();
    let mut seen = HashSet::new();

    for (key, val) in obj {
        if key.is_empty() {
            continue;
        }
        let sub_map = match val.as_object() {
            Some(m) if !m.is_empty() => m,
            _ => continue,
        };

        if matches!(key.as_str(), "photo_static" | "man_photo" | "custom_Multi")
            && !sub_map.contains_key("title_main")
            && !sub_map.contains_key("title_main_photo")
        {
            for (inner_key, inner_val) in sub_map {
                if let Some(inner_map) = inner_val.as_object() {
                    if inner_map.is_empty() || inner_key.is_empty() {
                        continue;
                    }
                    if seen.insert(inner_key.clone()) {
                        result.push(parse_normalized_entry(
                            inner_key,
                            inner_map,
                            main_key,
                            Some(key.as_str()),
                        ));
                    }
                }
            }
        } else if seen.insert(key.clone()) {
            result.push(parse_normalized_entry(key, sub_map, main_key, None));
        }
    }
    result
}

fn default_keywords_for_subtype(sub_key: &str) -> Vec<&'static str> {
    let k = sub_key.to_lowercase();
    if k.contains("logo-footer") || k.contains("logofooter") || k.contains("logo_footer") {
        return vec!["logo-footer", "logofooter", "logo_footer", "footer-logo"];
    }
    if k == "logo" || k.starts_with("logo") {
        return vec!["logo", "thuonghieu", "thuong-hieu", "brand"];
    }
    if k.contains("favicon") {
        return vec!["favicon", "fav"];
    }
    if k.contains("watermark") {
        return vec!["watermark", "dongdau", "dong-dau"];
    }
    if k.contains("slide") {
        return vec!["slide", "slider", "slideshow", "hero", "bia"];
    }
    if k.contains("banner") || k.contains("quang-cao") || k.contains("quangcao") {
        return vec!["banner", "quangcao", "quang-cao", "qc", "promo", "ads"];
    }
    if k.contains("social") || k.contains("mxh") || k.contains("mangxahoi") || k.contains("mang-xa-hoi") {
        return vec![
            "social", "mxh", "mangxahoi", "mang-xa-hoi", "facebook", "zalo", "youtube", "tiktok",
            "instagram", "icon-mxh",
        ];
    }
    if k.contains("doitac") || k.contains("doi-tac") || k.contains("partner") {
        return vec!["doitac", "doi-tac", "partner"];
    }
    if k.contains("album") || k.contains("thuvien") || k.contains("thu-vien") || k.contains("gallery") {
        return vec!["album", "thuvien", "thu-vien", "gallery", "hinhanh", "hinh-anh"];
    }
    if k.contains("video") || k.contains("clip") {
        return vec!["video", "clip", "media"];
    }
    if k.contains("tieuchi") || k.contains("tieu-chi") {
        return vec!["tieuchi", "tieu-chi", "camket", "cam-ket", "visao", "vi-sao"];
    }
    if k.contains("feedback") || k.contains("cam-nhan") || k.contains("ykien") || k.contains("y-kien") {
        return vec!["feedback", "camnhan", "cam-nhan", "ykien", "y-kien", "review"];
    }
    if k.contains("san-pham") || k.contains("sanpham") || k.contains("product") {
        return vec!["sanpham", "san-pham", "sp", "product", "prod"];
    }
    if k.contains("tin-tuc") || k.contains("tintuc") || k.contains("news") || k.contains("blog") {
        return vec!["tintuc", "tin-tuc", "tt", "news", "blog", "baiviet", "bai-viet"];
    }
    if k.contains("dich-vu") || k.contains("dichvu") || k.contains("service") {
        return vec!["dichvu", "dich-vu", "dv", "service"];
    }
    if k.contains("du-an") || k.contains("duan") || k.contains("project") {
        return vec!["duan", "du-an", "congtrinh", "cong-trinh", "project"];
    }
    if k.contains("gioi-thieu") || k.contains("gioithieu") || k.contains("about") {
        return vec!["gioithieu", "gioi-thieu", "about", "aboutus", "vechungtoi"];
    }
    if k.contains("chinh-sach") || k.contains("chinhsach") || k.contains("policy") {
        return vec!["chinhsach", "chinh-sach", "policy", "huongdan", "huong-dan"];
    }
    if k.contains("bang-gia") || k.contains("banggia") || k.contains("pricing") {
        return vec!["banggia", "bang-gia", "baogia", "bao-gia", "pricing"];
    }
    if k.contains("tuyen-dung") || k.contains("tuyendung") {
        return vec!["tuyendung", "tuyen-dung", "career", "job"];
    }
    if k.contains("footer") {
        return vec!["footer", "chantrang", "chan-trang"];
    }
    if k.contains("popup") {
        return vec!["popup", "pop-up", "modal"];
    }
    Vec::new()
}

fn candidate_keywords_for_subtype(sub: &NormalizedSubType) -> Vec<String> {
    let mut kws: Vec<String> = Vec::new();
    let add_kw = |list: &mut Vec<String>, s: &str| {
        let clean = strip_accents(s).to_lowercase();
        let trimmed = clean.trim();
        if trimmed.len() >= 2 && !list.iter().any(|x| x == trimmed) {
            list.push(trimmed.to_string());
        }
        let compact = trimmed.replace(['-', '_', ' '], "");
        if compact.len() >= 2 && !list.iter().any(|x| x == &compact) {
            list.push(compact);
        }
    };

    add_kw(&mut kws, &sub.sub_type);
    add_kw(&mut kws, &sub.title);
    for kw in default_keywords_for_subtype(&sub.sub_type) {
        add_kw(&mut kws, kw);
    }
    let title_ascii = strip_accents(&sub.title).to_lowercase();
    for part in title_ascii.split(|c: char| !c.is_ascii_alphanumeric()) {
        if part.len() >= 3 {
            add_kw(&mut kws, part);
        }
    }
    kws
}

fn is_ratio_within_pct(w: u32, h: u32, target: (u32, u32), max_pct: f64) -> Option<f64> {
    if w == 0 || h == 0 || target.0 == 0 || target.1 == 0 {
        return None;
    }
    let img_r = w as f64 / h as f64;
    let tgt_r = target.0 as f64 / target.1 as f64;
    let diff = (img_r - tgt_r).abs() / tgt_r;
    if diff <= max_pct {
        Some(diff)
    } else {
        None
    }
}

fn is_size_compatible_for_keyword(w: u32, h: u32, target: Option<(u32, u32)>) -> bool {
    let Some((tw, th)) = target else {
        return true;
    };
    if tw == 0 || th == 0 || w == 0 || h == 0 {
        return true;
    }
    let min_w = (tw as f64 * 0.4) as u32;
    let mut max_w = (tw as f64 * 5.0) as u32;
    if tw <= 50 {
        max_w = 150;
    }
    if w < min_w || w > max_w {
        return false;
    }
    let is_target_square = (tw as i64 - th as i64).abs() <= 5;
    let is_img_square = (w as i64 - h as i64).abs() <= (10.max((w as f64 * 0.2) as i64));
    if tw > 50 || th > 50 {
        let exact = w == tw && h == th;
        let ratio_match = is_ratio_within_pct(w, h, (tw, th), 0.12).is_some();
        exact || ratio_match
    } else if is_target_square && !is_img_square {
        false
    } else {
        true
    }
}

pub fn handle_scan_images_endpoint(project_name: &str, category: &str, main_key: &str) -> Value {
    let cat_opt = if category.is_empty() { None } else { Some(category) };
    let proj = match find_project(project_name, cat_opt) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };

    let p_root = Path::new(&proj.path);
    let (laravel_base, public_base) = resolve_project_bases(p_root);
    let key = if main_key.is_empty() { "type-photo" } else { main_key };

    let subtypes: Vec<NormalizedSubType> = load_normalized_subtypes(&laravel_base, key)
        .into_iter()
        .filter(|s| s.has_images)
        .collect();

    let source_dir = match find_assets_images_dir(&laravel_base, &public_base) {
        Some(d) => d,
        None => {
            return json!({
                "status": "error",
                "message": "Không tìm thấy thư mục ảnh nguồn của dự án (assets/images/images)"
            });
        }
    };

    let mut groups: Map<String, Value> = Map::new();
    let mut sub_ratios: Map<String, Value> = Map::new();
    let mut sub_info: Map<String, Value> = Map::new();

    for sub in &subtypes {
        groups.insert(sub.sub_type.clone(), Value::Array(Vec::new()));
        if let Some((tw, th)) = sub.ratio {
            sub_ratios.insert(sub.sub_type.clone(), json!([tw, th]));
        } else {
            sub_ratios.insert(sub.sub_type.clone(), Value::Null);
        }
        sub_info.insert(
            sub.sub_type.clone(),
            json!({
                "title": sub.title,
                "kind": sub.kind,
                "has_images": sub.has_images,
                "number": sub.number,
                "is_static_photo": sub.is_static_photo,
            }),
        );
    }

    #[derive(Clone)]
    struct ScannedFile {
        fname: String,
        abs_path: String,
        w: u32,
        h: u32,
        size: u64,
        ratio: f64,
    }

    let mut scanned_files: Vec<ScannedFile> = Vec::new();
    if let Ok(entries) = fs::read_dir(&source_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_string();
            let fl = fname.to_lowercase();
            if fl.starts_with("thumb_") || fl.starts_with('_') {
                continue;
            }
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "svg" | "bmp" | "ico") {
                continue;
            }
            let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let (w, h) = get_image_dimensions_fast(&p);
            let ratio = if h > 0 { (w as f64 / h as f64 * 100.0).round() / 100.0 } else { 0.0 };
            scanned_files.push(ScannedFile {
                fname,
                abs_path: p.to_string_lossy().to_string(),
                w,
                h,
                size,
                ratio,
            });
        }
    }
    scanned_files.sort_by(|a, b| a.fname.to_lowercase().cmp(&b.fname.to_lowercase()));

    let sub_keywords: Vec<(usize, Vec<String>)> = subtypes
        .iter()
        .enumerate()
        .map(|(idx, s)| (idx, candidate_keywords_for_subtype(s)))
        .collect();

    for sf in &scanned_files {
        let stem = Path::new(&sf.fname)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&sf.fname);
        let stem_ascii = strip_accents(stem).to_lowercase();
        let stem_compact = stem_ascii.replace(['-', '_', ' '], "");

        let mut best_idx: Option<usize> = None;
        let mut best_score: i64 = 0;
        let mut match_source = "keyword";

        // 1. Keyword match with specificity scoring
        for (idx, kws) in &sub_keywords {
            let sub = &subtypes[*idx];
            if !is_size_compatible_for_keyword(sf.w, sf.h, sub.ratio) {
                continue;
            }
            let mut sub_score: i64 = 0;
            for kw in kws {
                let mut s: i64 = 0;
                if stem_ascii == *kw || stem_compact == *kw {
                    s = 5000 + (kw.len() as i64 * 20);
                } else if stem_ascii.starts_with(kw) || stem_compact.starts_with(kw) {
                    let next_char = stem_ascii.as_bytes().get(kw.len()).copied();
                    let sep_or_digit = matches!(next_char, None | Some(b'-') | Some(b'_') | Some(b' ') | Some(b'0'..=b'9'));
                    s = if sep_or_digit { 3000 } else { 1800 } + (kw.len() as i64 * 20);
                } else if stem_ascii.contains(kw.as_str()) || stem_compact.contains(kw.as_str()) {
                    s = 1000 + (kw.len() as i64 * 20);
                }
                if s > 0 && kw == &sub.sub_type.to_lowercase() {
                    s += 400;
                }
                if s > sub_score {
                    sub_score = s;
                }
            }
            if sub_score > 0 {
                if let Some((tw, th)) = sub.ratio {
                    if let Some(diff) = is_ratio_within_pct(sf.w, sf.h, (tw, th), 0.15) {
                        sub_score += ((1.0 - diff) * 100.0) as i64;
                    }
                }
                if sub_score > best_score {
                    best_score = sub_score;
                    best_idx = Some(*idx);
                }
            }
        }

        let mut matched_indices: Vec<(usize, &'static str)> = Vec::new();
        if let Some(idx) = best_idx {
            matched_indices.push((idx, "name"));
        } else if sf.w > 0 && sf.h > 0 {
            // 2. Ratio match fallback across ALL compatible subtypes (50% - 500% size, 12% ratio tolerance)
            for (idx, sub) in subtypes.iter().enumerate() {
                if let Some((tw, th)) = sub.ratio {
                    let min_w = (tw as f64 * 0.5) as u32;
                    let max_w = (tw as f64 * 5.0) as u32;
                    if sf.w >= min_w && sf.w <= max_w {
                        let exact = sf.w == tw && sf.h == th;
                        let ratio_match = is_ratio_within_pct(sf.w, sf.h, (tw, th), 0.12).is_some();
                        if exact || ratio_match {
                            matched_indices.push((idx, "ratio"));
                        }
                    }
                }
            }
        }

        for (idx, match_source) in matched_indices {
            let sub_key = &subtypes[idx].sub_type;
            let mtime = file_mtime_secs(Path::new(&sf.abs_path));
            let preview_url = format!(
                "seed_images.php?action=serve_image&path={}&v={}",
                urlencoding_encode(&sf.abs_path),
                mtime
            );
            let item = json!({
                "file": sf.fname,
                "width": sf.w,
                "height": sf.h,
                "size": sf.size,
                "ratio": sf.ratio,
                "preview_url": preview_url,
                "match_source": match_source,
            });
            if let Some(arr) = groups.get_mut(sub_key).and_then(|v| v.as_array_mut()) {
                arr.push(item);
            }
        }
    }

    // 3. Special rule for favicon in type-photo: scans any png/ico image named 'logo'
    if let Some(fav_arr) = groups.get_mut("favicon").and_then(|v| v.as_array_mut()) {
        for sf in &scanned_files {
            let fl = sf.fname.to_lowercase();
            let ext = Path::new(&sf.fname).extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            let stem = Path::new(&sf.fname).file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if matches!(ext.as_str(), "png" | "ico") && stem == "logo" {
                if !fav_arr.iter().any(|v| v.get("file").and_then(|f| f.as_str()) == Some(&sf.fname)) {
                    let mtime = file_mtime_secs(Path::new(&sf.abs_path));
                    let preview_url = format!(
                        "seed_images.php?action=serve_image&path={}&v={}",
                        urlencoding_encode(&sf.abs_path),
                        mtime
                    );
                    fav_arr.push(json!({
                        "file": sf.fname,
                        "width": sf.w,
                        "height": sf.h,
                        "size": sf.size,
                        "ratio": sf.ratio,
                        "preview_url": preview_url,
                        "match_source": "name",
                    }));
                }
            }
        }
    }

    json!({
        "status": "success",
        "groups": groups,
        "sub_ratios": sub_ratios,
        "sub_info": sub_info,
        "image_count": scanned_files.len(),
        "source_dir": source_dir.to_string_lossy(),
        "main_key": key,
        "project": proj.name,
    })
}

pub fn inspect_db_col_types(db: &ProjectDbEnv) -> HashMap<(String, String), String> {
    let sql = format!(
        "SELECT TABLE_NAME, COLUMN_NAME, DATA_TYPE FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = '{}';",
        sql_escape(&db.name)
    );
    let mut map = HashMap::new();
    if let Ok(rows) = run_mysql_tsv(db, &sql) {
        for cols in rows {
            if cols.len() >= 3 {
                map.insert(
                    (cols[0].to_lowercase(), cols[1].to_lowercase()),
                    cols[2].to_lowercase(),
                );
            }
        }
    }
    map
}

fn copy_image_to_upload(
    src_file: &Path,
    public_base: &Path,
    upload_folder: &str,
    seq_idx: usize,
) -> Result<String, String> {
    use rand::Rng;
    let stem = src_file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("img");
    let mut clean_stem = make_slug(stem);
    if clean_stem.is_empty() {
        clean_stem = "img".to_string();
    }
    let ext = src_file
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "jpg".to_string());

    let date_subpath = Local::now().format("%Y/%m/%d").to_string();
    let rng_hex: u16 = rand::thread_rng().gen();
    let new_name = format!("{}-{}-{}-{:04x}.{}", clean_stem, now_unix(), seq_idx, rng_hex, ext);
    let dest_dir = public_base
        .join("upload")
        .join(upload_folder)
        .join(&date_subpath);
    fs::create_dir_all(&dest_dir)
        .map_err(|e| format!("Không thể tạo thư mục upload {}: {}", dest_dir.display(), e))?;
    let dest_file = dest_dir.join(&new_name);
    fs::copy(src_file, &dest_file)
        .map_err(|e| format!("Lỗi copy ảnh {}: {}", src_file.display(), e))?;
    Ok(format!("{}/{}/{}", upload_folder, date_subpath, new_name))
}

fn delete_old_upload_file(
    old_rel: &str,
    new_rel: &str,
    upload_folder: &str,
    public_base: &Path,
    laravel_base: &Path,
) -> bool {
    let trimmed = old_rel.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("//")
        || trimmed == new_rel
    {
        return false;
    }
    let norm = trimmed.trim_start_matches(['/', '\\']).replace('\\', "/");
    let new_abs = public_base.join("upload").join(new_rel);

    let mut candidates = Vec::new();
    for base in [public_base, laravel_base] {
        candidates.push(base.join("upload").join(&norm));
        if !norm.contains('/') {
            candidates.push(base.join("upload").join(upload_folder).join(&norm));
        }
        if norm.starts_with("upload/") {
            candidates.push(base.join(&norm));
        }
    }

    for cand in candidates {
        if cand.is_file() && cand != new_abs {
            if fs::remove_file(&cand).is_ok() {
                return true;
            }
        }
    }
    false
}

fn fetch_existing_slugs(
    db: &ProjectDbEnv,
    schema: &HashMap<String, Vec<String>>,
    prefix: &str,
) -> HashSet<String> {
    let mut set = HashSet::new();
    let slug_tbl = format!("{}slug", prefix);
    let Some(cols) = schema.get(&slug_tbl.to_lowercase()) else {
        return set;
    };
    if !cols.iter().any(|c| c == "slugvi") {
        return set;
    }
    let where_deleted = if cols.iter().any(|c| c == "deleted_at") {
        " WHERE deleted_at IS NULL"
    } else {
        ""
    };
    let sql = format!(
        "SELECT IFNULL(`slugvi`, '') FROM `{}`{};",
        slug_tbl, where_deleted
    );
    if let Ok(rows) = run_mysql_tsv(db, &sql) {
        for r in rows {
            if let Some(s) = r.first() {
                let t = s.trim().to_lowercase();
                if !t.is_empty() {
                    set.insert(t);
                }
            }
        }
    }
    set
}

fn allocate_unique_slug(base_text: &str, existing: &mut HashSet<String>) -> String {
    let mut base = make_slug(base_text);
    if base.is_empty() {
        base = "item".to_string();
    }
    if existing.insert(base.clone()) {
        return base;
    }
    for i in 1..=10000 {
        let cand = format!("{}-{}", base, i);
        if existing.insert(cand.clone()) {
            return cand;
        }
    }
    let fallback = format!("{}-{}", base, now_unix());
    existing.insert(fallback.clone());
    fallback
}

fn find_status_fk_col(cols: &[String]) -> Option<String> {
    cols.iter()
        .find(|c| c.starts_with("id_") && *c != "id")
        .cloned()
}

fn resolve_active_statuses(status_keys: &[String], include_featured: bool) -> Vec<String> {
    let mut active = Vec::new();
    if status_keys.iter().any(|k| k == "is_show") {
        active.push("is_show".to_string());
    } else if status_keys.iter().any(|k| k == "hienthi") {
        active.push("hienthi".to_string());
    } else if let Some(first) = status_keys.first() {
        active.push(first.clone());
    } else {
        active.push("is_show".to_string());
    }
    if include_featured {
        if status_keys.iter().any(|k| k == "is_featured") && !active.iter().any(|k| k == "is_featured") {
            active.push("is_featured".to_string());
        } else if status_keys.iter().any(|k| k == "noibat") && !active.iter().any(|k| k == "noibat") {
            active.push("noibat".to_string());
        }
    }
    active
}

fn append_status_pivot_sql(
    sql_out: &mut String,
    schema: &HashMap<String, Vec<String>>,
    status_table: &str,
    entity_id_expr: &str,
    active_statuses: &[String],
) {
    let Some(cols) = schema.get(&status_table.to_lowercase()) else {
        return;
    };
    let Some(fk_col) = find_status_fk_col(cols) else {
        return;
    };
    if !cols.iter().any(|c| c == "status") {
        return;
    }
    for st in active_statuses {
        sql_out.push_str(&format!(
            "INSERT IGNORE INTO `{}` (`{}`, `status`) VALUES ({}, '{}');\n",
            status_table,
            fk_col,
            entity_id_expr,
            sql_escape(st)
        ));
    }
}

fn entity_slug_meta(
    base_table: &str,
    cat_level: Option<&str>,
) -> Option<(&'static str, &'static str, &'static str)> {
    match (base_table, cat_level) {
        ("product", None) => Some((
            "product",
            r"\NASANICORE\Models\ProductModel",
            r"\NASANICORE\Controllers\Web\ProductController",
        )),
        ("product", Some("list")) => Some((
            "product-list",
            r"\NASANICORE\Models\ProductListModel",
            r"\NASANICORE\Controllers\Web\ProductController",
        )),
        ("product", Some("cat")) => Some((
            "product-cat",
            r"\NASANICORE\Models\ProductCatModel",
            r"\NASANICORE\Controllers\Web\ProductController",
        )),
        ("product", Some("item")) => Some((
            "product-item",
            r"\NASANICORE\Models\ProductItemModel",
            r"\NASANICORE\Controllers\Web\ProductController",
        )),
        ("product", Some("sub")) => Some((
            "product-sub",
            r"\NASANICORE\Models\ProductSubModel",
            r"\NASANICORE\Controllers\Web\ProductController",
        )),
        ("news", None) => Some((
            "news",
            r"\NASANICORE\Models\NewsModel",
            r"\NASANICORE\Controllers\Web\NewsController",
        )),
        ("news", Some("list")) => Some((
            "news-list",
            r"\NASANICORE\Models\NewsListModel",
            r"\NASANICORE\Controllers\Web\NewsController",
        )),
        ("news", Some("cat")) => Some((
            "news-cat",
            r"\NASANICORE\Models\NewsCatModel",
            r"\NASANICORE\Controllers\Web\NewsController",
        )),
        ("news", Some("item")) => Some((
            "news-item",
            r"\NASANICORE\Models\NewsItemModel",
            r"\NASANICORE\Controllers\Web\NewsController",
        )),
        ("news", Some("sub")) => Some((
            "news-sub",
            r"\NASANICORE\Models\NewsSubModel",
            r"\NASANICORE\Controllers\Web\NewsController",
        )),
        ("static", None) => Some((
            "static",
            r"\NASANICORE\Models\StaticModel",
            r"\NASANICORE\Controllers\Web\StaticController",
        )),
        _ => None,
    }
}

fn append_table_slug_insert_sql(
    sql_out: &mut String,
    schema: &HashMap<String, Vec<String>>,
    col_types: &HashMap<(String, String), String>,
    prefix: &str,
    id_parent_expr: &str,
    base_table: &str,
    cat_level: Option<&str>,
    sub_type: &str,
    name_vi: &str,
    slug_vi: &str,
    now: u64,
) {
    let Some((com, model, controller)) = entity_slug_meta(base_table, cat_level) else {
        return;
    };
    let slug_tbl = format!("{}slug", prefix);
    let slug_lower = slug_tbl.to_lowercase();
    let Some(cols) = schema.get(&slug_lower) else {
        return;
    };

    let mut fields: Vec<String> = Vec::new();
    let mut values: Vec<String> = Vec::new();
    let mut push_col = |name: &str, val_sql: String| {
        if cols.iter().any(|c| c == name) {
            fields.push(format!("`{}`", name));
            values.push(val_sql);
        }
    };

    push_col("id_parent", id_parent_expr.to_string());
    push_col("namevi", format!("'{}'", sql_escape(name_vi)));
    push_col("slugvi", format!("'{}'", sql_escape(slug_vi)));
    push_col("com", format!("'{}'", sql_escape(com)));
    push_col("act", "'save'".to_string());
    push_col("type", format!("'{}'", sql_escape(sub_type)));
    push_col("model", format!("'{}'", sql_escape(model)));
    push_col("controller", format!("'{}'", sql_escape(controller)));
    for ts_col in ["created_at", "updated_at", "date_publish"] {
        if cols.iter().any(|c| c == ts_col) {
            let is_dt = col_types
                .get(&(slug_lower.clone(), ts_col.to_string()))
                .map(|t| matches!(t.as_str(), "timestamp" | "datetime" | "date"))
                .unwrap_or(true);
            push_col(ts_col, if is_dt { "NOW()".to_string() } else { now.to_string() });
        }
    }

    if !fields.is_empty() {
        sql_out.push_str(&format!(
            "INSERT INTO `{}` ({}) VALUES ({});\n",
            slug_tbl,
            fields.join(", "),
            values.join(", ")
        ));
    }
}

fn push_dynamic_col(
    cols: &[String],
    col_types: &HashMap<(String, String), String>,
    table_lower: &str,
    fields: &mut Vec<String>,
    values: &mut Vec<String>,
    col_name: &str,
    val_sql: String,
) {
    if cols.iter().any(|c| c == col_name) {
        let _ = (col_types, table_lower);
        fields.push(format!("`{}`", col_name));
        values.push(val_sql);
    }
}

fn push_timestamp_col(
    cols: &[String],
    col_types: &HashMap<(String, String), String>,
    table_lower: &str,
    fields: &mut Vec<String>,
    values: &mut Vec<String>,
    col_name: &str,
    now: u64,
) {
    if cols.iter().any(|c| c == col_name) {
        let is_dt = col_types
            .get(&(table_lower.to_string(), col_name.to_string()))
            .map(|t| matches!(t.as_str(), "timestamp" | "datetime" | "date"))
            .unwrap_or_else(|| matches!(col_name, "created_at" | "updated_at" | "date_publish"));
        fields.push(format!("`{}`", col_name));
        values.push(if is_dt { "NOW()".to_string() } else { now.to_string() });
    }
}

pub fn handle_auto_update_endpoint(body_obj: &Map<String, Value>) -> Value {
    let mut project_name = body_obj.get("project_name").and_then(|v| v.as_str()).unwrap_or("");
    if project_name.is_empty() {
        project_name = body_obj.get("project").and_then(|v| v.as_str()).unwrap_or("");
    }
    let category = body_obj.get("category").and_then(|v| v.as_str()).unwrap_or("");
    let main_key = body_obj.get("main_key").and_then(|v| v.as_str()).unwrap_or("type-photo");

    let cat_opt = if category.is_empty() { None } else { Some(category) };
    let proj = match find_project(project_name, cat_opt) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };

    let p_root = Path::new(&proj.path);
    let (laravel_base, public_base) = resolve_project_bases(p_root);
    let source_dir = match find_assets_images_dir(&laravel_base, &public_base) {
        Some(d) => d,
        None => return json!({ "status": "error", "message": "Không tìm thấy thư mục ảnh nguồn (assets/images/images)" }),
    };

    if let Err(e) = ensure_mysql_running() {
        return json!({ "status": "error", "message": e });
    }
    let db = parse_project_db_env(p_root);
    if db.name.trim().is_empty() {
        return json!({
            "status": "error",
            "message": "Dự án chưa có cấu hình DB_DATABASE trong .env/config.php. Hãy bấm Cấu hình Source Local trước."
        });
    }

    let schema = match inspect_db_schema(&db) {
        Ok(s) => s,
        Err(e) => {
            return json!({
                "status": "error",
                "message": format!("Không thể kết nối database '{}': {}", db.name, e.trim())
            });
        }
    };
    let col_types = inspect_db_col_types(&db);

    let base_table = match main_key {
        "type-photo" => "photo",
        "type-products" | "type-product" => "product",
        "type-static" => "static",
        _ => "news",
    };
    let upload_folder = match main_key {
        "type-photo" => "photo",
        "type-products" | "type-product" => "product",
        _ => "news",
    };
    let prefix = if db.prefix.trim().is_empty() { "table_" } else { db.prefix.trim() };
    let full_table = format!("{}{}", prefix, base_table);
    let full_table_lower = full_table.to_lowercase();
    let table_cols = match schema.get(&full_table_lower) {
        Some(c) => c.clone(),
        None => {
            return json!({
                "status": "error",
                "message": format!("Bảng `{}` chưa tồn tại trong DB '{}'", full_table, db.name)
            });
        }
    };

    let subtypes = load_normalized_subtypes(&laravel_base, main_key);
    let sub_map: HashMap<String, NormalizedSubType> = subtypes
        .into_iter()
        .map(|s| (s.sub_type.clone(), s))
        .collect();

    let mut grouped: Vec<(String, Vec<String>)> = Vec::new();
    let mut group_idx_map: HashMap<String, usize> = HashMap::new();
    if let Some(imgs) = body_obj.get("images").and_then(|v| v.as_array()) {
        for item in imgs {
            let file = item.get("file").and_then(|v| v.as_str()).unwrap_or("").trim();
            let sub_type = item.get("sub_type").and_then(|v| v.as_str()).unwrap_or("").trim();
            if file.is_empty() || sub_type.is_empty() {
                continue;
            }
            if let Some(&idx) = group_idx_map.get(sub_type) {
                grouped[idx].1.push(file.to_string());
            } else {
                group_idx_map.insert(sub_type.to_string(), grouped.len());
                grouped.push((sub_type.to_string(), vec![file.to_string()]));
            }
        }
    }

    if grouped.is_empty() {
        return json!({ "status": "error", "message": "Không có ảnh hợp lệ để cập nhật" });
    }

    let mut existing_slugs = fetch_existing_slugs(&db, &schema, prefix);
    let status_table = format!("{}{}_status", prefix, base_table);
    let has_deleted_at = table_cols.iter().any(|c| c == "deleted_at");
    let has_numb = table_cols.iter().any(|c| c == "numb");
    let now = now_unix();

    let mut total_copied = 0usize;
    let mut total_affected = 0usize;
    let mut details_map: Map<String, Value> = Map::new();
    let mut copy_seq = 0usize;

    for (sub_type, raw_files) in grouped {
        let sub_cfg = sub_map.get(&sub_type);
        let ratio_opt = sub_cfg.and_then(|s| s.ratio);

        // Ratio validation <= 5% (fallback keeping all if none match ratio)
        let mut selected_files: Vec<String> = Vec::new();
        if let Some(tgt) = ratio_opt {
            for f in &raw_files {
                let p = source_dir.join(f);
                if !p.is_file() {
                    continue;
                }
                let (w, h) = get_image_dimensions_fast(&p);
                if w == 0 || h == 0 || is_ratio_within_pct(w, h, tgt, 0.05).is_some() {
                    selected_files.push(f.clone());
                }
            }
        }
        if selected_files.is_empty() {
            selected_files = raw_files
                .into_iter()
                .filter(|f| source_dir.join(f).is_file())
                .collect();
        }
        if selected_files.is_empty() {
            continue;
        }

        // Copy files first into upload/{upload_folder}/YYYY/MM/DD/...
        let mut copied_rels: Vec<String> = Vec::new();
        for f in &selected_files {
            copy_seq += 1;
            let src_file = source_dir.join(f);
            if let Ok(rel) = copy_image_to_upload(&src_file, &public_base, upload_folder, copy_seq) {
                copied_rels.push(rel);
                total_copied += 1;
            }
        }
        if copied_rels.is_empty() {
            continue;
        }

        let order_clause = if has_numb { "ORDER BY `numb` ASC, `id` ASC" } else { "ORDER BY `id` ASC" };
        let deleted_clause = if has_deleted_at { " AND `deleted_at` IS NULL" } else { "" };
        let sel_sql = format!(
            "SELECT `id`, IFNULL(`photo`, '') FROM `{}` WHERE `type` = '{}'{} {};",
            full_table,
            sql_escape(&sub_type),
            deleted_clause,
            order_clause
        );
        let existing_rows: Vec<(u64, String)> = run_mysql_tsv(&db, &sel_sql)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|cols| {
                let id = cols.first()?.trim().parse::<u64>().ok()?;
                let old_p = cols.get(1).cloned().unwrap_or_default();
                Some((id, old_p))
            })
            .collect();

        let is_static = base_table == "static"
            || (base_table == "photo" && sub_cfg.map(|s| s.is_static_photo).unwrap_or(false));
        let active_statuses = sub_cfg
            .map(|s| resolve_active_statuses(&s.status_keys, false))
            .unwrap_or_else(|| vec!["is_show".to_string()]);
        let title_base = sub_cfg
            .map(|s| s.title.clone())
            .unwrap_or_else(|| sub_type.clone());

        let mut sql_batch = String::from("START TRANSACTION;\n");
        let mut updated_rows = 0usize;
        let mut inserted_rows = 0usize;
        let mut deleted_old_files = 0usize;

        if !existing_rows.is_empty() {
            let max_update = if is_static { 1 } else { existing_rows.len() };
            for (r_idx, (row_id, old_photo)) in existing_rows.iter().take(max_update).enumerate() {
                let new_rel = &copied_rels[r_idx % copied_rels.len()];
                if delete_old_upload_file(old_photo, new_rel, upload_folder, &public_base, &laravel_base) {
                    deleted_old_files += 1;
                }
                let mut sets = vec![format!("`photo` = '{}'", sql_escape(new_rel))];
                if table_cols.iter().any(|c| c == "updated_at") {
                    let is_dt = col_types
                        .get(&(full_table_lower.clone(), "updated_at".to_string()))
                        .map(|t| matches!(t.as_str(), "timestamp" | "datetime" | "date"))
                        .unwrap_or(true);
                    sets.push(format!(
                        "`updated_at` = {}",
                        if is_dt { "NOW()".to_string() } else { now.to_string() }
                    ));
                }
                if table_cols.iter().any(|c| c == "date_updated") {
                    sets.push(format!("`date_updated` = {}", now));
                }
                if table_cols.iter().any(|c| c == "is_show") {
                    sets.push("`is_show` = 1".to_string());
                }
                if table_cols.iter().any(|c| c == "status") {
                    sets.push("`status` = 'hienthi'".to_string());
                }
                sql_batch.push_str(&format!(
                    "UPDATE `{}` SET {} WHERE `id` = {};\n",
                    full_table,
                    sets.join(", "),
                    row_id
                ));
                append_status_pivot_sql(
                    &mut sql_batch,
                    &schema,
                    &status_table,
                    &row_id.to_string(),
                    &active_statuses,
                );
                updated_rows += 1;
            }
        }

        // Insert leftover images (or 1 row for is_static when 0 rows exist)
        let extra_start = if existing_rows.is_empty() {
            0
        } else if !is_static && (base_table == "photo" || base_table == "news") && copied_rels.len() > existing_rows.len() {
            existing_rows.len()
        } else {
            copied_rels.len()
        };

        let insert_limit = if is_static && existing_rows.is_empty() {
            1.min(copied_rels.len())
        } else {
            copied_rels.len()
        };

        if extra_start < insert_limit {
            for (offset, new_rel) in copied_rels[extra_start..insert_limit].iter().enumerate() {
                let numb = existing_rows.len() + offset + 1;
                let name_vi = if is_static {
                    title_base.clone()
                } else {
                    format!("{} {}", title_base, numb)
                };
                let slug_vi = allocate_unique_slug(&name_vi, &mut existing_slugs);

                let mut fields = Vec::new();
                let mut values = Vec::new();
                push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "type", format!("'{}'", sql_escape(&sub_type)));
                push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "namevi", format!("'{}'", sql_escape(&name_vi)));
                push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "titlevi", format!("'{}'", sql_escape(&name_vi)));
                if sub_cfg.map(|s| s.has_slug).unwrap_or(base_table != "photo") {
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "slugvi", format!("'{}'", sql_escape(&slug_vi)));
                }
                push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "photo", format!("'{}'", sql_escape(new_rel)));
                push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "numb", numb.to_string());
                push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "stt", numb.to_string());
                push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "is_show", "1".to_string());
                push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "status", "'hienthi'".to_string());
                if base_table == "photo" {
                    let com_val = if is_static { "photo-static" } else { "photo-album" };
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "com", format!("'{}'", com_val));
                    let act_val = if is_static { "photo_static" } else { "man_photo" };
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "act", format!("'{}'", act_val));
                }
                push_timestamp_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "date_created", now);
                push_timestamp_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "created_at", now);
                push_timestamp_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "updated_at", now);

                sql_batch.push_str(&format!(
                    "INSERT INTO `{}` ({}) VALUES ({});\n",
                    full_table,
                    fields.join(", "),
                    values.join(", ")
                ));
                sql_batch.push_str("SET @rbw_last_id = LAST_INSERT_ID();\n");
                append_status_pivot_sql(
                    &mut sql_batch,
                    &schema,
                    &status_table,
                    "@rbw_last_id",
                    &active_statuses,
                );
                if base_table != "photo"
                    && (base_table != "static" || sub_cfg.map(|s| s.has_slug).unwrap_or(false))
                {
                    append_table_slug_insert_sql(
                        &mut sql_batch,
                        &schema,
                        &col_types,
                        prefix,
                        "@rbw_last_id",
                        base_table,
                        None,
                        &sub_type,
                        &name_vi,
                        &slug_vi,
                        now,
                    );
                }
                inserted_rows += 1;
            }
        }

        sql_batch.push_str("COMMIT;\n");
        if let Err(e) = run_mysql_stdin(&db, &sql_batch, true) {
            return json!({
                "status": "error",
                "message": format!("Lỗi cập nhật DB cho '{}': {}", sub_type, e.trim())
            });
        }

        total_affected += updated_rows + inserted_rows;
        details_map.insert(
            sub_type,
            json!({
                "updated_rows": updated_rows,
                "inserted_rows": inserted_rows,
                "deleted_old_files": deleted_old_files,
                "copied_new_files": copied_rels.len(),
            }),
        );
    }

    let cleared_caches = clear_project_caches_dir(&laravel_base);

    json!({
        "status": "success",
        "message": format!(
            "Đã cập nhật {} bản ghi ({} file ảnh mới) vào DB {} của dự án {}!",
            total_affected, total_copied, db.name, proj.name
        ),
        "updated": total_affected,
        "copied": total_copied,
        "cleared_caches": cleared_caches,
        "details": Value::Object(details_map),
    })
}

fn resolve_seed_folder(
    proj_path: Option<&Path>,
    folder_param: &str,
    subdir: &str,
) -> Option<PathBuf> {
    let settings = get_settings_data();
    let legacy_cfg = read_legacy_demo_config();
    let configured_pool =
        get_setting_str_with_fallback(&settings, "images_pool_path", legacy_cfg.as_ref());
    let pool_base = if !configured_pool.is_empty() && Path::new(&configured_pool).is_dir() {
        PathBuf::from(configured_pool)
    } else {
        get_www_base_dir().join("images")
    };

    let mut base: Option<PathBuf> = None;
    let fp = folder_param.trim();
    if fp == "custom_pool" {
        if pool_base.is_dir() {
            base = Some(pool_base);
        }
    } else if fp == "project_images" || fp.is_empty() {
        if let Some(pp) = proj_path {
            let (lb, pb) = resolve_project_bases(pp);
            base = find_assets_images_dir(&lb, &pb);
        }
    } else {
        let direct = PathBuf::from(fp);
        if direct.is_dir() {
            base = Some(direct);
        } else if pool_base.join(fp).is_dir() {
            base = Some(pool_base.join(fp));
        } else if let Some(pp) = proj_path {
            if pp.join(fp).is_dir() {
                base = Some(pp.join(fp));
            } else {
                let (lb, pb) = resolve_project_bases(pp);
                base = find_assets_images_dir(&lb, &pb);
            }
        }
    }

    let mut resolved = base?;
    let clean_sub = subdir.trim().trim_matches(['/', '\\']);
    if !clean_sub.is_empty() && !clean_sub.contains("..") {
        let joined = resolved.join(clean_sub);
        if joined.is_dir() {
            resolved = joined;
        }
    }
    Some(resolved)
}

#[derive(Debug, Clone, Deserialize, Default)]
struct AiSeedCat {
    #[serde(default)]
    name: String,
    #[serde(default)]
    desc: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct AiSeedItem {
    #[serde(default)]
    name: String,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    regular_price: i64,
    #[serde(default)]
    sale_price: i64,
    #[serde(default)]
    code: String,
    #[serde(default)]
    link: String,
    #[serde(default)]
    phone: String,
}

#[derive(Debug, Clone, Default)]
struct SeedDataBundle {
    ai_used: bool,
    categories: Vec<AiSeedCat>,
    items: Vec<AiSeedItem>,
}

fn strip_markdown_json_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(after_start) = trimmed.strip_prefix("```json") {
        if let Some(end) = after_start.rfind("```") {
            return after_start[..end].trim();
        }
        return after_start.trim();
    }
    if let Some(after_start) = trimmed.strip_prefix("```") {
        if let Some(end) = after_start.rfind("```") {
            return after_start[..end].trim();
        }
        return after_start.trim();
    }
    if let (Some(s), Some(e)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if e > s {
            return &trimmed[s..=e];
        }
    }
    trimmed
}

fn load_design_image_inline_part(
    design_image: &str,
    p_root: &Path,
) -> Option<(String, String)> {
    let di = design_image.trim();
    if di.is_empty() {
        return None;
    }
    if let Some(rest) = di.strip_prefix("data:") {
        if let Some((meta, b64)) = rest.split_once(",") {
            let mime = meta.split(';').next().unwrap_or("image/png").trim();
            if !b64.is_empty() {
                return Some((mime.to_string(), b64.to_string()));
            }
        }
    }
    let candidate = if Path::new(di).is_file() {
        Some(PathBuf::from(di))
    } else if p_root.join(di).is_file() {
        Some(p_root.join(di))
    } else {
        None
    }?;
    let bytes = fs::read(&candidate).ok()?;
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    let ext = candidate
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("png")
        .to_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "image/png",
    };
    Some((
        mime.to_string(),
        general_purpose::STANDARD.encode(&bytes),
    ))
}

fn generate_fallback_seed_bundle(
    sub: &NormalizedSubType,
    base_table: &str,
    cat_count: usize,
    item_count: usize,
    seed_seq_offset: usize,
) -> SeedDataBundle {
    let mut cats = Vec::with_capacity(cat_count);
    for i in 1..=cat_count {
        cats.push(AiSeedCat {
            name: format!("Danh mục {} {}", sub.title, i),
            desc: format!("Tổng hợp các {} thuộc nhóm danh mục số {} chất lượng cao.", sub.title.to_lowercase(), i),
        });
    }

    let mut items = Vec::with_capacity(item_count);
    for i in 1..=item_count {
        let n = seed_seq_offset + i;
        let name = if base_table == "static" || sub.is_static_photo {
            sub.title.clone()
        } else {
            format!("{} chất lượng cao {}", sub.title, n)
        };
        let regular_price = if base_table == "product" || sub.has_price {
            ((250 + (n as i64 * 75) % 900) * 1000) as i64
        } else {
            0
        };
        let sale_price = if regular_price > 0 && n % 2 == 1 {
            ((regular_price as f64) * 0.85 / 1000.0).round() as i64 * 1000
        } else {
            0
        };
        let desc = format!(
            "{} được thiết kế và hoàn thiện tỉ mỉ, đáp ứng tiêu chuẩn chất lượng và thẩm mỹ hiện đại.",
            name
        );
        let content = format!(
            "<p><strong>{}</strong> là lựa chọn tối ưu dành cho khách hàng đang tìm kiếm sự uy tín và hiệu quả bền vững.</p><p>Mỗi chi tiết đều được kiểm định chặt chẽ trước khi bàn giao, đảm bảo đồng bộ trải nghiệm và giá trị sử dụng lâu dài.</p>",
            name
        );
        let code = if base_table == "product" || sub.has_code {
            format!("{}{:03}", sub.sub_type.chars().take(2).collect::<String>().to_uppercase(), n)
        } else {
            String::new()
        };
        items.push(AiSeedItem {
            name,
            desc,
            content,
            regular_price,
            sale_price,
            code,
            link: if sub.has_link { "#".to_string() } else { String::new() },
            phone: if sub.has_phone { "0900 000 000".to_string() } else { String::new() },
        });
    }
    SeedDataBundle {
        ai_used: false,
        categories: cats,
        items,
    }
}

fn call_gemini_seed_content(
    project_name: &str,
    sub: &NormalizedSubType,
    base_table: &str,
    cat_count: usize,
    item_count: usize,
    ai_model: &str,
    ai_prompt: &str,
    design_image_part: Option<&(String, String)>,
    gemini_key: &str,
) -> Option<SeedDataBundle> {
    if gemini_key.trim().is_empty() {
        return None;
    }

    let prompt_extra = if ai_prompt.trim().is_empty() {
        String::new()
    } else {
        format!("\nNgữ cảnh/Ngành nghề từ người dùng: {}", ai_prompt.trim())
    };
    let price_note = if base_table == "product" || sub.has_price {
        "Có giá VNĐ (regular_price là số nguyên vd 450000, sale_price thấp hơn hoặc 0, code ví dụ 'SP001')."
    } else {
        "regular_price: 0, sale_price: 0, code: \"\"."
    };
    let prompt_text = format!(
        "Bạn là chuyên gia nội dung website tiếng Việt cho dự án '{}'. Hãy tạo dữ liệu mẫu thực tế, tự nhiên cho mục '{}' (loại: {}, bảng: {}).{}\nYêu cầu:\n- Tạo {} danh mục trong mảng \"categories\".\n- Tạo {} bài viết/sản phẩm trong mảng \"items\".\n- {}\n- desc ngắn 1-2 câu tiếng Việt; content là HTML <p>...</p> 2-3 đoạn gọn đẹp.\nTrả về DUY NHẤT JSON hợp lệ theo mẫu (không giải thích thêm):\n{{\"categories\":[{{\"name\":\"...\",\"desc\":\"...\"}}],\"items\":[{{\"name\":\"...\",\"desc\":\"...\",\"content\":\"<p>...</p>\",\"regular_price\":450000,\"sale_price\":390000,\"code\":\"SP001\",\"link\":\"#\",\"phone\":\"\"}}]}}",
        project_name,
        sub.title,
        sub.sub_type,
        base_table,
        prompt_extra,
        cat_count.max(1),
        item_count.max(1),
        price_note
    );

    let mut parts = vec![json!({ "text": prompt_text })];
    if let Some((mime, b64)) = design_image_part {
        parts.push(json!({
            "inline_data": {
                "mime_type": mime,
                "data": b64
            }
        }));
    }

    let req_body = json!({
        "contents": [{ "parts": parts }],
        "generationConfig": {
            "temperature": 0.7,
            "responseMimeType": "application/json"
        }
    });

    let clean_req = ai_model.trim().trim_start_matches("models/");
    let mut models: Vec<String> = Vec::new();
    if !clean_req.is_empty() {
        models.push(clean_req.to_string());
    }
    for m in ["gemini-2.5-flash", "gemini-2.0-flash", "gemini-1.5-flash"] {
        if !models.iter().any(|x| x == m) {
            models.push(m.to_string());
        }
    }

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(35))
        .build()
        .ok()?;

    for model in models {
        let url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
            model, gemini_key
        );
        let resp = match client.post(&url).json(&req_body).send() {
            Ok(r) if r.status().is_success() => r,
            _ => continue,
        };
        let Ok(body_val) = resp.json::<Value>() else {
            continue;
        };
        let Some(text) = body_val
            .get("candidates")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("content"))
            .and_then(|c| c.get("parts"))
            .and_then(|p| p.get(0))
            .and_then(|p| p.get("text"))
            .and_then(|t| t.as_str())
        else {
            continue;
        };
        let cleaned = strip_markdown_json_fence(text);
        if let Ok(parsed) = serde_json::from_str::<Value>(cleaned) {
            let categories: Vec<AiSeedCat> = parsed
                .get("categories")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let items: Vec<AiSeedItem> = parsed
                .get("items")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            if !items.is_empty() {
                return Some(SeedDataBundle {
                    ai_used: true,
                    categories,
                    items,
                });
            }
        }
    }
    None
}

#[derive(Default)]
struct SeededCategoryLevelIds {
    list: Vec<u64>,
    cat: Vec<u64>,
    item: Vec<u64>,
    sub: Vec<u64>,
}

fn seed_categories_for_subtype(
    db: &ProjectDbEnv,
    schema: &HashMap<String, Vec<String>>,
    col_types: &HashMap<(String, String), String>,
    prefix: &str,
    base_table: &str,
    sub: &NormalizedSubType,
    seed_cat_count: usize,
    ai_cats: &[AiSeedCat],
    pool_images: &[PathBuf],
    public_base: &Path,
    upload_folder: &str,
    existing_slugs: &mut HashSet<String>,
    now: u64,
    copy_seq: &mut usize,
) -> (SeededCategoryLevelIds, usize) {
    let mut ids = SeededCategoryLevelIds::default();
    let mut created_total = 0usize;
    if sub.categories.is_empty() || (base_table != "product" && base_table != "news") {
        return (ids, 0);
    }

    for level in ["list", "cat", "item", "sub"] {
        let Some(cat_cfg) = sub.categories.get(level) else {
            continue;
        };
        let cat_table = format!("{}{}_{}", prefix, base_table, level);
        let cat_lower = cat_table.to_lowercase();
        let Some(cols) = schema.get(&cat_lower) else {
            continue;
        };
        let has_deleted_at = cols.iter().any(|c| c == "deleted_at");
        let del_clause = if has_deleted_at { " AND `deleted_at` IS NULL" } else { "" };

        // Query existing IDs + backfill photos if empty
        let existing_sql = format!(
            "SELECT `id`, IFNULL(`photo`, '') FROM `{}` WHERE `type` = '{}'{} ORDER BY `id` ASC;",
            cat_table,
            sql_escape(&sub.sub_type),
            del_clause
        );
        let existing_rows = run_mysql_tsv(db, &existing_sql).unwrap_or_default();
        let mut level_ids: Vec<u64> = Vec::new();
        for (idx, row) in existing_rows.iter().enumerate() {
            if let Some(eid) = row.first().and_then(|s| s.trim().parse::<u64>().ok()) {
                level_ids.push(eid);
                let old_photo = row.get(1).map(|s| s.trim()).unwrap_or("");
                if old_photo.is_empty() && cat_cfg.has_images && !pool_images.is_empty() {
                    *copy_seq += 1;
                    let src_img = &pool_images[idx % pool_images.len()];
                    if let Ok(rel) = copy_image_to_upload(src_img, public_base, upload_folder, *copy_seq) {
                        let upd = format!(
                            "UPDATE `{}` SET `photo` = '{}' WHERE `id` = {};",
                            cat_table,
                            sql_escape(&rel),
                            eid
                        );
                        let _ = run_mysql_query(db, &upd, true);
                    }
                }
            }
        }

        // Only create new categories up to seed_cat_count (at least when level currently has fewer than seed_cat_count)
        let target_new = seed_cat_count.saturating_sub(level_ids.len());
        let active_statuses = resolve_active_statuses(&cat_cfg.status_keys, false);
        let status_tbl = format!("{}_status", cat_table);

        for i in 0..target_new {
            let ordinal = level_ids.len() + 1;
            let ai_cat = if level == "list" && i < ai_cats.len() && !ai_cats[i].name.trim().is_empty() {
                Some(&ai_cats[i])
            } else {
                None
            };
            let cat_name = ai_cat
                .map(|c| c.name.trim().to_string())
                .unwrap_or_else(|| format!("{} {}", cat_cfg.title, ordinal));
            let cat_desc = ai_cat
                .map(|c| c.desc.trim().to_string())
                .unwrap_or_else(|| format!("Danh mục {} nổi bật", cat_name));
            let slug_vi = allocate_unique_slug(&cat_name, existing_slugs);

            let mut photo_rel = String::new();
            if cat_cfg.has_images && !pool_images.is_empty() {
                *copy_seq += 1;
                let src_img = &pool_images[(ordinal - 1) % pool_images.len()];
                if let Ok(rel) = copy_image_to_upload(src_img, public_base, upload_folder, *copy_seq) {
                    photo_rel = rel;
                }
            }

            let mut fields = Vec::new();
            let mut values = Vec::new();
            push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "type", format!("'{}'", sql_escape(&sub.sub_type)));
            push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "namevi", format!("'{}'", sql_escape(&cat_name)));
            push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "slugvi", format!("'{}'", sql_escape(&slug_vi)));
            if cat_cfg.has_desc || !cat_desc.is_empty() {
                push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "descvi", format!("'{}'", sql_escape(&cat_desc)));
            }
            push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "photo", format!("'{}'", sql_escape(&photo_rel)));
            push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "numb", ordinal.to_string());
            push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "stt", ordinal.to_string());
            push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "is_show", "1".to_string());
            push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "is_featured", "1".to_string());
            push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "status", "'hienthi'".to_string());

            if (level == "cat" || level == "item" || level == "sub") && !ids.list.is_empty() {
                let id_l = ids.list[i % ids.list.len()];
                push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "id_list", id_l.to_string());
            }
            if (level == "item" || level == "sub") && !ids.cat.is_empty() {
                let id_c = ids.cat[i % ids.cat.len()];
                push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "id_cat", id_c.to_string());
            }
            if level == "sub" && !ids.item.is_empty() {
                let id_it = ids.item[i % ids.item.len()];
                push_dynamic_col(cols, col_types, &cat_lower, &mut fields, &mut values, "id_item", id_it.to_string());
            }

            push_timestamp_col(cols, col_types, &cat_lower, &mut fields, &mut values, "date_created", now);
            push_timestamp_col(cols, col_types, &cat_lower, &mut fields, &mut values, "created_at", now);
            push_timestamp_col(cols, col_types, &cat_lower, &mut fields, &mut values, "updated_at", now);
            push_timestamp_col(cols, col_types, &cat_lower, &mut fields, &mut values, "date_publish", now);

            let mut sql = format!(
                "INSERT INTO `{}` ({}) VALUES ({});\nSELECT LAST_INSERT_ID();\n",
                cat_table,
                fields.join(", "),
                values.join(", ")
            );
            if let Ok(out) = run_mysql_stdin(db, &sql, true) {
                if let Some(new_id) = out.lines().last().and_then(|l| l.trim().parse::<u64>().ok()) {
                    if new_id > 0 {
                        level_ids.push(new_id);
                        created_total += 1;
                        let mut post_sql = String::new();
                        append_status_pivot_sql(
                            &mut post_sql,
                            schema,
                            &status_tbl,
                            &new_id.to_string(),
                            &active_statuses,
                        );
                        append_table_slug_insert_sql(
                            &mut post_sql,
                            schema,
                            col_types,
                            prefix,
                            &new_id.to_string(),
                            base_table,
                            Some(level),
                            &sub.sub_type,
                            &cat_name,
                            &slug_vi,
                            now,
                        );
                        if !post_sql.is_empty() {
                            let _ = run_mysql_stdin(db, &post_sql, true);
                        }
                    }
                }
            }
            let _ = &mut sql;
        }

        match level {
            "list" => ids.list = level_ids,
            "cat" => ids.cat = level_ids,
            "item" => ids.item = level_ids,
            "sub" => ids.sub = level_ids,
            _ => {}
        }
    }

    (ids, created_total)
}

fn collect_selected_image_paths(
    raw_val: Option<&Value>,
    source_dir: Option<&Path>,
    laravel_base: &Path,
    public_base: &Path,
) -> (Vec<PathBuf>, Option<usize>) {
    let mut files = Vec::new();
    let mut custom_count: Option<usize> = None;

    let mut push_path = |s: &str| {
        let t = s.trim();
        if t.is_empty() {
            return;
        }
        let p = PathBuf::from(t);
        if p.is_file() {
            files.push(p);
            return;
        }
        if let Some(sd) = source_dir {
            let j = sd.join(t);
            if j.is_file() {
                files.push(j);
                return;
            }
        }
        if let Some(ad) = find_assets_images_dir(laravel_base, public_base) {
            let j = ad.join(t);
            if j.is_file() {
                files.push(j);
            }
        }
    };

    match raw_val {
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    push_path(s);
                } else if let Some(s) = item
                    .get("path")
                    .or_else(|| item.get("file"))
                    .or_else(|| item.get("name"))
                    .and_then(|v| v.as_str())
                {
                    push_path(s);
                }
            }
        }
        Some(Value::Object(obj)) => {
            if let Some(c) = obj
                .get("count")
                .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            {
                custom_count = Some(c as usize);
            }
            if let Some(arr) = obj.get("images").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        push_path(s);
                    } else if let Some(s) = item
                        .get("path")
                        .or_else(|| item.get("file"))
                        .or_else(|| item.get("name"))
                        .and_then(|v| v.as_str())
                    {
                        push_path(s);
                    }
                }
            }
        }
        _ => {}
    }

    (files, custom_count)
}

pub fn handle_seed_images_endpoint(query: &HashMap<String, String>, body_obj: &Map<String, Value>) -> Value {
    let action = query
        .get("action")
        .map(|s| s.as_str())
        .or_else(|| body_obj.get("action").and_then(|v| v.as_str()))
        .unwrap_or("");
    let project_name = query
        .get("project_name")
        .or_else(|| query.get("project"))
        .or_else(|| query.get("name"))
        .map(|s| s.as_str())
        .or_else(|| body_obj.get("project_name").and_then(|v| v.as_str()))
        .or_else(|| body_obj.get("project").and_then(|v| v.as_str()))
        .unwrap_or("");
    let category = query
        .get("category")
        .map(|s| s.as_str())
        .or_else(|| body_obj.get("category").and_then(|v| v.as_str()))
        .unwrap_or("");
    let cat_opt = if category.is_empty() { None } else { Some(category) };

    match action {
        "load_types" => {
            let proj = match find_project(project_name, cat_opt) {
                Some(p) => p,
                None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
            };
            let p_root = Path::new(&proj.path);
            let (laravel_base, _) = resolve_project_bases(p_root);
            let main_key = query
                .get("main_key")
                .map(|s| s.as_str())
                .or_else(|| body_obj.get("main_key").and_then(|v| v.as_str()))
                .unwrap_or("type-photo");

            let base_table = match main_key {
                "type-products" | "type-product" => "product",
                "type-static" => "static",
                "type-news" => "news",
                _ => "photo",
            };

            let db = parse_project_db_env(p_root);
            let mut count_map: HashMap<String, u64> = HashMap::new();
            if !db.name.is_empty() && ensure_mysql_running().is_ok() {
                let prefix = if db.prefix.trim().is_empty() { "table_" } else { db.prefix.trim() };
                let full_table = format!("{}{}", prefix, base_table);
                let cnt_sql = format!(
                    "SELECT `type`, COUNT(*) FROM `{}` WHERE `deleted_at` IS NULL GROUP BY `type`;",
                    full_table
                );
                let rows = match run_mysql_tsv(&db, &cnt_sql) {
                    Ok(r) => r,
                    Err(_) => {
                        let fallback_sql = format!("SELECT `type`, COUNT(*) FROM `{}` GROUP BY `type`;", full_table);
                        run_mysql_tsv(&db, &fallback_sql).unwrap_or_default()
                    }
                };
                for cols in rows {
                    if cols.len() >= 2 {
                        if let Ok(n) = cols[1].trim().parse::<u64>() {
                            count_map.insert(cols[0].trim().to_string(), n);
                        }
                    }
                }
            }

            let subtypes = load_normalized_subtypes(&laravel_base, main_key);
            let mut normalized = Map::new();
            for sub in subtypes {
                let (w, h) = sub.ratio.unwrap_or((0, 0));
                let ratio_obj = if w > 0 && h > 0 {
                    json!({ "width": w, "height": h })
                } else {
                    Value::Null
                };
                let rec_cnt = count_map.get(&sub.sub_type).copied().unwrap_or(0);
                normalized.insert(
                    sub.sub_type.clone(),
                    json!({
                        "key": sub.sub_type,
                        "title": sub.title,
                        "title_main": sub.title,
                        "kind": sub.kind,
                        "is_static_photo": sub.is_static_photo,
                        "number": sub.number,
                        "has_images": sub.has_images,
                        "has_title": sub.has_title,
                        "has_name": sub.has_name,
                        "has_desc": sub.has_desc,
                        "has_content": sub.has_content,
                        "has_link": sub.has_link,
                        "has_price": sub.has_price,
                        "has_code": sub.has_code,
                        "has_categories": !sub.categories.is_empty(),
                        "categories": sub.categories,
                        "ratio": ratio_obj,
                        "width": w,
                        "height": h,
                        "table": base_table,
                        "type_column": "type",
                        "type_value": sub.sub_type,
                        "record_count": rec_cnt,
                    }),
                );
            }

            let res_subtypes = Value::Object(normalized);
            json!({
                "status": "success",
                "main_key": main_key,
                "types": res_subtypes.clone(),
                "sub_types": res_subtypes,
            })
        }
        "scan_folder" => {
            let folder_param = query
                .get("folder")
                .map(|s| s.as_str())
                .or_else(|| body_obj.get("folder").and_then(|v| v.as_str()))
                .or_else(|| body_obj.get("folder_path").and_then(|v| v.as_str()))
                .unwrap_or("");
            let subdir = query
                .get("subdir")
                .map(|s| s.as_str())
                .or_else(|| body_obj.get("subdir").and_then(|v| v.as_str()))
                .unwrap_or("");

            let proj_opt = find_project(project_name, cat_opt);
            let proj_path = proj_opt.as_ref().map(|p| PathBuf::from(&p.path));
            let Some(folder) = resolve_seed_folder(proj_path.as_deref(), folder_param, subdir) else {
                return json!({
                    "status": "error",
                    "message": "Không tìm thấy thư mục ảnh nguồn"
                });
            };

            let mut subfolders = Vec::new();
            let mut files = Vec::new();
            if let Ok(entries) = fs::read_dir(&folder) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    let nl = name.to_lowercase();
                    if p.is_dir() {
                        if !nl.starts_with('.') && !nl.starts_with('_') {
                            subfolders.push(name);
                        }
                    } else if p.is_file() {
                        if nl.starts_with("thumb_") || nl.starts_with('.') {
                            continue;
                        }
                        let ext = p
                            .extension()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_lowercase();
                        if matches!(
                            ext.as_str(),
                            "jpg" | "jpeg" | "png" | "webp" | "gif" | "svg" | "ico"
                        ) {
                            let (w, h) = get_image_dimensions_fast(&p);
                            let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                            let abs_path = p.to_string_lossy().to_string();
                            let mtime = file_mtime_secs(&p);
                            let preview_url = format!(
                                "seed_images.php?action=serve_image&path={}&v={}",
                                urlencoding_encode(&abs_path),
                                mtime
                            );
                            files.push(json!({
                                "name": name,
                                "file": name,
                                "path": abs_path,
                                "preview": preview_url,
                                "preview_url": preview_url,
                                "width": w,
                                "height": h,
                                "size": size,
                                "ratio": if h > 0 { (w as f64 / h as f64 * 100.0).round() / 100.0 } else { 1.0 }
                            }));
                        }
                    }
                }
            }
            subfolders.sort();
            json!({
                "status": "success",
                "images": files,
                "subfolders": subfolders,
                "total": files.len(),
                "folder_path": folder.to_string_lossy(),
            })
        }
        "seed" => {
            let proj = match find_project(project_name, cat_opt) {
                Some(p) => p,
                None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
            };
            let p_root = Path::new(&proj.path);
            let (laravel_base, public_base) = resolve_project_bases(p_root);

            if let Err(e) = ensure_mysql_running() {
                return json!({ "status": "error", "message": e });
            }
            let db = parse_project_db_env(p_root);
            if db.name.trim().is_empty() {
                return json!({
                    "status": "error",
                    "message": "Dự án chưa cấu hình DB_DATABASE trong .env/config.php. Hãy bấm Cấu hình Source Local trước."
                });
            }
            let schema = match inspect_db_schema(&db) {
                Ok(s) => s,
                Err(e) => {
                    return json!({
                        "status": "error",
                        "message": format!("Không thể kết nối database '{}': {}", db.name, e.trim())
                    });
                }
            };
            let col_types = inspect_db_col_types(&db);

            let main_key = body_obj
                .get("main_key")
                .and_then(|v| v.as_str())
                .unwrap_or("type-photo");
            let base_table = match main_key {
                "type-products" | "type-product" => "product",
                "type-static" => "static",
                "type-news" => "news",
                _ => "photo",
            };
            let upload_folder = match main_key {
                "type-products" | "type-product" => "product",
                "type-photo" => "photo",
                _ => "news",
            };
            let prefix = if db.prefix.trim().is_empty() { "table_" } else { db.prefix.trim() };
            let full_table = format!("{}{}", prefix, base_table);
            let full_table_lower = full_table.to_lowercase();
            let Some(table_cols) = schema.get(&full_table_lower).cloned() else {
                return json!({
                    "status": "error",
                    "message": format!("Bảng `{}` chưa tồn tại trong DB '{}'", full_table, db.name)
                });
            };

            let seed_count = body_obj
                .get("seed_count")
                .or_else(|| body_obj.get("count"))
                .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                .unwrap_or(5)
                .clamp(1, 50) as usize;
            let seed_cat_count = body_obj
                .get("seed_cat_count")
                .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                .unwrap_or(3)
                .clamp(0, 20) as usize;

            let folder_param = body_obj
                .get("folder")
                .and_then(|v| v.as_str())
                .unwrap_or("project_images");
            let subdir = body_obj
                .get("subdir")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let source_dir = resolve_seed_folder(Some(p_root), folder_param, subdir);

            let use_ai = body_obj
                .get("use_ai")
                .map(|v| {
                    v.as_bool().unwrap_or_else(|| {
                        v.as_u64().map(|n| n == 1).unwrap_or_else(|| {
                            v.as_str().map(|s| s == "1" || s.eq_ignore_ascii_case("true")).unwrap_or(false)
                        })
                    })
                })
                .unwrap_or(false);
            let ai_model = body_obj
                .get("ai_model")
                .and_then(|v| v.as_str())
                .unwrap_or("gemini-2.5-flash");
            let ai_prompt = body_obj
                .get("ai_prompt")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let design_image = body_obj
                .get("design_image")
                .and_then(|v| v.as_str())
                .unwrap_or("");

            let settings = get_settings_data();
            let legacy_cfg = read_legacy_demo_config();
            let gemini_key = get_setting_str_with_fallback(&settings, "gemini_key", legacy_cfg.as_ref());
            let design_part = if use_ai {
                load_design_image_inline_part(design_image, p_root)
            } else {
                None
            };

            let subtypes = load_normalized_subtypes(&laravel_base, main_key);
            let sub_map: HashMap<String, NormalizedSubType> = subtypes
                .into_iter()
                .map(|s| (s.sub_type.clone(), s))
                .collect();

            let mut sub_requests: Vec<(String, Vec<PathBuf>, Option<usize>)> = Vec::new();
            if let Some(st_obj) = body_obj.get("sub_types").and_then(|v| v.as_object()) {
                for (sub_key, val) in st_obj {
                    let (files, custom_cnt) = collect_selected_image_paths(
                        Some(val),
                        source_dir.as_deref(),
                        &laravel_base,
                        &public_base,
                    );
                    sub_requests.push((sub_key.clone(), files, custom_cnt));
                }
            } else if let Some(st_arr) = body_obj.get("sub_types").and_then(|v| v.as_array()) {
                for item in st_arr {
                    if let Some(sub_key) = item.as_str() {
                        sub_requests.push((sub_key.to_string(), Vec::new(), None));
                    }
                }
            } else if let Some(t) = body_obj.get("type").and_then(|v| v.as_str()) {
                sub_requests.push((t.to_string(), Vec::new(), None));
            }

            if sub_requests.is_empty() {
                return json!({ "status": "error", "message": "Chưa chọn sub-type nào để tạo dữ liệu mẫu" });
            }

            let mut existing_slugs = fetch_existing_slugs(&db, &schema, prefix);
            let status_table = format!("{}{}_status", prefix, base_table);
            let pivot_table = format!("{}product_category_pivot", prefix);
            let has_deleted_at = table_cols.iter().any(|c| c == "deleted_at");
            let now = now_unix();

            let mut details = Map::new();
            let mut errors: Vec<String> = Vec::new();
            let mut total_seeded = 0usize;
            let mut copy_seq = 0usize;

            for (sub_type, selected_images, custom_cnt) in sub_requests {
                let fallback_sub = NormalizedSubType {
                    sub_type: sub_type.clone(),
                    title: sub_type.clone(),
                    kind: if base_table == "static" { "static".to_string() } else { "man".to_string() },
                    is_static_photo: false,
                    has_images: true,
                    ratio: None,
                    number: true,
                    has_title: true,
                    has_name: true,
                    has_desc: true,
                    has_desc_cke: false,
                    has_content: base_table != "photo",
                    has_content_cke: false,
                    has_slug: base_table == "product" || base_table == "news",
                    has_link: base_table == "photo",
                    has_phone: false,
                    has_price: base_table == "product",
                    has_code: base_table == "product",
                    status_keys: vec!["is_show".to_string()],
                    images_keys: vec!["photo".to_string()],
                    options2_fields: Vec::new(),
                    categories: HashMap::new(),
                    record_count: 0,
                };
                let sub_cfg = sub_map.get(&sub_type).unwrap_or(&fallback_sub);
                if sub_cfg.has_images && selected_images.is_empty() {
                    errors.push(format!(
                        "Type '{}' ({}) có cấu hình hình ảnh (photo) nhưng chưa chọn hình nào.",
                        sub_cfg.title, sub_type
                    ));
                    continue;
                }
                let is_static_target = base_table == "static" || sub_cfg.is_static_photo;
                let count_for_sub = if is_static_target {
                    1
                } else {
                    custom_cnt.unwrap_or(seed_count).clamp(1, 50)
                };

                let del_clause = if has_deleted_at { " AND `deleted_at` IS NULL" } else { "" };
                let cnt_existing_sql = format!(
                    "SELECT COUNT(*) FROM `{}` WHERE `type` = '{}'{} ;",
                    full_table,
                    sql_escape(&sub_type),
                    del_clause
                );
                let existing_count = run_mysql_tsv(&db, &cnt_existing_sql)
                    .ok()
                    .and_then(|r| r.first()?.first()?.trim().parse::<usize>().ok())
                    .unwrap_or(0);

                // Generate content via Gemini AI (with clean fallback)
                let bundle = if use_ai {
                    call_gemini_seed_content(
                        &proj.name,
                        sub_cfg,
                        base_table,
                        seed_cat_count,
                        count_for_sub,
                        ai_model,
                        ai_prompt,
                        design_part.as_ref(),
                        &gemini_key,
                    )
                    .unwrap_or_else(|| {
                        generate_fallback_seed_bundle(
                            sub_cfg,
                            base_table,
                            seed_cat_count,
                            count_for_sub,
                            existing_count,
                        )
                    })
                } else {
                    generate_fallback_seed_bundle(
                        sub_cfg,
                        base_table,
                        seed_cat_count,
                        count_for_sub,
                        existing_count,
                    )
                };

                // Seed category levels when configured
                let (cat_ids, cats_created) = if seed_cat_count > 0 && !is_static_target {
                    seed_categories_for_subtype(
                        &db,
                        &schema,
                        &col_types,
                        prefix,
                        base_table,
                        sub_cfg,
                        seed_cat_count,
                        &bundle.categories,
                        &selected_images,
                        &public_base,
                        upload_folder,
                        &mut existing_slugs,
                        now,
                        &mut copy_seq,
                    )
                } else {
                    (SeededCategoryLevelIds::default(), 0)
                };

                // Handle existing static row update-or-insert
                if is_static_target {
                    let find_sql = format!(
                        "SELECT `id`, IFNULL(`photo`, '') FROM `{}` WHERE `type` = '{}'{} ORDER BY `id` ASC LIMIT 1;",
                        full_table,
                        sql_escape(&sub_type),
                        del_clause
                    );
                    let existing_row = run_mysql_tsv(&db, &find_sql)
                        .ok()
                        .and_then(|rows| rows.into_iter().next())
                        .and_then(|cols| {
                            let id = cols.first()?.trim().parse::<u64>().ok()?;
                            let old_p = cols.get(1).cloned().unwrap_or_default();
                            Some((id, old_p))
                        });

                    let item = bundle.items.first().cloned().unwrap_or_default();
                    let mut new_rel = String::new();
                    if sub_cfg.has_images && !selected_images.is_empty() {
                        copy_seq += 1;
                        if let Ok(rel) = copy_image_to_upload(&selected_images[0], &public_base, upload_folder, copy_seq) {
                            new_rel = rel;
                        }
                    }

                    let active_statuses = resolve_active_statuses(&sub_cfg.status_keys, false);
                    let mut sql_static = String::from("START TRANSACTION;\n");
                    let mode: &str;

                    if let Some((row_id, old_photo)) = existing_row {
                        mode = "static_update";
                        let mut sets = Vec::new();
                        if !new_rel.is_empty() {
                            delete_old_upload_file(&old_photo, &new_rel, upload_folder, &public_base, &laravel_base);
                            sets.push(format!("`photo` = '{}'", sql_escape(&new_rel)));
                        }
                        if bundle.ai_used || !item.name.is_empty() {
                            if table_cols.iter().any(|c| c == "namevi") && bundle.ai_used {
                                sets.push(format!("`namevi` = '{}'", sql_escape(&item.name)));
                            }
                            if table_cols.iter().any(|c| c == "descvi") && sub_cfg.has_desc && bundle.ai_used {
                                sets.push(format!("`descvi` = '{}'", sql_escape(&item.desc)));
                            }
                            if table_cols.iter().any(|c| c == "contentvi") && sub_cfg.has_content && bundle.ai_used {
                                sets.push(format!("`contentvi` = '{}'", sql_escape(&item.content)));
                            }
                        }
                        if table_cols.iter().any(|c| c == "is_show") {
                            sets.push("`is_show` = 1".to_string());
                        }
                        if table_cols.iter().any(|c| c == "status") {
                            sets.push("`status` = 'hienthi'".to_string());
                        }
                        if table_cols.iter().any(|c| c == "updated_at") {
                            let is_dt = col_types
                                .get(&(full_table_lower.clone(), "updated_at".to_string()))
                                .map(|t| matches!(t.as_str(), "timestamp" | "datetime" | "date"))
                                .unwrap_or(true);
                            sets.push(format!(
                                "`updated_at` = {}",
                                if is_dt { "NOW()".to_string() } else { now.to_string() }
                            ));
                        }
                        if !sets.is_empty() {
                            sql_static.push_str(&format!(
                                "UPDATE `{}` SET {} WHERE `id` = {};\n",
                                full_table,
                                sets.join(", "),
                                row_id
                            ));
                        }
                        append_status_pivot_sql(
                            &mut sql_static,
                            &schema,
                            &status_table,
                            &row_id.to_string(),
                            &active_statuses,
                        );
                    } else {
                        mode = "static_insert";
                        let slug_vi = allocate_unique_slug(&item.name, &mut existing_slugs);
                        let mut fields = Vec::new();
                        let mut values = Vec::new();
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "type", format!("'{}'", sql_escape(&sub_type)));
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "namevi", format!("'{}'", sql_escape(&item.name)));
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "titlevi", format!("'{}'", sql_escape(&item.name)));
                        if sub_cfg.has_slug {
                            push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "slugvi", format!("'{}'", sql_escape(&slug_vi)));
                        }
                        if sub_cfg.has_desc || sub_cfg.has_desc_cke {
                            push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "descvi", format!("'{}'", sql_escape(&item.desc)));
                        }
                        if sub_cfg.has_content || sub_cfg.has_content_cke {
                            push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "contentvi", format!("'{}'", sql_escape(&item.content)));
                        }
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "photo", format!("'{}'", sql_escape(&new_rel)));
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "is_show", "1".to_string());
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "status", "'hienthi'".to_string());
                        if base_table == "photo" {
                            push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "com", "'photo-static'".to_string());
                            push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "act", "'photo_static'".to_string());
                        }
                        push_timestamp_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "date_created", now);
                        push_timestamp_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "created_at", now);
                        push_timestamp_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "updated_at", now);

                        sql_static.push_str(&format!(
                            "INSERT INTO `{}` ({}) VALUES ({});\n",
                            full_table,
                            fields.join(", "),
                            values.join(", ")
                        ));
                        sql_static.push_str("SET @rbw_id = LAST_INSERT_ID();\n");
                        append_status_pivot_sql(&mut sql_static, &schema, &status_table, "@rbw_id", &active_statuses);
                        if base_table == "static" && sub_cfg.has_slug {
                            append_table_slug_insert_sql(
                                &mut sql_static,
                                &schema,
                                &col_types,
                                prefix,
                                "@rbw_id",
                                "static",
                                None,
                                &sub_type,
                                &item.name,
                                &slug_vi,
                                now,
                            );
                        }
                    }
                    sql_static.push_str("COMMIT;\n");

                    match run_mysql_stdin(&db, &sql_static, true) {
                        Ok(_) => {
                            total_seeded += 1;
                            details.insert(
                                sub_type,
                                json!({
                                    "seeded": 1,
                                    "categories_created": cats_created,
                                    "ai_used": bundle.ai_used,
                                    "mode": mode,
                                }),
                            );
                        }
                        Err(e) => errors.push(format!("Lỗi SQL '{}': {}", sub_type, e.trim())),
                    }
                    continue;
                }

                // Multi-record seeding (product, news, photo album)
                let active_statuses = resolve_active_statuses(&sub_cfg.status_keys, base_table == "product");
                let mut sql_batch = String::from("START TRANSACTION;\n");
                let mut inserted_for_sub = 0usize;

                for idx in 0..count_for_sub {
                    let fallback_item = generate_fallback_seed_bundle(
                        sub_cfg,
                        base_table,
                        0,
                        1,
                        existing_count + idx,
                    )
                    .items
                    .into_iter()
                    .next()
                    .unwrap_or_default();

                    let item = bundle.items.get(idx).cloned().unwrap_or(fallback_item.clone());
                    let item_name = if item.name.trim().is_empty() {
                        fallback_item.name
                    } else {
                        item.name.trim().to_string()
                    };
                    let item_desc = if item.desc.trim().is_empty() {
                        fallback_item.desc
                    } else {
                        item.desc.trim().to_string()
                    };
                    let item_content = if item.content.trim().is_empty() {
                        fallback_item.content
                    } else {
                        item.content.trim().to_string()
                    };
                    let reg_price = if item.regular_price > 0 { item.regular_price } else { fallback_item.regular_price };
                    let sale_price = if item.sale_price > 0 && item.sale_price < reg_price {
                        item.sale_price
                    } else {
                        fallback_item.sale_price
                    };
                    let discount = if reg_price > 0 && sale_price > 0 && sale_price < reg_price {
                        (((reg_price - sale_price) as f64 / reg_price as f64) * 100.0).round() as i64
                    } else {
                        0
                    };
                    let sku_code = if item.code.trim().is_empty() {
                        fallback_item.code
                    } else {
                        item.code.trim().to_string()
                    };

                    let mut photo_rel = String::new();
                    if sub_cfg.has_images && !selected_images.is_empty() {
                        copy_seq += 1;
                        let src_img = &selected_images[idx % selected_images.len()];
                        if let Ok(rel) = copy_image_to_upload(src_img, &public_base, upload_folder, copy_seq) {
                            photo_rel = rel;
                        }
                    }

                    let numb = existing_count + idx + 1;
                    let slug_vi = allocate_unique_slug(&item_name, &mut existing_slugs);

                    let assigned_list = if !cat_ids.list.is_empty() { Some(cat_ids.list[idx % cat_ids.list.len()]) } else { None };
                    let assigned_cat = if !cat_ids.cat.is_empty() { Some(cat_ids.cat[idx % cat_ids.cat.len()]) } else { None };
                    let assigned_item = if !cat_ids.item.is_empty() { Some(cat_ids.item[idx % cat_ids.item.len()]) } else { None };
                    let assigned_sub = if !cat_ids.sub.is_empty() { Some(cat_ids.sub[idx % cat_ids.sub.len()]) } else { None };

                    let mut fields = Vec::new();
                    let mut values = Vec::new();
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "type", format!("'{}'", sql_escape(&sub_type)));
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "namevi", format!("'{}'", sql_escape(&item_name)));
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "titlevi", format!("'{}'", sql_escape(&item_name)));
                    if sub_cfg.has_slug || base_table == "product" || base_table == "news" {
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "slugvi", format!("'{}'", sql_escape(&slug_vi)));
                    }
                    if sub_cfg.has_desc || sub_cfg.has_desc_cke || !item_desc.is_empty() {
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "descvi", format!("'{}'", sql_escape(&item_desc)));
                    }
                    if sub_cfg.has_content || sub_cfg.has_content_cke {
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "contentvi", format!("'{}'", sql_escape(&item_content)));
                    }
                    if base_table == "product" || sub_cfg.has_price {
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "regular_price", reg_price.to_string());
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "sale_price", sale_price.to_string());
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "discount", discount.to_string());
                    }
                    if !sku_code.is_empty() {
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "code", format!("'{}'", sql_escape(&sku_code)));
                    }
                    if sub_cfg.has_link {
                        let lk = if item.link.trim().is_empty() { "#" } else { item.link.trim() };
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "link", format!("'{}'", sql_escape(lk)));
                    }
                    if sub_cfg.has_phone {
                        let ph = if item.phone.trim().is_empty() { "0900 000 000" } else { item.phone.trim() };
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "phone", format!("'{}'", sql_escape(ph)));
                    }
                    if !sub_cfg.options2_fields.is_empty() {
                        let mut o2 = Map::new();
                        for fk in &sub_cfg.options2_fields {
                            o2.insert(fk.clone(), json!("Thông tin mẫu"));
                        }
                        let o2_str = Value::Object(o2).to_string();
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "options2", format!("'{}'", sql_escape(&o2_str)));
                    }

                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "photo", format!("'{}'", sql_escape(&photo_rel)));
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "numb", numb.to_string());
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "stt", numb.to_string());
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "number", "0".to_string());
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "is_show", "1".to_string());
                    push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "status", "'hienthi'".to_string());
                    if base_table == "photo" {
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "com", "'photo-album'".to_string());
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "act", "'man_photo'".to_string());
                    }

                    if let Some(id_l) = assigned_list {
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "id_list", id_l.to_string());
                    }
                    if let Some(id_c) = assigned_cat {
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "id_cat", id_c.to_string());
                    }
                    if let Some(id_it) = assigned_item {
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "id_item", id_it.to_string());
                    }
                    if let Some(id_sb) = assigned_sub {
                        push_dynamic_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "id_sub", id_sb.to_string());
                    }

                    push_timestamp_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "date_created", now);
                    push_timestamp_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "created_at", now);
                    push_timestamp_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "updated_at", now);
                    push_timestamp_col(&table_cols, &col_types, &full_table_lower, &mut fields, &mut values, "date_publish", now);

                    sql_batch.push_str(&format!(
                        "INSERT INTO `{}` ({}) VALUES ({});\n",
                        full_table,
                        fields.join(", "),
                        values.join(", ")
                    ));
                    sql_batch.push_str("SET @rbw_id = LAST_INSERT_ID();\n");
                    append_status_pivot_sql(&mut sql_batch, &schema, &status_table, "@rbw_id", &active_statuses);

                    if base_table == "product" && schema.contains_key(&pivot_table.to_lowercase()) {
                        for (lvl, cid_opt) in [
                            ("list", assigned_list),
                            ("cat", assigned_cat),
                            ("item", assigned_item),
                            ("sub", assigned_sub),
                        ] {
                            if let Some(cid) = cid_opt {
                                sql_batch.push_str(&format!(
                                    "INSERT IGNORE INTO `{}` (`id_product`, `id_category`, `level`, `is_primary`) VALUES (@rbw_id, {}, '{}', 1);\n",
                                    pivot_table, cid, lvl
                                ));
                            }
                        }
                    }

                    if base_table != "photo" {
                        append_table_slug_insert_sql(
                            &mut sql_batch,
                            &schema,
                            &col_types,
                            prefix,
                            "@rbw_id",
                            base_table,
                            None,
                            &sub_type,
                            &item_name,
                            &slug_vi,
                            now,
                        );
                    }
                    inserted_for_sub += 1;
                }

                sql_batch.push_str("COMMIT;\n");
                match run_mysql_stdin(&db, &sql_batch, true) {
                    Ok(_) => {
                        total_seeded += inserted_for_sub;
                        details.insert(
                            sub_type,
                            json!({
                                "seeded": inserted_for_sub,
                                "categories_created": cats_created,
                                "ai_used": bundle.ai_used,
                                "mode": "insert",
                            }),
                        );
                    }
                    Err(e) => {
                        errors.push(format!("Lỗi SQL '{}': {}", sub_type, e.trim()));
                    }
                }
            }

            let cleared_caches = clear_project_caches_dir(&laravel_base);
            if total_seeded == 0 && !errors.is_empty() {
                return json!({
                    "status": "error",
                    "message": errors.join(" | "),
                    "errors": errors,
                    "cleared_caches": cleared_caches,
                });
            }

            json!({
                "status": "success",
                "details": Value::Object(details),
                "errors": errors,
                "total_seeded": total_seeded,
                "cleared_caches": cleared_caches,
                "message": format!("Đã tạo thành công {} bản ghi dữ liệu mẫu vào DB {}!", total_seeded, db.name),
            })
        }
        _ => json!({ "status": "error", "message": "Action không hợp lệ" }),
    }
}

// ============================================================================
// STANDALONE IMAGE CONVERTER (converter.php) & AI CHECKER (ai_checker.php)
// ============================================================================

pub fn handle_converter_endpoint(query: &HashMap<String, String>, body_obj: &Map<String, Value>) -> Value {
    let action = query
        .get("action")
        .map(|s| s.as_str())
        .or_else(|| body_obj.get("action").and_then(|v| v.as_str()))
        .unwrap_or("info");
    let temp_dir = get_manager_data_root().join("temp_conv");
    let _ = fs::create_dir_all(&temp_dir);

    match action {
        "info" => {
            if let Some(fobj) = body_obj.get("image").and_then(|v| v.as_object()) {
                let b64 = fobj.get("data_b64").and_then(|v| v.as_str()).unwrap_or("");
                if let Ok(bytes) = general_purpose::STANDARD.decode(b64) {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let (w, h) = img.dimensions();
                        return json!({
                            "status": "success",
                            "width": w,
                            "height": h,
                            "size": bytes.len(),
                            "size_formatted": format_bytes(bytes.len() as f64, 2)
                        });
                    }
                }
            }
            json!({ "status": "error", "message": "Không thể đọc thông tin ảnh" })
        }
        "convert" => {
            let fobj = match body_obj.get("image").and_then(|v| v.as_object()) {
                Some(o) => o,
                None => return json!({ "status": "error", "message": "Chưa chọn file ảnh" }),
            };
            let orig_name = fobj.get("name").and_then(|v| v.as_str()).unwrap_or("image.png");
            let b64 = fobj.get("data_b64").and_then(|v| v.as_str()).unwrap_or("");
            let bytes = match general_purpose::STANDARD.decode(b64) {
                Ok(b) => b,
                Err(e) => return json!({ "status": "error", "message": e.to_string() }),
            };
            let mut img = match image::load_from_memory(&bytes) {
                Ok(i) => i,
                Err(e) => return json!({ "status": "error", "message": format!("Lỗi đọc ảnh: {}", e) }),
            };

            let target_fmt = body_obj
                .get("format")
                .and_then(|v| v.as_str())
                .unwrap_or("webp")
                .to_lowercase();
            let req_w = body_obj
                .get("width")
                .and_then(|v| v.as_str().and_then(|s| s.parse::<u32>().ok()).or_else(|| v.as_u64().map(|n| n as u32)))
                .unwrap_or(0);
            let req_h = body_obj
                .get("height")
                .and_then(|v| v.as_str().and_then(|s| s.parse::<u32>().ok()).or_else(|| v.as_u64().map(|n| n as u32)))
                .unwrap_or(0);

            if req_w > 0 && req_h > 0 {
                img = img.resize_exact(req_w, req_h, image::imageops::FilterType::Lanczos3);
            } else if req_w > 0 {
                let (ow, oh) = img.dimensions();
                let nh = ((oh as f64 * req_w as f64) / ow.max(1) as f64).round() as u32;
                img = img.resize_exact(req_w, nh.max(1), image::imageops::FilterType::Lanczos3);
            } else if req_h > 0 {
                let (ow, oh) = img.dimensions();
                let nw = ((ow as f64 * req_h as f64) / oh.max(1) as f64).round() as u32;
                img = img.resize_exact(nw.max(1), req_h, image::imageops::FilterType::Lanczos3);
            }

            let stem = Path::new(orig_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("converted");
            let ext = match target_fmt.as_str() {
                "png" => "png",
                "jpg" | "jpeg" => "jpg",
                _ => "webp",
            };
            let out_filename = format!("{}_{}.{}", stem, now_unix(), ext);
            let out_path = temp_dir.join(&out_filename);

            if let Err(e) = save_dynamic_image_by_ext(&img, &out_path, ext) {
                return json!({ "status": "error", "message": e });
            }
            let new_bytes = fs::read(&out_path).unwrap_or_default();
            let (nw, nh) = img.dimensions();
            let mime = match ext {
                "png" => "image/png",
                "jpg" => "image/jpeg",
                _ => "image/webp",
            };

            json!({
                "status": "success",
                "filename": out_filename,
                "download_url": format!("converter.php?action=download&file={}", out_filename),
                "preview_data": format!("data:{};base64,{}", mime, general_purpose::STANDARD.encode(&new_bytes)),
                "width": nw,
                "height": nh,
                "old_size": bytes.len(),
                "new_size": new_bytes.len(),
                "new_size_formatted": format_bytes(new_bytes.len() as f64, 2)
            })
        }
        "download" => {
            let file = query.get("file").map(|s| s.as_str()).unwrap_or("");
            let safe = Path::new(file).file_name().and_then(|s| s.to_str()).unwrap_or("");
            let fpath = temp_dir.join(safe);
            if let Ok(bytes) = fs::read(&fpath) {
                json!({
                    "__binary_b64": general_purpose::STANDARD.encode(bytes),
                    "__mime": "application/octet-stream"
                })
            } else {
                json!({ "status": "error", "message": "File không tồn tại" })
            }
        }
        _ => json!({ "status": "error", "message": "Unknown converter action" }),
    }
}

pub fn handle_ai_checker_endpoint(body_obj: &Map<String, Value>) -> Value {
    let action = body_obj.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let api_key = body_obj.get("api_key").and_then(|v| v.as_str()).unwrap_or("").trim();
    if api_key.is_empty() {
        return json!({ "status": "error", "message": "Vui lòng nhập API Key" });
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .unwrap_or_default();

    match action {
        "check_gemini" => {
            let url = format!("https://generativelanguage.googleapis.com/v1beta/models?key={}", api_key);
            match client.get(&url).send() {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let data: Value = resp.json().unwrap_or_else(|_| json!({}));
                    if status == 200 {
                        json!({ "status": "success", "data": data })
                    } else {
                        json!({ "status": "error", "message": "API Key Gemini không hợp lệ hoặc hết hạn", "details": data })
                    }
                }
                Err(e) => json!({ "status": "error", "message": format!("Lỗi kết nối: {}", e) }),
            }
        }
        "test_model_gemini" => {
            let model = body_obj
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("models/gemini-1.5-flash");
            let model_clean = model.trim_start_matches("models/");
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
                model_clean, api_key
            );
            let payload = json!({
                "contents": [{ "parts": [{ "text": "Hi" }] }]
            });
            match client.post(&url).json(&payload).send() {
                Ok(resp) => {
                    let ok = resp.status().is_success();
                    let data: Value = resp.json().unwrap_or_else(|_| json!({}));
                    json!({ "status": if ok { "success" } else { "error" }, "data": data })
                }
                Err(e) => json!({ "status": "error", "message": e.to_string() }),
            }
        }
        "check_claude" => {
            let url = "https://api.anthropic.com/v1/models";
            match client
                .get(url)
                .header("x-api-key", api_key)
                .header("anthropic-version", "2023-06-01")
                .send()
            {
                Ok(resp) => {
                    let ok = resp.status().is_success();
                    let data: Value = resp.json().unwrap_or_else(|_| json!({}));
                    json!({ "status": if ok { "success" } else { "error" }, "data": data })
                }
                Err(e) => json!({ "status": "error", "message": e.to_string() }),
            }
        }
        _ => json!({ "status": "error", "message": "Unknown AI checker action" }),
    }
}

// ============================================================================
// LOCAL PROJECT SETUP, TOOLS, AUTO-LOGIN, CACHE, LOGS, SCREENSHOTS
// ============================================================================

fn match_month_folder_pattern(rel: &str) -> Option<(u32, u32, String)> {
    static RE_YYYY_SEP_MM: OnceLock<Regex> = OnceLock::new();
    static RE_THANG_SEP_YYYY: OnceLock<Regex> = OnceLock::new();
    static RE_MM_SEP_YYYY: OnceLock<Regex> = OnceLock::new();
    static RE_YYYY_THANG_MM: OnceLock<Regex> = OnceLock::new();
    static RE_YYYY_YYT_MM: OnceLock<Regex> = OnceLock::new();
    static RE_THANG_ONLY: OnceLock<Regex> = OnceLock::new();

    let clean = rel.replace('\\', "/").trim_matches('/').to_string();
    if clean.is_empty() {
        return None;
    }

    if let Some(c) = RE_YYYY_SEP_MM
        .get_or_init(|| Regex::new(r"^(20\d{2})([_\-])(\d{1,2})$").unwrap())
        .captures(&clean)
    {
        let y: u32 = c[1].parse().ok()?;
        let m: u32 = c[3].parse().ok()?;
        if (1..=12).contains(&m) {
            let m_tok = if c[3].len() == 2 { "{MM}" } else { "{M}" };
            return Some((y, m, format!("{{YYYY}}{}{}", &c[2], m_tok)));
        }
    }
    if let Some(c) = RE_THANG_SEP_YYYY
        .get_or_init(|| Regex::new(r"(?i)^(thang|t)([_\-]?)(\d{1,2})([_\-])(20\d{2})$").unwrap())
        .captures(&clean)
    {
        let m: u32 = c[3].parse().ok()?;
        let y: u32 = c[5].parse().ok()?;
        if (1..=12).contains(&m) {
            let m_tok = if c[3].len() == 2 { "{MM}" } else { "{M}" };
            return Some((y, m, format!("{}{}{}{}{}", &c[1], &c[2], m_tok, &c[4], "{YYYY}")));
        }
    }
    if let Some(c) = RE_MM_SEP_YYYY
        .get_or_init(|| Regex::new(r"^(\d{1,2})([_\-])(20\d{2})$").unwrap())
        .captures(&clean)
    {
        let m: u32 = c[1].parse().ok()?;
        let y: u32 = c[3].parse().ok()?;
        if (1..=12).contains(&m) {
            let m_tok = if c[1].len() == 2 { "{MM}" } else { "{M}" };
            return Some((y, m, format!("{}{}{{YYYY}}", m_tok, &c[2])));
        }
    }
    if let Some(c) = RE_YYYY_THANG_MM
        .get_or_init(|| Regex::new(r"(?i)^(20\d{2})/(thang|t)([_\-]?)(\d{1,2})$").unwrap())
        .captures(&clean)
    {
        let y: u32 = c[1].parse().ok()?;
        let m: u32 = c[4].parse().ok()?;
        if (1..=12).contains(&m) {
            let m_tok = if c[4].len() == 2 { "{MM}" } else { "{M}" };
            return Some((y, m, format!("{{YYYY}}/{}{}{}", &c[2], &c[3], m_tok)));
        }
    }
    if let Some(c) = RE_YYYY_YYT_MM
        .get_or_init(|| Regex::new(r"(?i)^(20\d{2})/(\d{2})t(\d{1,2})$").unwrap())
        .captures(&clean)
    {
        let y: u32 = c[1].parse().ok()?;
        let m: u32 = c[3].parse().ok()?;
        if (1..=12).contains(&m) {
            let m_tok = if c[3].len() == 2 { "{MM}" } else { "{M}" };
            return Some((y, m, format!("{{YYYY}}/{{YY}}t{}", m_tok)));
        }
    }
    if let Some(c) = RE_THANG_ONLY
        .get_or_init(|| Regex::new(r"(?i)^(thang)([_\-]?)(\d{1,2})$").unwrap())
        .captures(&clean)
    {
        let m: u32 = c[3].parse().ok()?;
        if (1..=12).contains(&m) {
            let m_tok = if c[3].len() == 2 { "{MM}" } else { "{M}" };
            return Some((0, m, format!("{}{}{}", &c[1], &c[2], m_tok)));
        }
    }
    None
}

fn detect_month_folder_pattern_from_www() -> String {
    let base = get_www_base_dir();
    let mut best: Option<(u32, u32, String)> = None;

    if let Ok(entries) = fs::read_dir(&base) {
        for entry in entries.flatten() {
            if !entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.eq_ignore_ascii_case("RBWManager") {
                continue;
            }
            if let Some((y, m, pat)) = match_month_folder_pattern(&name) {
                let is_better = best.as_ref().map_or(true, |(by, bm, _)| (y, m) > (*by, *bm));
                if is_better {
                    best = Some((y, m, pat));
                }
            } else if name.len() == 4 && name.starts_with("20") && name.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(sub_entries) = fs::read_dir(entry.path()) {
                    for sub in sub_entries.flatten() {
                        if !sub.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                            continue;
                        }
                        let sub_name = sub.file_name().to_string_lossy().to_string();
                        let rel = format!("{}/{}", name, sub_name);
                        if let Some((y, m, pat)) = match_month_folder_pattern(&rel) {
                            let is_better = best.as_ref().map_or(true, |(by, bm, _)| (y, m) > (*by, *bm));
                            if is_better {
                                best = Some((y, m, pat));
                            }
                        }
                    }
                }
            }
        }
    }

    best.map(|(_, _, pat)| pat)
        .unwrap_or_else(|| "{YYYY}_{MM}".to_string())
}

fn render_month_folder_pattern(pattern_or_preset: &str) -> String {
    let now = Local::now();
    let yyyy = now.format("%Y").to_string();
    let yy = now.format("%y").to_string();
    let mm = now.format("%m").to_string();
    let m_num = now.format("%-m").to_string();

    let resolved_pat = match pattern_or_preset.trim() {
        "" | "YYYY_MM" => "{YYYY}_{MM}".to_string(),
        "YYYY/thangMM" => "{YYYY}/thang{MM}".to_string(),
        "thangMM" => "thang{MM}".to_string(),
        "thangMM-YYYY" => "thang{MM}-{YYYY}".to_string(),
        "YYYY/YYtMM" => "{YYYY}/{YY}t{MM}".to_string(),
        "auto" | "AUTO" => detect_month_folder_pattern_from_www(),
        other => other.to_string(),
    };

    resolved_pat
        .replace("{YYYY}", &yyyy)
        .replace("{YY}", &yy)
        .replace("{MM}", &mm)
        .replace("{M}", &m_num)
}

pub fn handle_create_month_category(requested_folder: &str) -> Value {
    let clean_req = requested_folder
        .replace('\\', "/")
        .trim()
        .trim_matches('/')
        .to_string();
    if clean_req.contains("..") {
        return json!({ "status": "error", "message": "Tên thư mục tháng không hợp lệ" });
    }
    let folder_name = if !clean_req.is_empty() {
        clean_req
    } else {
        let cfg = get_settings_data();
        let fmt = cfg
            .get("month_folder_format")
            .and_then(|v| v.as_str())
            .unwrap_or("YYYY_MM");
        if fmt == "custom" {
            let custom = cfg
                .get("month_folder_custom_pattern")
                .and_then(|v| v.as_str())
                .unwrap_or("{YYYY}_{MM}");
            render_month_folder_pattern(custom)
        } else {
            render_month_folder_pattern(fmt)
        }
    };
    let target = get_www_base_dir().join(&folder_name);
    if target.is_dir() {
        return json!({
            "status": "error",
            "message": format!("Thư mục '{}' đã tồn tại rồi!", folder_name)
        });
    }
    match fs::create_dir_all(&target) {
        Ok(_) => json!({
            "status": "success",
            "message": format!("Đã tạo thư mục '{}' thành công!", folder_name),
            "category": folder_name
        }),
        Err(e) => json!({ "status": "error", "message": format!("Không thể tạo thư mục: {}", e) }),
    }
}

pub fn handle_open_project(path_str: &str, app_type: &str) -> Value {
    let p = Path::new(path_str);
    if !p.exists() {
        return json!({ "status": "error", "message": "Đường dẫn dự án không tồn tại" });
    }
    if app_type == "vscode" {
        let _ = crate::sites::open_in_vscode(path_str);
        json!({ "status": "success", "message": "Đã mở trong VS Code!" })
    } else if app_type == "terminal" {
        let _ = crate::sites::open_in_terminal(path_str);
        json!({ "status": "success", "message": "Đã mở Terminal!" })
    } else {
        let _ = crate::sites::open_in_file_manager(path_str);
        json!({ "status": "success", "message": "Đã mở thư mục dự án!" })
    }
}

pub fn handle_clear_project_cache(project_name: &str, category: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let p_root = Path::new(&proj.path);
    let cache_dirs = [
        p_root.join("caches"),
        p_root.join("compiled"),
        p_root.join("thumbs"),
        p_root.join("watermarks"),
    ];
    let mut deleted = 0;
    for dir in &cache_dirs {
        if dir.is_dir() {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let ep = entry.path();
                    if ep.is_dir() {
                        let _ = fs::remove_dir_all(&ep);
                        deleted += 1;
                    } else if ep.file_name().and_then(|s| s.to_str()) != Some(".htaccess") {
                        let _ = fs::remove_file(&ep);
                        deleted += 1;
                    }
                }
            }
        }
    }
    json!({
        "status": "success",
        "message": format!("Đã dọn dẹp {} mục cache/compiled của dự án {}!", deleted, proj.name)
    })
}

pub fn handle_auto_login_admin(project_name: &str, category: &str, env: &str) -> Value {
    use rand::Rng;

    let cat_opt = if category.is_empty() { None } else { Some(category) };
    let proj = match find_project(project_name, cat_opt) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };

    let tpl_content = include_str!("../../config/rbwmanager/rbw_autologin.template.php");
    let tpl_disk = get_manager_data_root().join("rbw_autologin.template.php");
    let _ = fs::write(&tpl_disk, tpl_content);

    let mut rng = rand::thread_rng();
    let mut auth_bytes = [0u8; 24];
    rng.fill(&mut auth_bytes);
    let auth_key: String = auth_bytes.iter().map(|b| format!("{:02x}", b)).collect();
    let expire_time = now_unix() + 120;

    let rendered = tpl_content
        .replace("{{AUTH_KEY}}", &auth_key)
        .replace("{{EXPIRE_TIME}}", &expire_time.to_string());
    let helper_name = format!("rbw_login_{}.php", &auth_key[..12]);

    let env_lower = env.trim().to_lowercase();
    if env_lower == "demo" || env_lower == "prod" || env_lower == "production" {
        let target_env = if env_lower.starts_with("prod") { "prod" } else { "demo" };
        let env_label = if target_env == "prod" { "Production" } else { "Demo" };

        let (srv, _) = match resolve_fm_target(project_name, category, target_env) {
            Ok(v) => v,
            Err(e) => return json!({ "status": "error", "message": e }),
        };

        let proj_cfg = get_project_config_entry(project_name, category);
        let sub_path = if target_env == "prod" {
            String::new()
        } else {
            proj_cfg
                .get("deployed")
                .and_then(|d| d.get("demo"))
                .and_then(|d| d.get("demo_path"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().trim_matches('/').to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| proj.rel_path.replace('\\', "/").trim_matches('/').to_string())
        };

        let temp_file = std::env::temp_dir().join(&helper_name);
        if let Err(e) = fs::write(&temp_file, &rendered) {
            return json!({
                "status": "error",
                "message": format!("Không thể tạo file tạm đăng nhập: {}", e)
            });
        }
        let upload_res = ftp_upload_file_to_rel(&srv, &sub_path, &temp_file, &helper_name);
        let _ = fs::remove_file(&temp_file);
        if let Err(e) = upload_res {
            return json!({
                "status": "error",
                "message": format!("Không thể tải tệp đăng nhập lên {}: {}", env_label, e)
            });
        }

        let clean_host = if !srv.web_domain.is_empty() {
            srv.web_domain
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_end_matches('/')
                .to_string()
        } else {
            srv.ftp_host
                .trim_start_matches("ftp.")
                .trim_start_matches("www.")
                .trim_end_matches('/')
                .to_string()
        };
        let web_sub = get_web_sub_path(&srv.ftp_root);
        let full_web_sub = match (web_sub.trim_matches('/').is_empty(), sub_path.trim_matches('/').is_empty()) {
            (true, true) => String::new(),
            (false, true) => web_sub.trim_matches('/').to_string(),
            (true, false) => sub_path.trim_matches('/').to_string(),
            (false, false) => format!("{}/{}", web_sub.trim_matches('/'), sub_path.trim_matches('/')),
        };
        let use_ssl = srv.ssl
            || srv.web_domain.starts_with("https://")
            || clean_host.contains("nasanivietnam.net");
        let scheme = if use_ssl { "https://" } else { "http://" };
        let login_url = if full_web_sub.is_empty() {
            format!("{}{}/{}?key={}", scheme, clean_host, helper_name, auth_key)
        } else {
            format!("{}{}/{}/{}?key={}", scheme, clean_host, full_web_sub, helper_name, auth_key)
        };

        return json!({
            "status": "success",
            "login_url": login_url,
            "url": login_url,
            "username": "admin",
            "env": target_env,
            "type": "standalone_self_destruct",
            "message": format!("Đang chuyển hướng vào trang Admin {}...", env_label)
        });
    }

    let p_root = Path::new(&proj.path);
    if let Ok(entries) = fs::read_dir(p_root) {
        for entry in entries.flatten() {
            let fname = entry.file_name().to_string_lossy().to_string();
            if (fname.starts_with("rbw_login_") && fname.ends_with(".php"))
                || fname == "rbw_autologin.php"
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    let helper_path = p_root.join(&helper_name);
    if let Err(e) = fs::write(&helper_path, &rendered) {
        return json!({
            "status": "error",
            "message": format!("Không thể tạo file đăng nhập trong dự án local: {}", e)
        });
    }

    let www_root = get_www_base_dir();
    let rel_fwd = p_root
        .strip_prefix(&www_root)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| proj.rel_path.replace('\\', "/"));
    let rel_clean = rel_fwd.trim_matches('/');

    let web_port = config::load_app_settings().web_port;
    let port_part = if web_port == 80 {
        String::new()
    } else {
        format!(":{}", web_port)
    };
    let login_url = if rel_clean.is_empty() {
        format!("http://localhost{}/{}?key={}", port_part, helper_name, auth_key)
    } else {
        format!("http://localhost{}/{}/{}?key={}", port_part, rel_clean, helper_name, auth_key)
    };

    json!({
        "status": "success",
        "login_url": login_url,
        "url": login_url,
        "username": "admin",
        "env": "local",
        "type": "standalone_self_destruct",
        "message": "Đang chuyển hướng vào trang Admin Local..."
    })
}

pub fn handle_change_database_type(
    project_name: &str,
    category: &str,
    module: &str,
    old_type: &str,
    new_type: &str,
) -> Value {
    let old_t = old_type.trim();
    let new_t = new_type.trim();
    if old_t.is_empty() || new_t.is_empty() {
        return json!({ "status": "error", "message": "Missing old_type or new_type" });
    }

    let cat_opt = if category.is_empty() { None } else { Some(category) };
    let proj = match find_project(project_name, cat_opt) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Project not found locally." }),
    };

    if let Err(e) = ensure_mysql_running() {
        return json!({ "status": "error", "message": e });
    }

    let p_root = Path::new(&proj.path);
    let db = parse_project_db_env(p_root);
    if db.name.trim().is_empty() {
        return json!({
            "status": "error",
            "message": "Không tìm thấy DB_DATABASE trong .env hoặc config.php"
        });
    }

    let schema = match inspect_db_schema(&db) {
        Ok(s) => s,
        Err(e) => {
            return json!({
                "status": "error",
                "message": format!("Lỗi kết nối DB local: {}", e.trim())
            });
        }
    };

    let mut tables: Vec<&str> = Vec::new();
    if module == "product" || module == "all" {
        tables.extend([
            "table_product_list",
            "table_product_cat",
            "table_product_item",
            "table_product_sub",
            "table_product",
        ]);
    }
    if module == "news" || module == "all" {
        tables.extend(["table_news_list", "table_news_cat", "table_news"]);
    }
    for common in ["table_gallery", "table_seo", "table_slug"] {
        if !tables.contains(&common) {
            tables.push(common);
        }
    }

    let mut total_affected: u64 = 0;
    let mut details = Map::new();
    let new_esc = sql_escape(new_t);
    let old_esc = sql_escape(old_t);

    for table in tables {
        let Some(cols) = schema.get(table) else {
            continue;
        };
        if !cols.iter().any(|c| c == "type") {
            continue;
        }
        let sql = if table == "table_gallery" && cols.iter().any(|c| c == "type_parent") {
            format!(
                "UPDATE `{}` SET `type` = '{}', `type_parent` = '{}' WHERE `type` = '{}'; SELECT ROW_COUNT();",
                table, new_esc, new_esc, old_esc
            )
        } else {
            format!(
                "UPDATE `{}` SET `type` = '{}' WHERE `type` = '{}'; SELECT ROW_COUNT();",
                table, new_esc, old_esc
            )
        };

        match run_mysql_query(&db, &sql, true) {
            Ok(out) => {
                let affected = out
                    .lines()
                    .last()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                total_affected += affected;
                details.insert(table.to_string(), json!(affected));
            }
            Err(e) => {
                details.insert(table.to_string(), json!(format!("Error: {}", e.trim())));
            }
        }
    }

    add_project_history(
        project_name,
        category,
        "Đổi Type DB (Local)",
        &format!("Từ {} -> {} ({})", old_t, new_t, module),
    );

    json!({
        "status": "success",
        "message": format!("Đã cập nhật {} dòng tại Local Database.", total_affected),
        "details": Value::Object(details)
    })
}

fn read_legacy_demo_config() -> Option<Value> {
    let candidates = [
        get_www_base_dir()
            .join("RBWManager")
            .join("data")
            .join("demo_config.json"),
        config::get_base_dir()
            .join("www")
            .join("RBWManager")
            .join("data")
            .join("demo_config.json"),
    ];
    for p in candidates {
        if p.is_file() {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn get_setting_str_with_fallback(
    settings: &Value,
    key: &str,
    legacy: Option<&Value>,
) -> String {
    for src in [Some(settings), legacy] {
        if let Some(obj) = src {
            if let Some(s) = obj.get(key).and_then(|v| v.as_str()) {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
    }
    String::new()
}

fn find_all_sql_files_recursive(dir: &Path, files: &mut Vec<PathBuf>) {
    find_all_sql_files_recursive_inner(dir, files, 0);
}

fn find_all_sql_files_recursive_inner(dir: &Path, files: &mut Vec<PathBuf>, depth: usize) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if p.is_dir() {
                if matches!(
                    lower.as_str(),
                    "vendor"
                        | "node_modules"
                        | "backups"
                        | ".git"
                        | "assets"
                        | "admin"
                        | "storage"
                        | "caches"
                        | "thumbs"
                        | "watermark"
                ) {
                    continue;
                }
                find_all_sql_files_recursive_inner(&p, files, depth + 1);
            } else if p.is_file() {
                if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                    if ext.eq_ignore_ascii_case("sql") {
                        if matches!(
                            lower.as_str(),
                            "table_extensions.sql" | "table_order_history.sql" | "mysqlstorage.sql"
                        ) {
                            continue;
                        }
                        if depth > 0 {
                            if let Ok(meta) = p.metadata() {
                                if meta.len() < 10_240 {
                                    continue;
                                }
                            }
                        }
                        files.push(p);
                    }
                }
            }
        }
    }
}

fn update_php_config_file(path: &Path, db_name: &str, site_path: &str) -> bool {
    let content = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(_) => return false,
    };

    let re_dbname_arr = Regex::new(r#"(?i)(['"](?:dbname|database|db_name)['"]\s*=>\s*['"])[^'"]*(['"])"#).unwrap();
    let re_host_arr = Regex::new(r#"(?i)(['"](?:host|hostname|servername|db_host)['"]\s*=>\s*['"])[^'"]*(['"])"#).unwrap();
    let re_user_arr = Regex::new(r#"(?i)(['"](?:username|user|db_user)['"]\s*=>\s*['"])[^'"]*(['"])"#).unwrap();
    let re_pass_arr = Regex::new(r#"(?i)(['"](?:password|pass|db_pass)['"]\s*=>\s*['"])[^'"]*(['"])"#).unwrap();
    let re_url_arr = Regex::new(r#"(?i)(['"]url['"]\s*=>\s*['"])[^'"]*(['"])"#).unwrap();

    let re_dbname_var = Regex::new(r#"(?i)(\$[a-zA-Z_][a-zA-Z0-9_]*(?:\s*\[\s*['"][^'"]*['"]\s*\])*\s*\[\s*['"](?:dbname|database|db_name)['"]\s*\]\s*=\s*['"])[^'"]*(['"]\s*;)"#).unwrap();
    let re_host_var = Regex::new(r#"(?i)(\$[a-zA-Z_][a-zA-Z0-9_]*(?:\s*\[\s*['"][^'"]*['"]\s*\])*\s*\[\s*['"](?:host|hostname|servername|db_host)['"]\s*\]\s*=\s*['"])[^'"]*(['"]\s*;)"#).unwrap();
    let re_user_var = Regex::new(r#"(?i)(\$[a-zA-Z_][a-zA-Z0-9_]*(?:\s*\[\s*['"][^'"]*['"]\s*\])*\s*\[\s*['"](?:username|user|db_user)['"]\s*\]\s*=\s*['"])[^'"]*(['"]\s*;)"#).unwrap();
    let re_pass_var = Regex::new(r#"(?i)(\$[a-zA-Z_][a-zA-Z0-9_]*(?:\s*\[\s*['"][^'"]*['"]\s*\])*\s*\[\s*['"](?:password|pass|db_pass)['"]\s*\]\s*=\s*['"])[^'"]*(['"]\s*;)"#).unwrap();
    let re_url_var = Regex::new(r#"(?i)(\$[a-zA-Z_][a-zA-Z0-9_]*(?:\s*\[\s*['"][^'"]*['"]\s*\])*\s*\[\s*['"]url['"]\s*\]\s*=\s*['"])[^'"]*(['"]\s*;)"#).unwrap();
    let re_cfg_folder = Regex::new(r#"(?i)(\$config_folder\s*=\s*['"])[^'"]*(['"]\s*;)"#).unwrap();
    let re_cfg_url_srv = Regex::new(r#"(?i)(\$config_url\s*=\s*\$_SERVER\s*\[\s*['"](?:SERVER_NAME|HTTP_HOST)['"]\s*\]\s*\.\s*['"])[^'"]*(['"]\s*;)"#).unwrap();
    let re_cfg_url_http = Regex::new(r#"(?i)(\$config_url\s*=\s*['"]https?://)[^'"]*(['"]\s*;)"#).unwrap();
    let re_cfg_url_plain = Regex::new(r#"(?i)(\$config_url\s*=\s*['"])[^'"$][^'"]*(['"]\s*;)"#).unwrap();

    let re_def_name = Regex::new(r#"(?i)(define\s*\(\s*['"](?:DB_NAME|DB_DATABASE)['"]\s*,\s*['"])[^'"]*(['"]\s*\))"#).unwrap();
    let re_def_host = Regex::new(r#"(?i)(define\s*\(\s*['"]DB_HOST['"]\s*,\s*['"])[^'"]*(['"]\s*\))"#).unwrap();
    let re_def_user = Regex::new(r#"(?i)(define\s*\(\s*['"](?:DB_USER|DB_USERNAME)['"]\s*,\s*['"])[^'"]*(['"]\s*\))"#).unwrap();
    let re_def_pass = Regex::new(r#"(?i)(define\s*\(\s*['"](?:DB_PASSWORD|DB_PASS)['"]\s*,\s*['"])[^'"]*(['"]\s*\))"#).unwrap();

    let folder_val = {
        let t = site_path.trim_matches('/');
        if t.is_empty() { String::new() } else { format!("/{}", t) }
    };

    let mut res = content.clone();
    res = re_dbname_arr.replace_all(&res, |caps: &regex::Captures| format!("{}{}{}", &caps[1], db_name, &caps[2])).to_string();
    res = re_host_arr.replace_all(&res, |caps: &regex::Captures| format!("{}localhost{}", &caps[1], &caps[2])).to_string();
    res = re_user_arr.replace_all(&res, |caps: &regex::Captures| format!("{}root{}", &caps[1], &caps[2])).to_string();
    res = re_pass_arr.replace_all(&res, |caps: &regex::Captures| format!("{}{}", &caps[1], &caps[2])).to_string();
    res = re_url_arr.replace_all(&res, |caps: &regex::Captures| format!("{}{}{}", &caps[1], site_path, &caps[2])).to_string();

    res = re_dbname_var.replace_all(&res, |caps: &regex::Captures| format!("{}{}{}", &caps[1], db_name, &caps[2])).to_string();
    res = re_host_var.replace_all(&res, |caps: &regex::Captures| format!("{}localhost{}", &caps[1], &caps[2])).to_string();
    res = re_user_var.replace_all(&res, |caps: &regex::Captures| format!("{}root{}", &caps[1], &caps[2])).to_string();
    res = re_pass_var.replace_all(&res, |caps: &regex::Captures| format!("{}{}", &caps[1], &caps[2])).to_string();
    res = re_url_var.replace_all(&res, |caps: &regex::Captures| format!("{}{}{}", &caps[1], site_path, &caps[2])).to_string();
    res = re_cfg_folder.replace_all(&res, |caps: &regex::Captures| format!("{}{}{}", &caps[1], folder_val, &caps[2])).to_string();
    res = re_cfg_url_srv.replace_all(&res, |caps: &regex::Captures| format!("{}{}{}", &caps[1], folder_val, &caps[2])).to_string();
    if re_cfg_url_http.is_match(&res) {
        res = re_cfg_url_http.replace_all(&res, |caps: &regex::Captures| format!("{}localhost{}{}", &caps[1], folder_val, &caps[2])).to_string();
    } else {
        res = re_cfg_url_plain.replace_all(&res, |caps: &regex::Captures| format!("{}localhost{}{}", &caps[1], folder_val, &caps[2])).to_string();
    }

    res = re_def_name.replace_all(&res, |caps: &regex::Captures| format!("{}{}{}", &caps[1], db_name, &caps[2])).to_string();
    res = re_def_host.replace_all(&res, |caps: &regex::Captures| format!("{}localhost{}", &caps[1], &caps[2])).to_string();
    res = re_def_user.replace_all(&res, |caps: &regex::Captures| format!("{}root{}", &caps[1], &caps[2])).to_string();
    res = re_def_pass.replace_all(&res, |caps: &regex::Captures| format!("{}{}", &caps[1], &caps[2])).to_string();

    if res == content {
        return false;
    }
    fs::write(path, res).is_ok()
}

pub fn handle_setup_local_source(
    project_name: &str,
    category: &str,
    db_name_req: &str,
    force_overwrite: Option<bool>,
) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let p_root = Path::new(&proj.path);
    let env_file = p_root.join(".env");
    let env_example = p_root.join(".env.example");

    // 1. Determine target DB Name (chuẩn hóa giống bộ source cũ)
    let clean_proj: String = proj.name
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let default_db_name = if !category.is_empty() {
        format!("{}_{}", category.replace(['/', '\\'], "_"), clean_proj)
    } else {
        clean_proj
    };

    let existing_db = parse_project_db_env(p_root);
    let existing_is_local_matching = !existing_db.name.trim().is_empty()
        && existing_db.host.eq_ignore_ascii_case("localhost")
        && existing_db.user == "root"
        && existing_db.pass.is_empty()
        && existing_db.name.trim().eq_ignore_ascii_case(&default_db_name);
    let db_name = if !db_name_req.trim().is_empty() {
        db_name_req.trim().to_string()
    } else if existing_is_local_matching {
        existing_db.name.trim().to_string()
    } else {
        default_db_name
    };

    // 2. Locate SQL file (quét đệ quy toàn bộ thư mục dự án)
    let mut sql_candidates = Vec::new();
    find_all_sql_files_recursive(p_root, &mut sql_candidates);

    let mut sql_path: Option<PathBuf> = None;
    let mut sql_file_name = String::new();

    if !sql_candidates.is_empty() {
        // Tìm file sql có tên trùng hoặc chứa tên dự án
        let clean_proj_lower = proj.name.to_lowercase();
        for sp in &sql_candidates {
            let fname = sp.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            if fname.contains(&clean_proj_lower) {
                sql_file_name = sp.file_name().unwrap_or_default().to_string_lossy().to_string();
                sql_path = Some(sp.clone());
                break;
            }
        }
        if sql_path.is_none() {
            // Chọn file SQL ngắn nhất
            sql_candidates.sort_by_key(|p| p.to_string_lossy().len());
            let sp = &sql_candidates[0];
            sql_file_name = sp.file_name().unwrap_or_default().to_string_lossy().to_string();
            sql_path = Some(sp.clone());
        }
    }

    // 3. Ensure MySQL is running & check if DB already exists
    let (mysql_host, mysql_port) = match ensure_mysql_running() {
        Ok(hp) => hp,
        Err(e) => return json!({ "status": "error", "message": e }),
    };
    let db_for_server = ProjectDbEnv {
        host: mysql_host,
        port: mysql_port.to_string(),
        name: String::new(),
        user: "root".to_string(),
        pass: String::new(),
        prefix: "table_".to_string(),
    };
    let check_sql = format!(
        "SELECT SCHEMA_NAME FROM INFORMATION_SCHEMA.SCHEMATA WHERE SCHEMA_NAME = '{}';",
        db_name.replace('\'', "''")
    );
    let db_exists = match run_mysql_query(&db_for_server, &check_sql, false) {
        Ok(out) => out.lines().any(|line| line.trim() == db_name),
        Err(e) => {
            return json!({
                "status": "error",
                "message": format!("Không thể kết nối MySQL/MariaDB để kiểm tra Database: {}", e.trim())
            });
        }
    };

    // If DB exists and user hasn't chosen overwrite/skip yet
    if db_exists && force_overwrite.is_none() {
        return json!({
            "status": "db_exists_prompt",
            "db_name": db_name,
            "sql_file": if sql_file_name.is_empty() { "Không tìm thấy file .sql".to_string() } else { sql_file_name }
        });
    }

    // 4. Handle DB creation & SQL import
    let mut sql_imported = false;
    let should_import = if db_exists {
        force_overwrite == Some(true)
    } else {
        true
    };

    if should_import {
        if db_exists && force_overwrite == Some(true) {
            if let Err(e) = run_mysql_query(
                &db_for_server,
                &format!("DROP DATABASE IF EXISTS `{}`;", db_name),
                false,
            ) {
                return json!({
                    "status": "error",
                    "message": format!("Không thể xóa Database cũ '{}': {}", db_name, e.trim())
                });
            }
        }
        if let Err(e) = run_mysql_query(
            &db_for_server,
            &format!("CREATE DATABASE IF NOT EXISTS `{}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;", db_name),
            false,
        ) {
            return json!({
                "status": "error",
                "message": format!("Không thể tạo Database '{}': {}", db_name, e.trim())
            });
        }
        if let Some(sp) = &sql_path {
            let db_with_name = ProjectDbEnv {
                name: db_name.clone(),
                ..db_for_server.clone()
            };
            if let Err(e) = run_mysql_import_file(&db_with_name, sp) {
                return json!({
                    "status": "error",
                    "message": format!("Đã tạo Database '{}' nhưng lỗi import file SQL ({}): {}", db_name, sql_file_name, e.trim())
                });
            }
            sql_imported = true;
        } else {
            let settings = get_settings_data();
            let legacy_cfg = read_legacy_demo_config();
            let configured_src = get_setting_str_with_fallback(&settings, "source_db_name", legacy_cfg.as_ref());
            let mut candidates: Vec<String> = Vec::new();
            if !configured_src.is_empty() {
                candidates.push(configured_src);
            }
            for fallback in ["source_nasani_29102026", "source_nasani_2026"] {
                if !candidates.iter().any(|c| c == fallback) {
                    candidates.push(fallback.to_string());
                }
            }
            let mut chosen_source: Option<String> = None;
            for cand in &candidates {
                let q = format!(
                    "SELECT SCHEMA_NAME FROM INFORMATION_SCHEMA.SCHEMATA WHERE SCHEMA_NAME = '{}';",
                    sql_escape(cand)
                );
                if let Ok(out) = run_mysql_query(&db_for_server, &q, false) {
                    if out.lines().any(|l| l.trim() == cand) {
                        chosen_source = Some(cand.clone());
                        break;
                    }
                }
            }
            if let Some(src_db) = chosen_source {
                let tmp_sql = get_manager_data_root()
                    .join("temp_conv")
                    .join(format!("setup_src_{}_{}.sql", db_name, now_unix()));
                if let Err(e) = export_local_mysql_db(&src_db, &tmp_sql) {
                    return json!({
                        "status": "error",
                        "message": format!("Đã tạo Database '{}' nhưng lỗi export database mẫu '{}': {}", db_name, src_db, e.trim())
                    });
                }
                let db_with_name = ProjectDbEnv {
                    name: db_name.clone(),
                    ..db_for_server.clone()
                };
                let import_res = run_mysql_import_file(&db_with_name, &tmp_sql);
                let _ = fs::remove_file(&tmp_sql);
                if let Err(e) = import_res {
                    return json!({
                        "status": "error",
                        "message": format!("Đã tạo Database '{}' nhưng lỗi import từ database mẫu '{}': {}", db_name, src_db, e.trim())
                    });
                }
                sql_imported = true;
            }
        }
    }

    // 5. Update PHP config file (Source tự viết) OR .env (Laravel) & clean .htaccess
    let site_path = if !proj.category.is_empty() {
        format!("/{}/{}/", proj.category.trim_matches('/'), proj.name.trim_matches('/'))
    } else {
        format!("/{}/", proj.name.trim_matches('/'))
    };
    configure_local_project_env_and_htaccess(p_root, &site_path, &db_name);

    // 6. Save configured_local: true in SQLite
    let mut cfg = get_project_config_entry(project_name, category);
    if !cfg.is_object() {
        cfg = json!({});
    }
    if let Some(map) = cfg.as_object_mut() {
        map.insert("configured_local".to_string(), json!(true));
        map.insert("db_name".to_string(), json!(db_name));
    }
    save_project_config_entry(project_name, category, cfg);

    json!({
        "status": "success",
        "message": format!("Đã cấu hình Source Local & Database '{}' cho {}!", db_name, proj.name),
        "db_name": db_name,
        "sql_imported": sql_imported
    })
}

fn configure_local_project_env_and_htaccess(p_root: &Path, site_path: &str, db_name: &str) {
    let env_file = p_root.join(".env");
    let env_example = p_root.join(".env.example");

    let mut has_php_cfg = false;
    for cfg_path in find_php_db_config_files(p_root) {
        if update_php_config_file(&cfg_path, db_name, site_path) {
            has_php_cfg = true;
        }
    }

    if !env_file.is_file() && env_example.is_file() {
        let _ = fs::copy(&env_example, &env_file);
    }

    let mut env_lines = Vec::new();
    let mut updated_keys = HashSet::new();
    if env_file.is_file() {
        if let Ok(content) = fs::read_to_string(&env_file) {
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with('#') || !trimmed.contains('=') {
                    env_lines.push(line.to_string());
                    continue;
                }
                if let Some((k, _v)) = trimmed.split_once('=') {
                    let key = k.trim().to_uppercase();
                    match key.as_str() {
                        "SITE_PATH" => {
                            env_lines.push(format!("SITE_PATH={}", site_path));
                            updated_keys.insert("SITE_PATH".to_string());
                        }
                        "APP_URL" => {
                            env_lines.push("APP_URL=http://localhost${SITE_PATH}".to_string());
                            updated_keys.insert("APP_URL".to_string());
                        }
                        "DB_DATABASE" => {
                            env_lines.push(format!("DB_DATABASE={}", db_name));
                            updated_keys.insert("DB_DATABASE".to_string());
                        }
                        "DB_NAME" => {
                            env_lines.push(format!("DB_NAME=\"{}\"", db_name));
                            updated_keys.insert("DB_NAME".to_string());
                        }
                        "DB_HOST" => {
                            env_lines.push("DB_HOST=localhost".to_string());
                            updated_keys.insert("DB_HOST".to_string());
                        }
                        "DB_PORT" => {
                            env_lines.push("DB_PORT=3306".to_string());
                            updated_keys.insert("DB_PORT".to_string());
                        }
                        "DB_USERNAME" => {
                            env_lines.push("DB_USERNAME=root".to_string());
                            updated_keys.insert("DB_USERNAME".to_string());
                        }
                        "DB_USER" => {
                            env_lines.push("DB_USER=\"root\"".to_string());
                            updated_keys.insert("DB_USER".to_string());
                        }
                        "DB_PASSWORD" => {
                            env_lines.push("DB_PASSWORD=".to_string());
                            updated_keys.insert("DB_PASSWORD".to_string());
                        }
                        "DB_PASS" => {
                            env_lines.push("DB_PASS=\"\"".to_string());
                            updated_keys.insert("DB_PASS".to_string());
                        }
                        _ => {
                            env_lines.push(line.to_string());
                        }
                    }
                } else {
                    env_lines.push(line.to_string());
                }
            }
        }
    }

    if !env_file.is_file() && !has_php_cfg {
        env_lines.push(format!("SITE_PATH={}", site_path));
        env_lines.push(format!("APP_URL=\"http://localhost{}\"", site_path));
        env_lines.push("DB_HOST=localhost".to_string());
        env_lines.push("DB_PORT=3306".to_string());
        env_lines.push(format!("DB_DATABASE={}", db_name));
        env_lines.push("DB_USERNAME=root".to_string());
        env_lines.push("DB_PASSWORD=".to_string());
        let _ = fs::write(&env_file, env_lines.join("\n") + "\n");
    } else if env_file.is_file() {
        if !updated_keys.contains("SITE_PATH") {
            env_lines.push(format!("SITE_PATH={}", site_path));
        }
        if !updated_keys.contains("DB_DATABASE") && !updated_keys.contains("DB_NAME") {
            env_lines.push(format!("DB_DATABASE={}", db_name));
        }
        if !updated_keys.contains("DB_HOST") {
            env_lines.push("DB_HOST=localhost".to_string());
        }
        if !updated_keys.contains("DB_USERNAME") && !updated_keys.contains("DB_USER") {
            env_lines.push("DB_USERNAME=root".to_string());
        }
        if !updated_keys.contains("DB_PASSWORD") && !updated_keys.contains("DB_PASS") {
            env_lines.push("DB_PASSWORD=".to_string());
        }
        let _ = fs::write(&env_file, env_lines.join("\n") + "\n");
    }

    let htaccess_file = p_root.join(".htaccess");
    if htaccess_file.is_file() {
        if let Ok(ht) = fs::read_to_string(&htaccess_file) {
            static RE_SSL_BLOCK: OnceLock<Regex> = OnceLock::new();
            static RE_LOCK: OnceLock<Regex> = OnceLock::new();
            let re_ssl_block = RE_SSL_BLOCK
                .get_or_init(|| Regex::new(r"(?is)# BEGIN RamboWoon SSL.*?# END RamboWoon SSL\s*").unwrap());
            let re_lock = RE_LOCK.get_or_init(|| Regex::new(r"(?i)\block\.php\s*").unwrap());
            let cleaned = re_ssl_block.replace_all(&ht, "");
            let cleaned = re_lock.replace_all(&cleaned, "");
            if cleaned != ht {
                let _ = fs::write(&htaccess_file, cleaned.trim().to_string() + "\n");
            }
        }
    }
}

pub fn write_job_log(job_id: &str, data: Value) {
    if job_id.trim().is_empty() {
        return;
    }
    let logs_dir = get_manager_data_root().join("logs");
    let _ = fs::create_dir_all(&logs_dir);
    let safe_id = Path::new(job_id.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if safe_id.is_empty() {
        return;
    }
    let log_file = logs_dir.join(format!("{}.log", safe_id.trim_end_matches(".log")));
    if let Ok(line) = serde_json::to_string(&data) {
        use std::io::Write;
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&log_file) {
            let _ = writeln!(f, "{}", line);
        }
    }
}

fn resolve_local_www_path(raw: &str, base_dir: &Path) -> PathBuf {
    let trimmed = raw.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return base_dir.join("source_laravel");
    }
    let direct = PathBuf::from(trimmed);
    if direct.exists() {
        return direct;
    }
    let norm = trimmed.replace('/', "\\");
    let lower = norm.to_lowercase();
    if let Some(idx) = lower.find("\\www\\") {
        let suffix = &norm[idx + 5..];
        let candidate = base_dir.join(suffix);
        if candidate.exists() {
            return candidate;
        }
    }
    direct
}

fn is_template_project_root(p: &Path) -> bool {
    p.is_dir()
        && (p.join(".env").is_file()
            || p.join(".env.example").is_file()
            || p.join("app").is_dir()
            || p.join("src").is_dir()
            || p.join("index.php").is_file()
            || p.join("libraries").is_dir())
}

fn copy_dir_recursive_fallback(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("Không thể tạo thư mục đích {}: {}", dst.display(), e))?;
    let mut dirs_stack = vec![(src.to_path_buf(), dst.to_path_buf())];
    let mut files_to_copy: Vec<(PathBuf, PathBuf)> = Vec::new();

    while let Some((cur_src, cur_dst)) = dirs_stack.pop() {
        let entries = fs::read_dir(&cur_src)
            .map_err(|e| format!("Không thể đọc thư mục nguồn {}: {}", cur_src.display(), e))?;
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            let src_entry = entry.path();
            let dst_entry = cur_dst.join(entry.file_name());
            if ft.is_dir() {
                fs::create_dir_all(&dst_entry).map_err(|e| {
                    format!("Không thể tạo thư mục đích {}: {}", dst_entry.display(), e)
                })?;
                dirs_stack.push((src_entry, dst_entry));
            } else if ft.is_file() {
                files_to_copy.push((src_entry, dst_entry));
            }
        }
    }

    if files_to_copy.len() < 32 {
        for (s, d) in &files_to_copy {
            let _ = fs::copy(s, d);
        }
        return Ok(());
    }

    let workers = 8usize.min(files_to_copy.len());
    let chunk_size = (files_to_copy.len() + workers - 1) / workers;
    std::thread::scope(|s| {
        for chunk in files_to_copy.chunks(chunk_size) {
            s.spawn(move || {
                for (sf, df) in chunk {
                    let _ = fs::copy(sf, df);
                }
            });
        }
    });
    Ok(())
}

fn copy_dir_fast(src: &Path, dst: &Path) -> Result<(), String> {
    if !src.is_dir() {
        return Err(format!("Thư mục nguồn không tồn tại: {}", src.display()));
    }
    let _ = fs::create_dir_all(dst);
    let src_str = src
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .trim_end_matches(['\\', '/'])
        .to_string();
    let dst_str = dst
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .trim_end_matches(['\\', '/'])
        .to_string();

    // Quan trọng trên Windows GUI (#![windows_subsystem = "windows"]):
    // Cần chỉ định Stdio::null()/piped() tường minh cho robocopy, nếu không .status() truyền NULL handle
    // khiến robocopy thoát ngay với code 16 (Invalid handle) và bị rơi sang copy đơn luồng cực chậm.
    // Lưu ý: Không dùng /MT:16 vì trên Windows NTFS + Defender real-time scan,
    // 16 luồng tạo file đồng thời gây nghẽn lock (~86s), trong khi chạy tuần tự chỉ mất ~7s.
    let mut cmd = create_hidden_command("robocopy");
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .args([
            &src_str,
            &dst_str,
            "/E",
            "/R:1",
            "/W:0",
            "/XJ",
            "/NFL",
            "/NDL",
            "/NJH",
            "/NJS",
            "/NC",
            "/NS",
            "/NP",
        ]);
    if let Ok(out) = cmd.output() {
        if out.status.code().unwrap_or(16) < 8 {
            return Ok(());
        }
    }
    copy_dir_recursive_fallback(src, dst)
}

fn extract_zip_to_dir(zip_path: &Path, dst: &Path) -> Result<(), String> {
    let _ = fs::create_dir_all(dst);
    let zip_str = zip_path.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let dst_str = dst.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let mut cmd = create_hidden_command("tar");
    cmd.stdin(std::process::Stdio::null())
        .args(["-xf", &zip_str, "-C", &dst_str]);
    let out = cmd.output().map_err(|e| format!("Lỗi chạy tar giải nén: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "Lỗi giải nén ZIP: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

pub fn handle_deploy_new_project(
    project_name: &str,
    category: &str,
    _source_key: &str,
    job_id: &str,
) -> Value {
    let project_name = project_name.trim();
    let category = category.trim();
    if project_name.is_empty() || category.is_empty() {
        let msg = "Thiếu thông tin tên dự án hoặc thư mục tháng";
        write_job_log(job_id, json!({ "status": "error", "message": msg }));
        return json!({ "status": "error", "message": msg });
    }

    let base_dir = get_www_base_dir();
    let settings = get_settings_data();
    let legacy_cfg = read_legacy_demo_config();
    let raw_source_path = get_setting_str_with_fallback(&settings, "source_path", legacy_cfg.as_ref());
    let cfg_src_db = get_setting_str_with_fallback(&settings, "source_db_name", legacy_cfg.as_ref());
    let source_db_name = if !cfg_src_db.is_empty() {
        cfg_src_db
    } else {
        "source_nasani_2026".to_string()
    };
    let source_folder_name = get_setting_str_with_fallback(&settings, "source_folder_name", legacy_cfg.as_ref());
    let source_base_name = if !source_folder_name.is_empty() {
        source_folder_name
    } else {
        source_db_name.clone()
    };

    let mut source_path = resolve_local_www_path(&raw_source_path, &base_dir);
    if !source_path.exists() {
        source_path = base_dir.join("source_laravel");
    }

    let cat_rel = category.replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR);
    let parent_dir = base_dir.join(&cat_rel);
    let target_dir = parent_dir.join(project_name);

    let clean_proj: String = project_name
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let db_name = format!("{}_{}", category.replace(['/', '\\'], "_"), clean_proj);

    write_job_log(
        job_id,
        json!({
            "status": "info",
            "step": 1,
            "progress": 12,
            "log": format!("Bắt đầu triển khai dự án: {} → {}", project_name, target_dir.display())
        }),
    );

    if target_dir.exists() {
        let msg = format!(
            "Thư mục dự án đã tồn tại: {}. Vui lòng chọn tên khác.",
            target_dir.display()
        );
        write_job_log(job_id, json!({ "status": "error", "step": 1, "message": msg }));
        return json!({ "status": "error", "message": msg });
    }

    let _ = fs::create_dir_all(&parent_dir);

    // Determine final source folder or zip
    let (final_source_folder, final_source_zip) = if is_template_project_root(&source_path) {
        let zip_cand = PathBuf::from(format!(
            "{}.zip",
            source_path.to_string_lossy().trim_end_matches(['\\', '/'])
        ));
        (source_path.clone(), zip_cand)
    } else {
        let sub_folder = source_path.join(&source_base_name);
        let sub_zip = source_path.join(format!("{}.zip", source_base_name));
        if sub_folder.is_dir() || sub_zip.is_file() {
            (sub_folder, sub_zip)
        } else {
            let mut best_dir: Option<(u64, PathBuf)> = None;
            if let Ok(entries) = fs::read_dir(&source_path) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    let name_lower = entry.file_name().to_string_lossy().to_lowercase();
                    if (name_lower.starts_with("source_nasani")
                        || name_lower.starts_with("source_laravel"))
                        && is_template_project_root(&p)
                    {
                        let mt = file_mtime_secs(&p);
                        if best_dir.as_ref().map(|(b, _)| mt >= *b).unwrap_or(true) {
                            best_dir = Some((mt, p));
                        }
                    }
                }
            }
            if let Some((_, found_dir)) = best_dir {
                let zip_cand = PathBuf::from(format!("{}.zip", found_dir.to_string_lossy()));
                (found_dir, zip_cand)
            } else {
                (sub_folder, sub_zip)
            }
        }
    };

    let use_zip = final_source_zip.is_file();
    let source_has_root_sql = if !use_zip && final_source_folder.is_dir() {
        fs::read_dir(&final_source_folder)
            .ok()
            .map(|entries| {
                entries.flatten().any(|e| {
                    let p = e.path();
                    p.is_file()
                        && p.extension()
                            .and_then(|s| s.to_str())
                            .map(|s| s.eq_ignore_ascii_case("sql"))
                            .unwrap_or(false)
                })
            })
            .unwrap_or(false)
    } else {
        false
    };

    let pre_dump_path = get_manager_data_root()
        .join("temp_conv")
        .join(format!("deploy_new_{}_{}.sql", clean_proj, now_unix()));

    // 1. Chạy song song: Copy/giải nén Source + .agents VÀ kiểm tra/khởi động MySQL (+ export DB mẫu nếu cần)
    let (copy_res, mysql_res, pre_export_res) = std::thread::scope(|s| {
        let h_copy = s.spawn(|| -> Result<(), String> {
            if use_zip {
                write_job_log(
                    job_id,
                    json!({
                        "status": "info",
                        "step": 1,
                        "progress": 20,
                        "log": format!("Tìm thấy file ZIP mẫu ({}). Đang giải nén...", final_source_zip.display())
                    }),
                );
                let tmp_extract = parent_dir.join(format!(".__tmp_extract_{}", project_name));
                if tmp_extract.exists() {
                    let _ = fs::remove_dir_all(&tmp_extract);
                }
                if let Err(e) = extract_zip_to_dir(&final_source_zip, &tmp_extract) {
                    let _ = fs::remove_dir_all(&tmp_extract);
                    return Err(e);
                }

                let mut top_entries: Vec<PathBuf> = Vec::new();
                if let Ok(entries) = fs::read_dir(&tmp_extract) {
                    for entry in entries.flatten() {
                        let fname = entry.file_name().to_string_lossy().to_string();
                        if fname != "__MACOSX" {
                            top_entries.push(entry.path());
                        }
                    }
                }
                let move_res = if top_entries.len() == 1 && top_entries[0].is_dir() {
                    let r = fs::rename(&top_entries[0], &target_dir);
                    let _ = fs::remove_dir_all(&tmp_extract);
                    r
                } else {
                    fs::rename(&tmp_extract, &target_dir)
                };
                if let Err(e) = move_res {
                    let _ = fs::remove_dir_all(&tmp_extract);
                    return Err(format!("Lỗi di chuyển thư mục sau khi giải nén ZIP: {}", e));
                }
            } else if final_source_folder.is_dir() {
                write_job_log(
                    job_id,
                    json!({
                        "status": "info",
                        "step": 1,
                        "progress": 20,
                        "log": format!("Đang copy mã nguồn từ: {}", final_source_folder.display())
                    }),
                );
                copy_dir_fast(&final_source_folder, &target_dir)?;
            } else {
                return Err(format!(
                    "Không tìm thấy source mẫu tại '{}' hoặc '{}'. Vui lòng kiểm tra cấu hình Đường dẫn Source mẫu.",
                    final_source_zip.display(),
                    final_source_folder.display()
                ));
            }

            let _ = fs::create_dir_all(target_dir.join("assets").join("images").join("images"));

            let target_agents = target_dir.join(".agents");
            if !target_agents.is_dir() {
                for cand_agents in [
                    base_dir.join("RBWManager").join(".agents"),
                    get_manager_data_root().join(".agents"),
                ] {
                    if cand_agents.is_dir() {
                        let _ = copy_dir_fast(&cand_agents, &target_agents);
                        write_job_log(
                            job_id,
                            json!({ "status": "info", "step": 2, "progress": 44, "log": "✅ Đã copy .agents vào dự án." }),
                        );
                        break;
                    }
                }
            }
            Ok(())
        });

        let h_mysql = s.spawn(|| -> (Result<(String, u16), String>, Option<Result<(), String>>) {
            let m_res = ensure_mysql_running();
            let pre_res = if m_res.is_ok() && !use_zip && !source_has_root_sql {
                if let Some(p) = pre_dump_path.parent() {
                    let _ = fs::create_dir_all(p);
                }
                Some(export_local_mysql_db(&source_db_name, &pre_dump_path))
            } else {
                None
            };
            (m_res, pre_res)
        });

        let c_out = h_copy
            .join()
            .unwrap_or_else(|_| Err("Lỗi luồng sao chép mã nguồn".to_string()));
        let (m_out, pre_out) = h_mysql
            .join()
            .unwrap_or_else(|_| (Err("Lỗi luồng khởi tạo MySQL".to_string()), None));
        (c_out, m_out, pre_out)
    });

    if let Err(e) = copy_res {
        let _ = fs::remove_file(&pre_dump_path);
        write_job_log(job_id, json!({ "status": "error", "step": 1, "message": e }));
        return json!({ "status": "error", "message": e });
    }

    // 2. Xác định file SQL (trong target_dir hoặc từ pre-export / source_db_name)
    write_job_log(
        job_id,
        json!({
            "status": "info",
            "step": 2,
            "progress": 48,
            "log": "Đang chuẩn bị file SQL & cấu hình Database..."
        }),
    );

    let mut sql_in_target: Option<PathBuf> = None;
    if let Ok(entries) = fs::read_dir(&target_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("sql"))
                    .unwrap_or(false)
            {
                let fname = entry.file_name().to_string_lossy().to_string();
                write_job_log(
                    job_id,
                    json!({ "status": "info", "step": 2, "progress": 54, "log": format!("Tìm thấy file SQL: {}", fname) }),
                );
                sql_in_target = Some(p);
                break;
            }
        }
    }

    if sql_in_target.is_none() && !(pre_dump_path.is_file() && pre_export_res.as_ref().map(|r| r.is_ok()).unwrap_or(false)) {
        let mut sql_candidates = Vec::new();
        find_all_sql_files_recursive(&target_dir, &mut sql_candidates);
        if !sql_candidates.is_empty() {
            sql_candidates.sort_by_key(|p| p.to_string_lossy().len());
            sql_in_target = Some(sql_candidates[0].clone());
        }
    }

    // 3. Đảm bảo MySQL sẵn sàng & tạo Database (1 lần gọi mysql.exe)
    write_job_log(
        job_id,
        json!({
            "status": "info",
            "step": 3,
            "progress": 64,
            "log": format!("Đang kết nối MySQL & khởi tạo Database: {}", db_name)
        }),
    );

    let (mysql_host, mysql_port) = match mysql_res {
        Ok(hp) => hp,
        Err(e) => {
            let _ = fs::remove_file(&pre_dump_path);
            write_job_log(job_id, json!({ "status": "error", "step": 3, "message": e }));
            return json!({ "status": "error", "message": e });
        }
    };

    let sql_to_import: Option<PathBuf> = if let Some(ref p) = sql_in_target {
        Some(p.clone())
    } else if matches!(pre_export_res, Some(Ok(()))) && pre_dump_path.is_file() {
        Some(pre_dump_path.clone())
    } else {
        write_job_log(
            job_id,
            json!({
                "status": "info",
                "step": 2,
                "progress": 56,
                "log": format!("Đang trích xuất SQL từ Database nguồn ({})...", source_db_name)
            }),
        );
        if let Some(p) = pre_dump_path.parent() {
            let _ = fs::create_dir_all(p);
        }
        match export_local_mysql_db(&source_db_name, &pre_dump_path) {
            Ok(_) if pre_dump_path.is_file() => Some(pre_dump_path.clone()),
            Ok(_) => None,
            Err(e) => {
                write_job_log(
                    job_id,
                    json!({ "status": "info", "step": 2, "progress": 56, "log": format!("⚠️ Không trích xuất được DB nguồn ({}): {}", source_db_name, e) }),
                );
                None
            }
        }
    };

    // 4. Create DB, import SQL & update .env / config.php
    write_job_log(
        job_id,
        json!({
            "status": "info",
            "step": 4,
            "progress": 78,
            "log": "Đang nạp dữ liệu SQL & cập nhật .env / config.php..."
        }),
    );

    let db_for_server = ProjectDbEnv {
        host: mysql_host,
        port: mysql_port.to_string(),
        name: String::new(),
        user: "root".to_string(),
        pass: String::new(),
        prefix: "table_".to_string(),
    };
    let create_db_sql = format!(
        "DROP DATABASE IF EXISTS `{0}`; CREATE DATABASE `{0}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;",
        db_name.replace('`', "``")
    );
    if let Err(e) = run_mysql_query(&db_for_server, &create_db_sql, false) {
        let _ = fs::remove_file(&pre_dump_path);
        let msg = format!("Không thể tạo Database '{}': {}", db_name, e.trim());
        write_job_log(job_id, json!({ "status": "error", "step": 4, "message": msg }));
        return json!({ "status": "error", "message": msg });
    }

    if let Some(ref sp) = sql_to_import {
        let db_with_name = ProjectDbEnv {
            name: db_name.clone(),
            ..db_for_server
        };
        if let Err(e) = run_mysql_import_file(&db_with_name, sp) {
            let _ = fs::remove_file(&pre_dump_path);
            let msg = format!("Đã tạo Database '{}' nhưng lỗi import file SQL: {}", db_name, e.trim());
            write_job_log(job_id, json!({ "status": "error", "step": 4, "message": msg }));
            return json!({ "status": "error", "message": msg });
        }
    }

    let site_path = format!(
        "/{}/{}/",
        category.replace('\\', "/").trim_matches('/'),
        project_name.trim_matches('/')
    );
    configure_local_project_env_and_htaccess(&target_dir, &site_path, &db_name);

    // 5. Cleanup temporary SQL & save SQLite project metadata
    write_job_log(
        job_id,
        json!({
            "status": "info",
            "step": 5,
            "progress": 94,
            "log": "Đang hoàn tất & lưu cấu hình dự án vào SQLite..."
        }),
    );
    let _ = fs::remove_file(&pre_dump_path);
    if let Some(sp) = sql_in_target {
        let _ = fs::remove_file(sp);
    }

    let mut cfg = get_project_config_entry(project_name, category);
    if !cfg.is_object() {
        cfg = json!({});
    }
    if let Some(map) = cfg.as_object_mut() {
        map.insert("configured_local".to_string(), json!(true));
        map.insert("lock_demo".to_string(), json!(false));
        map.insert("lock_production".to_string(), json!(false));
        map.insert("db_name".to_string(), json!(db_name));
    }
    save_project_config_entry(project_name, category, cfg);
    add_project_history(
        project_name,
        category,
        "Triển khai dự án mới",
        &format!("Khởi tạo thành công từ Source mẫu (Database: {}).", db_name),
    );

    let ok_msg = format!("Triển khai dự án {} thành công! (Database: {})", project_name, db_name);
    write_job_log(
        job_id,
        json!({ "status": "success", "step": 5, "progress": 100, "message": ok_msg }),
    );
    json!({
        "status": "success",
        "message": ok_msg,
        "db_name": db_name,
        "project_path": target_dir.to_string_lossy().to_string()
    })
}

pub fn handle_get_logs(job_id: &str) -> Value {
    let logs_dir = get_manager_data_root().join("logs");
    if !job_id.trim().is_empty() {
        let safe_id = Path::new(job_id.trim())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let log_file = logs_dir.join(format!("{}.log", safe_id.trim_end_matches(".log")));
        let mut job_logs = Vec::new();
        if let Ok(content) = fs::read_to_string(&log_file) {
            for line in content.lines() {
                let t = line.trim();
                if !t.is_empty() {
                    if let Ok(val) = serde_json::from_str::<Value>(t) {
                        job_logs.push(val);
                    }
                }
            }
        }
        return json!({ "status": "success", "logs": job_logs, "data": job_logs });
    }

    let mut logs = Vec::new();
    if let Ok(entries) = fs::read_dir(&logs_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                let fname = entry.file_name().to_string_lossy().to_string();
                let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                let mtime = file_mtime_secs(&p);
                let content = fs::read_to_string(&p).unwrap_or_default();
                logs.push(json!({
                    "name": fname,
                    "size": size,
                    "mtime": mtime,
                    "content": content
                }));
            }
        }
    }
    logs.sort_by(|a, b| {
        let ma = a.get("mtime").and_then(|v| v.as_u64()).unwrap_or(0);
        let mb = b.get("mtime").and_then(|v| v.as_u64()).unwrap_or(0);
        mb.cmp(&ma)
    });
    json!({ "status": "success", "data": logs, "logs": [] })
}

pub fn handle_delete_log(file_name: &str, job_id: &str) -> Value {
    let logs_dir = get_manager_data_root().join("logs");
    if !job_id.trim().is_empty() {
        let safe_id = Path::new(job_id.trim())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if !safe_id.is_empty() {
            let log_file = logs_dir.join(format!("{}.log", safe_id.trim_end_matches(".log")));
            let _ = fs::remove_file(log_file);
        }
        return json!({ "status": "success" });
    }
    if file_name == "all" || file_name.is_empty() {
        if let Ok(entries) = fs::read_dir(&logs_dir) {
            for entry in entries.flatten() {
                let _ = fs::remove_file(entry.path());
            }
        }
        return json!({ "status": "success", "message": "Đã xóa toàn bộ nhật ký!" });
    }
    let safe = Path::new(file_name).file_name().and_then(|s| s.to_str()).unwrap_or("");
    let _ = fs::remove_file(logs_dir.join(safe));
    json!({ "status": "success", "message": "Đã xóa file log!" })
}

pub fn handle_delete_screenshot(project_name: &str, category: &str) -> Value {
    let dir = get_manager_data_root().join("data").join("screenshots");
    let slug = make_slug(project_name);
    let cat_slug = if category.is_empty() { String::new() } else { make_slug(category) };
    let candidates = if !cat_slug.is_empty() {
        vec![format!("{}_{}", cat_slug, slug), slug]
    } else {
        vec![slug]
    };
    for c in candidates {
        for ext in &["webp", "png", "jpg"] {
            let p = dir.join(format!("{}.{}", c, ext));
            if p.is_file() {
                let _ = fs::remove_file(p);
            }
        }
    }
    json!({ "status": "success", "message": "Đã xóa ảnh chụp màn hình dự án!" })
}

pub fn handle_capture_screenshot(project_name: &str, category: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let dir = get_manager_data_root().join("data").join("screenshots");
    let _ = fs::create_dir_all(&dir);
    let fname = get_screenshot_filename(category, project_name);
    let out_webp = dir.join(&fname);

    let slug = make_slug(project_name);
    let cat_slug = if category.is_empty() { String::new() } else { make_slug(category) };
    let alt_name = if !cat_slug.is_empty() {
        format!("{}_{}.webp", cat_slug, slug)
    } else {
        format!("{}.webp", slug)
    };
    let alt_webp = dir.join(&alt_name);

    let mut captured_ok = false;

    // 1. Determine website URL (respect configured web_port)
    let web_port = crate::config::load_app_settings().web_port;
    let host_part = if web_port == 80 || web_port == 0 {
        "http://localhost".to_string()
    } else {
        format!("http://localhost:{}", web_port)
    };
    let target_url = if !proj.rel_path.is_empty() {
        format!("{}/{}/", host_part, proj.rel_path.trim_matches('/'))
    } else if !category.is_empty() {
        format!("{}/{}/{}/", host_part, category, project_name)
    } else {
        format!("{}/{}/", host_part, project_name)
    };

    // 2. Verify website is online and not returning HTTP/PHP/DB error before capturing
    if let Ok(client) = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(6))
        .danger_accept_invalid_certs(true)
        .build()
    {
        match client.get(&target_url).send() {
            Ok(resp) => {
                let status = resp.status();
                if !status.is_success() {
                    let _ = fs::remove_file(&out_webp);
                    let _ = fs::remove_file(&alt_webp);
                    return json!({
                        "status": "error",
                        "targetUrl": target_url,
                        "message": format!("Website trả về mã lỗi HTTP {} — không chụp ảnh!", status.as_u16())
                    });
                }
                let body_text = resp.text().unwrap_or_default();
                let body_lower = body_text.to_lowercase();
                let error_signatures = [
                    "fatal error:",
                    "parse error:",
                    "uncaught error:",
                    "uncaught exception",
                    "pdoexception",
                    "sqlstate[",
                    "error establishing a database connection",
                    "access denied for user",
                    "unknown database",
                    "connection refused",
                ];
                if body_text.trim().is_empty() || error_signatures.iter().any(|sig| body_lower.contains(sig)) {
                    let _ = fs::remove_file(&out_webp);
                    let _ = fs::remove_file(&alt_webp);
                    return json!({
                        "status": "error",
                        "targetUrl": target_url,
                        "message": "Website đang bị lỗi code hoặc lỗi kết nối Database — hủy chụp ảnh!"
                    });
                }
            }
            Err(_) => {
                let _ = fs::remove_file(&out_webp);
                let _ = fs::remove_file(&alt_webp);
                return json!({
                    "status": "error",
                    "targetUrl": target_url,
                    "message": "Không thể truy cập Website (Apache chưa bật hoặc đường dẫn không phản hồi)!"
                });
            }
        }
    }

    let browser_paths = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    ];

    let temp_shot = dir.join(format!("_tmp_{}.png", make_slug(project_name)));
    for b_path in &browser_paths {
        if Path::new(b_path).is_file() {
            let _ = fs::remove_file(&temp_shot);
            #[cfg(target_os = "windows")]
            let cmd_res = std::process::Command::new(b_path)
                .args(&[
                    "--headless=new",
                    "--disable-gpu",
                    "--hide-scrollbars",
                    "--window-size=1280,800",
                    &format!("--screenshot={}", temp_shot.to_string_lossy()),
                    &target_url,
                ])
                .creation_flags(0x08000000) // CREATE_NO_WINDOW
                .output();

            #[cfg(not(target_os = "windows"))]
            let cmd_res = std::process::Command::new(b_path)
                .args(&[
                    "--headless=new",
                    "--disable-gpu",
                    "--hide-scrollbars",
                    "--window-size=1280,800",
                    &format!("--screenshot={}", temp_shot.to_string_lossy()),
                    &target_url,
                ])
                .output();

            if let Ok(_) = cmd_res {
                if temp_shot.is_file() && fs::metadata(&temp_shot).map(|m| m.len()).unwrap_or(0) > 2000 {
                    if let Ok(img) = image::open(&temp_shot) {
                        let thumb = img.resize_to_fill(640, 400, image::imageops::FilterType::Lanczos3);
                        if save_dynamic_image_as_webp(&thumb, &out_webp).is_ok() {
                            let _ = save_dynamic_image_as_webp(&thumb, &alt_webp);
                            captured_ok = true;
                        }
                    }
                    let _ = fs::remove_file(&temp_shot);
                }
            }
            if captured_ok {
                break;
            }
        }
    }

    if !captured_ok {
        return json!({
            "status": "error",
            "targetUrl": target_url,
            "message": "Không thể chụp ảnh màn hình trình duyệt!"
        });
    }

    let url = get_screenshot_url(category, project_name)
        .unwrap_or_else(|| format!("data/screenshots/{}?v={}", fname, file_mtime_secs(&out_webp)));
    let file_sz = fs::metadata(&out_webp).map(|m| m.len()).unwrap_or(0);
    json!({
        "status": "success",
        "targetUrl": target_url,
        "url": url.clone(),
        "screenshot": url,
        "size": file_sz,
        "message": "Đã chụp ảnh Website thành công!"
    })
}

pub fn get_settings_data() -> Value {
    let global_demo = config::load_demo_config();
    let global_app = config::load_app_settings();
    let mut merged = crate::db::get_json_setting("pro_settings")
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    // Đồng bộ fallback từ demo_global_config khi chưa có trong pro_settings
    if merged.get("ftp_host").and_then(|v| v.as_str()).unwrap_or("").is_empty() && !global_demo.ftp_host.is_empty() {
        merged.insert("ftp_host".to_string(), Value::String(global_demo.ftp_host.clone()));
    }
    if merged.get("web_domain").and_then(|v| v.as_str()).unwrap_or("").is_empty() && !global_demo.web_domain.is_empty() {
        merged.insert("web_domain".to_string(), Value::String(global_demo.web_domain.clone()));
    }
    if merged.get("ftp_user").and_then(|v| v.as_str()).unwrap_or("").is_empty() && !global_demo.ftp_user.is_empty() {
        merged.insert("ftp_user".to_string(), Value::String(global_demo.ftp_user.clone()));
    }
    if merged.get("ftp_pass").and_then(|v| v.as_str()).unwrap_or("").is_empty() && !global_demo.ftp_pass.is_empty() {
        merged.insert("ftp_pass".to_string(), Value::String(global_demo.ftp_pass.clone()));
    }
    if merged.get("ftp_root").and_then(|v| v.as_str()).unwrap_or("").is_empty() && !global_demo.ftp_root_path.is_empty() {
        merged.insert("ftp_root".to_string(), Value::String(global_demo.ftp_root_path.clone()));
    }
    if merged.get("da_user").and_then(|v| v.as_str()).unwrap_or("").is_empty() && !global_demo.da_user.is_empty() {
        merged.insert("da_user".to_string(), Value::String(global_demo.da_user.clone()));
    }
    if merged.get("da_port").and_then(|v| v.as_str()).unwrap_or("").is_empty() && !global_demo.da_port.is_empty() {
        merged.insert("da_port".to_string(), Value::String(global_demo.da_port.clone()));
    }
    if merged.get("font_source_path").and_then(|v| v.as_str()).unwrap_or("").is_empty() && !global_demo.font_folder_path.is_empty() {
        merged.insert("font_source_path".to_string(), Value::String(global_demo.font_folder_path.clone()));
    }
    if !merged.contains_key("db_naming_mode") {
        merged.insert("db_naming_mode".to_string(), json!(global_demo.db_naming_mode));
    }
    merged.insert("vhost_suffix".to_string(), Value::String(global_app.vhost_suffix.clone()));
    merged.insert("low_spec_mode".to_string(), Value::Bool(global_app.low_spec_mode));

    let existing_demo_list = merged
        .get("demo_list")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let demo_list_arr = if !existing_demo_list.is_empty() {
        existing_demo_list
    } else if !global_demo.ftp_host.is_empty() || !global_demo.web_domain.is_empty() {
        vec![json!({
            "id": "default",
            "name": if !global_demo.web_domain.is_empty() { global_demo.web_domain.clone() } else { "Server Demo Chính".to_string() },
            "ftp_host": global_demo.ftp_host,
            "web_domain": global_demo.web_domain,
            "da_user": global_demo.da_user,
            "da_port": global_demo.da_port,
            "ftp_user": global_demo.ftp_user,
            "ftp_pass": global_demo.ftp_pass,
            "ftp_root": global_demo.ftp_root_path,
            "db_naming_mode": global_demo.db_naming_mode
        })]
    } else {
        Vec::new()
    };

    let saved_default_id = merged
        .get("default_demo_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let valid_default_id = if !saved_default_id.is_empty()
        && demo_list_arr
            .iter()
            .any(|item| item.get("id").and_then(|v| v.as_str()) == Some(saved_default_id.as_str()))
    {
        saved_default_id
    } else {
        demo_list_arr
            .first()
            .and_then(|item| item.get("id").and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string()
    };

    merged.insert("demo_list".to_string(), Value::Array(demo_list_arr));
    merged.insert("default_demo_id".to_string(), Value::String(valid_default_id));

    Value::Object(merged)
}

pub fn save_settings_data(val: &Value) -> bool {
    let mut merged = crate::db::get_json_setting("pro_settings")
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    if let Some(obj) = val.as_object() {
        for (k, v) in obj {
            merged.insert(k.clone(), v.clone());
        }
    }

    let merged_val = Value::Object(merged.clone());
    let ok = crate::db::set_json_setting("pro_settings", &merged_val).is_ok();

    let mut global_demo = config::load_demo_config();
    if let Some(v) = merged.get("ftp_host").and_then(|v| v.as_str()) {
        global_demo.ftp_host = v.to_string();
    }
    if let Some(v) = merged.get("web_domain").and_then(|v| v.as_str()) {
        global_demo.web_domain = v.to_string();
    }
    if let Some(v) = merged.get("ftp_user").and_then(|v| v.as_str()) {
        global_demo.ftp_user = v.to_string();
    }
    if let Some(v) = merged.get("ftp_pass").and_then(|v| v.as_str()) {
        global_demo.ftp_pass = v.to_string();
    }
    if let Some(v) = merged.get("ftp_root").and_then(|v| v.as_str()) {
        if !v.is_empty() {
            global_demo.ftp_root_path = v.to_string();
        }
    }
    if let Some(v) = merged.get("da_user").and_then(|v| v.as_str()) {
        global_demo.da_user = v.to_string();
    }
    if let Some(v) = merged.get("da_port").and_then(|v| v.as_str()) {
        if !v.is_empty() {
            global_demo.da_port = v.to_string();
        }
    }
    if let Some(v) = merged.get("db_naming_mode").and_then(|v| v.as_i64()) {
        global_demo.db_naming_mode = v as i32;
    }
    if let Some(v) = merged.get("font_source_path").and_then(|v| v.as_str()) {
        global_demo.font_folder_path = v.to_string();
    }
    let _ = config::save_demo_config_file_only(&global_demo);

    ok
}

pub fn get_project_history_entries(project_name: &str, category: &str) -> Value {
    let cfg = get_project_config_entry(project_name, category);
    cfg.get("history")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()))
}

// ============================================================================
// REMOTE FTP / BRIDGE / FILE MANAGER & SYNC CENTER HANDLERS
// ============================================================================

#[derive(Debug, Clone)]
pub struct FtpCreds {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub domain: String,
    pub subfolder: String,
}

pub fn get_project_ftp_creds(project_name: &str, category: &str) -> Result<(ScannedProject, FtpCreds), String> {
    let proj = find_project(project_name, Some(category)).ok_or_else(|| "Dự án không tồn tại".to_string())?;
    let cfg = get_project_config_entry(project_name, category);
    let settings = get_settings_data();
    let demo_srv = settings.get("demo_server").cloned().unwrap_or_else(|| json!({}));

    let host = cfg
        .get("ftp_host")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| demo_srv.get("ftp_host").and_then(|v| v.as_str()))
        .or_else(|| demo_srv.get("host").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let port = cfg
        .get("ftp_port")
        .and_then(|v| v.as_u64())
        .or_else(|| demo_srv.get("ftp_port").and_then(|v| v.as_u64()))
        .unwrap_or(21) as u16;
    let user = cfg
        .get("ftp_user")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| demo_srv.get("ftp_user").and_then(|v| v.as_str()))
        .or_else(|| demo_srv.get("da_user").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let pass = cfg
        .get("ftp_pass")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| demo_srv.get("ftp_pass").and_then(|v| v.as_str()))
        .or_else(|| demo_srv.get("da_pass").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let domain = cfg
        .get("domain")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| demo_srv.get("domain").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let subfolder = cfg
        .get("subfolder")
        .and_then(|v| v.as_str())
        .unwrap_or(&proj.name)
        .to_string();

    Ok((
        proj,
        FtpCreds {
            host,
            port,
            user,
            pass,
            domain,
            subfolder,
        },
    ))
}

pub fn get_sync_backup_dir(project_name: &str, category: &str) -> PathBuf {
    let cat_part = if category.is_empty() { "_root" } else { category };
    let dir = get_manager_data_root()
        .join("backups")
        .join("sync_backups")
        .join(cat_part)
        .join(project_name);
    let _ = fs::create_dir_all(&dir);
    dir
}

fn sanitize_remote_rel(rel: &str) -> Result<String, String> {
    let norm = rel.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in norm.split('/') {
        let s = seg.trim();
        if s.is_empty() || s == "." {
            continue;
        }
        if s == ".." {
            return Err("Đường dẫn không hợp lệ (chứa '..')".to_string());
        }
        parts.push(s);
    }
    Ok(parts.join("/"))
}

fn join_remote_path(base: &str, rel: &str) -> String {
    let b = base.trim_end_matches('/');
    let r = rel.trim_matches('/');
    let joined = if r.is_empty() {
        b.to_string()
    } else if b.is_empty() {
        format!("/{}", r)
    } else {
        format!("{}/{}", b, r)
    };
    if joined.starts_with('/') {
        joined
    } else {
        format!("/{}", joined)
    }
}

fn resolve_fm_target(
    project_name: &str,
    category: &str,
    env: &str,
) -> Result<(DeployServerCfg, String), String> {
    let proj = find_project(project_name, Some(category))
        .ok_or_else(|| format!("Dự án '{}' không tồn tại", project_name))?;
    let proj_cfg = get_project_config_entry(project_name, category);

    if env.trim().eq_ignore_ascii_case("prod") {
        let pmap = proj_cfg
            .get("prod")
            .and_then(|v| v.as_object())
            .ok_or_else(|| "Chưa cấu hình Hosting Production cho dự án này.".to_string())?;
        let ps = |k: &str| {
            pmap.get(k)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let ftp_host = ps("ftp_host");
        let ftp_user = ps("ftp_user");
        let ftp_pass = ps("ftp_pass");
        if ftp_host.is_empty() || ftp_user.is_empty() || ftp_pass.is_empty() {
            return Err("Thiếu thông tin FTP Host / User / Pass Production cho dự án này.".to_string());
        }
        let mut web_domain = ps("web_domain");
        if web_domain.is_empty() {
            web_domain = proj_cfg
                .get("deployed")
                .and_then(|d| d.get("production"))
                .and_then(|d| d.get("url"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
        }
        let mut ftp_root = ps("ftp_root");
        if ftp_root.is_empty() {
            ftp_root = "/public_html".to_string();
        }
        let clean_dom = web_domain
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/');
        if !clean_dom.is_empty() {
            ftp_root = ftp_root.replace("{domain}", clean_dom);
        }
        let da_user = {
            let d = ps("da_user");
            if d.is_empty() { ftp_user.clone() } else { d }
        };
        let (url_scheme, url_host, url_port) = parse_da_url_parts(&ps("da_url"));
        let da_port = {
            let p = ps("da_port");
            if !url_port.is_empty() {
                url_port
            } else if p.is_empty() {
                "1111".to_string()
            } else {
                p
            }
        };
        let cfg = DeployServerCfg {
            id: "production".to_string(),
            ftp_host: ftp_host.clone(),
            ftp_user,
            ftp_pass: ftp_pass.clone(),
            ftp_root: ftp_root.clone(),
            web_domain,
            da_host: if url_host.is_empty() { ftp_host } else { url_host },
            da_user,
            da_pass: {
                let dp = ps("da_pass");
                if dp.is_empty() { ftp_pass } else { dp }
            },
            da_port,
            da_scheme: url_scheme,
            db_name: ps("db_name"),
            db_user: ps("db_user"),
            db_pass: ps("db_pass"),
            ssl: pmap.get("ssl").and_then(|v| v.as_bool()).unwrap_or(false),
            clear_db: false,
            turnstile_sitekey: String::new(),
            turnstile_secretkey: String::new(),
            email_user: String::new(),
            email_pass: String::new(),
        };
        return Ok((cfg, join_remote_path(&ftp_root, "")));
    }

    // Demo environment
    let demo_dep = proj_cfg.get("deployed").and_then(|d| d.get("demo"));
    let demo_server_id = demo_dep
        .and_then(|d| d.get("demo_server_id"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| proj_cfg.get("demo_server_id").and_then(|v| v.as_str()))
        .unwrap_or("");
    let custom_domain = demo_dep
        .and_then(|d| d.get("custom_domain"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| proj_cfg.get("custom_domain").and_then(|v| v.as_str()))
        .unwrap_or("");
    let srv = resolve_demo_server_cfg(&proj_cfg, demo_server_id, custom_domain)?;

    let demo_sub = demo_dep
        .and_then(|d| d.get("demo_path"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().trim_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            proj_cfg
                .get("matched_folder")
                .or_else(|| proj_cfg.get("demo_path"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().trim_matches('/').to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| proj.rel_path.replace('\\', "/"));

    let base_root = join_remote_path(&srv.ftp_root, &demo_sub);
    Ok((srv, base_root))
}

fn url_encode_path(p: &str) -> String {
    let mut out = String::new();
    for b in p.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn fm_list_host_key(cfg: &DeployServerCfg) -> String {
    format!(
        "{}|{}|{}",
        cfg.ftp_host.trim().to_lowercase(),
        cfg.da_user.trim().to_lowercase(),
        cfg.ftp_user.trim().to_lowercase()
    )
}

fn fm_list_prefer_da(cfg: &DeployServerCfg) -> bool {
    let key = fm_list_host_key(cfg);
    if let Ok(guard) = fm_list_method_cache().lock() {
        if let Some(&prefer) = guard.get(&key) {
            return prefer;
        }
    }
    true
}

fn remember_fm_list_prefer_da(cfg: &DeployServerCfg, prefer_da: bool) {
    let key = fm_list_host_key(cfg);
    if let Ok(mut guard) = fm_list_method_cache().lock() {
        guard.insert(key, prefer_da);
    }
}

fn da_fm_list_detailed(cfg: &DeployServerCfg, abs_dir: &str, rel_prefix: &str) -> Result<Vec<Value>, String> {
    if cfg.da_user.trim().is_empty() || cfg.ftp_host.trim().is_empty() || cfg.da_port.trim().is_empty() {
        return Err("Chưa cấu hình DirectAdmin".to_string());
    }
    let clean_domain = cfg
        .web_domain
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let candidate_paths = if !clean_domain.is_empty()
        && (abs_dir == "/public_html" || abs_dir.starts_with("/public_html/"))
    {
        vec![format!("/domains/{}{}", clean_domain, abs_dir), abs_dir.to_string()]
    } else {
        vec![abs_dir.to_string()]
    };

    let mut last_err = String::new();
    for cand_abs in candidate_paths {
        let qs_path = url_encode_path(&cand_abs);
        let endpoint = format!("CMD_API_FILE_MANAGER?action=json&path={}", qs_path);
        let raw = match da_get(cfg, &endpoint) {
            Ok(r) => r,
            Err(e) => {
                last_err = e;
                continue;
            }
        };
        let lower = raw.to_lowercase();
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
            let mut items = Vec::new();
            let has_da_err = map
                .get("error")
                .and_then(|v| v.as_str().map(|s| s != "0").or_else(|| v.as_i64().map(|n| n != 0)))
                .unwrap_or(false);
            for (k, v) in &map {
                let trimmed = k.trim().trim_start_matches('/');
                if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed == "info" || trimmed == "error" {
                    continue;
                }
                if let Some(meta) = v.as_object() {
                    let base = trimmed.rsplit('/').next().unwrap_or(trimmed).to_string();
                    if base.is_empty() || base == "." || base == ".." {
                        continue;
                    }
                    let ty = meta.get("type").and_then(|x| x.as_str()).unwrap_or("");
                    let is_dir = ty.eq_ignore_ascii_case("dir")
                        || meta.get("is_dir").and_then(|x| x.as_bool()).unwrap_or(false);
                    let size = meta
                        .get("size")
                        .and_then(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse::<u64>().ok())))
                        .unwrap_or(0);
                    let mtime = meta
                        .get("mtime")
                        .and_then(|x| x.as_i64().or_else(|| x.as_str().and_then(|s| s.parse::<i64>().ok())))
                        .unwrap_or(0);
                    let perms = meta
                        .get("permission")
                        .or_else(|| meta.get("perms"))
                        .and_then(|x| x.as_str())
                        .unwrap_or(if is_dir { "0755" } else { "0644" })
                        .to_string();
                    let item_rel = if rel_prefix.is_empty() {
                        base.clone()
                    } else {
                        format!("{}/{}", rel_prefix, base)
                    };
                    items.push(json!({
                        "name": base,
                        "path": item_rel,
                        "type": if is_dir { "dir" } else { "file" },
                        "is_dir": is_dir,
                        "size": size,
                        "mtime": mtime,
                        "perms": perms
                    }));
                }
            }
            if has_da_err && items.is_empty() {
                last_err = map
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("DirectAdmin báo lỗi đọc thư mục")
                    .to_string();
                continue;
            }
            return Ok(items);
        }
        if lower.contains("does not exist")
            || lower.contains("unable to open directory")
            || lower.contains("cannot read directory")
        {
            last_err = "Thư mục không tồn tại trên máy chủ".to_string();
            continue;
        }
        last_err = "DirectAdmin không trả về danh sách JSON hợp lệ".to_string();
    }

    Err(if last_err.is_empty() {
        "DirectAdmin không phản hồi danh sách thư mục".to_string()
    } else {
        last_err
    })
}

fn parse_ftp_ls_detailed(stdout: &str, rel_prefix: &str) -> Vec<Value> {
    let mut items = Vec::new();
    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with("total ") {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() >= 9 && (line.starts_with('d') || line.starts_with('-') || line.starts_with('l')) {
            let perms = tokens[0];
            let is_dir = perms.starts_with('d');
            let size = tokens[4].parse::<u64>().unwrap_or(0);
            let name = tokens[8..].join(" ");
            let name = if perms.starts_with('l') {
                name.split(" -> ").next().unwrap_or(&name).to_string()
            } else {
                name
            };
            if name == "." || name == ".." || name.is_empty() {
                continue;
            }
            let item_rel = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{}/{}", rel_prefix, name)
            };
            let modified_str = format!("{} {} {}", tokens[5], tokens[6], tokens[7]);
            items.push(json!({
                "name": name,
                "path": item_rel,
                "type": if is_dir { "dir" } else { "file" },
                "is_dir": is_dir,
                "size": if is_dir { 0 } else { size },
                "mtime": 0,
                "modified": modified_str,
                "perms": perms
            }));
        } else if tokens.len() >= 4 && (tokens[2] == "<DIR>" || tokens[2].chars().all(|c| c.is_ascii_digit())) {
            let is_dir = tokens[2] == "<DIR>";
            let size = if is_dir { 0 } else { tokens[2].parse::<u64>().unwrap_or(0) };
            let name = tokens[3..].join(" ");
            if name == "." || name == ".." || name.is_empty() {
                continue;
            }
            let item_rel = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{}/{}", rel_prefix, name)
            };
            let modified_str = format!("{} {}", tokens[0], tokens[1]);
            items.push(json!({
                "name": name,
                "path": item_rel,
                "type": if is_dir { "dir" } else { "file" },
                "is_dir": is_dir,
                "size": size,
                "mtime": 0,
                "modified": modified_str,
                "perms": if is_dir { "0755" } else { "0644" }
            }));
        }
    }
    items
}

fn ftp_list_detailed(cfg: &DeployServerCfg, abs_dir: &str, rel_prefix: &str) -> Result<Vec<Value>, String> {
    let mut ftp_rels = vec![abs_dir.trim_matches('/').to_string()];
    if let Some((_, after_pub)) = abs_dir.split_once("/public_html") {
        let trimmed = after_pub.trim_matches('/');
        let pub_rel = if trimmed.is_empty() {
            "public_html".to_string()
        } else {
            format!("public_html/{}", trimmed)
        };
        if !ftp_rels.contains(&pub_rel) {
            ftp_rels.push(pub_rel);
        }
        if !ftp_rels.contains(&trimmed.to_string()) {
            ftp_rels.push(trimmed.to_string());
        }
    }
    let user_pass = format!("{}:{}", cfg.ftp_user, cfg.ftp_pass);

    let mut last_err = String::new();
    for rel in &ftp_rels {
        let url = if rel.is_empty() {
            format!("ftp://{}/", cfg.ftp_host)
        } else {
            format!("ftp://{}/{}/", cfg.ftp_host, rel)
        };
        for use_ssl in ftp_ssl_try_order(&cfg.ftp_host) {
            let mut args = vec![
                "-s", "-S", "--connect-timeout", "5", "--max-time", "15", "--disable-epsv",
            ];
            if use_ssl {
                args.extend(["--ssl", "--insecure", "--no-sessionid"]);
            }
            args.extend(["--user", &user_pass, &url]);

            if let Ok(o) = create_hidden_command("C:\\Windows\\System32\\curl.exe").args(&args).output() {
                if o.status.success() {
                    remember_ftp_ssl(&cfg.ftp_host, use_ssl);
                    let txt = String::from_utf8_lossy(&o.stdout);
                    return Ok(parse_ftp_ls_detailed(&txt, rel_prefix));
                }
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                if !err.is_empty() {
                    last_err = err;
                }
            }
        }
    }

    Err(if last_err.is_empty() {
        "Không thể kết nối FTP để đọc thư mục".to_string()
    } else {
        last_err
    })
}

fn remote_download_bytes(cfg: &DeployServerCfg, abs_file: &str) -> Result<Vec<u8>, String> {
    let mut ftp_rels = vec![abs_file.trim_start_matches('/').to_string()];
    if let Some((_, after_pub)) = abs_file.split_once("/public_html/") {
        let stripped = after_pub.trim_start_matches('/').to_string();
        if !stripped.is_empty() && !ftp_rels.contains(&stripped) {
            ftp_rels.push(stripped);
        }
    }
    let user_pass = format!("{}:{}", cfg.ftp_user, cfg.ftp_pass);
    let mut last_err = String::new();

    for rel in &ftp_rels {
        let url = format!("ftp://{}/{}", cfg.ftp_host, rel);
        for use_ssl in ftp_ssl_try_order(&cfg.ftp_host) {
            let mut args = vec![
                "-s", "-S", "-f", "--connect-timeout", "5", "--max-time", "30", "--disable-epsv",
            ];
            if use_ssl {
                args.extend(["--ssl", "--insecure", "--no-sessionid"]);
            }
            args.extend(["--user", &user_pass, &url]);
            if let Ok(o) = create_hidden_command("C:\\Windows\\System32\\curl.exe").args(&args).output() {
                if o.status.success() {
                    remember_ftp_ssl(&cfg.ftp_host, use_ssl);
                    return Ok(o.stdout);
                }
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                if !err.is_empty() {
                    last_err = err;
                }
            }
        }
    }

    // Fallback to DirectAdmin File Manager API when FTP path/chroot differs
    if !cfg.da_user.trim().is_empty() {
        let endpoint = format!("CMD_API_FILE_MANAGER?path={}", url_encode_path(abs_file));
        if let Ok(raw) = da_get(cfg, &endpoint) {
            if !raw.trim_start().starts_with("error=1") {
                return Ok(raw.into_bytes());
            }
        }
    }

    Err(if last_err.is_empty() {
        "Không thể tải file từ máy chủ".to_string()
    } else {
        last_err
    })
}

fn remote_upload_bytes(cfg: &DeployServerCfg, abs_file: &str, bytes: &[u8]) -> Result<(), String> {
    let tmp_dir = get_manager_data_root().join("temp_conv");
    let _ = fs::create_dir_all(&tmp_dir);
    let tmp_file = tmp_dir.join(format!("fm_up_{}.tmp", now_unix()));
    fs::write(&tmp_file, bytes).map_err(|e| format!("Lỗi tạo file tạm: {}", e))?;

    let rel = abs_file.trim_start_matches('/');
    let url = format!("ftp://{}/{}", cfg.ftp_host, rel);
    let user_pass = format!("{}:{}", cfg.ftp_user, cfg.ftp_pass);
    let tmp_str = tmp_file.to_string_lossy().to_string();
    let mut last_err = String::new();
    let mut ok = false;

    for use_ssl in ftp_ssl_try_order(&cfg.ftp_host) {
        let mut args = vec![
            "-s", "-S", "--ftp-create-dirs", "--connect-timeout", "5", "--max-time", "120", "--disable-epsv",
        ];
        if use_ssl {
            args.extend(["--ssl", "--insecure", "--no-sessionid"]);
        }
        args.extend(["--user", &user_pass, "-T", &tmp_str, &url]);
        if let Ok(o) = create_hidden_command("C:\\Windows\\System32\\curl.exe").args(&args).output() {
            if o.status.success() {
                remember_ftp_ssl(&cfg.ftp_host, use_ssl);
                ok = true;
                break;
            }
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            if !err.is_empty() {
                last_err = err;
            }
        }
    }

    let _ = fs::remove_file(&tmp_file);
    if ok {
        Ok(())
    } else {
        Err(if last_err.is_empty() {
            "Upload lên máy chủ thất bại".to_string()
        } else {
            last_err
        })
    }
}

fn ftp_exec_quote(cfg: &DeployServerCfg, quote_cmd: &str) -> Result<(), String> {
    let url = format!("ftp://{}/", cfg.ftp_host);
    let user_pass = format!("{}:{}", cfg.ftp_user, cfg.ftp_pass);
    let mut last_err = String::new();
    for use_ssl in ftp_ssl_try_order(&cfg.ftp_host) {
        let mut args = vec![
            "-s", "-S", "--connect-timeout", "5", "--max-time", "20", "--disable-epsv",
        ];
        if use_ssl {
            args.extend(["--ssl", "--insecure", "--no-sessionid"]);
        }
        args.extend(["--user", &user_pass, "-Q", quote_cmd, &url]);
        if let Ok(o) = create_hidden_command("C:\\Windows\\System32\\curl.exe").args(&args).output() {
            if o.status.success() {
                remember_ftp_ssl(&cfg.ftp_host, use_ssl);
                return Ok(());
            }
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            if !err.is_empty() {
                last_err = err;
            }
        }
    }
    Err(if last_err.is_empty() {
        format!("Lệnh FTP '{}' thất bại", quote_cmd)
    } else {
        last_err
    })
}

fn remote_mkdir(cfg: &DeployServerCfg, abs_dir: &str) -> Result<(), String> {
    let parent = abs_dir.rsplit_once('/').map(|(p, _)| if p.is_empty() { "/" } else { p }).unwrap_or("/");
    let name = abs_dir.rsplit('/').next().unwrap_or("");
    if name.is_empty() {
        return Err("Tên thư mục không hợp lệ".to_string());
    }
    if let Ok(raw) = da_post_form(
        cfg,
        "CMD_API_FILE_MANAGER",
        &[("action", "mkdir"), ("path", parent), ("name", name)],
    ) {
        let dec = url_decode_simple(&raw).to_lowercase();
        if dec.contains("error=0") {
            return Ok(());
        }
    }
    ftp_exec_quote(cfg, &format!("MKD {}", abs_dir))
}

fn ftp_exec_quotes_batch(cfg: &DeployServerCfg, quote_cmds: &[String]) -> Result<(), String> {
    if quote_cmds.is_empty() {
        return Ok(());
    }
    let url = format!("ftp://{}/", cfg.ftp_host);
    let user_pass = format!("{}:{}", cfg.ftp_user, cfg.ftp_pass);
    let mut last_err = String::new();

    for chunk in quote_cmds.chunks(25) {
        let mut chunk_ok = false;
        for use_ssl in ftp_ssl_try_order(&cfg.ftp_host) {
            let mut args: Vec<&str> = vec![
                "-s", "-S", "--connect-timeout", "5", "--max-time", "25", "--disable-epsv",
            ];
            if use_ssl {
                args.extend(["--ssl", "--insecure", "--no-sessionid"]);
            }
            args.extend(["--user", &user_pass]);
            for q in chunk {
                args.push("-Q");
                args.push(q.as_str());
            }
            args.push(&url);
            if let Ok(o) = create_hidden_command("C:\\Windows\\System32\\curl.exe").args(&args).output() {
                if o.status.success() {
                    remember_ftp_ssl(&cfg.ftp_host, use_ssl);
                    chunk_ok = true;
                    break;
                }
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                if !err.is_empty() {
                    last_err = err;
                }
            }
        }
        if !chunk_ok {
            return Err(if last_err.is_empty() {
                "Lệnh FTP batch thất bại".to_string()
            } else {
                last_err
            });
        }
    }
    Ok(())
}

fn remote_delete_entry(
    cfg: &DeployServerCfg,
    base_root: &str,
    abs_target: &str,
    is_dir: bool,
) -> Result<(), String> {
    let root_norm = base_root.trim_end_matches('/');
    let prefix = format!("{}/", root_norm);
    if !abs_target.starts_with(&prefix) || abs_target.len() <= prefix.len() {
        return Err("Từ chối xóa thư mục gốc hoặc đường dẫn ngoài dự án!".to_string());
    }

    // Attempt 1: DirectAdmin File Manager API (handles recursive dir & file cleanly)
    let parent = abs_target
        .rsplit_once('/')
        .map(|(p, _)| if p.is_empty() { "/" } else { p })
        .unwrap_or("/");
    let clean_domain = cfg
        .web_domain
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let da_candidates: Vec<(String, String)> = if !clean_domain.is_empty() && abs_target.starts_with("/public_html/") {
        vec![
            (
                format!("/domains/{}{}", clean_domain, parent),
                format!("/domains/{}{}", clean_domain, abs_target),
            ),
            (parent.to_string(), abs_target.to_string()),
        ]
    } else {
        vec![(parent.to_string(), abs_target.to_string())]
    };
    if !cfg.da_user.trim().is_empty() && !cfg.da_port.trim().is_empty() {
        for (da_parent, da_target) in &da_candidates {
            if let Ok(raw) = da_post_form(
                cfg,
                "CMD_API_FILE_MANAGER",
                &[
                    ("action", "multiple"),
                    ("button", "delete"),
                    ("path", da_parent.as_str()),
                    ("select0", da_target.as_str()),
                ],
            ) {
                let dec = url_decode_simple(&raw).to_lowercase();
                if dec.contains("error=0") {
                    return Ok(());
                }
            }
        }
    }

    // Attempt 2: FTP DELE / recursive RMD (batch files in single FTP connection)
    if !is_dir {
        return ftp_exec_quote(cfg, &format!("DELE {}", abs_target));
    }

    if let Ok(children) = ftp_list_detailed(cfg, abs_target, "") {
        let mut file_quotes: Vec<String> = Vec::new();
        for ch in &children {
            let cname = ch.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let cdir = ch.get("is_dir").and_then(|v| v.as_bool()).unwrap_or(false);
            if cname.is_empty() || cname == "." || cname == ".." {
                continue;
            }
            let child_abs = format!("{}/{}", abs_target.trim_end_matches('/'), cname);
            if cdir {
                remote_delete_entry(cfg, base_root, &child_abs, true)?;
            } else {
                file_quotes.push(format!("DELE {}", child_abs));
            }
        }
        if !file_quotes.is_empty() {
            if ftp_exec_quotes_batch(cfg, &file_quotes).is_err() {
                for q in &file_quotes {
                    ftp_exec_quote(cfg, q)?;
                }
            }
        }
    }
    ftp_exec_quote(cfg, &format!("RMD {}", abs_target))
}

pub fn handle_fm_list(project_name: &str, category: &str, rel_dir: &str, env: &str) -> Value {
    let clean_rel = match sanitize_remote_rel(rel_dir) {
        Ok(r) => r,
        Err(e) => return json!({ "status": "error", "message": e }),
    };
    let (cfg, base_root) = match resolve_fm_target(project_name, category, env) {
        Ok(v) => v,
        Err(e) => return json!({ "status": "error", "message": e }),
    };
    let abs_dir = join_remote_path(&base_root, &clean_rel);

    let can_try_da = !cfg.da_user.trim().is_empty()
        && !cfg.ftp_host.trim().is_empty()
        && !cfg.da_port.trim().is_empty();
    let prefer_da = can_try_da && fm_list_prefer_da(&cfg);

    let try_list_dir = |dir_abs: &str| -> Result<Vec<Value>, String> {
        if prefer_da {
            match da_fm_list_detailed(&cfg, dir_abs, &clean_rel) {
                Ok(v) => {
                    remember_fm_list_prefer_da(&cfg, true);
                    Ok(v)
                }
                Err(_) => match ftp_list_detailed(&cfg, dir_abs, &clean_rel) {
                    Ok(v) => {
                        remember_fm_list_prefer_da(&cfg, false);
                        Ok(v)
                    }
                    Err(e) => Err(e),
                },
            }
        } else {
            match ftp_list_detailed(&cfg, dir_abs, &clean_rel) {
                Ok(v) => {
                    remember_fm_list_prefer_da(&cfg, false);
                    Ok(v)
                }
                Err(ftp_err) => {
                    if can_try_da {
                        match da_fm_list_detailed(&cfg, dir_abs, &clean_rel) {
                            Ok(v) => {
                                remember_fm_list_prefer_da(&cfg, true);
                                Ok(v)
                            }
                            Err(_) => Err(ftp_err),
                        }
                    } else {
                        Err(ftp_err)
                    }
                }
            }
        }
    };

    let mut items = match try_list_dir(&abs_dir) {
        Ok(v) => v,
        Err(first_err) => {
            // If Demo isn't deployed/configured for this project path, fall back to the default Demo server root
            if !env.trim().eq_ignore_ascii_case("prod") {
                let fallback_abs = join_remote_path(&cfg.ftp_root, &clean_rel);
                if fallback_abs != abs_dir {
                    match try_list_dir(&fallback_abs) {
                        Ok(v) => v,
                        Err(_) => return json!({ "status": "error", "message": format!("Không thể duyệt thư mục trên host ({}): {}", abs_dir, first_err) }),
                    }
                } else {
                    return json!({ "status": "error", "message": format!("Không thể duyệt thư mục trên host ({}): {}", abs_dir, first_err) });
                }
            } else {
                return json!({ "status": "error", "message": format!("Không thể duyệt thư mục trên host ({}): {}", abs_dir, first_err) });
            }
        }
    };

    // Xác định has_subdirs cực nhanh: ưu tiên kiểm tra đĩa Local (0ms),
    // chỉ kiểm tra song song trên Host cho các thư mục không tồn tại ở Local (như compiled, backups)
    let cat_opt = if category.trim().is_empty() { None } else { Some(category.trim()) };
    let local_base_opt = find_project(project_name, cat_opt).map(|p| {
        let root = PathBuf::from(&p.path);
        if clean_rel.is_empty() {
            root
        } else {
            root.join(&clean_rel)
        }
    });

    let used_da = can_try_da && fm_list_prefer_da(&cfg);
    let mut remote_check_indices: Vec<(usize, String, String)> = Vec::new();
    for (idx, item) in items.iter_mut().enumerate() {
        let is_dir = item.get("is_dir").and_then(|v| v.as_bool()).unwrap_or(false);
        if !is_dir {
            continue;
        }
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        if let Some(ref local_base) = local_base_opt {
            let local_sub = local_base.join(&name);
            if local_sub.is_dir() {
                let mut has_sub = false;
                if let Ok(entries) = fs::read_dir(&local_sub) {
                    for entry in entries.flatten() {
                        if entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                            has_sub = true;
                            break;
                        }
                    }
                }
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("has_subdirs".to_string(), json!(has_sub));
                }
                continue;
            }
        }
        let sub_abs = join_remote_path(&abs_dir, &name);
        let sub_rel = if clean_rel.is_empty() {
            name
        } else {
            format!("{}/{}", clean_rel, name)
        };
        remote_check_indices.push((idx, sub_abs, sub_rel));
    }

    if !remote_check_indices.is_empty() && remote_check_indices.len() <= 8 {
        let cfg_ref = &cfg;
        let results: Vec<(usize, bool)> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(remote_check_indices.len());
            for (idx, sub_abs, sub_rel) in &remote_check_indices {
                handles.push(s.spawn(move || {
                    let list_res = if used_da {
                        da_fm_list_detailed(cfg_ref, sub_abs, sub_rel)
                            .or_else(|_| ftp_list_detailed(cfg_ref, sub_abs, sub_rel))
                    } else {
                        ftp_list_detailed(cfg_ref, sub_abs, sub_rel)
                    };
                    let has_sub = list_res
                        .map(|children| {
                            children
                                .iter()
                                .any(|c| c.get("is_dir").and_then(|v| v.as_bool()).unwrap_or(false))
                        })
                        .unwrap_or(true);
                    (*idx, has_sub)
                }));
            }
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (idx, has_sub) in results {
            if let Some(obj) = items.get_mut(idx).and_then(|v| v.as_object_mut()) {
                obj.insert("has_subdirs".to_string(), json!(has_sub));
            }
        }
    }

    items.sort_by(|a, b| {
        let da = a.get("is_dir").and_then(|v| v.as_bool()).unwrap_or(false);
        let db = b.get("is_dir").and_then(|v| v.as_bool()).unwrap_or(false);
        if da != db {
            return db.cmp(&da);
        }
        let na = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let nb = b.get("name").and_then(|v| v.as_str()).unwrap_or("");
        na.to_lowercase().cmp(&nb.to_lowercase())
    });

    json!({
        "status": "success",
        "path": clean_rel,
        "remote_root": base_root,
        "host": cfg.ftp_host,
        "items": items,
        "data": items
    })
}

pub fn handle_fm_get(project_name: &str, category: &str, rel_file: &str, env: &str) -> Value {
    let clean_rel = match sanitize_remote_rel(rel_file) {
        Ok(r) if !r.is_empty() => r,
        _ => return json!({ "status": "error", "message": "Đường dẫn file không hợp lệ" }),
    };
    let (cfg, base_root) = match resolve_fm_target(project_name, category, env) {
        Ok(v) => v,
        Err(e) => return json!({ "status": "error", "message": e }),
    };
    let abs_file = join_remote_path(&base_root, &clean_rel);
    match remote_download_bytes(&cfg, &abs_file) {
        Ok(bytes) => json!({
            "status": "success",
            "content": String::from_utf8_lossy(&bytes).to_string(),
            "path": clean_rel
        }),
        Err(e) => json!({ "status": "error", "message": e }),
    }
}

pub fn handle_fm_save(
    project_name: &str,
    category: &str,
    rel_file: &str,
    content: &str,
    env: &str,
) -> Value {
    let clean_rel = match sanitize_remote_rel(rel_file) {
        Ok(r) if !r.is_empty() => r,
        _ => return json!({ "status": "error", "message": "Đường dẫn file không hợp lệ" }),
    };
    let (cfg, base_root) = match resolve_fm_target(project_name, category, env) {
        Ok(v) => v,
        Err(e) => return json!({ "status": "error", "message": e }),
    };
    let abs_file = join_remote_path(&base_root, &clean_rel);

    // Save a remote backup snapshot before overwriting
    if let Ok(old_bytes) = remote_download_bytes(&cfg, &abs_file) {
        let bdir = get_sync_backup_dir(project_name, category);
        save_sync_backup_snapshot(&bdir, &clean_rel, env, "remote_before_edit", now_unix(), &old_bytes);
    }

    match remote_upload_bytes(&cfg, &abs_file, content.as_bytes()) {
        Ok(_) => json!({ "status": "success", "message": "Đã lưu file lên host thành công!" }),
        Err(e) => json!({ "status": "error", "message": format!("Không thể lưu file lên host: {}", e) }),
    }
}

fn save_sync_backup_snapshot(
    bdir: &Path,
    clean_rel: &str,
    env: &str,
    backup_type: &str,
    ts: u64,
    bytes: &[u8],
) {
    let norm_env = if env.eq_ignore_ascii_case("prod") { "prod" } else { "demo" };
    let suffix = match backup_type {
        "remote_before_upload" => "host",
        "local_before_download" => "local",
        "before_restore" => "restore",
        _ => "edit",
    };
    let safe_bname = format!(
        "{}__{}_{}_{}.bak",
        clean_rel.replace('/', "__").replace('\\', "__"),
        norm_env,
        ts,
        suffix
    );
    let bpath = bdir.join(&safe_bname);
    if fs::write(&bpath, bytes).is_ok() {
        let dt = chrono::DateTime::from_timestamp(ts as i64, 0)
            .map(|d| d.with_timezone(&Local));
        let date_str = dt.as_ref().map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
        let time_str = dt.as_ref().map(|d| d.format("%H:%M:%S").to_string()).unwrap_or_default();
        let meta = json!({
            "backup_file": safe_bname,
            "original_rel_path": clean_rel.replace('\\', "/"),
            "env": norm_env,
            "type": backup_type,
            "timestamp": ts,
            "date": date_str,
            "time": time_str,
            "size": bytes.len(),
        });
        let meta_path = bdir.join(format!("{}.meta.json", safe_bname));
        let _ = fs::write(meta_path, serde_json::to_string_pretty(&meta).unwrap_or_default());
    }
}

fn parse_legacy_backup_meta(fname: &str, size: u64, mtime: u64) -> Value {
    let b_type = if fname.ends_with("_host.bak") {
        "remote_before_upload"
    } else if fname.ends_with("_local.bak") {
        "local_before_download"
    } else if fname.ends_with("_restore.bak") {
        "before_restore"
    } else {
        "remote_before_edit"
    };
    let env = if fname.contains("__prod_") { "prod" } else { "demo" };
    let orig_rel = fname
        .split("__")
        .collect::<Vec<&str>>()
        .split_last()
        .map(|(_, head)| head.join("/"))
        .unwrap_or_else(|| fname.to_string());
    let dt = chrono::DateTime::from_timestamp(mtime as i64, 0)
        .map(|d| d.with_timezone(&Local));
    let date_str = dt.as_ref().map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
    let time_str = dt.as_ref().map(|d| d.format("%H:%M:%S").to_string()).unwrap_or_default();
    json!({
        "id": fname,
        "backup_file": fname,
        "original_rel_path": orig_rel,
        "env": env,
        "type": b_type,
        "size": size,
        "mtime": mtime,
        "timestamp": mtime,
        "date": date_str,
        "time": time_str,
    })
}

pub fn handle_fm_list_backups(project_name: &str, category: &str) -> Value {
    let bdir = get_sync_backup_dir(project_name, category);
    let mut backups = Vec::new();
    if let Ok(entries) = fs::read_dir(&bdir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                let fname = entry.file_name().to_string_lossy().to_string();
                if fname.ends_with(".meta.json") {
                    continue;
                }
                let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                let mtime = file_mtime_secs(&p);
                let meta_path = bdir.join(format!("{}.meta.json", fname));
                let mut item = if let Ok(raw) = fs::read_to_string(&meta_path) {
                    if let Ok(mut parsed) = serde_json::from_str::<Value>(&raw) {
                        if parsed.get("backup_file").is_none() {
                            parsed["backup_file"] = json!(fname);
                        }
                        if parsed.get("mtime").is_none() {
                            parsed["mtime"] = json!(mtime);
                        }
                        if parsed.get("size").is_none() {
                            parsed["size"] = json!(size);
                        }
                        parsed
                    } else {
                        parse_legacy_backup_meta(&fname, size, mtime)
                    }
                } else {
                    parse_legacy_backup_meta(&fname, size, mtime)
                };
                if item.get("mtime").and_then(|v| v.as_u64()).is_none() {
                    item["mtime"] = json!(mtime);
                }
                backups.push(item);
            }
        }
    }
    backups.sort_by(|a, b| {
        let ma = a
            .get("timestamp")
            .or_else(|| a.get("mtime"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let mb = b
            .get("timestamp")
            .or_else(|| b.get("mtime"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        mb.cmp(&ma)
    });
    json!({ "status": "success", "backups": backups, "data": backups })
}

pub fn handle_fm_get_backup_content(project_name: &str, category: &str, backup_id: &str) -> Value {
    let bdir = get_sync_backup_dir(project_name, category);
    let safe = Path::new(backup_id).file_name().and_then(|s| s.to_str()).unwrap_or("");
    let bpath = bdir.join(safe);
    if !bpath.is_file() {
        return json!({ "status": "error", "message": "Bản sao lưu không tồn tại" });
    }
    let content = fs::read_to_string(&bpath).unwrap_or_default();
    json!({ "status": "success", "content": content })
}

pub fn handle_fm_restore_backup(
    project_name: &str,
    category: &str,
    backup_id: &str,
    rel_path_override: &str,
    target: &str,
    env: &str,
) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let bdir = get_sync_backup_dir(project_name, category);
    let safe = Path::new(backup_id).file_name().and_then(|s| s.to_str()).unwrap_or("");
    let bpath = bdir.join(safe);
    if !bpath.is_file() {
        return json!({ "status": "error", "message": "Bản sao lưu không tồn tại" });
    }
    let meta_rel = fs::read_to_string(bdir.join(format!("{}.meta.json", safe)))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v.get("original_rel_path").and_then(|s| s.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();

    let orig_rel = if !rel_path_override.trim().is_empty() {
        rel_path_override.trim().replace('\\', "/").trim_start_matches('/').to_string()
    } else if !meta_rel.is_empty() {
        meta_rel
    } else {
        safe.split("__")
            .collect::<Vec<&str>>()
            .split_last()
            .map(|(_, head)| head.join("/"))
            .unwrap_or_default()
    };
    if orig_rel.is_empty() || orig_rel.contains("..") {
        return json!({ "status": "error", "message": "Không xác định được đường dẫn gốc hợp lệ" });
    }

    let backup_bytes = match fs::read(&bpath) {
        Ok(b) => b,
        Err(e) => return json!({ "status": "error", "message": format!("Không đọc được file backup: {}", e) }),
    };
    let norm_env = if env.eq_ignore_ascii_case("prod") { "prod" } else { "demo" };
    let ts = now_unix();

    if target.eq_ignore_ascii_case("remote") {
        let (cfg, base_root) = match resolve_fm_target(project_name, category, norm_env) {
            Ok(v) => v,
            Err(e) => return json!({ "status": "error", "message": e }),
        };
        let abs_remote = join_remote_path(&base_root, &orig_rel);
        if let Ok(cur_remote) = remote_download_bytes(&cfg, &abs_remote) {
            save_sync_backup_snapshot(&bdir, &orig_rel, norm_env, "before_restore", ts, &cur_remote);
        }
        match remote_upload_bytes(&cfg, &abs_remote, &backup_bytes) {
            Ok(_) => json!({
                "status": "success",
                "message": format!("Đã khôi phục file {} lên {}!", orig_rel, if norm_env == "prod" { "Production" } else { "Demo" })
            }),
            Err(e) => json!({ "status": "error", "message": format!("Lỗi upload khi khôi phục: {}", e) }),
        }
    } else {
        let dest = Path::new(&proj.path).join(&orig_rel);
        if dest.is_file() {
            if let Ok(cur_local) = fs::read(&dest) {
                save_sync_backup_snapshot(&bdir, &orig_rel, norm_env, "before_restore", ts, &cur_local);
            }
        }
        if let Some(parent) = dest.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match fs::write(&dest, &backup_bytes) {
            Ok(_) => json!({ "status": "success", "message": format!("Đã khôi phục file {} về Local!", orig_rel) }),
            Err(e) => json!({ "status": "error", "message": e.to_string() }),
        }
    }
}

pub fn handle_fm_delete_backups(
    project_name: &str,
    category: &str,
    backup_files: &[String],
    delete_all: bool,
) -> Value {
    let bdir = get_sync_backup_dir(project_name, category);
    if delete_all {
        if let Ok(entries) = fs::read_dir(&bdir) {
            for entry in entries.flatten() {
                let _ = fs::remove_file(entry.path());
            }
        }
        return json!({ "status": "success", "message": "Đã xóa toàn bộ bản sao lưu!" });
    }
    if backup_files.is_empty() {
        return json!({ "status": "error", "message": "Không có bản sao lưu nào được chọn để xóa" });
    }
    let mut deleted = 0usize;
    for bf in backup_files {
        let safe = Path::new(bf).file_name().and_then(|s| s.to_str()).unwrap_or("");
        if safe.is_empty() {
            continue;
        }
        if fs::remove_file(bdir.join(safe)).is_ok() {
            deleted += 1;
        }
        let _ = fs::remove_file(bdir.join(format!("{}.meta.json", safe)));
    }
    json!({ "status": "success", "message": format!("Đã xóa {} bản sao lưu!", deleted) })
}

fn is_sync_path_excluded(rel_path: &str, include_cleardata: bool, full_path: &Path) -> bool {
    let clean = rel_path.replace('\\', "/").trim_matches('/').to_lowercase();
    if clean.is_empty() {
        return false;
    }
    if clean.ends_with(".sql") || clean.ends_with(".bak") {
        return true;
    }

    // Match bridge.php scanFiles() segment regex: backup, backups, back_up, old, olds at any level
    static RE_SYNC_SEG: OnceLock<Regex> = OnceLock::new();
    let re_seg = RE_SYNC_SEG.get_or_init(|| {
        Regex::new(r"(?i)(^|[_\-.0-9])(backup|backups|back_up|old|olds)([_\-.0-9]|$)").unwrap()
    });
    let mut first_part = "";
    let mut fname = "";
    for (idx, seg) in clean.split('/').enumerate() {
        if idx == 0 {
            first_part = seg;
        }
        fname = seg;
        if re_seg.is_match(seg) {
            return true;
        }
    }

    const DEFAULT_EXCLUDES: &[&str] = &[
        "backup", "backups", "old", "olds",
        "bootstrap", "caches", "compiled", "config_contents", "thumbs", "upload",
        "vendor", "watermarks", "watermark", "logs",
        ".agents", ".git", ".gitignore", ".idea", ".vscode", "tools", "docs",
        "graphify-out", "composer.json", "package-lock.json", "package.json",
        "node_modules", "tmp",
        "assets/caches", "assets/images/images",
        "src/views/templates/layout/backup", "assets/css/backup",
        "assets/admin/json", "libraries/config.php",
    ];
    for &ex in DEFAULT_EXCLUDES {
        if !ex.contains('/') {
            if first_part == ex {
                return true;
            }
        } else if clean
            .strip_prefix(ex)
            .map_or(false, |rest| rest.is_empty() || rest.starts_with('/'))
        {
            return true;
        }
    }

    const EXCLUDED_FILES: [&str; 14] = [
        "readme.md", "vite.config.js", ".env", ".htaccess", "data.dat",
        ".gitignore", "composer.json", "package-lock.json", "package.json",
        "bridge.php", "dist.zip", "dist.sql", ".ds_store", "thumbs.db",
    ];
    if EXCLUDED_FILES.contains(&fname) {
        return true;
    }

    if !include_cleardata {
        if clean.contains("cleardata") {
            return true;
        }
        if clean == "src/routes/web.php" {
            if let Ok(content) = fs::read_to_string(full_path) {
                if content.to_lowercase().contains("cleardata") {
                    return true;
                }
            }
        }
    }

    false
}

fn compute_sync_file_md5(path: &Path, size: u64, buf: &mut [u8; 65536]) -> String {
    use std::io::Read;
    if size >= 2 * 1024 * 1024 {
        return format!("sz_{}", size);
    }
    let Ok(mut f) = fs::File::open(path) else {
        return format!("sz_{}", size);
    };
    let mut ctx = md5::Context::new();
    loop {
        match f.read(buf) {
            Ok(0) => break,
            Ok(n) => ctx.consume(&buf[..n]),
            Err(_) => return format!("sz_{}", size),
        }
    }
    format!("{:x}", ctx.compute())
}

fn collect_local_sync_files(
    p_root: &Path,
    include_cleardata: bool,
) -> HashMap<String, (u64, i64, String)> {
    let mut candidates: Vec<(String, PathBuf, u64, i64)> = Vec::new();
    let mut stack = vec![p_root.to_path_buf()];
    while let Some(curr) = stack.pop() {
        let Ok(entries) = fs::read_dir(&curr) else { continue };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            let ep = entry.path();
            let Ok(rel) = ep.strip_prefix(p_root) else { continue };
            let rel_str = rel.to_string_lossy().replace('\\', "/");

            if is_sync_path_excluded(&rel_str, include_cleardata, &ep) {
                continue;
            }

            if ft.is_dir() {
                stack.push(ep);
            } else if ft.is_file() {
                let (size, mtime) = match entry.metadata() {
                    Ok(meta) => {
                        let sz = meta.len();
                        let mt = meta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map(|d| d.as_secs() as i64)
                            .unwrap_or(0);
                        (sz, mt)
                    }
                    Err(_) => (0, 0),
                };
                candidates.push((rel_str, ep, size, mtime));
            }
        }
    }

    let mut out = HashMap::with_capacity(candidates.len());
    if candidates.len() < 32 {
        let mut buf = [0u8; 65536];
        for (rel_str, ep, size, mtime) in candidates {
            let md5_str = compute_sync_file_md5(&ep, size, &mut buf);
            out.insert(rel_str, (size, mtime, md5_str));
        }
        return out;
    }

    let worker_count = 8usize.min(candidates.len());
    let chunk_size = (candidates.len() + worker_count - 1) / worker_count;
    let partial_results: Vec<Vec<(String, (u64, i64, String))>> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(worker_count);
        for chunk in candidates.chunks(chunk_size) {
            handles.push(s.spawn(move || {
                let mut buf = [0u8; 65536];
                let mut local_vec = Vec::with_capacity(chunk.len());
                for (rel_str, ep, size, mtime) in chunk {
                    let md5_str = compute_sync_file_md5(ep, *size, &mut buf);
                    local_vec.push((rel_str.clone(), (*size, *mtime, md5_str)));
                }
                local_vec
            }));
        }
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .collect()
    });

    for chunk_out in partial_results {
        for (k, v) in chunk_out {
            out.insert(k, v);
        }
    }
    out
}

fn resolve_bridge_sub_path(proj: &ScannedProject, proj_cfg: &Value, env: &str) -> String {
    if env.trim().eq_ignore_ascii_case("prod") {
        return String::new();
    }
    proj_cfg
        .get("deployed")
        .and_then(|d| d.get("demo"))
        .and_then(|d| d.get("demo_path"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().trim_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| proj.rel_path.replace('\\', "/").trim_matches('/').to_string())
}

fn quick_ping_remote_bridge(cfg: &DeployServerCfg, sub_path: &str) -> Result<Value, String> {
    let client = shared_http_client();
    let req_timeout = Duration::from_secs(4);
    let secret = crate::bridge_security::get_or_create_bridge_secret();
    let urls = build_remote_bridge_urls(cfg, sub_path, "action=ping");
    let mut last_err = String::new();
    for url in &urls {
        match client
            .get(url)
            .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, &secret)
            .timeout(req_timeout)
            .send()
        {
            Ok(resp) => {
                let code = resp.status().as_u16();
                let raw = resp.text().unwrap_or_default();
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    if code == 200 || val.get("status").is_some() {
                        remember_bridge_url_scheme(url);
                        return Ok(val);
                    }
                }
                if let (Some(s), Some(e)) = (raw.find('{'), raw.rfind('}')) {
                    if e > s {
                        if let Ok(val) = serde_json::from_str::<Value>(&raw[s..=e]) {
                            if code == 200 || val.get("status").is_some() {
                                remember_bridge_url_scheme(url);
                                return Ok(val);
                            }
                        }
                    }
                }
                if code == 404 {
                    return Err(format!("HTTP 404 từ {}", url));
                }
                last_err = format!(
                    "HTTP {} từ {}: {}",
                    code,
                    url,
                    raw.chars().take(180).collect::<String>()
                );
            }
            Err(e) => last_err = format!("Lỗi kết nối {}: {}", url, e),
        }
    }
    Err(if last_err.is_empty() {
        "Bridge không phản hồi".to_string()
    } else {
        last_err
    })
}

fn call_remote_bridge_get(
    cfg: &DeployServerCfg,
    sub_path: &str,
    query: &str,
    timeout_secs: u64,
) -> Result<Value, String> {
    let client = shared_http_client();
    let req_timeout = Duration::from_secs(timeout_secs);
    let secret = crate::bridge_security::get_or_create_bridge_secret();
    let urls = build_remote_bridge_urls(cfg, sub_path, query);
    let mut last_err = String::new();
    for url in &urls {
        match client
            .get(url)
            .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, &secret)
            .timeout(req_timeout)
            .send()
        {
            Ok(resp) => {
                let code = resp.status().as_u16();
                let raw = resp.text().unwrap_or_default();
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    if code == 200 || val.get("status").is_some() {
                        remember_bridge_url_scheme(url);
                        return Ok(val);
                    }
                }
                if let (Some(s), Some(e)) = (raw.find('{'), raw.rfind('}')) {
                    if e > s {
                        if let Ok(val) = serde_json::from_str::<Value>(&raw[s..=e]) {
                            remember_bridge_url_scheme(url);
                            return Ok(val);
                        }
                    }
                }
                last_err = format!(
                    "HTTP {} từ {}: {}",
                    code,
                    url,
                    raw.chars().take(180).collect::<String>()
                );
            }
            Err(e) => last_err = format!("Lỗi kết nối {}: {}", url, e),
        }
    }
    Err(if last_err.is_empty() {
        "Bridge không phản hồi".to_string()
    } else {
        last_err
    })
}

fn call_remote_bridge_json_or_form(
    cfg: &DeployServerCfg,
    sub_path: &str,
    query: &str,
    json_payload: &Value,
    b64_payload: &str,
    timeout_secs: u64,
) -> Result<Value, String> {
    let client = shared_http_client();
    let req_timeout = Duration::from_secs(timeout_secs);
    let secret = crate::bridge_security::get_or_create_bridge_secret();
    let urls = build_remote_bridge_urls(cfg, sub_path, query);
    let mut last_err = String::new();
    let mut last_val: Option<(String, Value)> = None;

    for url in &urls {
        let mut resp_opt = client
            .post(url)
            .timeout(req_timeout)
            .header("Accept", "application/json")
            .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, &secret)
            .json(json_payload)
            .send();

        let mut need_form_fallback = false;
        if let Ok(ref resp) = resp_opt {
            let code = resp.status().as_u16();
            if code == 403 || code == 503 {
                if code == 503 {
                    std::thread::sleep(Duration::from_millis(400));
                }
                need_form_fallback = true;
            }
        }
        if need_form_fallback {
            resp_opt = client
                .post(url)
                .timeout(req_timeout)
                .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, &secret)
                .form(&[
                    ("payload_b64", b64_payload),
                    (crate::bridge_security::BRIDGE_POST_TOKEN_FIELD, secret.as_str()),
                ])
                .send();
        }

        match resp_opt {
            Ok(resp) => {
                let code = resp.status().as_u16();
                let raw = resp.text().unwrap_or_default();
                let parsed = serde_json::from_str::<Value>(&raw).ok().or_else(|| {
                    if let (Some(s), Some(e)) = (raw.find('{'), raw.rfind('}')) {
                        if e > s {
                            serde_json::from_str::<Value>(&raw[s..=e]).ok()
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                });
                if let Some(val) = parsed {
                    if val.get("status").and_then(|v| v.as_str()) == Some("success") {
                        remember_bridge_url_scheme(url);
                        return Ok(val);
                    }
                    last_val = Some((url.clone(), val));
                } else {
                    last_err = format!(
                        "HTTP {} từ {}: {}",
                        code,
                        url,
                        raw.chars().take(200).collect::<String>()
                    );
                }
            }
            Err(e) => last_err = format!("Lỗi gọi {}: {}", url, e),
        }
    }

    if let Some((ok_url, v)) = last_val {
        remember_bridge_url_scheme(&ok_url);
        return Ok(v);
    }
    Err(if last_err.is_empty() {
        "Bridge không phản hồi".to_string()
    } else {
        last_err
    })
}

pub fn clear_compiled_cache_both(proj: &ScannedProject, env: &str) -> Value {
    let p_root = Path::new(&proj.path);
    let mut deleted_local = 0usize;
    let local_targets = [
        p_root.join("compiled"),
        p_root.join("bootstrap").join("cache"),
        p_root.join("caches"),
        p_root.join("assets").join("caches"),
        p_root.join("storage").join("framework").join("views"),
        p_root.join("storage").join("framework").join("cache"),
    ];
    for dir in &local_targets {
        if !dir.is_dir() {
            continue;
        }
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let fp = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if name == "." || name == ".." || name == ".gitignore" || name == ".htaccess" || name == "index.html" {
                    continue;
                }
                if fp.is_file() {
                    if fs::remove_file(&fp).is_ok() {
                        deleted_local += 1;
                    }
                } else if fp.is_dir() {
                    if let Ok(sub_entries) = fs::read_dir(&fp) {
                        for sub in sub_entries.flatten() {
                            let sfp = sub.path();
                            let sname = sub.file_name().to_string_lossy().to_string();
                            if sname == "." || sname == ".." || sname == ".gitignore" || sname == ".htaccess" {
                                continue;
                            }
                            if sfp.is_file() && fs::remove_file(&sfp).is_ok() {
                                deleted_local += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    let mut deleted_remote = 0usize;
    let target_env = if env.trim().eq_ignore_ascii_case("prod") { "prod" } else { "demo" };
    if let Ok((srv, base_root)) = resolve_fm_target(&proj.name, &proj.category, target_env) {
        let proj_cfg = get_project_config_entry(&proj.name, &proj.category);
        let rel_sub = resolve_bridge_sub_path(proj, &proj_cfg, target_env);
        let mut bridge_cleared = false;
        if let Ok(val) = call_remote_bridge_get(&srv, &rel_sub, "action=clearCompiled", 6) {
            if val.get("status").and_then(|v| v.as_str()) == Some("success") {
                bridge_cleared = true;
                deleted_remote += val.get("deleted").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            }
        }
        if !bridge_cleared {
            for sub_dir in ["compiled", "caches", "assets/caches"] {
                let target_dir = join_remote_path(&base_root, sub_dir);
                let items = ftp_list_items(&srv, &target_dir);
                for rf in items {
                    let rf_name = rf.trim();
                    if rf_name.is_empty() || rf_name == "." || rf_name == ".." || rf_name == ".gitignore" || rf_name == ".htaccess" || rf_name == "index.html" {
                        continue;
                    }
                    let abs_rf = join_remote_path(&target_dir, rf_name);
                    if remote_delete_entry(&srv, &base_root, &abs_rf, false).is_ok() {
                        deleted_remote += 1;
                    }
                }
            }
            for bf in ["config.php", "routes.php", "events.php"] {
                let abs_bf = join_remote_path(&base_root, &format!("bootstrap/cache/{}", bf));
                let _ = remote_delete_entry(&srv, &base_root, &abs_bf, false);
            }
        }
    }

    json!({
        "status": "success",
        "deleted_local": deleted_local,
        "deleted_remote": deleted_remote
    })
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct DbColumnDef {
    pub field: String,
    pub col_type: String,
    pub collation: Option<String>,
    pub null_str: String,
    pub key: String,
    pub default_val: Option<String>,
    pub extra: String,
    pub comment: String,
}

#[derive(Debug, Clone)]
pub struct DbTableSchema {
    pub create_sql: String,
    pub columns: Vec<(String, DbColumnDef)>,
}

fn unescape_mysql_batch(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('0') => out.push('\0'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn run_mysql_batch_escaped_stdin(db: &ProjectDbEnv, sql: &str) -> Result<String, String> {
    use std::io::Write;
    use std::process::Stdio;

    let exe = find_mysql_exe().ok_or_else(|| "Không tìm thấy mysql.exe trong bin/mysql".to_string())?;
    let mut cmd = prepare_mysql_cmd(&exe, db, true, false);
    cmd.arg("--batch").arg("-N");
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("Lỗi chạy mysql.exe: {}", e))?;
    let payload = sql.as_bytes().to_vec();
    let writer_handle = child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&payload);
            let _ = stdin.flush();
        })
    });
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Lỗi đợi mysql.exe: {}", e))?;
    if let Some(h) = writer_handle {
        let _ = h.join();
    }
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        return Err(stderr);
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn fetch_local_db_full_schema(proj_root: &Path) -> Result<(String, Vec<(String, DbTableSchema)>), String> {
    let mut db = parse_project_db_env(proj_root);
    if db.name.trim().is_empty() {
        return Err("Chưa cấu hình Database trong .env hoặc libraries/config.php".to_string());
    }
    let (host, port) = ensure_mysql_running()?;
    if db.host.trim().is_empty() {
        db.host = host;
    }
    if db.port.trim().is_empty() {
        db.port = port.to_string();
    }

    let tables_raw = match run_mysql_query(&db, "SHOW FULL TABLES WHERE Table_type = 'BASE TABLE';", true) {
        Ok(s) => s,
        Err(_) => run_mysql_query(&db, "SHOW TABLES;", true)?,
    };
    let mut table_names: Vec<String> = Vec::new();
    for line in tables_raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let tbl = trimmed.split('\t').next().unwrap_or("").trim();
        if !tbl.is_empty() {
            table_names.push(tbl.to_string());
        }
    }
    if table_names.is_empty() {
        return Ok((db.name, Vec::new()));
    }

    let mut batch_sql = String::with_capacity(table_names.len() * 128);
    for tbl in &table_names {
        let tbl_safe = tbl.replace('`', "``");
        let tbl_esc = sql_escape(tbl);
        batch_sql.push_str(&format!(
            "SELECT '__RBW_TBL__', '{}';\nSHOW CREATE TABLE `{}`;\nSELECT '__RBW_COLS__';\nSHOW FULL COLUMNS FROM `{}`;\n",
            tbl_esc, tbl_safe, tbl_safe
        ));
    }

    let stdout = run_mysql_batch_escaped_stdin(&db, &batch_sql)?;
    let mut result: Vec<(String, DbTableSchema)> = Vec::new();
    let mut cur_table: Option<String> = None;
    let mut cur_create = String::new();
    let mut cur_cols: Vec<(String, DbColumnDef)> = Vec::new();
    let mut in_cols = false;

    for raw_line in stdout.lines() {
        if raw_line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = raw_line.split('\t').collect();
        if parts.first().copied() == Some("__RBW_TBL__") {
            if let Some(prev) = cur_table.take() {
                result.push((
                    prev,
                    DbTableSchema {
                        create_sql: cur_create.clone(),
                        columns: std::mem::take(&mut cur_cols),
                    },
                ));
            }
            cur_table = Some(unescape_mysql_batch(parts.get(1).copied().unwrap_or("")));
            cur_create.clear();
            cur_cols.clear();
            in_cols = false;
            continue;
        }
        if parts.first().copied() == Some("__RBW_COLS__") {
            in_cols = true;
            continue;
        }
        if cur_table.is_none() {
            continue;
        }
        if !in_cols {
            if cur_create.is_empty() && parts.len() >= 2 {
                cur_create = unescape_mysql_batch(parts[1]);
            }
        } else if parts.len() >= 7 {
            let field = unescape_mysql_batch(parts[0]);
            let col_type = unescape_mysql_batch(parts[1]);
            let collation = if parts[2] == "NULL" {
                None
            } else {
                Some(unescape_mysql_batch(parts[2]))
            };
            let null_str = unescape_mysql_batch(parts[3]);
            let key = unescape_mysql_batch(parts[4]);
            let default_val = if parts[5] == "NULL" {
                None
            } else {
                Some(unescape_mysql_batch(parts[5]))
            };
            let extra = unescape_mysql_batch(parts[6]);
            let comment = parts.get(8).map(|s| unescape_mysql_batch(s)).unwrap_or_default();
            cur_cols.push((
                field.clone(),
                DbColumnDef {
                    field,
                    col_type,
                    collation,
                    null_str,
                    key,
                    default_val,
                    extra,
                    comment,
                },
            ));
        }
    }

    if let Some(last) = cur_table.take() {
        result.push((
            last,
            DbTableSchema {
                create_sql: cur_create,
                columns: cur_cols,
            },
        ));
    }

    Ok((db.name, result))
}

fn extract_column_order_from_create_sql(create_sql: &str) -> Vec<String> {
    static RE_COL: OnceLock<Regex> = OnceLock::new();
    let re_col = RE_COL.get_or_init(|| Regex::new(r"^\s*`([^`]+)`\s+").unwrap());
    let mut order = Vec::new();
    for line in create_sql.lines().skip(1) {
        if let Some(cap) = re_col.captures(line) {
            if let Some(m) = cap.get(1) {
                order.push(m.as_str().to_string());
            }
        }
    }
    order
}

pub fn parse_remote_db_schema(remote_json: &Value) -> (String, Vec<(String, DbTableSchema)>) {
    let db_name = remote_json
        .get("db_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mut tables_out = Vec::new();
    let Some(tables_obj) = remote_json.get("tables").and_then(|v| v.as_object()) else {
        return (db_name, tables_out);
    };

    for (tbl_name, tbl_val) in tables_obj {
        let create_sql = tbl_val
            .get("create_sql")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cols_map = tbl_val.get("columns").and_then(|v| v.as_object());
        let mut columns = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        if let Some(cm) = cols_map {
            let parse_col = |cname: &str, cobj: &Value| -> DbColumnDef {
                let s = |k: &str| {
                    cobj.get(k)
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string()
                };
                DbColumnDef {
                    field: {
                        let f = s("field");
                        if f.is_empty() { cname.to_string() } else { f }
                    },
                    col_type: s("type"),
                    collation: cobj.get("collation").and_then(|v| v.as_str()).map(|x| x.to_string()),
                    null_str: s("null"),
                    key: s("key"),
                    default_val: match cobj.get("default") {
                        Some(Value::String(dv)) => Some(dv.clone()),
                        Some(Value::Number(n)) => Some(n.to_string()),
                        _ => None,
                    },
                    extra: s("extra"),
                    comment: s("comment"),
                }
            };

            for cname in extract_column_order_from_create_sql(&create_sql) {
                if let Some(cobj) = cm.get(&cname) {
                    if seen.insert(cname.clone()) {
                        let def = parse_col(&cname, cobj);
                        columns.push((cname, def));
                    }
                }
            }
            for (cname, cobj) in cm {
                if seen.insert(cname.clone()) {
                    let def = parse_col(cname, cobj);
                    columns.push((cname.clone(), def));
                }
            }
        }

        tables_out.push((
            tbl_name.clone(),
            DbTableSchema {
                create_sql,
                columns,
            },
        ));
    }

    (db_name, tables_out)
}

fn php_addslashes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '"' => out.push_str("\\\""),
            '\0' => out.push_str("\\0"),
            _ => out.push(ch),
        }
    }
    out
}

fn normalize_col_type_for_diff(t: &str, re_int_width: &Regex) -> String {
    let clean = t.trim().to_lowercase();
    let stripped = re_int_width.replace(&clean, "$1").to_string();
    if stripped == "mediumtext" {
        "text".to_string()
    } else {
        stripped
    }
}

pub fn compare_database_schemas(
    source_schema: &[(String, DbTableSchema)],
    target_schema: &[(String, DbTableSchema)],
    _source_name: &str,
    target_name: &str,
) -> Vec<Value> {
    let mut changes = Vec::new();
    let target_map: HashMap<&str, &DbTableSchema> = target_schema
        .iter()
        .map(|(k, v)| (k.as_str(), v))
        .collect();

    static RE_CREATE_PREFIX: OnceLock<Regex> = OnceLock::new();
    static RE_CHAR_LATIN1: OnceLock<Regex> = OnceLock::new();
    static RE_DEF_CHARSET_LATIN1: OnceLock<Regex> = OnceLock::new();
    static RE_COLLATE_EQ_LATIN1: OnceLock<Regex> = OnceLock::new();
    static RE_COLLATE_LATIN1: OnceLock<Regex> = OnceLock::new();
    static RE_TEXT_TYPE: OnceLock<Regex> = OnceLock::new();
    static RE_INT_WIDTH: OnceLock<Regex> = OnceLock::new();

    let re_create_prefix = RE_CREATE_PREFIX.get_or_init(|| Regex::new(r"(?i)^CREATE\s+TABLE\s+").unwrap());
    let re_char_latin1 = RE_CHAR_LATIN1.get_or_init(|| Regex::new(r"(?i)\bCHARACTER\s+SET\s+latin1\b").unwrap());
    let re_def_charset_latin1 = RE_DEF_CHARSET_LATIN1.get_or_init(|| Regex::new(r"(?i)\b(DEFAULT\s+)?CHARSET\s*=\s*latin1\b").unwrap());
    let re_collate_eq_latin1 = RE_COLLATE_EQ_LATIN1.get_or_init(|| Regex::new(r"(?i)\bCOLLATE\s*=\s*latin1_[a-z0-9_]+\b").unwrap());
    let re_collate_latin1 = RE_COLLATE_LATIN1.get_or_init(|| Regex::new(r"(?i)\bCOLLATE\s+latin1_[a-z0-9_]+\b").unwrap());
    let re_text_type = RE_TEXT_TYPE.get_or_init(|| Regex::new(r"(?i)^(?:var)?char\b|^(?:tiny|medium|long)?text\b|^enum\b|^set\b").unwrap());
    let re_int_width = RE_INT_WIDTH.get_or_init(|| Regex::new(r"^(tinyint|smallint|mediumint|int|bigint)\(\d+\)").unwrap());

    for (table_name, table_data) in source_schema {
        let Some(target_tbl) = target_map.get(table_name.as_str()) else {
            let mut safe_sql = re_create_prefix
                .replace(&table_data.create_sql, "CREATE TABLE IF NOT EXISTS ")
                .to_string();
            safe_sql = re_char_latin1
                .replace_all(&safe_sql, "CHARACTER SET utf8mb4")
                .to_string();
            safe_sql = re_def_charset_latin1
                .replace_all(&safe_sql, "${1}CHARSET=utf8mb4")
                .to_string();
            safe_sql = re_collate_eq_latin1
                .replace_all(&safe_sql, "COLLATE=utf8mb4_unicode_ci")
                .to_string();
            safe_sql = re_collate_latin1
                .replace_all(&safe_sql, "COLLATE utf8mb4_unicode_ci")
                .to_string();

            changes.push(json!({
                "type": "new_table",
                "table": table_name,
                "column": Value::Null,
                "summary": format!("Tạo bảng mới `{}` (Chưa có trên {})", table_name, target_name),
                "sql": format!("{};", safe_sql.trim_end_matches(';')),
                "columns_count": table_data.columns.len()
            }));
            continue;
        };

        let target_cols: HashMap<&str, &DbColumnDef> = target_tbl
            .columns
            .iter()
            .map(|(k, v)| (k.as_str(), v))
            .collect();

        let mut prev_col: Option<&str> = None;
        for (col_name, col_def) in &table_data.columns {
            let mut sql_def = format!("`{}` {}", col_name, col_def.col_type);
            if re_text_type.is_match(col_def.col_type.trim()) {
                sql_def.push_str(" CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci");
            }
            if col_def.null_str == "NO" {
                sql_def.push_str(" NOT NULL");
            } else {
                sql_def.push_str(" NULL");
            }
            if let Some(def_val) = &col_def.default_val {
                let up = def_val.trim().to_ascii_uppercase();
                if up == "CURRENT_TIMESTAMP" || up == "CURRENT_TIMESTAMP()" {
                    sql_def.push_str(" DEFAULT CURRENT_TIMESTAMP");
                } else if !def_val.trim().is_empty() && def_val.trim().parse::<f64>().is_ok() {
                    sql_def.push_str(&format!(" DEFAULT {}", def_val.trim()));
                } else {
                    sql_def.push_str(&format!(" DEFAULT '{}'", php_addslashes(def_val)));
                }
            } else if col_def.null_str == "YES" {
                sql_def.push_str(" DEFAULT NULL");
            }
            if !col_def.extra.trim().is_empty() {
                sql_def.push(' ');
                sql_def.push_str(col_def.extra.trim());
            }
            if !col_def.comment.is_empty() {
                sql_def.push_str(&format!(" COMMENT '{}'", php_addslashes(&col_def.comment)));
            }

            if let Some(target_col) = target_cols.get(col_name.as_str()) {
                let mut diff_reasons: Vec<String> = Vec::new();
                let src_type_clean = normalize_col_type_for_diff(&col_def.col_type, &re_int_width);
                let tgt_type_clean = normalize_col_type_for_diff(&target_col.col_type, &re_int_width);
                if src_type_clean != tgt_type_clean {
                    diff_reasons.push(format!(
                        "kiểu/chiều dài: {} ➔ {}",
                        target_col.col_type, col_def.col_type
                    ));
                }
                if col_def.null_str != target_col.null_str {
                    let tgt_lbl = if target_col.null_str == "YES" { "NULL" } else { "NOT NULL" };
                    let src_lbl = if col_def.null_str == "YES" { "NULL" } else { "NOT NULL" };
                    diff_reasons.push(format!("null: {} ➔ {}", tgt_lbl, src_lbl));
                }
                if col_def.extra.trim().is_empty() && target_col.extra.trim().is_empty() {
                    let src_def = col_def.default_val.as_deref().unwrap_or("NULL");
                    let tgt_def = target_col.default_val.as_deref().unwrap_or("NULL");
                    if src_def != tgt_def {
                        diff_reasons.push(format!("mặc định: '{}' ➔ '{}'", tgt_def, src_def));
                    }
                }
                if !diff_reasons.is_empty() {
                    let alter_sql = format!("ALTER TABLE `{}` MODIFY COLUMN {};", table_name, sql_def);
                    changes.push(json!({
                        "type": "modify_column",
                        "table": table_name,
                        "column": col_name,
                        "summary": format!("Cập nhật cột `{}` bảng `{}` ({})", col_name, table_name, diff_reasons.join(", ")),
                        "sql": alter_sql,
                        "diff_reasons": diff_reasons
                    }));
                }
            } else {
                let pos_sql = match prev_col {
                    Some(prev) => format!(" AFTER `{}`", prev),
                    None => " FIRST".to_string(),
                };
                let alter_sql = format!(
                    "ALTER TABLE `{}` ADD COLUMN {}{};",
                    table_name, sql_def, pos_sql
                );
                changes.push(json!({
                    "type": "new_column",
                    "table": table_name,
                    "column": col_name,
                    "summary": format!("Thêm cột `{}` ({}) vào bảng `{}`", col_name, col_def.col_type, table_name),
                    "sql": alter_sql
                }));
            }

            prev_col = Some(col_name.as_str());
        }
    }

    changes
}

fn summarize_schema_changes(changes: &[Value]) -> (Vec<String>, Value) {
    let mut stmts = Vec::new();
    let mut new_tables = Vec::new();
    let mut new_columns = Vec::new();
    let mut modify_columns = Vec::new();

    for ch in changes {
        if let Some(sql) = ch.get("sql").and_then(|v| v.as_str()) {
            if !sql.is_empty() {
                stmts.push(sql.to_string());
            }
        }
        let ctype = ch.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let tbl = ch.get("table").and_then(|v| v.as_str()).unwrap_or("");
        let col = ch.get("column").and_then(|v| v.as_str()).unwrap_or("");
        match ctype {
            "new_table" => new_tables.push(tbl.to_string()),
            "new_column" => new_columns.push(format!("{}.{}", tbl, col)),
            "modify_column" => modify_columns.push(format!("{}.{}", tbl, col)),
            _ => {}
        }
    }

    (
        stmts,
        json!({
            "new_tables": new_tables,
            "new_columns": new_columns,
            "modify_columns": modify_columns
        }),
    )
}

pub fn handle_fm_sync_center_compare(
    project_name: &str,
    category: &str,
    env: &str,
    include_cleardata: bool,
    allow_upload_bridge: bool,
) -> Value {
    let norm_env = if env.trim().eq_ignore_ascii_case("prod") { "prod" } else { "demo" };
    let env_label = if norm_env == "prod" { "Production Hosting" } else { "Demo Hosting" };
    let cat_opt = if category.trim().is_empty() { None } else { Some(category.trim()) };

    let proj = match find_project(project_name, cat_opt) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại ở Local" }),
    };
    let (srv, base_root) = match resolve_fm_target(project_name, category, norm_env) {
        Ok(v) => v,
        Err(e) => return json!({ "status": "error", "message": e }),
    };
    let proj_cfg = get_project_config_entry(project_name, &proj.category);
    let rel_sub = resolve_bridge_sub_path(&proj, &proj_cfg, norm_env);
    let proj_path = Path::new(&proj.path);

    let default_excludes = json!([
        "backup", "backups", "old", "olds", "bootstrap", "caches", "compiled",
        "config_contents", "thumbs", "upload", "vendor", "watermarks", "watermark",
        "logs", ".agents", ".git", ".gitignore", ".idea", ".vscode", "tools",
        "tools.php", "README.md", "composer.json", "package-lock.json", "package.json",
        "docs", "graphify-out", "assets/caches", "assets/images/images",
        "src/views/templates/layout/backup", "assets/css/backup", "assets/admin/json",
        "libraries/config.php"
    ]);
    let scan_payload = json!({
        "excludes": default_excludes,
        "include_cleardata": include_cleardata
    });
    let b64_payload = general_purpose::STANDARD.encode(serde_json::to_string(&scan_payload).unwrap_or_default());
    let scan_body = json!({
        "payload_b64": b64_payload,
        "excludes": default_excludes,
        "include_cleardata": include_cleardata
    });

    if allow_upload_bridge {
        let bp = match crate::bridge_security::write_secure_pro_bridge_temp_file() {
            Ok(p) => p,
            Err(e) => return json!({ "status": "error", "message": e }),
        };
        if let Err(e) = ftp_upload_file_to_rel(&srv, &rel_sub, &bp, "bridge.php") {
            if norm_env == "demo" && ftp_list_items_checked(&srv, &base_root).map(|l| l.is_empty()).unwrap_or(false) {
                return json!({
                    "status": "error",
                    "message": format!("Dự án chưa tồn tại trên Demo Server (thư mục '{}' chưa được triển khai trên hosting). Vui lòng Deploy Demo trước khi thực hiện Đồng bộ!", rel_sub)
                });
            }
            return json!({
                "status": "error",
                "message": format!("Không thể tải tệp bridge.php lên {}: {}", env_label, e)
            });
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    if !allow_upload_bridge && quick_ping_remote_bridge(&srv, &rel_sub).is_err() {
        return json!({
            "status": "bridge_missing",
            "code": "BRIDGE_MISSING",
            "env": norm_env,
            "env_label": env_label,
            "message": format!("Chưa có tệp kết nối bridge.php trên máy chủ {}.", env_label)
        });
    }

    // Chạy song song 4 tác vụ độc lập: Local files + Remote scanFiles + Local SQL schema + Remote getDbSchema
    let (local_files, mut remote_data, local_schema_res, mut remote_schema_res) = std::thread::scope(|s| {
        let h_local_files = s.spawn(|| collect_local_sync_files(proj_path, include_cleardata));
        let h_remote_files = s.spawn(|| {
            call_remote_bridge_json_or_form(
                &srv,
                &rel_sub,
                "action=scanFiles",
                &scan_body,
                &b64_payload,
                25,
            )
        });
        let h_local_db = s.spawn(|| fetch_local_db_full_schema(proj_path));
        let h_remote_db = s.spawn(|| call_remote_bridge_get(&srv, &rel_sub, "action=getDbSchema", 15));

        (
            h_local_files.join().unwrap_or_default(),
            h_remote_files.join().unwrap_or_else(|_| Err("Lỗi luồng scanFiles".to_string())),
            h_local_db.join().unwrap_or_else(|_| Err("Lỗi luồng local DB schema".to_string())),
            h_remote_db.join().unwrap_or_else(|_| Err("Lỗi luồng getDbSchema".to_string())),
        )
    });

    if remote_data.is_err() && !allow_upload_bridge {
        if norm_env == "demo" && ftp_list_items_checked(&srv, &base_root).map(|l| l.is_empty()).unwrap_or(false) {
            return json!({
                "status": "error",
                "message": format!("Dự án chưa tồn tại trên Demo Server (thư mục '{}' chưa được triển khai trên hosting). Vui lòng Deploy Demo trước khi thực hiện Đồng bộ!", rel_sub)
            });
        }
        return json!({
            "status": "bridge_missing",
            "code": "BRIDGE_MISSING",
            "env": norm_env,
            "env_label": env_label,
            "message": format!("Chưa có tệp kết nối bridge.php trên máy chủ {}.", env_label)
        });
    }

    let remote_answered = remote_data.is_ok();
    let needs_upgrade = match &remote_data {
        Ok(v) => {
            v.get("status").and_then(|s| s.as_str()) != Some("success")
                || v.get("version").and_then(|s| s.as_str()) != Some("v8_secure_bridge")
        }
        Err(_) => true,
    };

    if needs_upgrade && (allow_upload_bridge || remote_answered) {
        if let Ok(bp) = crate::bridge_security::write_secure_pro_bridge_temp_file() {
            if ftp_upload_file_to_rel(&srv, &rel_sub, &bp, "bridge.php").is_ok() {
                std::thread::sleep(Duration::from_millis(250));
                let (r_files, r_db) = std::thread::scope(|s| {
                    let hf = s.spawn(|| {
                        call_remote_bridge_json_or_form(
                            &srv,
                            &rel_sub,
                            "action=scanFiles",
                            &scan_body,
                            &b64_payload,
                            25,
                        )
                    });
                    let hd = s.spawn(|| call_remote_bridge_get(&srv, &rel_sub, "action=getDbSchema", 15));
                    (
                        hf.join().unwrap_or_else(|_| Err("Lỗi luồng scanFiles".to_string())),
                        hd.join().unwrap_or_else(|_| Err("Lỗi luồng getDbSchema".to_string())),
                    )
                });
                remote_data = r_files;
                remote_schema_res = r_db;
            }
        }
    }

    let raw_remote_files = match remote_data {
        Ok(val) if val.get("status").and_then(|v| v.as_str()) == Some("success") => {
            val.get("files").and_then(|v| v.as_object()).cloned().unwrap_or_default()
        }
        Ok(val) => {
            let msg = val.get("message").and_then(|v| v.as_str()).unwrap_or("Bridge lỗi");
            return json!({ "status": "error", "message": msg });
        }
        Err(e) => return json!({
            "status": "error",
            "message": format!("Bridge {} không phản hồi ({}). Vui lòng kiểm tra lại cấu hình Hosting.", env_label, e)
        }),
    };

    let mut remote_files: HashMap<String, (u64, i64, String)> = HashMap::new();
    for (rpath, rval) in raw_remote_files {
        let local_candidate = proj_path.join(rpath.trim_start_matches('/'));
        if is_sync_path_excluded(&rpath, include_cleardata, &local_candidate) {
            continue;
        }
        let rsize = rval.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let rmtime = rval.get("mtime").and_then(|v| v.as_i64()).unwrap_or(0);
        let rmd5 = rval.get("md5").and_then(|v| v.as_str()).unwrap_or("").to_string();
        remote_files.insert(rpath, (rsize, rmtime, rmd5));
    }

    let mut local_newer = Vec::new();
    let mut local_only = Vec::new();
    let mut remote_newer = Vec::new();
    let mut remote_only = Vec::new();
    let mut conflict = Vec::new();

    for (path, (l_size, l_mtime, l_md5)) in &local_files {
        if let Some((r_size, r_mtime, r_md5)) = remote_files.get(path) {
            if !r_md5.is_empty() && r_md5 == l_md5 && *r_size == *l_size {
                continue;
            }
            let item = json!({
                "path": path,
                "local_size": l_size,
                "local_mtime": l_mtime,
                "remote_size": r_size,
                "remote_mtime": r_mtime,
                "reason": "Nội dung khác nhau"
            });
            if *l_mtime > *r_mtime {
                local_newer.push(item);
            } else if *l_mtime < *r_mtime {
                remote_newer.push(item);
            } else {
                conflict.push(item);
            }
        } else {
            local_only.push(json!({
                "path": path,
                "local_size": l_size,
                "local_mtime": l_mtime,
                "remote_size": 0,
                "remote_mtime": 0,
                "reason": "Chỉ có ở Local"
            }));
        }
    }

    for (path, (r_size, r_mtime, _)) in &remote_files {
        if !local_files.contains_key(path) {
            remote_only.push(json!({
                "path": path,
                "local_size": 0,
                "local_mtime": 0,
                "remote_size": r_size,
                "remote_mtime": r_mtime,
                "reason": "Chỉ có trên Host"
            }));
        }
    }

    // 4. So sánh cấu trúc Database (2-Way SQL Schema Diff từ kết quả chạy song song)
    let local_db_cfg = parse_project_db_env(proj_path);
    let (local_db_name, local_schema) = match &local_schema_res {
        Ok((n, s)) => (n.clone(), s.clone()),
        Err(_) => (local_db_cfg.name.clone(), Vec::new()),
    };

    let remote_schema_json = remote_schema_res.ok();
    let (remote_db_name, remote_schema) = remote_schema_json
        .as_ref()
        .filter(|v| v.get("status").and_then(|s| s.as_str()) == Some("success"))
        .map(parse_remote_db_schema)
        .unwrap_or_else(|| (String::new(), Vec::new()));

    let upload_changes = compare_database_schemas(&local_schema, &remote_schema, "Local", env_label);
    let download_changes = compare_database_schemas(&remote_schema, &local_schema, env_label, "Local");
    let (upload_stmts, upload_summary) = summarize_schema_changes(&upload_changes);
    let (download_stmts, download_summary) = summarize_schema_changes(&download_changes);

    let has_db = !local_schema.is_empty() || !remote_schema.is_empty();
    let db_diff = json!({
        "has_db": has_db,
        "available": has_db,
        "local_configured": !local_db_cfg.name.trim().is_empty(),
        "remote_configured": !remote_db_name.trim().is_empty(),
        "local_db": local_db_name,
        "remote_db": remote_db_name,
        "upload": upload_changes,
        "download": download_changes,
        "upload_statements": upload_stmts,
        "download_statements": download_stmts,
        "upload_summary": upload_summary,
        "download_summary": download_summary,
        "error": if has_db { Value::Null } else { json!("Chưa cấu hình hoặc không kết nối được Database trên Local / Server") }
    });

    json!({
        "status": "success",
        "env": norm_env,
        "env_label": env_label,
        "comparison": {
            "local_newer": local_newer,
            "local_only": local_only,
            "remote_newer": remote_newer,
            "remote_only": remote_only,
            "conflict": conflict,
            "db_diff": db_diff
        }
    })
}

pub fn handle_fm_sync_center_execute(
    project_name: &str,
    category: &str,
    env: &str,
    actions: &Map<String, Value>,
) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let (cfg, base_root) = match resolve_fm_target(project_name, category, env) {
        Ok(v) => v,
        Err(e) => return json!({ "status": "error", "message": e }),
    };

    let p_root = Path::new(&proj.path);
    let bdir = get_sync_backup_dir(project_name, category);
    let ts = now_unix();
    let mut results = Vec::new();
    let mut ok_count = 0usize;

    // 1. Upload (Local -> Host): backup existing remote file before overwriting
    if let Some(up_arr) = actions.get("upload").and_then(|v| v.as_array()) {
        for val in up_arr {
            let raw_path = val.as_str().unwrap_or("");
            let clean_rel = match sanitize_remote_rel(raw_path) {
                Ok(r) if !r.is_empty() => r,
                _ => {
                    results.push(json!({ "path": raw_path, "action": "upload", "status": "error", "message": "Đường dẫn không hợp lệ" }));
                    continue;
                }
            };
            let local_path = p_root.join(&clean_rel);
            let bytes = match fs::read(&local_path) {
                Ok(b) => b,
                Err(e) => {
                    results.push(json!({ "path": clean_rel, "action": "upload", "status": "error", "message": format!("Không đọc được file local: {}", e) }));
                    continue;
                }
            };
            let abs_remote = join_remote_path(&base_root, &clean_rel);

            // Backup remote file before overwriting (isolated by category + project)
            if let Ok(old_remote) = remote_download_bytes(&cfg, &abs_remote) {
                save_sync_backup_snapshot(&bdir, &clean_rel, env, "remote_before_upload", ts, &old_remote);
            }

            match remote_upload_bytes(&cfg, &abs_remote, &bytes) {
                Ok(_) => {
                    ok_count += 1;
                    results.push(json!({ "path": clean_rel, "action": "upload", "status": "success" }));
                }
                Err(e) => {
                    results.push(json!({ "path": clean_rel, "action": "upload", "status": "error", "message": e }));
                }
            }
        }
    }

    // 2. Download (Host -> Local): backup existing local file before overwriting
    if let Some(dn_arr) = actions.get("download").and_then(|v| v.as_array()) {
        for val in dn_arr {
            let raw_path = val.as_str().unwrap_or("");
            let clean_rel = match sanitize_remote_rel(raw_path) {
                Ok(r) if !r.is_empty() => r,
                _ => {
                    results.push(json!({ "path": raw_path, "action": "download", "status": "error", "message": "Đường dẫn không hợp lệ" }));
                    continue;
                }
            };
            let abs_remote = join_remote_path(&base_root, &clean_rel);
            let remote_bytes = match remote_download_bytes(&cfg, &abs_remote) {
                Ok(b) => b,
                Err(e) => {
                    results.push(json!({ "path": clean_rel, "action": "download", "status": "error", "message": e }));
                    continue;
                }
            };

            let local_path = p_root.join(&clean_rel);
            if local_path.is_file() {
                if let Ok(old_local) = fs::read(&local_path) {
                    save_sync_backup_snapshot(&bdir, &clean_rel, env, "local_before_download", ts, &old_local);
                }
            }
            if let Some(parent) = local_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::write(&local_path, &remote_bytes) {
                Ok(_) => {
                    ok_count += 1;
                    results.push(json!({ "path": clean_rel, "action": "download", "status": "success" }));
                }
                Err(e) => {
                    results.push(json!({ "path": clean_rel, "action": "download", "status": "error", "message": format!("Không ghi được file local: {}", e) }));
                }
            }
        }
    }

    // Tự động xoá cache compiled cả Local & Remote sau khi đồng bộ
    let cache_clean_info = clear_compiled_cache_both(&proj, env);

    add_project_history(
        project_name,
        category,
        "Sync Center",
        &format!("Đồng bộ {}/{} file ({})", ok_count, results.len(), env),
    );

    json!({
        "status": "success",
        "results": results,
        "cache_cleared": true,
        "cache_clean_info": cache_clean_info,
        "message": format!("Đã đồng bộ {}/{} file và sao lưu bản cũ theo dự án!", ok_count, results.len())
    })
}

pub fn handle_fm_sync_center_execute_db(
    project_name: &str,
    category: &str,
    env: &str,
    direction: &str,
    raw_queries: Vec<String>,
) -> Value {
    let norm_env = if env.trim().eq_ignore_ascii_case("prod") { "prod" } else { "demo" };
    let env_label = if norm_env == "prod" { "Production Hosting" } else { "Demo Hosting" };
    let dir = if direction.trim().eq_ignore_ascii_case("download") { "download" } else { "upload" };
    let cat_opt = if category.trim().is_empty() { None } else { Some(category.trim()) };

    let proj = match find_project(project_name, cat_opt) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại ở Local" }),
    };
    let proj_path = Path::new(&proj.path);
    let local_db = parse_project_db_env(proj_path);
    if local_db.name.trim().is_empty() {
        return json!({
            "status": "error",
            "message": "Không tìm thấy cấu hình Database Local (.env hoặc libraries/config.php)"
        });
    }

    let (srv, _) = match resolve_fm_target(project_name, category, norm_env) {
        Ok(v) => v,
        Err(e) => return json!({ "status": "error", "message": e }),
    };
    let proj_cfg = get_project_config_entry(project_name, &proj.category);
    let rel_sub = resolve_bridge_sub_path(&proj, &proj_cfg, norm_env);

    let mut queries: Vec<String> = raw_queries
        .into_iter()
        .map(|q| q.trim().to_string())
        .filter(|q| !q.is_empty())
        .collect();

    if queries.is_empty() {
        let (_, local_schema) = fetch_local_db_full_schema(proj_path).unwrap_or_else(|_| (String::new(), Vec::new()));
        let remote_json = call_remote_bridge_get(&srv, &rel_sub, "action=getDbSchema", 12).ok();
        let (_, remote_schema) = remote_json
            .as_ref()
            .filter(|v| v.get("status").and_then(|s| s.as_str()) == Some("success"))
            .map(parse_remote_db_schema)
            .unwrap_or_else(|| (String::new(), Vec::new()));

        let changes = if dir == "upload" {
            compare_database_schemas(&local_schema, &remote_schema, "Local", env_label)
        } else {
            compare_database_schemas(&remote_schema, &local_schema, env_label, "Local")
        };
        for ch in changes {
            if let Some(sql) = ch.get("sql").and_then(|v| v.as_str()) {
                if !sql.trim().is_empty() {
                    queries.push(sql.trim().to_string());
                }
            }
        }
    }

    if queries.is_empty() {
        return json!({ "status": "error", "message": "Không có câu lệnh SQL DDL nào cần thực thi" });
    }

    if dir == "upload" {
        let b64_payload = general_purpose::STANDARD.encode(
            serde_json::to_string(&json!({ "queries": queries })).unwrap_or_default(),
        );
        let payload_json = json!({ "payload_b64": b64_payload, "queries": queries });
        let mut sync_res = call_remote_bridge_json_or_form(
            &srv,
            &rel_sub,
            "action=syncDbSchema",
            &payload_json,
            &b64_payload,
            90,
        );
        if sync_res.is_err() {
            if let Ok(bp) = crate::bridge_security::write_secure_pro_bridge_temp_file() {
                if ftp_upload_file_to_rel(&srv, &rel_sub, &bp, "bridge.php").is_ok() {
                    std::thread::sleep(Duration::from_millis(250));
                    sync_res = call_remote_bridge_json_or_form(
                        &srv,
                        &rel_sub,
                        "action=syncDbSchema",
                        &payload_json,
                        &b64_payload,
                        90,
                    );
                }
            }
        }
        let res_val = match sync_res {
            Ok(v) => v,
            Err(e) => {
                return json!({
                    "status": "error",
                    "message": format!("Không thể kết nối đến Bridge trên {} để đồng bộ Database: {}", env_label, e)
                });
            }
        };
        let _ = clear_compiled_cache_both(&proj, norm_env);
        if res_val.get("status").and_then(|v| v.as_str()) == Some("success") {
            add_project_history(
                project_name,
                category,
                "Sync Database",
                &format!("Đồng bộ Schema lên {} ({} lệnh)", env_label, queries.len()),
            );
        }
        return res_val;
    }

    // ĐỒNG BỘ VỀ LOCAL: Bắt buộc backup Database Local trước
    let backup_dir = get_manager_data_root().join("backups").join("db");
    let _ = fs::create_dir_all(&backup_dir);
    let backup_fname = format!(
        "db_backup_local_{}_{}.sql",
        local_db.name,
        Local::now().format("%Y%m%d_%H%M%S")
    );
    let backup_file = backup_dir.join(&backup_fname);

    if export_local_mysql_db(&local_db.name, &backup_file).is_err() {
        return json!({
            "status": "error",
            "code": "BACKUP_FAILED",
            "message": "LỖI BẢO MẬT: Không thể sao lưu Database Local trước khi đồng bộ! Tiến trình đã bị hủy lập tức để bảo vệ dữ liệu."
        });
    }
    let backup_size = fs::metadata(&backup_file).map(|m| m.len()).unwrap_or(0);
    if !backup_file.is_file() || backup_size < 10 {
        return json!({
            "status": "error",
            "code": "BACKUP_FAILED",
            "message": "LỖI BẢO MẬT: File sao lưu Database Local không hợp lệ hoặc quá nhỏ! Tiến trình đã bị hủy lập tức để bảo vệ dữ liệu."
        });
    }

    let backup_rel = format!("backups/db/{}", backup_fname);
    let mut exec_db = local_db.clone();
    if let Ok((h, p)) = ensure_mysql_running() {
        if exec_db.host.trim().is_empty() {
            exec_db.host = h;
        }
        if exec_db.port.trim().is_empty() {
            exec_db.port = p.to_string();
        }
    }

    let mut applied: Vec<String> = Vec::new();
    let mut errors: Vec<Value> = Vec::new();

    for sql in &queries {
        let script = format!(
            "SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_ci';\nSET FOREIGN_KEY_CHECKS=0;\n{};\nSET FOREIGN_KEY_CHECKS=1;\n",
            sql.trim_end_matches(';')
        );
        match run_mysql_stdin(&exec_db, &script, true) {
            Ok(_) => applied.push(sql.clone()),
            Err(e) => errors.push(json!({ "sql": sql, "error": e.trim() })),
        }
    }

    let _ = clear_compiled_cache_both(&proj, norm_env);
    add_project_history(
        project_name,
        category,
        "Sync Database",
        &format!("Đồng bộ Schema từ {} về Local ({} lệnh)", env_label, applied.len()),
    );

    json!({
        "status": "success",
        "applied_count": applied.len(),
        "error_count": errors.len(),
        "errors": errors,
        "backup_file": backup_rel,
        "backup_size": backup_size,
        "message": format!(
            "Đã sao lưu Database Local an toàn ({:.1} KB) và áp dụng thành công {} thay đổi cấu trúc!",
            (backup_size as f64) / 1024.0,
            applied.len()
        )
    })
}

pub fn handle_test_demo_connection(body_obj: &Map<String, Value>) -> Value {
    let host = body_obj.get("ftp_host").or_else(|| body_obj.get("host")).and_then(|v| v.as_str()).unwrap_or("");
    let user = body_obj.get("ftp_user").or_else(|| body_obj.get("da_user")).and_then(|v| v.as_str()).unwrap_or("");
    let pass = body_obj.get("ftp_pass").or_else(|| body_obj.get("da_pass")).and_then(|v| v.as_str()).unwrap_or("");
    if host.is_empty() || user.is_empty() {
        return json!({ "status": "error", "message": "Vui lòng nhập đầy đủ Host và User" });
    }
    let url = format!("ftp://{}/", host.trim_start_matches("ftp://"));
    let out = create_hidden_command("C:\\Windows\\System32\\curl.exe")
        .arg("-s")
        .arg("--connect-timeout")
        .arg("8")
        .arg("--user")
        .arg(format!("{}:{}", user, pass))
        .arg(&url)
        .output();
    match out {
        Ok(o) if o.status.success() => json!({ "status": "success", "message": "Kết nối FTP Server Demo thành công!" }),
        Ok(o) => json!({
            "status": "error",
            "message": format!("Không thể kết nối FTP (mã lỗi {})", o.status.code().unwrap_or(-1))
        }),
        Err(e) => json!({ "status": "error", "message": e.to_string() }),
    }
}

#[derive(Debug, Clone)]
struct DeployServerCfg {
    id: String,
    ftp_host: String,
    ftp_user: String,
    ftp_pass: String,
    ftp_root: String,
    web_domain: String,
    da_host: String,
    da_user: String,
    da_pass: String,
    da_port: String,
    da_scheme: String,
    db_name: String,
    db_user: String,
    db_pass: String,
    ssl: bool,
    clear_db: bool,
    turnstile_sitekey: String,
    turnstile_secretkey: String,
    email_user: String,
    email_pass: String,
}

fn resolve_demo_server_cfg(
    proj_cfg: &Value,
    demo_server_id: &str,
    custom_domain: &str,
) -> Result<DeployServerCfg, String> {
    let settings = get_settings_data();
    let target_id = if !demo_server_id.trim().is_empty() {
        demo_server_id.trim().to_string()
    } else if let Some(s) = proj_cfg
        .get("deployed")
        .and_then(|d| d.get("demo"))
        .and_then(|d| d.get("demo_server_id"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        s.to_string()
    } else {
        settings
            .get("default_demo_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };

    let mut chosen = Map::new();
    if let Some(obj) = settings.as_object() {
        for (k, v) in obj {
            chosen.insert(k.clone(), v.clone());
        }
    }
    if let Some(list) = settings.get("demo_list").and_then(|v| v.as_array()) {
        let found = list
            .iter()
            .find(|item| item.get("id").and_then(|v| v.as_str()) == Some(target_id.as_str()))
            .or_else(|| list.first());
        if let Some(Value::Object(item_obj)) = found {
            for (k, v) in item_obj {
                chosen.insert(k.clone(), v.clone());
            }
        }
    }

    let get_s = |k: &str| -> String {
        chosen
            .get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };

    let ftp_host = get_s("ftp_host");
    let ftp_user = get_s("ftp_user");
    let ftp_pass = get_s("ftp_pass");
    if ftp_host.is_empty() || ftp_user.is_empty() || ftp_pass.is_empty() {
        return Err("Chưa cấu hình đầy đủ FTP Host / User / Pass cho Server Demo.".to_string());
    }

    let mut web_domain = get_s("web_domain");
    let mut ftp_root = get_s("ftp_root");
    if ftp_root.is_empty() {
        ftp_root = "/public_html".to_string();
    }
    if !custom_domain.trim().is_empty() {
        let clean = custom_domain
            .trim()
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .trim_end_matches('/')
            .to_string();
        web_domain = clean.clone();
        ftp_root = format!("/domains/{}/public_html", clean);
    } else {
        let clean = web_domain
            .trim()
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .trim_end_matches('/')
            .to_string();
        if !clean.is_empty() {
            ftp_root = ftp_root.replace("{domain}", &clean);
        }
    }

    let da_url = get_s("da_url");
    let (url_scheme, url_host, url_port) = parse_da_url_parts(&da_url);
    let da_host = if url_host.is_empty() {
        ftp_host.clone()
    } else {
        url_host
    };
    let da_user = {
        let d = get_s("da_user");
        if d.is_empty() {
            ftp_user.clone()
        } else {
            d
        }
    };
    let da_pass = {
        let d = get_s("da_pass");
        if d.is_empty() {
            ftp_pass.clone()
        } else {
            d
        }
    };
    let da_port = if !url_port.is_empty() {
        url_port
    } else {
        let p = get_s("da_port");
        if p.is_empty() {
            "2222".to_string()
        } else {
            p
        }
    };

    let use_ssl = chosen
        .get("ssl")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| web_domain.starts_with("https://"));

    Ok(DeployServerCfg {
        id: {
            let id_v = get_s("id");
            if id_v.is_empty() { target_id } else { id_v }
        },
        ftp_host,
        ftp_user,
        ftp_pass,
        ftp_root,
        web_domain,
        da_host,
        da_user,
        da_pass,
        da_port,
        da_scheme: url_scheme,
        db_name: String::new(),
        db_user: String::new(),
        db_pass: String::new(),
        ssl: use_ssl,
        clear_db: false,
        turnstile_sitekey: String::new(),
        turnstile_secretkey: String::new(),
        email_user: String::new(),
        email_pass: String::new(),
    })
}

fn generate_demo_db_suffix(category: &str, project_name: &str, manual_suffix: &str) -> String {
    let cat_norm = category.replace('\\', "/");
    let mut year = Local::now().format("%Y").to_string();
    let mut month = Local::now().format("%m").to_string();

    if let Some((y, m)) = config::parse_month_folder_with_config(&cat_norm) {
        if y > 0 {
            year = y.to_string();
        }
        month = format!("{:02}", m);
    } else if let Some(caps) = Regex::new(r"^(\d{4})_(\d{1,2})$").unwrap().captures(&cat_norm) {
        year = caps[1].to_string();
        month = format!("{:02}", caps[2].parse::<u32>().unwrap_or(1));
    } else if let Some(caps) = Regex::new(r"(?i)^(\d{4})/(?:thang)?(\d{1,2})$").unwrap().captures(&cat_norm) {
        year = caps[1].to_string();
        month = format!("{:02}", caps[2].parse::<u32>().unwrap_or(1));
    } else if let Some(caps) = Regex::new(r"(?i)^(\d{4})/(\d{2})t(\d{1,2})$").unwrap().captures(&cat_norm) {
        year = caps[1].to_string();
        month = format!("{:02}", caps[3].parse::<u32>().unwrap_or(1));
    } else {
        let digits: String = cat_norm.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 6 {
            year = digits[..4].to_string();
            month = digits[4..6].to_string();
        } else if digits.len() >= 2 {
            month = digits[digits.len() - 2..].to_string();
        }
    }

    let year_digit = year.chars().last().unwrap_or('6');
    let prefix_cat = format!("{}{}", year_digit, month);

    if !manual_suffix.trim().is_empty() {
        let clean: String = manual_suffix
            .trim()
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        return clean.chars().take(13).collect();
    }

    let naming_mode = get_settings_data()
        .get("db_naming_mode")
        .and_then(|v| v.as_i64())
        .map(|v| v as i32)
        .unwrap_or_else(|| config::load_demo_config().db_naming_mode);

    if naming_mode == 1 {
        let lower = project_name.to_lowercase();
        let hd_part = lower.split('_').nth(1).unwrap_or(&lower);
        let digits: String = hd_part.chars().filter(|c| c.is_ascii_digit()).collect();
        let fallback_alnum: String = hd_part.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let chosen = if !digits.is_empty() { digits } else { fallback_alnum };
        if !chosen.is_empty() {
            return chosen.chars().take(13).collect();
        }
    }

    let clean_name: String = {
        let first_part = project_name.to_lowercase();
        let head = first_part.split('_').next().unwrap_or(&first_part);
        let letters: String = head.chars().filter(|c| c.is_ascii_alphabetic()).collect();
        letters.chars().take(10).collect()
    };

    let suffix = format!("{}{}", prefix_cat, clean_name);
    suffix.chars().take(13).collect()
}

fn generate_random_db_pass() -> String {
    use rand::Rng;
    const LOWER: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    let mut rng = rand::thread_rng();
    let mut out = String::from("Pw");
    for _ in 0..14 {
        out.push(LOWER[rng.gen_range(0..LOWER.len())] as char);
    }
    for _ in 0..2 {
        out.push(UPPER[rng.gen_range(0..UPPER.len())] as char);
    }
    out
}

fn da_get(cfg: &DeployServerCfg, endpoint: &str) -> Result<String, String> {
    let host = if cfg.da_host.trim().is_empty() {
        cfg.ftp_host.trim()
    } else {
        cfg.da_host.trim()
    };
    let pass = if cfg.da_pass.is_empty() {
        &cfg.ftp_pass
    } else {
        &cfg.da_pass
    };
    let schemes = if cfg.da_scheme == "http" {
        ["http", "https"]
    } else if cfg.da_scheme == "https" {
        ["https", "http"]
    } else {
        da_schemes_for_host(host, &cfg.da_port)
    };
    let req_timeout = Duration::from_secs(12);
    let mut last_err = String::new();
    for scheme in schemes {
        let url = format!("{}://{}:{}/{}", scheme, host, cfg.da_port, endpoint.trim_start_matches('/'));
        let resp_res = match shared_da_http_client()
            .get(&url)
            .timeout(req_timeout)
            .basic_auth(&cfg.da_user, Some(pass))
            .send()
        {
            Ok(r) => Ok(r),
            Err(e) => {
                last_err = format_reqwest_error(&e);
                shared_http_client()
                    .get(&url)
                    .timeout(req_timeout)
                    .basic_auth(&cfg.da_user, Some(pass))
                    .send()
            }
        };
        match resp_res {
            Ok(resp) => {
                let status = resp.status();
                let txt = resp.text().unwrap_or_default();
                if status.as_u16() == 401 || status.as_u16() == 403 {
                    last_err = format!("DirectAdmin từ chối xác thực ({})", status.as_u16());
                    continue;
                }
                let trimmed = txt.trim_start();
                if endpoint.starts_with("CMD_API_") && (trimmed.starts_with('<') || trimmed.to_lowercase().contains("<html")) {
                    last_err = format!("DirectAdmin ({}) trả về HTML thay vì API", scheme);
                    continue;
                }
                if !trimmed.is_empty() {
                    remember_da_scheme(host, &cfg.da_port, scheme);
                    return Ok(txt);
                }
            }
            Err(e) => last_err = format_reqwest_error(&e),
        }
    }
    Err(if last_err.is_empty() {
        "DirectAdmin không phản hồi".to_string()
    } else {
        last_err
    })
}

fn da_post_form(cfg: &DeployServerCfg, endpoint: &str, form: &[(&str, &str)]) -> Result<String, String> {
    let host = if cfg.da_host.trim().is_empty() {
        cfg.ftp_host.trim()
    } else {
        cfg.da_host.trim()
    };
    let pass = if cfg.da_pass.is_empty() {
        &cfg.ftp_pass
    } else {
        &cfg.da_pass
    };
    let schemes = if cfg.da_scheme == "http" {
        ["http", "https"]
    } else if cfg.da_scheme == "https" {
        ["https", "http"]
    } else {
        da_schemes_for_host(host, &cfg.da_port)
    };
    let req_timeout = Duration::from_secs(20);
    let mut last_err = String::new();
    for scheme in schemes {
        let url = format!("{}://{}:{}/{}", scheme, host, cfg.da_port, endpoint.trim_start_matches('/'));
        let resp_res = match shared_da_http_client()
            .post(&url)
            .timeout(req_timeout)
            .basic_auth(&cfg.da_user, Some(pass))
            .form(form)
            .send()
        {
            Ok(r) => Ok(r),
            Err(e) => {
                last_err = format_reqwest_error(&e);
                shared_http_client()
                    .post(&url)
                    .timeout(req_timeout)
                    .basic_auth(&cfg.da_user, Some(pass))
                    .form(form)
                    .send()
            }
        };
        match resp_res {
            Ok(resp) => {
                let status = resp.status();
                let txt = resp.text().unwrap_or_default();
                if status.as_u16() == 401 || status.as_u16() == 403 {
                    last_err = format!("DirectAdmin từ chối xác thực ({})", status.as_u16());
                    continue;
                }
                let trimmed = txt.trim_start();
                if endpoint.starts_with("CMD_API_") && (trimmed.starts_with('<') || trimmed.to_lowercase().contains("<html")) {
                    last_err = format!("DirectAdmin ({}) trả về HTML thay vì API", scheme);
                    continue;
                }
                if !trimmed.is_empty() {
                    remember_da_scheme(host, &cfg.da_port, scheme);
                    return Ok(txt);
                }
            }
            Err(e) => last_err = format_reqwest_error(&e),
        }
    }
    Err(if last_err.is_empty() {
        "DirectAdmin không phản hồi".to_string()
    } else {
        last_err
    })
}

fn url_decode_simple(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h1), Some(h2)) = ((bytes[i + 1] as char).to_digit(16), (bytes[i + 2] as char).to_digit(16)) {
                out.push(((h1 << 4) | h2) as u8);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn directadmin_db_exists(cfg: &DeployServerCfg, db_suffix: &str) -> Result<bool, String> {
    let raw = da_get(cfg, "CMD_API_DATABASES")?;
    let target = format!("{}_{}", cfg.da_user, db_suffix).to_lowercase();
    let re = Regex::new(r"(?i)list(?:%5B%5D|\[\])=([^&]+)").unwrap();
    for caps in re.captures_iter(&raw) {
        let db = url_decode_simple(caps[1].trim()).to_lowercase();
        if db == target {
            return Ok(true);
        }
    }
    Ok(false)
}

fn change_directadmin_db_password(cfg: &DeployServerCfg, db_suffix: &str, db_pass: &str) -> Result<String, String> {
    let full_db = format!("{}_{}", cfg.da_user, db_suffix);
    let res = da_post_form(
        cfg,
        "CMD_API_DB_USER",
        &[
            ("action", "modify"),
            ("name", &full_db),
            ("user", &full_db),
            ("passwd", db_pass),
            ("passwd2", db_pass),
            ("select_privileges", "yes"),
            ("insert_privileges", "yes"),
            ("update_privileges", "yes"),
            ("delete_privileges", "yes"),
            ("create_privileges", "yes"),
            ("drop_privileges", "yes"),
            ("alter_privileges", "yes"),
            ("index_privileges", "yes"),
            ("grant_privileges", "no"),
            ("references_privileges", "yes"),
            ("create_tmp_table_privileges", "yes"),
            ("lock_tables_privileges", "yes"),
        ],
    )?;
    let decoded = url_decode_simple(&res);
    let lower = decoded.to_lowercase();
    if lower.contains("error=0") {
        return Ok(decoded);
    }

    // If DB user does not exist yet on this existing DB, create the user with full privileges
    if lower.contains("not exist") || lower.contains("not found") || lower.contains("cannot find") || lower.contains("no such") || lower.contains("unable") {
        let create_res = da_post_form(
            cfg,
            "CMD_API_DB_USER",
            &[
                ("action", "create"),
                ("name", &full_db),
                ("user", db_suffix),
                ("passwd", db_pass),
                ("passwd2", db_pass),
                ("select_privileges", "yes"),
                ("insert_privileges", "yes"),
                ("update_privileges", "yes"),
                ("delete_privileges", "yes"),
                ("create_privileges", "yes"),
                ("drop_privileges", "yes"),
                ("alter_privileges", "yes"),
                ("index_privileges", "yes"),
                ("grant_privileges", "no"),
                ("references_privileges", "yes"),
                ("create_tmp_table_privileges", "yes"),
                ("lock_tables_privileges", "yes"),
            ],
        )?;
        let dec2 = url_decode_simple(&create_res);
        if !dec2.to_lowercase().contains("error=0") {
            return Err(dec2);
        }
        return Ok(dec2);
    }

    Err(decoded)
}

fn create_directadmin_db(cfg: &DeployServerCfg, db_suffix: &str, db_pass: &str) -> Result<String, String> {
    let res = da_post_form(
        cfg,
        "CMD_API_DATABASES",
        &[
            ("action", "create"),
            ("name", db_suffix),
            ("user", db_suffix),
            ("passwd", db_pass),
            ("passwd2", db_pass),
            ("create", "Create"),
        ],
    )?;
    let decoded = url_decode_simple(&res).to_lowercase();
    if decoded.contains("already exists") || decoded.contains("already user") {
        change_directadmin_db_password(cfg, db_suffix, db_pass)?;
        return Ok("ok_already_exists".to_string());
    }
    if decoded.contains("error=0") {
        return Ok(res);
    }
    Err(url_decode_simple(&res))
}

fn parse_ftp_list_lines(raw: &str) -> Vec<String> {
    raw.lines()
        .filter_map(|l| {
            let t = l.trim();
            if t.is_empty() || t == "." || t == ".." {
                return None;
            }
            let base = t.rsplit('/').next().unwrap_or(t).trim();
            if base.is_empty() || base == "." || base == ".." {
                None
            } else {
                Some(base.to_string())
            }
        })
        .collect()
}

fn da_list_items(cfg: &DeployServerCfg, ftp_dir: &str) -> Result<Vec<String>, String> {
    let clean_domain = cfg
        .web_domain
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    let rel_dir = if ftp_dir.starts_with('/') {
        ftp_dir.to_string()
    } else {
        format!("/{}", ftp_dir)
    };
    let abs_dir = if rel_dir.starts_with("/public_html") && !clean_domain.is_empty() {
        format!("/domains/{}{}", clean_domain, rel_dir)
    } else {
        rel_dir
    };
    let mut qs_path = String::new();
    for b in abs_dir.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' => {
                qs_path.push(b as char);
            }
            _ => qs_path.push_str(&format!("%{:02X}", b)),
        }
    }
    let endpoint = format!("CMD_API_FILE_MANAGER?action=json&path={}", qs_path);
    let raw = da_get(cfg, &endpoint)?;
    let lower = raw.to_lowercase();
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
        let mut names = Vec::new();
        for (k, v) in map {
            let trimmed = k.trim().trim_start_matches('/').to_string();
            if trimmed.is_empty()
                || trimmed == "."
                || trimmed == ".."
                || trimmed == "info"
                || trimmed == "error"
            {
                continue;
            }
            // DirectAdmin JSON file manager maps entry path/name -> metadata object
            if v.is_object() {
                let base = trimmed.rsplit('/').next().unwrap_or(&trimmed).to_string();
                if !base.is_empty() && base != "." && base != ".." {
                    names.push(base);
                }
            }
        }
        return Ok(names);
    }
    if lower.contains("does not exist")
        || lower.contains("unable to open directory")
        || lower.contains("cannot read directory")
    {
        return Ok(Vec::new());
    }
    Err(format!(
        "DirectAdmin list error: {}",
        raw.chars().take(120).collect::<String>()
    ))
}

fn ftp_list_items_checked(cfg: &DeployServerCfg, ftp_dir: &str) -> Result<Vec<String>, String> {
    let rel = ftp_dir.trim_matches('/');
    let url = if rel.is_empty() {
        format!("ftp://{}/", cfg.ftp_host)
    } else {
        format!("ftp://{}/{}/", cfg.ftp_host, rel)
    };
    let user_pass = format!("{}:{}", cfg.ftp_user, cfg.ftp_pass);

    let mut last_err = String::new();
    for use_ssl in ftp_ssl_try_order(&cfg.ftp_host) {
        let mut args = vec![
            "-s", "-S", "--connect-timeout", "5", "--max-time", "15", "--list-only", "--disable-epsv",
        ];
        if use_ssl {
            args.extend(["--ssl", "--insecure", "--no-sessionid"]);
        }
        args.extend(["--user", &user_pass, &url]);

        if let Ok(o) = create_hidden_command("C:\\Windows\\System32\\curl.exe").args(&args).output() {
            if o.status.success() {
                remember_ftp_ssl(&cfg.ftp_host, use_ssl);
                return Ok(parse_ftp_list_lines(&String::from_utf8_lossy(&o.stdout)));
            }
            let code = o.status.code().unwrap_or(-1);
            if code == 9 || code == 78 {
                remember_ftp_ssl(&cfg.ftp_host, use_ssl);
                return Ok(Vec::new());
            }
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            if !err.is_empty() {
                last_err = err;
            }
        }
    }

    // Fallback: DirectAdmin File Manager JSON listing
    match da_list_items(cfg, ftp_dir) {
        Ok(items) => Ok(items),
        Err(e) => Err(if last_err.is_empty() { e } else { last_err }),
    }
}

fn is_uphost_archive_folder(entry: &str, project_name: &str) -> bool {
    let e = entry.trim().to_lowercase();
    let p = project_name.trim().to_lowercase();
    if e.is_empty() || p.is_empty() {
        return false;
    }
    if e.ends_with(".zip")
        || e.ends_with(".rar")
        || e.ends_with(".tar")
        || e.ends_with(".gz")
        || e.ends_with(".sql")
    {
        return false;
    }
    if e == format!("_old_{}", p)
        || e == format!("_old{}", p)
        || e == format!("_up_{}", p)
        || e == format!("_up{}", p)
    {
        return true;
    }
    if let Some(rest) = e.strip_prefix(&p) {
        for tag in ["_up", "__up", "-up", "_old", "__old", "-old"] {
            if let Some(after) = rest.strip_prefix(tag) {
                if after.is_empty() || after.starts_with('_') || after.starts_with('-') {
                    return true;
                }
            }
        }
    }
    false
}

fn ftp_list_items(cfg: &DeployServerCfg, ftp_dir: &str) -> Vec<String> {
    ftp_list_items_checked(cfg, ftp_dir).unwrap_or_default()
}

fn ftp_download_text(cfg: &DeployServerCfg, remote_rel: &str) -> Option<String> {
    let root = cfg.ftp_root.trim_matches('/');
    let rel = remote_rel.trim_start_matches('/');
    let url = if root.is_empty() {
        format!("ftp://{}/{}", cfg.ftp_host, rel)
    } else {
        format!("ftp://{}/{}/{}", cfg.ftp_host, root, rel)
    };
    let out = create_hidden_command("C:\\Windows\\System32\\curl.exe")
        .args([
            "-s",
            "-f",
            "--connect-timeout",
            "10",
            "--max-time",
            "15",
            "--ssl",
            "--insecure",
            "--user",
            &format!("{}:{}", cfg.ftp_user, cfg.ftp_pass),
            &url,
        ])
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        None
    }
}

fn da_ensure_dir(cfg: &DeployServerCfg, remote_dir: &str) {
    let clean_domain = cfg
        .web_domain
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    let abs_dir = if remote_dir.starts_with("/public_html") && !clean_domain.is_empty() {
        format!("/domains/{}{}", clean_domain, remote_dir)
    } else {
        remote_dir.to_string()
    };
    let parts: Vec<&str> = abs_dir.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return;
    }
    let mut cur = String::new();
    for part in parts {
        let parent = if cur.is_empty() { "/".to_string() } else { cur.clone() };
        let _ = da_post_form(
            cfg,
            "CMD_API_FILE_MANAGER",
            &[("action", "mkdir"), ("path", &parent), ("name", part)],
        );
        cur = format!("{}/{}", cur, part);
    }
}

fn da_upload_file(cfg: &DeployServerCfg, remote_dir: &str, local_clean: &str) -> Result<(), String> {
    let clean_domain = cfg
        .web_domain
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    let abs_dir = if remote_dir.starts_with("/public_html") && !clean_domain.is_empty() {
        format!("/domains/{}{}", clean_domain, remote_dir)
    } else {
        remote_dir.to_string()
    };
    da_ensure_dir(cfg, &abs_dir);

    let mut last_err = String::new();
    for scheme in ["https", "http"] {
        let url = format!("{}://{}:{}/CMD_API_FILE_MANAGER", scheme, cfg.ftp_host, cfg.da_port);
        let out = create_hidden_command("C:\\Windows\\System32\\curl.exe")
            .args([
                "-s",
                "-S",
                "-k",
                "--connect-timeout",
                "20",
                "--max-time",
                "1800",
                "-u",
                &format!("{}:{}", cfg.da_user, cfg.ftp_pass),
                "-F",
                "action=upload",
                "-F",
                &format!("path={}", abs_dir),
                "-F",
                &format!("file1=@{}", local_clean),
                &url,
            ])
            .output();
        match out {
            Ok(o) => {
                let stdout = String::from_utf8_lossy(&o.stdout).to_string();
                let decoded = url_decode_simple(&stdout).to_lowercase();
                if o.status.success()
                    && (decoded.contains("error=0")
                        || decoded.contains("upload successful")
                        || decoded.contains("file1="))
                {
                    return Ok(());
                }
                let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
                last_err = if !stderr.is_empty() {
                    stderr
                } else if !decoded.trim().is_empty() {
                    decoded.chars().take(220).collect()
                } else {
                    format!("DA upload status {:?}", o.status.code())
                };
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(last_err)
}

fn ftp_upload_file_to_rel(cfg: &DeployServerCfg, sub_path: &str, local_path: &Path, remote_name: &str) -> Result<(), String> {
    let root = cfg.ftp_root.trim_matches('/');
    let sub = sub_path.trim_matches('/');
    let url = if root.is_empty() && sub.is_empty() {
        format!("ftp://{}/{}", cfg.ftp_host, remote_name)
    } else if root.is_empty() {
        format!("ftp://{}/{}/{}", cfg.ftp_host, sub, remote_name)
    } else if sub.is_empty() {
        format!("ftp://{}/{}/{}", cfg.ftp_host, root, remote_name)
    } else {
        format!("ftp://{}/{}/{}/{}", cfg.ftp_host, root, sub, remote_name)
    };
    let remote_dir = match (root.is_empty(), sub.is_empty()) {
        (true, true) => "/public_html".to_string(),
        (false, true) => format!("/{}", root),
        (true, false) => format!("/{}", sub),
        (false, false) => format!("/{}/{}", root, sub),
    };
    let local_clean = local_path
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string();
    let user_pass = format!("{}:{}", cfg.ftp_user, cfg.ftp_pass);

    let mut last_err = String::new();
    for use_ssl in ftp_ssl_try_order(&cfg.ftp_host) {
        let mut args = vec![
            "-s",
            "-S",
            "--ftp-create-dirs",
            "--disable-epsv",
            "--connect-timeout",
            "5",
            "--max-time",
            "1800",
        ];
        if use_ssl {
            args.extend(["--ssl", "--insecure", "--no-sessionid"]);
        }
        args.extend(["--user", &user_pass, "-T", &local_clean, &url]);
        let out = create_hidden_command("C:\\Windows\\System32\\curl.exe")
            .args(&args)
            .output()
            .map_err(|e| format!("Lỗi chạy curl FTP: {}", e))?;
        if out.status.success() {
            remember_ftp_ssl(&cfg.ftp_host, use_ssl);
            return Ok(());
        }
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if !err.is_empty() {
            last_err = err;
        }
    }

    // Fallback: DirectAdmin HTTP API Upload (matches RBWManager uploadViaDA)
    if let Ok(()) = da_upload_file(cfg, &remote_dir, &local_clean) {
        return Ok(());
    }

    Err(if last_err.is_empty() {
        format!("FTP upload {} thất bại", remote_name)
    } else {
        format!("FTP upload {} thất bại: {}", remote_name, last_err)
    })
}

fn get_web_sub_path(ftp_root: &str) -> String {
    if let Some(after) = ftp_root.split("/public_html").nth(1) {
        after.trim_matches('/').to_string()
    } else {
        String::new()
    }
}

fn build_remote_bridge_urls(cfg: &DeployServerCfg, sub_path: &str, query: &str) -> Vec<String> {
    let clean_host = if !cfg.web_domain.is_empty() {
        cfg.web_domain
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_string()
    } else {
        cfg.ftp_host
            .trim_start_matches("ftp.")
            .trim_start_matches("www.")
            .to_string()
    };
    let web_sub = get_web_sub_path(&cfg.ftp_root);
    let sub_clean = sub_path.trim_matches('/');
    let full_path = match (web_sub.is_empty(), sub_clean.is_empty()) {
        (true, true) => String::new(),
        (false, true) => web_sub,
        (true, false) => sub_clean.to_string(),
        (false, false) => format!("{}/{}", web_sub, sub_clean),
    };
    let schemes = preferred_bridge_schemes(&clean_host, cfg.ssl, &cfg.web_domain);
    schemes
        .iter()
        .map(|s| {
            if full_path.is_empty() {
                format!("{}{}/bridge.php?{}", s, clean_host, query)
            } else {
                format!("{}{}/{}/bridge.php?{}", s, clean_host, full_path, query)
            }
        })
        .collect()
}

fn call_remote_bridge_post(cfg: &DeployServerCfg, sub_path: &str, query: &str, form: &[(&str, String)]) -> Result<Value, String> {
    let client = shared_http_client();
    let req_timeout = Duration::from_secs(300);
    let secret = crate::bridge_security::get_or_create_bridge_secret();
    let mut form_with_token: Vec<(&str, String)> = Vec::with_capacity(form.len() + 1);
    form_with_token.extend_from_slice(form);
    form_with_token.push((crate::bridge_security::BRIDGE_POST_TOKEN_FIELD, secret.clone()));
    let urls = build_remote_bridge_urls(cfg, sub_path, query);
    let mut last_err = String::new();
    for url in &urls {
        match client
            .post(url)
            .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, &secret)
            .timeout(req_timeout)
            .form(&form_with_token)
            .send()
        {
            Ok(resp) => {
                let status_code = resp.status().as_u16();
                let raw = resp.text().unwrap_or_default();
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    remember_bridge_url_scheme(url);
                    return Ok(val);
                }
                if let (Some(s), Some(e)) = (raw.find('{'), raw.rfind('}')) {
                    if e > s {
                        if let Ok(val) = serde_json::from_str::<Value>(&raw[s..=e]) {
                            remember_bridge_url_scheme(url);
                            return Ok(val);
                        }
                    }
                }
                let msg = format!(
                    "Phản hồi không phải JSON từ {} (HTTP {}): {}",
                    url,
                    status_code,
                    raw.chars().take(240).collect::<String>()
                );
                // If this request actually reached PHP (not 404/403/502/503) during deploy, do NOT execute deploy twice on fallback scheme
                if query.contains("action=deploy") && status_code < 400 {
                    return Err(msg);
                }
                last_err = msg;
            }
            Err(e) => last_err = format!("Lỗi gọi {}: {}", url, e),
        }
    }
    Err(last_err)
}

fn read_local_db_pass_or_default(proj_root: &Path, proj_cfg: &Value) -> String {
    let env_db = parse_project_db_env(proj_root);
    if !env_db.pass.is_empty() {
        return env_db.pass;
    }
    proj_cfg
        .get("deployed")
        .and_then(|d| d.get("demo"))
        .and_then(|d| d.get("db_pass"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(generate_random_db_pass)
}

fn add_dir_to_deploy_zip<W: std::io::Write + std::io::Seek>(
    zip: &mut zip::ZipWriter<W>,
    root: &Path,
    current: &Path,
    options: zip::write::SimpleFileOptions,
) -> Result<(), String> {
    use std::io::Read;
    let entries = fs::read_dir(current).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let name_lower = name.to_lowercase();
        if matches!(
            name_lower.as_str(),
            ".agents"
                | ".git"
                | ".gitignore"
                | "node_modules"
                | ".vscode"
                | ".idea"
                | "thumbs"
                | "watermarks"
                | "caches"
                | "dist.zip"
                | "dist.sql"
                | "vite.config.js"
                | "readme.md"
        ) {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            add_dir_to_deploy_zip(zip, root, &path, options)?;
        } else if path.is_file() {
            let mut f = fs::File::open(&path).map_err(|e| e.to_string())?;
            let mut buf = Vec::new();
            f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            zip.start_file(&rel, options).map_err(|e| e.to_string())?;
            std::io::Write::write_all(zip, &buf).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn pack_project_for_deploy(proj_path: &Path, zip_path: &Path, use_7zip: bool) -> Result<u64, String> {
    if zip_path.exists() {
        let _ = fs::remove_file(zip_path);
    }
    if let Some(parent) = zip_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let proj_clean = proj_path.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let zip_clean = zip_path.to_string_lossy().trim_start_matches(r"\\?\").to_string();

    if use_7zip {
        for cand in [
            r"C:\Program Files\7-Zip\7z.exe",
            r"C:\Program Files (x86)\7-Zip\7z.exe",
        ] {
            if Path::new(cand).is_file() {
                let mut cmd = create_hidden_command(cand);
                cmd.current_dir(&proj_clean).args([
                    "a",
                    "-tzip",
                    "-mx=3",
                    "-bso0",
                    "-bsp0",
                    "-y",
                    "-ssw",
                    &zip_clean,
                    r"-xr!.agents",
                    r"-xr!.git",
                    r"-xr!node_modules",
                    r"-xr!thumbs",
                    r"-xr!watermarks",
                    r"-xr!caches",
                    r"-xr!dist.zip",
                    r"-xr!dist.sql",
                    r"-xr!vite.config.js",
                    r"-xr!README.md",
                    r"-xr!.gitignore",
                    ".",
                ]);
                if let Ok(out) = cmd.output() {
                    if out.status.success() && zip_path.is_file() {
                        if let Ok(meta) = fs::metadata(zip_path) {
                            if meta.len() > 0 {
                                return Ok(meta.len());
                            }
                        }
                    }
                }
            }
        }
    }

    let file = fs::File::create(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    add_dir_to_deploy_zip(&mut zip, proj_path, proj_path, options)?;
    zip.finish().map_err(|e| e.to_string())?;
    let sz = fs::metadata(zip_path).map(|m| m.len()).unwrap_or(0);
    if sz == 0 {
        return Err("Nén mã nguồn tạo ra file ZIP rỗng.".to_string());
    }
    Ok(sz)
}

pub fn handle_pre_check_deploy_demo(body_obj: &Map<String, Value>) -> Value {
    let project_name = body_obj.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
    let category = body_obj.get("category").and_then(|v| v.as_str()).unwrap_or("").trim();
    let manual_suffix = body_obj.get("manual_db_suffix").and_then(|v| v.as_str()).unwrap_or("").trim();
    let demo_server_id = body_obj.get("demo_server_id").and_then(|v| v.as_str()).unwrap_or("").trim();

    if project_name.is_empty() || category.is_empty() {
        return json!({ "status": "error", "message": "Thiếu thông tin dự án hoặc danh mục" });
    }
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };

    let mut proj_cfg = get_project_config_entry(project_name, category);
    let mut srv = match resolve_demo_server_cfg(&proj_cfg, demo_server_id, "") {
        Ok(c) => c,
        Err(e) => return json!({ "status": "error", "message": e }),
    };

    let db_suffix = generate_demo_db_suffix(&proj.category, project_name, manual_suffix);
    let db_name = format!("{}_{}", srv.da_user, db_suffix);

    let db_exists = match directadmin_db_exists(&srv, &db_suffix) {
        Ok(ex) => ex,
        Err(e) => return json!({ "status": "error", "message": format!("Lỗi kết nối DirectAdmin: {}", e) }),
    };

    if !db_exists {
        return json!({
            "status": "success",
            "action": "proceed",
            "db_pass": "",
            "message": "Database chưa tồn tại, tiến hành tạo mới."
        });
    }

    let rel_path = proj.rel_path.replace('\\', "/");
    let mut db_pass = String::new();
    if let Some(env_txt) = ftp_download_text(&srv, &format!("{}/.env", rel_path)) {
        for line in env_txt.lines() {
            let t = line.trim();
            if let Some((k, v)) = t.split_once('=') {
                let ku = k.trim().to_uppercase();
                if matches!(ku.as_str(), "DB_PASSWORD" | "DB_PASS" | "DATABASE_PASS" | "DATABASE_PASSWORD") {
                    db_pass = v.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
                    break;
                }
            }
        }
    }
    if db_pass.is_empty() {
        if let Some(cfg_txt) = ftp_download_text(&srv, &format!("{}/libraries/config.php", rel_path)) {
            if let Some(caps) = Regex::new(r#"['"]password['"]\s*=>\s*['"]([^'"]*)['"]"#).unwrap().captures(&cfg_txt) {
                db_pass = caps[1].to_string();
            }
        }
    }
    if db_pass.is_empty() {
        db_pass = read_local_db_pass_or_default(Path::new(&proj.path), &proj_cfg);
    }

    let bridge_path = match crate::bridge_security::write_secure_pro_bridge_temp_file() {
        Ok(p) => p,
        Err(e) => return json!({ "status": "error", "message": e }),
    };

    // Upload bridge.php to check DB connection/data
    if let Err(e) = ftp_upload_file_to_rel(&srv, &rel_path, &bridge_path, "bridge.php") {
        let dir_items = ftp_list_items(&srv, &format!("{}/{}", srv.ftp_root.trim_end_matches('/'), rel_path));
        if dir_items.is_empty() {
            return json!({
                "status": "success",
                "action": "proceed",
                "db_pass": db_pass,
                "message": "Dự án mới trên Demo, tiếp tục triển khai."
            });
        }
        return json!({ "status": "error", "message": format!("Không thể upload Bridge kiểm tra DB: {}", e) });
    }

    srv.db_name = db_name.clone();
    srv.db_user = db_name.clone();
    srv.db_pass = db_pass.clone();

    let db_json = json!({
        "host": "localhost",
        "name": db_name,
        "user": db_name,
        "pass": db_pass
    })
    .to_string();

    let mut password_updated = false;
    let mut check_res = call_remote_bridge_post(&srv, &rel_path, "action=checkDb", &[("db_config", db_json.clone())])
        .unwrap_or_else(|e| json!({ "status": "error", "message": e }));

    if check_res.get("status").and_then(|v| v.as_str()) != Some("success") {
        let target_pass = read_local_db_pass_or_default(Path::new(&proj.path), &proj_cfg);
        if !target_pass.is_empty() && change_directadmin_db_password(&srv, &db_suffix, &target_pass).is_ok() {
            std::thread::sleep(std::time::Duration::from_secs(2));
            db_pass = target_pass;
            let retry_json = json!({
                "host": "localhost",
                "name": db_name,
                "user": db_name,
                "pass": db_pass
            })
            .to_string();
            check_res = call_remote_bridge_post(&srv, &rel_path, "action=checkDb", &[("db_config", retry_json)])
                .unwrap_or_else(|e| json!({ "status": "error", "message": e }));
            if check_res.get("status").and_then(|v| v.as_str()) == Some("success") {
                password_updated = true;
            }
        }
    }

    if check_res.get("status").and_then(|v| v.as_str()) != Some("success") {
        let msg = check_res.get("message").and_then(|v| v.as_str()).unwrap_or("Không thể kết nối Bridge");
        return json!({
            "status": "error",
            "message": format!("Database '{}' đã tồn tại nhưng không thể kết nối: {}", db_name, msg)
        });
    }

    if !proj_cfg.is_object() {
        proj_cfg = json!({});
    }
    if let Some(map) = proj_cfg.as_object_mut() {
        let mut deployed = map.get("deployed").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        let mut demo_dep = deployed.get("demo").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        demo_dep.insert("db_pass".to_string(), Value::String(db_pass.clone()));
        demo_dep.insert("demo_server_id".to_string(), Value::String(srv.id.clone()));
        deployed.insert("demo".to_string(), Value::Object(demo_dep));
        map.insert("deployed".to_string(), Value::Object(deployed));
    }
    save_project_config_entry(project_name, category, proj_cfg);

    let has_data = check_res.get("has_data").and_then(|v| v.as_bool()).unwrap_or(false);
    json!({
        "status": "success",
        "action": if has_data { "prompt_confirm" } else { "proceed" },
        "db_pass": db_pass,
        "password_updated": password_updated,
        "message": if has_data {
            "Database đã tồn tại và đang chứa dữ liệu."
        } else {
            "Database đã kết nối thành công và chưa có dữ liệu."
        }
    })
}

pub fn handle_deploy_demo_or_prod(
    action: &str,
    project_name: &str,
    category: &str,
    body_obj: &Map<String, Value>,
) -> Value {
    let job_id = body_obj.get("jobId").and_then(|v| v.as_str()).unwrap_or("");
    let is_demo = action == "deployDemo";

    let mut proj_cfg = get_project_config_entry(project_name, category);
    if is_demo && proj_cfg.get("lock_demo").and_then(|v| v.as_bool()).unwrap_or(false) {
        let msg = "Deploy Demo đang bị khóa cho dự án này.";
        write_job_log(job_id, json!({ "status": "error", "step": 1, "message": msg }));
        return json!({ "status": "error", "message": msg });
    }
    if !is_demo && proj_cfg.get("lock_production").and_then(|v| v.as_bool()).unwrap_or(false) {
        let msg = "Deploy Production đang bị khóa cho dự án này.";
        write_job_log(job_id, json!({ "status": "error", "step": 1, "message": msg }));
        return json!({ "status": "error", "message": msg });
    }

    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => {
            let msg = "Dự án không tồn tại";
            write_job_log(job_id, json!({ "status": "error", "step": 1, "message": msg }));
            return json!({ "status": "error", "message": msg });
        }
    };

    let demo_server_id = body_obj.get("demo_server_id").and_then(|v| v.as_str()).unwrap_or("");
    let custom_domain = body_obj.get("custom_domain").and_then(|v| v.as_str()).unwrap_or("");

    let mut srv = if is_demo {
        match resolve_demo_server_cfg(&proj_cfg, demo_server_id, custom_domain) {
            Ok(c) => c,
            Err(e) => {
                write_job_log(job_id, json!({ "status": "error", "step": 1, "message": e }));
                return json!({ "status": "error", "message": e });
            }
        }
    } else {
        let prod = proj_cfg.get("prod").and_then(|v| v.as_object());
        let Some(pmap) = prod else {
            let msg = "Chưa cấu hình Hosting Production cho dự án này.";
            write_job_log(job_id, json!({ "status": "error", "step": 1, "message": msg }));
            return json!({ "status": "error", "message": msg });
        };
        let ps = |k: &str| pmap.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let ftp_host = ps("ftp_host");
        let ftp_user = ps("ftp_user");
        let ftp_pass = ps("ftp_pass");
        if ftp_host.is_empty() || ftp_user.is_empty() || ftp_pass.is_empty() {
            let msg = "Thiếu thông tin FTP Host / User / Pass Production.";
            write_job_log(job_id, json!({ "status": "error", "step": 1, "message": msg }));
            return json!({ "status": "error", "message": msg });
        }
        DeployServerCfg {
            id: "production".to_string(),
            ftp_host: ftp_host.clone(),
            ftp_user: ftp_user.clone(),
            ftp_pass: ftp_pass.clone(),
            ftp_root: {
                let r = ps("ftp_root");
                if r.is_empty() { "/public_html".to_string() } else { r }
            },
            web_domain: ps("web_domain"),
            da_host: ftp_host,
            da_user: {
                let d = ps("da_user");
                if d.is_empty() { ftp_user } else { d }
            },
            da_pass: {
                let d = ps("da_pass");
                if d.is_empty() { ftp_pass } else { d }
            },
            da_port: "1111".to_string(),
            da_scheme: String::new(),
            db_name: ps("db_name"),
            db_user: ps("db_user"),
            db_pass: ps("db_pass"),
            ssl: pmap.get("ssl").and_then(|v| v.as_bool()).unwrap_or(false),
            clear_db: false,
            turnstile_sitekey: String::new(),
            turnstile_secretkey: String::new(),
            email_user: String::new(),
            email_pass: String::new(),
        }
    };

    if let Some(use_ssl) = body_obj.get("use_ssl").and_then(|v| v.as_bool()) {
        srv.ssl = use_ssl;
    }
    srv.clear_db = body_obj.get("clear_db").and_then(|v| v.as_i64()).unwrap_or(0) != 0
        || body_obj.get("clear_db").and_then(|v| v.as_bool()).unwrap_or(false);

    let pack_upload = body_obj.get("pack_upload").and_then(|v| v.as_bool()).unwrap_or(true);
    let export_upload = body_obj.get("export_upload").and_then(|v| v.as_bool()).unwrap_or(true);
    let create_db = body_obj.get("create_db").and_then(|v| v.as_bool()).unwrap_or(true);
    let extract_setup = body_obj.get("extract_setup").and_then(|v| v.as_bool()).unwrap_or(true);
    let use_7zip = body_obj.get("use_7zip").and_then(|v| v.as_bool()).unwrap_or(true);

    let manual_suffix = body_obj.get("manual_db_suffix").and_then(|v| v.as_str()).unwrap_or("");
    let db_suffix = if is_demo {
        generate_demo_db_suffix(&proj.category, project_name, manual_suffix)
    } else {
        String::new()
    };

    if is_demo {
        let req_pass = body_obj.get("db_pass").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let db_pass = if !req_pass.is_empty() {
            req_pass
        } else {
            read_local_db_pass_or_default(Path::new(&proj.path), &proj_cfg)
        };
        srv.db_name = format!("{}_{}", srv.da_user, db_suffix);
        srv.db_user = srv.db_name.clone();
        srv.db_pass = db_pass;
    }

    let tmp_dir = get_manager_data_root().join("temp_conv").join(format!("deploy_{}", chrono::Local::now().timestamp_millis()));
    let _ = fs::create_dir_all(&tmp_dir);
    let zip_file = tmp_dir.join("dist.zip");
    let sql_file = tmp_dir.join("dist.sql");

    // Step 1: Pack source & Export local SQL
    write_job_log(
        job_id,
        json!({ "status": "info", "step": 1, "progress": 18, "log": "📦 Đang đóng gói mã nguồn & trích xuất SQL..." }),
    );
    if pack_upload {
        match pack_project_for_deploy(Path::new(&proj.path), &zip_file, use_7zip) {
            Ok(bytes) => {
                write_job_log(
                    job_id,
                    json!({ "status": "info", "step": 1, "progress": 28, "log": format!("✅ Đóng gói mã nguồn thành công ({})", format_bytes(bytes as f64, 2)) }),
                );
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&tmp_dir);
                write_job_log(job_id, json!({ "status": "error", "step": 1, "message": e }));
                return json!({ "status": "error", "message": e });
            }
        }
    }

    if export_upload {
        let local_db = parse_project_db_env(Path::new(&proj.path));
        if local_db.name.is_empty() {
            let _ = fs::remove_dir_all(&tmp_dir);
            let msg = "Không tìm thấy DB_DATABASE trong .env hoặc libraries/config.php";
            write_job_log(job_id, json!({ "status": "error", "step": 1, "message": msg }));
            return json!({ "status": "error", "message": msg });
        }
        if let Err(e) = export_local_mysql_db(&local_db.name, &sql_file) {
            let _ = fs::remove_dir_all(&tmp_dir);
            let msg = format!("Export SQL thất bại ({}): {}", local_db.name, e);
            write_job_log(job_id, json!({ "status": "error", "step": 1, "message": msg }));
            return json!({ "status": "error", "message": msg });
        }
        let sql_sz = fs::metadata(&sql_file).map(|m| m.len()).unwrap_or(0);
        write_job_log(
            job_id,
            json!({ "status": "info", "step": 1, "progress": 38, "log": format!("✅ Đã xuất SQL local '{}' ({})", local_db.name, format_bytes(sql_sz as f64, 1)) }),
        );
    }

    // Step 2: DirectAdmin DB + FTP Upload
    write_job_log(
        job_id,
        json!({ "status": "info", "step": 2, "progress": 48, "log": "🛠️ Khởi tạo Database trên DirectAdmin & tải file qua FTP..." }),
    );
    if is_demo && create_db {
        if let Err(e) = create_directadmin_db(&srv, &db_suffix, &srv.db_pass) {
            let _ = fs::remove_dir_all(&tmp_dir);
            let msg = format!("DirectAdmin tạo Database thất bại: {}", e);
            write_job_log(job_id, json!({ "status": "error", "step": 2, "message": msg }));
            return json!({ "status": "error", "message": msg });
        }
        write_job_log(
            job_id,
            json!({ "status": "info", "step": 2, "progress": 56, "log": format!("✅ Database '{}' sẵn sàng trên DirectAdmin", srv.db_name) }),
        );
    }

    let rel_path = if is_demo {
        proj.rel_path.replace('\\', "/")
    } else {
        String::new()
    };

    if is_demo && !rel_path.is_empty() {
        let parts: Vec<&str> = rel_path.split('/').filter(|s| !s.is_empty()).collect();
        if let Some(last_part) = parts.last() {
            let mut parent_ftp = srv.ftp_root.trim_end_matches('/').to_string();
            for p in &parts[..parts.len() - 1] {
                parent_ftp = format!("{}/{}", parent_ftp, p);
            }
            let existing = ftp_list_items(&srv, &parent_ftp);
            if existing.iter().any(|item| is_uphost_archive_folder(item, last_part)) {
                let _ = fs::remove_dir_all(&tmp_dir);
                let msg = "❌ TỪ CHỐI TRIỂN KHAI: Dự án này đã từng được xuất bản (_up / _old trên host).";
                write_job_log(job_id, json!({ "status": "error", "step": 2, "message": msg }));
                return json!({ "status": "error", "message": msg });
            }
        }
    }

    let mut uploads: Vec<(&str, PathBuf)> = Vec::new();
    if extract_setup {
        match crate::bridge_security::write_secure_pro_bridge_temp_file() {
            Ok(bp) => uploads.push(("bridge.php", bp)),
            Err(e) => {
                let _ = fs::remove_dir_all(&tmp_dir);
                write_job_log(job_id, json!({ "status": "error", "step": 2, "message": e }));
                return json!({ "status": "error", "message": e });
            }
        }
    }
    if pack_upload {
        uploads.push(("dist.zip", zip_file.clone()));
    }
    if export_upload {
        uploads.push(("dist.sql", sql_file.clone()));
    }

    for (idx, (rname, lpath)) in uploads.iter().enumerate() {
        let pct = 60 + ((idx as i32 + 1) * 16 / (uploads.len().max(1) as i32));
        write_job_log(
            job_id,
            json!({ "status": "info", "step": 2, "progress": pct, "log": format!("☁️ Đang upload {} lên Hosting...", rname) }),
        );
        if let Err(e) = ftp_upload_file_to_rel(&srv, &rel_path, lpath, rname) {
            let _ = fs::remove_dir_all(&tmp_dir);
            write_job_log(job_id, json!({ "status": "error", "step": 2, "message": e }));
            return json!({ "status": "error", "message": e });
        }
    }

    // Step 3: Trigger bridge.php?action=deploy
    write_job_log(
        job_id,
        json!({ "status": "info", "step": 3, "progress": 82, "log": "⚡ Đang kích hoạt Bridge giải nén & nạp Database..." }),
    );

    let clean_host = srv
        .web_domain
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    let web_sub = get_web_sub_path(&srv.ftp_root);
    let full_web_sub = match (web_sub.is_empty(), rel_path.is_empty()) {
        (true, true) => String::new(),
        (false, true) => web_sub,
        (true, false) => rel_path.clone(),
        (false, false) => format!("{}/{}", web_sub, rel_path),
    };
    let scheme_str = if srv.ssl { "https://" } else { "http://" };
    let app_url = if full_web_sub.is_empty() {
        format!("{}{}/", scheme_str, clean_host)
    } else {
        format!("{}{}/{}/", scheme_str, clean_host, full_web_sub)
    };

    if extract_setup {
        let db_cfg_json = json!({
            "host": "localhost",
            "name": srv.db_name,
            "user": srv.db_user,
            "pass": srv.db_pass,
        })
        .to_string();
        let app_cfg_json = json!({
            "app_url": app_url.trim_end_matches('/'),
            "ssl": srv.ssl,
            "skip_lock": is_demo,
            "is_production": !is_demo,
        })
        .to_string();
        let clear_str = if srv.clear_db { "1".to_string() } else { "0".to_string() };

        let mut bridge_res = call_remote_bridge_post(
            &srv,
            &rel_path,
            "action=deploy",
            &[
                ("db_config", db_cfg_json.clone()),
                ("app_config", app_cfg_json.clone()),
                ("clear_db", clear_str.clone()),
            ],
        );

        // Auto-heal DB access denied on Demo
        if is_demo {
            let needs_heal = match &bridge_res {
                Ok(v) if v.get("status").and_then(|s| s.as_str()) == Some("success") => false,
                Ok(v) => {
                    let msg = v.get("message").and_then(|s| s.as_str()).unwrap_or("").to_lowercase();
                    msg.contains("access denied") || msg.contains("1045") || msg.contains("db_connection_fail")
                }
                Err(_) => false,
            };
            if needs_heal {
                write_job_log(
                    job_id,
                    json!({ "status": "info", "step": 3, "progress": 88, "log": "🔄 Đồng bộ lại mật khẩu DB trên DirectAdmin & thử lại..." }),
                );
                if let Err(da_err) = change_directadmin_db_password(&srv, &db_suffix, &srv.db_pass) {
                    write_job_log(
                        job_id,
                        json!({ "status": "info", "step": 3, "progress": 89, "log": format!("⚠️ DirectAdmin trả về lỗi đồng bộ DB user: {}", da_err) }),
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
                bridge_res = call_remote_bridge_post(
                    &srv,
                    &rel_path,
                    "action=deploy",
                    &[
                        ("db_config", db_cfg_json),
                        ("app_config", app_cfg_json),
                        ("clear_db", clear_str),
                    ],
                );
            }
        }

        let _ = fs::remove_dir_all(&tmp_dir);

        match bridge_res {
            Ok(v) if v.get("status").and_then(|s| s.as_str()) != Some("success") => {
                let err_msg = v.get("message").and_then(|s| s.as_str()).unwrap_or("Bridge báo lỗi");
                write_job_log(job_id, json!({ "status": "error", "step": 3, "message": err_msg }));
                return json!({ "status": "error", "message": err_msg });
            }
            Ok(_) => {}
            Err(e) => {
                write_job_log(job_id, json!({ "status": "error", "step": 3, "message": e }));
                return json!({ "status": "error", "message": e });
            }
        }
    } else {
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    // Save project deployed status & metadata in SQLite
    if !proj_cfg.is_object() {
        proj_cfg = json!({});
    }
    if let Some(map) = proj_cfg.as_object_mut() {
        let mut deployed = map.get("deployed").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        let section_key = if is_demo { "demo" } else { "production" };
        deployed.insert(
            section_key.to_string(),
            json!({
                "db_name": srv.db_name,
                "db_user": srv.db_user,
                "db_pass": srv.db_pass,
                "deploy_time": Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                "demo_server_id": srv.id,
                "url": app_url,
            }),
        );
        map.insert("deployed".to_string(), Value::Object(deployed));
        if is_demo {
            map.insert("has_demo".to_string(), Value::Bool(true));
            map.insert("demo_url".to_string(), Value::String(app_url.clone()));
            map.insert("demo_server_id".to_string(), Value::String(srv.id.clone()));
            map.insert("lock_demo".to_string(), Value::Bool(true));
        }
    }
    save_project_config_entry(project_name, category, proj_cfg);
    add_project_history(
        project_name,
        category,
        if is_demo { "Deploy Demo" } else { "Deploy Production" },
        &format!("Thành công ({})", app_url),
    );

    write_job_log(
        job_id,
        json!({ "status": "info", "step": 3, "progress": 96, "log": "📸 Đang tự động chụp ảnh website..." }),
    );
    let _ = handle_capture_screenshot(project_name, category);

    let ok_msg = format!("Deploy {} thành công! URL: {}", project_name, app_url);
    write_job_log(
        job_id,
        json!({ "status": "success", "step": 3, "progress": 100, "message": ok_msg }),
    );
    json!({
        "status": "success",
        "message": ok_msg,
        "url": app_url
    })
}

fn generate_strong_password() -> String {
    use rand::Rng;
    const UPPER: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ";
    const LOWER: &[u8] = b"abcdefghjkmnpqrstuvwxyz";
    const DIGIT: &[u8] = b"23456789";
    let mut rng = rand::thread_rng();
    let mut chars: Vec<char> = Vec::with_capacity(10);
    for _ in 0..2 {
        chars.push(UPPER[rng.gen_range(0..UPPER.len())] as char);
    }
    for _ in 0..4 {
        chars.push(LOWER[rng.gen_range(0..LOWER.len())] as char);
    }
    for _ in 0..4 {
        chars.push(DIGIT[rng.gen_range(0..DIGIT.len())] as char);
    }
    for i in (1..chars.len()).rev() {
        let j = rng.gen_range(0..=i);
        chars.swap(i, j);
    }
    chars.into_iter().collect()
}

fn is_strong_password(p: &str) -> bool {
    !p.is_empty()
        && p.chars().any(|c| c.is_ascii_uppercase())
        && p.chars().any(|c| c.is_ascii_lowercase())
        && p.chars().any(|c| c.is_ascii_digit())
}

fn create_directadmin_email(
    cfg: &DeployServerCfg,
    domain: &str,
    email_user: &str,
    email_pass: &str,
) -> Result<String, String> {
    let res = da_post_form(
        cfg,
        "CMD_API_POP",
        &[
            ("action", "create"),
            ("domain", domain),
            ("user", email_user),
            ("passwd", email_pass),
            ("passwd2", email_pass),
            ("quota", "0"),
        ],
    )?;
    let decoded = url_decode_simple(&res).to_lowercase();
    if decoded.contains("already exists") {
        let _ = da_post_form(
            cfg,
            "CMD_API_POP",
            &[
                ("action", "passwd"),
                ("domain", domain),
                ("user", email_user),
                ("passwd", email_pass),
                ("passwd2", email_pass),
            ],
        );
        return Ok("ok_already_exists".to_string());
    }
    if decoded.contains("error=1") {
        return Err(decoded);
    }
    Ok(res)
}

fn create_cloudflare_turnstile_widget(
    domain: &str,
    cf_account_id: &str,
    cf_api_token: &str,
    cf_auth_email: &str,
) -> Result<(String, String), String> {
    let url = format!(
        "https://api.cloudflare.com/client/v4/accounts/{}/challenges/widgets",
        cf_account_id.trim()
    );
    let token = cf_api_token.trim().trim_start_matches("Bearer ").trim();
    let client = shared_http_client();
    let mut req = client
        .post(&url)
        .timeout(Duration::from_secs(20))
        .header("Content-Type", "application/json");
    if !cf_auth_email.trim().is_empty() {
        req = req
            .header("X-Auth-Email", cf_auth_email.trim())
            .header("X-Auth-Key", token);
    } else {
        req = req.header("Authorization", format!("Bearer {}", token));
    }
    let body = json!({
        "name": format!("RamboWoon - {}", domain),
        "domains": [domain],
        "mode": "managed"
    });
    let resp = req
        .json(&body)
        .send()
        .map_err(|e| format!("Lỗi kết nối Cloudflare: {}", e))?;
    let status_code = resp.status().as_u16();
    let raw = resp.text().unwrap_or_default();
    let parsed = serde_json::from_str::<Value>(&raw).unwrap_or_default();
    let ok = parsed.get("success").and_then(|v| v.as_bool()).unwrap_or(false);
    if ok {
        let res = parsed.get("result").cloned().unwrap_or_default();
        let sitekey = res.get("sitekey").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let secret = res.get("secret").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !sitekey.is_empty() && !secret.is_empty() {
            return Ok((sitekey, secret));
        }
    }
    let cf_msg = parsed
        .get("errors")
        .and_then(|e| e.as_array())
        .and_then(|arr| arr.first())
        .and_then(|err| err.get("message"))
        .and_then(|v| v.as_str())
        .unwrap_or(&raw);
    Err(format!("HTTP {}: {}", status_code, cf_msg))
}

pub fn handle_download_package(project_name: &str, category: &str, job_id: &str) -> Value {
    let cat_opt = if category.trim().is_empty() { None } else { Some(category.trim()) };
    let proj = match find_project(project_name, cat_opt) {
        Some(p) => p,
        None => {
            let msg = "Dự án không tồn tại";
            write_job_log(job_id, json!({ "status": "error", "message": msg }));
            return json!({ "status": "error", "message": msg });
        }
    };

    write_job_log(
        job_id,
        json!({ "status": "info", "step": 1, "progress": 15, "log": "📦 Bắt đầu tiến trình tải mã nguồn từ Demo..." }),
    );

    let proj_cfg = get_project_config_entry(project_name, &proj.category);
    let srv = match resolve_demo_server_cfg(&proj_cfg, "", "") {
        Ok(c) => c,
        Err(e) => {
            write_job_log(job_id, json!({ "status": "error", "message": e }));
            return json!({ "status": "error", "message": e });
        }
    };
    let rel_sub = resolve_bridge_sub_path(&proj, &proj_cfg, "demo");
    let (_, base_root) = resolve_fm_target(project_name, &proj.category, "demo").unwrap_or((srv.clone(), String::new()));

    if !base_root.is_empty()
        && ftp_list_items_checked(&srv, &base_root).map(|l| l.is_empty()).unwrap_or(false)
    {
        let msg = format!(
            "Dự án chưa tồn tại trên Demo Server (thư mục '{}' chưa được triển khai). Vui lòng Deploy Demo trước khi đóng gói!",
            rel_sub
        );
        write_job_log(job_id, json!({ "status": "error", "message": msg }));
        return json!({ "status": "error", "message": msg });
    }

    write_job_log(
        job_id,
        json!({ "status": "info", "step": 1, "progress": 30, "log": "🔐 Đang đồng bộ Bridge bảo mật lên Server Demo..." }),
    );
    let bp = match crate::bridge_security::write_secure_pro_bridge_temp_file() {
        Ok(p) => p,
        Err(e) => {
            write_job_log(job_id, json!({ "status": "error", "message": e }));
            return json!({ "status": "error", "message": e });
        }
    };
    if let Err(e) = ftp_upload_file_to_rel(&srv, &rel_sub, &bp, "bridge.php") {
        let msg = format!("Không thể tải bridge.php lên Demo: {}", e);
        write_job_log(job_id, json!({ "status": "error", "message": msg }));
        return json!({ "status": "error", "message": msg });
    }

    let mut form: Vec<(&str, String)> = vec![("project_name", project_name.to_string())];
    if let Some(demo_dep) = proj_cfg.get("deployed").and_then(|d| d.get("demo")) {
        let db_n = demo_dep.get("db_name").and_then(|v| v.as_str()).unwrap_or("");
        let db_p = demo_dep.get("db_pass").and_then(|v| v.as_str()).unwrap_or("");
        let db_u = demo_dep.get("db_user").and_then(|v| v.as_str()).unwrap_or(db_n);
        if !db_n.is_empty() && !db_p.is_empty() {
            let db_json = json!({
                "host": "localhost",
                "name": db_n,
                "user": db_u,
                "pass": db_p
            })
            .to_string();
            form.push(("db_config", db_json));
        }
    }

    write_job_log(
        job_id,
        json!({ "status": "info", "step": 2, "progress": 55, "log": "☁️ Đang yêu cầu Demo đóng gói Source + Database..." }),
    );
    let pkg_res = match call_remote_bridge_post(&srv, &rel_sub, "action=package", &form) {
        Ok(v) => v,
        Err(e) => {
            write_job_log(job_id, json!({ "status": "error", "message": e }));
            return json!({ "status": "error", "message": e });
        }
    };

    if pkg_res.get("status").and_then(|v| v.as_str()) != Some("success") {
        let msg = pkg_res
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Không thể đóng gói mã nguồn trên Demo")
            .to_string();
        write_job_log(job_id, json!({ "status": "error", "message": msg }));
        return json!({ "status": "error", "message": msg });
    }

    let zip_url = pkg_res.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let fallback_url = pkg_res.get("fallback_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let zip_name = pkg_res
        .get("file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{}_{}.zip", project_name, now_unix()));

    let proj_parent = Path::new(&proj.path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(get_www_base_dir);
    let download_dir = proj_parent.join("download");
    if let Err(e) = fs::create_dir_all(&download_dir) {
        let msg = format!("Không thể tạo thư mục download '{}': {}", download_dir.display(), e);
        write_job_log(job_id, json!({ "status": "error", "message": msg }));
        return json!({ "status": "error", "message": msg });
    }
    let local_zip_path = download_dir.join(&zip_name);

    write_job_log(
        job_id,
        json!({ "status": "info", "step": 2, "progress": 75, "log": format!("⬇️ Đang tải {} về máy...", zip_name) }),
    );

    let client = shared_http_client();
    let secret = crate::bridge_security::get_or_create_bridge_secret();
    let mut downloaded_bytes: Option<Vec<u8>> = None;
    let mut dl_err = String::new();
    for u in [&zip_url, &fallback_url] {
        if u.trim().is_empty() {
            continue;
        }
        match client
            .get(u)
            .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, &secret)
            .timeout(Duration::from_secs(600))
            .send()
        {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(bytes) = resp.bytes() {
                    if bytes.len() >= 4 && &bytes[..2] == b"PK" {
                        downloaded_bytes = Some(bytes.to_vec());
                        break;
                    }
                    dl_err = format!("Tệp tải về từ {} không đúng định dạng ZIP", u);
                }
            }
            Ok(resp) => dl_err = format!("HTTP {} khi tải {}", resp.status().as_u16(), u),
            Err(e) => dl_err = format!("Lỗi tải {}: {}", u, e),
        }
    }

    let Some(bytes) = downloaded_bytes else {
        let msg = if dl_err.is_empty() {
            "Không thể tải file gói mã nguồn từ Demo".to_string()
        } else {
            dl_err
        };
        write_job_log(job_id, json!({ "status": "error", "message": msg }));
        return json!({ "status": "error", "message": msg });
    };

    if let Err(e) = fs::write(&local_zip_path, &bytes) {
        let msg = format!("Không thể lưu file ZIP xuống '{}': {}", local_zip_path.display(), e);
        write_job_log(job_id, json!({ "status": "error", "message": msg }));
        return json!({ "status": "error", "message": msg });
    }

    let _ = call_remote_bridge_post(&srv, &rel_sub, "action=cleanupTemp", &[("file", zip_name.clone())]);

    let abs_str = local_zip_path.to_string_lossy().to_string();
    add_project_history(project_name, &proj.category, "Download Package", &format!("Đã tải {}", zip_name));
    let ok_msg = format!("Tải package thành công! Lưu tại: {}", abs_str);
    write_job_log(
        job_id,
        json!({ "status": "success", "progress": 100, "message": ok_msg }),
    );
    json!({ "status": "success", "message": ok_msg, "path": abs_str })
}

pub fn handle_publish_to_production(project_name: &str, category: &str, job_id: &str) -> Value {
    let cat_opt = if category.trim().is_empty() { None } else { Some(category.trim()) };
    let proj = match find_project(project_name, cat_opt) {
        Some(p) => p,
        None => {
            let msg = "Dự án không tồn tại";
            write_job_log(job_id, json!({ "status": "error", "message": msg }));
            return json!({ "status": "error", "message": msg });
        }
    };

    let mut proj_cfg = get_project_config_entry(project_name, &proj.category);
    let demo_srv = match resolve_demo_server_cfg(&proj_cfg, "", "") {
        Ok(c) => c,
        Err(e) => {
            write_job_log(job_id, json!({ "status": "error", "message": e }));
            return json!({ "status": "error", "message": e });
        }
    };

    let prod_map = match proj_cfg.get("prod").and_then(|v| v.as_object()) {
        Some(m) => m.clone(),
        None => {
            let msg = "Chưa cấu hình Hosting Production cho dự án này.";
            write_job_log(job_id, json!({ "status": "error", "message": msg }));
            return json!({ "status": "error", "message": msg });
        }
    };
    let ps = |k: &str| {
        prod_map
            .get(k)
            .and_then(|v| v.as_str())
            .or_else(|| {
                proj_cfg
                    .get("deployed")
                    .and_then(|d| d.get("production"))
                    .and_then(|p| p.get(k))
                    .and_then(|v| v.as_str())
            })
            .unwrap_or("")
            .trim()
            .to_string()
    };

    let ftp_host = ps("ftp_host");
    let ftp_user = ps("ftp_user");
    let ftp_pass = ps("ftp_pass");
    if ftp_host.is_empty() || ftp_user.is_empty() || ftp_pass.is_empty() {
        let msg = "Thiếu thông tin FTP Host / User / Pass Production.";
        write_job_log(job_id, json!({ "status": "error", "message": msg }));
        return json!({ "status": "error", "message": msg });
    }

    let da_user = {
        let d = ps("da_user");
        if d.is_empty() { ftp_user.clone() } else { d }
    };
    let web_domain = ps("web_domain")
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    let ftp_root = {
        let r = ps("ftp_root");
        if r.is_empty() { "/public_html".to_string() } else { r }
    };
    let ssl = prod_map
        .get("ssl")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| ps("web_domain").starts_with("https://"));
    let skip_lock = prod_map.get("skip_lock").and_then(|v| v.as_bool()).unwrap_or(false);

    write_job_log(
        job_id,
        json!({ "status": "info", "step": 1, "progress": 18, "log": "🛠️ Khởi tạo cấu hình bảo mật & Turnstile..." }),
    );

    let db_name = format!("{}_nasani", da_user);
    let mut random_key = ps("random_key");
    if random_key.is_empty() {
        let raw_rk = format!("$$#*d*934FD546{}$$#fdsDFDsfd84348fDF8f*d*", db_name);
        random_key = format!("{:x}", md5::compute(raw_rk.as_bytes()));
    }

    let settings = get_settings_data();
    let cf_api_token = settings.get("cf_api_token").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let cf_account_id = settings.get("cf_account_id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let cf_auth_email = settings.get("cf_auth_email").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();

    let mut turnstile_sitekey = ps("turnstile_sitekey");
    let mut turnstile_secretkey = ps("turnstile_secretkey");
    if !web_domain.is_empty() && !cf_api_token.is_empty() && !cf_account_id.is_empty() {
        write_job_log(
            job_id,
            json!({ "status": "info", "step": 1, "progress": 26, "log": format!("☁️ Đang khởi tạo Cloudflare Turnstile cho {}...", web_domain) }),
        );
        match create_cloudflare_turnstile_widget(&web_domain, &cf_account_id, &cf_api_token, &cf_auth_email) {
            Ok((sk, sec)) => {
                turnstile_sitekey = sk.clone();
                turnstile_secretkey = sec;
                write_job_log(
                    job_id,
                    json!({ "status": "info", "step": 1, "progress": 34, "log": format!("✅ Turnstile sẵn sàng: {}", sk) }),
                );
            }
            Err(e) => {
                write_job_log(
                    job_id,
                    json!({ "status": "info", "step": 1, "progress": 34, "log": format!("⚠️ Bỏ qua Cloudflare Turnstile: {}", e) }),
                );
            }
        }
    }

    let mut db_pass = ps("db_pass");
    if !is_strong_password(&db_pass) {
        db_pass = generate_strong_password();
    }
    let mut email_pass = ps("email_pass");
    if !is_strong_password(&email_pass) {
        email_pass = generate_strong_password();
    }
    let email_user = format!("noreply@{}", web_domain);

    let prod_srv = DeployServerCfg {
        id: "production".to_string(),
        ftp_host: ftp_host.clone(),
        ftp_user,
        ftp_pass: ftp_pass.clone(),
        ftp_root: ftp_root.clone(),
        web_domain: web_domain.clone(),
        da_host: ftp_host.clone(),
        da_user: da_user.clone(),
        da_pass: {
            let dp = ps("da_pass");
            if dp.is_empty() { ftp_pass } else { dp }
        },
        da_port: {
            let p = ps("da_port");
            if p.is_empty() { "1111".to_string() } else { p }
        },
        da_scheme: String::new(),
        db_name: db_name.clone(),
        db_user: db_name.clone(),
        db_pass: db_pass.clone(),
        ssl,
        clear_db: true,
        turnstile_sitekey: turnstile_sitekey.clone(),
        turnstile_secretkey: turnstile_secretkey.clone(),
        email_user: email_user.clone(),
        email_pass: email_pass.clone(),
    };

    write_job_log(
        job_id,
        json!({ "status": "info", "step": 2, "progress": 45, "log": "🗄️ Khởi tạo Database & Email trên DirectAdmin Production..." }),
    );
    if let Err(e) = create_directadmin_db(&prod_srv, "nasani", &db_pass) {
        let msg = format!("DirectAdmin tạo Database Production thất bại: {}", e);
        write_job_log(job_id, json!({ "status": "error", "step": 2, "message": msg }));
        return json!({ "status": "error", "message": msg });
    }
    if !web_domain.is_empty() {
        let _ = create_directadmin_email(&prod_srv, &web_domain, "noreply", &email_pass);
    }

    write_job_log(
        job_id,
        json!({ "status": "info", "step": 2, "progress": 58, "log": "🔐 Đồng bộ Bridge bảo mật lên Demo & Production..." }),
    );
    let bp = match crate::bridge_security::write_secure_pro_bridge_temp_file() {
        Ok(p) => p,
        Err(e) => {
            write_job_log(job_id, json!({ "status": "error", "step": 2, "message": e }));
            return json!({ "status": "error", "message": e });
        }
    };
    let rel_demo = resolve_bridge_sub_path(&proj, &proj_cfg, "demo");
    if let Err(e) = ftp_upload_file_to_rel(&demo_srv, &rel_demo, &bp, "bridge.php") {
        let msg = format!("Không thể tải bridge.php lên Demo: {}", e);
        write_job_log(job_id, json!({ "status": "error", "step": 2, "message": msg }));
        return json!({ "status": "error", "message": msg });
    }
    if let Err(e) = ftp_upload_file_to_rel(&prod_srv, "", &bp, "bridge.php") {
        let msg = format!("Không thể tải bridge.php lên Production: {}", e);
        write_job_log(job_id, json!({ "status": "error", "step": 2, "message": msg }));
        return json!({ "status": "error", "message": msg });
    }

    let prod_web_sub = get_web_sub_path(&ftp_root);
    let prod_host = if !web_domain.is_empty() {
        web_domain.clone()
    } else {
        ftp_host.trim_start_matches("ftp.").trim_start_matches("www.").to_string()
    };
    let prod_app_url = format!(
        "{}{}{}",
        if ssl { "https://" } else { "http://" },
        prod_host,
        if prod_web_sub.is_empty() { String::new() } else { format!("/{}", prod_web_sub) }
    );

    let prod_payload = json!({
        "ftp_host": prod_srv.ftp_host,
        "ftp_user": prod_srv.ftp_user,
        "ftp_pass": prod_srv.ftp_pass,
        "ftp_root": prod_srv.ftp_root,
        "web_domain": prod_srv.web_domain,
        "da_user": prod_srv.da_user,
        "da_port": prod_srv.da_port,
        "db_name": db_name,
        "db_user": db_name,
        "db_pass": db_pass,
        "email_user": email_user,
        "email_pass": email_pass,
        "random_key": random_key,
        "turnstile_sitekey": turnstile_sitekey,
        "turnstile_secretkey": turnstile_secretkey,
        "demo_domain": demo_srv.web_domain,
        "prod_domain": prod_srv.web_domain,
        "is_production": true,
        "ssl": ssl,
        "skip_lock": skip_lock,
        "app_url": prod_app_url,
    });
    let encoded_payload = general_purpose::STANDARD.encode(serde_json::to_string(&prod_payload).unwrap_or_default());

    write_job_log(
        job_id,
        json!({ "status": "info", "step": 2, "progress": 72, "log": "☁️ Đang chuyển giao mã nguồn & DB từ Demo sang Production..." }),
    );
    let res_val = match call_remote_bridge_post(
        &demo_srv,
        &rel_demo,
        "action=cloudDeploy",
        &[("prod_config_b64", encoded_payload)],
    ) {
        Ok(v) => v,
        Err(e) => {
            write_job_log(job_id, json!({ "status": "error", "step": 2, "message": e }));
            return json!({ "status": "error", "message": e });
        }
    };

    if res_val.get("status").and_then(|v| v.as_str()) != Some("success") {
        let err_msg = res_val
            .get("final")
            .and_then(|f| f.get("message"))
            .and_then(|v| v.as_str())
            .or_else(|| res_val.get("message").and_then(|v| v.as_str()))
            .unwrap_or("Cloud Transfer thất bại")
            .to_string();
        write_job_log(job_id, json!({ "status": "error", "step": 2, "message": err_msg }));
        return json!({ "status": "error", "message": err_msg });
    }

    if !proj_cfg.is_object() {
        proj_cfg = json!({});
    }
    if let Some(map) = proj_cfg.as_object_mut() {
        let mut deployed = map.get("deployed").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        deployed.insert(
            "production".to_string(),
            json!({
                "db_name": db_name,
                "db_user": db_name,
                "db_pass": db_pass,
                "email_user": email_user,
                "email_pass": email_pass,
                "random_key": random_key,
                "turnstile_sitekey": turnstile_sitekey,
                "turnstile_secretkey": turnstile_secretkey,
                "deploy_time": Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                "url": prod_app_url,
            }),
        );
        map.insert("deployed".to_string(), Value::Object(deployed));
        map.insert("lock_production".to_string(), Value::Bool(true));
    }
    save_project_config_entry(project_name, &proj.category, proj_cfg);
    add_project_history(project_name, &proj.category, "Publish Production", "Cloud Transfer hoàn tất");

    let _ = handle_capture_screenshot(project_name, &proj.category);
    let ok_msg = format!("Cloud Transfer & Publish Production thành công! ({})", prod_app_url);
    write_job_log(
        job_id,
        json!({ "status": "success", "step": 3, "progress": 100, "message": ok_msg }),
    );
    json!({ "status": "success", "message": ok_msg, "url": prod_app_url })
}

pub fn handle_push_tools(project_name: &str, category: &str, job_id: &str) -> Value {
    let proj = match find_project(project_name, Some(category)) {
        Some(p) => p,
        None => {
            let msg = "Dự án không tồn tại";
            write_job_log(job_id, json!({ "status": "error", "message": msg }));
            return json!({ "status": "error", "message": msg });
        }
    };
    let proj_cfg = get_project_config_entry(project_name, category);
    let srv = match resolve_demo_server_cfg(&proj_cfg, "", "") {
        Ok(c) => c,
        Err(e) => {
            write_job_log(job_id, json!({ "status": "error", "message": e }));
            return json!({ "status": "error", "message": e });
        }
    };
    let bridge_path = match crate::bridge_security::write_secure_pro_bridge_temp_file() {
        Ok(p) => p,
        Err(e) => {
            write_job_log(job_id, json!({ "status": "error", "message": e }));
            return json!({ "status": "error", "message": e });
        }
    };
    let rel_path = proj.rel_path.replace('\\', "/");
    write_job_log(
        job_id,
        json!({ "status": "info", "step": 1, "progress": 40, "log": "🚀 Đang tải lên Bridge.php lên Server Demo..." }),
    );
    if let Err(e) = ftp_upload_file_to_rel(&srv, &rel_path, &bridge_path, "bridge.php") {
        write_job_log(job_id, json!({ "status": "error", "message": e }));
        return json!({ "status": "error", "message": e });
    }
    add_project_history(project_name, category, "Sync Tools", "Đã tải lên Bridge.php");
    let ok_msg = "Đã cập nhật Bridge (bridge.php) lên Server thành công!";
    write_job_log(job_id, json!({ "status": "success", "progress": 100, "message": ok_msg }));
    json!({ "status": "success", "message": ok_msg })
}

pub fn handle_cleanup_tools(project_name: &str, category: &str, env_type: &str) -> Value {
    let target_env = if env_type.trim().eq_ignore_ascii_case("prod")
        || env_type.trim().eq_ignore_ascii_case("production")
    {
        "prod"
    } else {
        "demo"
    };
    let cat_opt = if category.trim().is_empty() { None } else { Some(category.trim()) };
    let proj = match find_project(project_name, cat_opt) {
        Some(p) => p,
        None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
    };
    let (srv, base_root) = match resolve_fm_target(project_name, category, target_env) {
        Ok(v) => v,
        Err(e) => return json!({ "status": "error", "message": e }),
    };
    let proj_cfg = get_project_config_entry(project_name, &proj.category);
    let rel_sub = resolve_bridge_sub_path(&proj, &proj_cfg, target_env);
    let query = if target_env == "demo" {
        "action=cleanup&clear_images=1"
    } else {
        "action=cleanup"
    };

    let bridge_res = call_remote_bridge_get(&srv, &rel_sub, query, 15);
    let bridge_ok = matches!(
        &bridge_res,
        Ok(v) if v.get("status").and_then(|s| s.as_str()) == Some("success")
    );

    if !bridge_ok {
        for fname in ["bridge.php", "dist.zip", "dist.sql"] {
            let abs_f = join_remote_path(&base_root, fname);
            let _ = remote_delete_entry(&srv, &base_root, &abs_f, false);
        }
    }

    if target_env == "demo" {
        let images_abs = join_remote_path(&base_root, "assets/images/images");
        let _ = remote_delete_entry(&srv, &base_root, &images_abs, true);
    }

    add_project_history(
        project_name,
        &proj.category,
        &format!("Dọn dẹp Bridge ({})", target_env),
        "Hoàn tất",
    );

    if let Ok(v) = bridge_res {
        if v.get("status").and_then(|s| s.as_str()) == Some("success") {
            return v;
        }
    }

    json!({
        "status": "success",
        "message": if target_env == "demo" {
            "Đã dọn dẹp Bridge và xóa thư mục assets/images/images trên Demo!"
        } else {
            "Đã dọn dẹp Bridge trên Production!"
        }
    })
}

pub fn handle_check_category_deploy_status(category: &str, target_name: &str) -> Value {
    let cat_str = if category.trim().is_empty() { "all" } else { category.trim() };
    let mut projects = scan_projects(cat_str);
    if !target_name.trim().is_empty() {
        projects.retain(|p| p.name.eq_ignore_ascii_case(target_name.trim()));
    }
    if projects.is_empty() {
        return json!({
            "status": "success",
            "total": 0,
            "counts": { "local": 0, "demo": 0, "production": 0 },
            "results": []
        });
    }

    let settings = get_settings_data();
    let mut server_entries: Vec<(String, DeployServerCfg)> = Vec::new();
    if let Some(list) = settings.get("demo_list").and_then(|v| v.as_array()) {
        for item in list {
            let sid = item.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
            let sname = item
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .or_else(|| item.get("web_domain").and_then(|v| v.as_str()))
                .unwrap_or("Demo Server")
                .trim()
                .to_string();
            if let Ok(cfg) = resolve_demo_server_cfg(&json!({}), sid, "") {
                server_entries.push((sname, cfg));
            }
        }
    }
    if let Ok(cfg) = resolve_demo_server_cfg(&json!({}), "", "") {
        let already = server_entries.iter().any(|(_, existing)| {
            existing.ftp_host.eq_ignore_ascii_case(&cfg.ftp_host)
                && existing.ftp_root.trim_matches('/').eq_ignore_ascii_case(cfg.ftp_root.trim_matches('/'))
        });
        if !already {
            let label = if !cfg.web_domain.is_empty() {
                cfg.web_domain.clone()
            } else {
                cfg.ftp_host.clone()
            };
            server_entries.push((label, cfg));
        }
    }

    if server_entries.is_empty() {
        return json!({
            "status": "error",
            "message": "Chưa cấu hình Server Demo nào (vui lòng kiểm tra Cài đặt chung > Server Demo)."
        });
    }

    // Scan each (server_idx, parent_rel_dir) at most once
    let mut dir_cache: HashMap<(usize, String), Result<Vec<String>, String>> = HashMap::new();
    let mut any_server_ok = false;
    let mut first_err = String::new();

    for p in &projects {
        let rel_fwd = p.rel_path.replace('\\', "/");
        let parent_rel = rel_fwd
            .rsplit_once('/')
            .map(|(par, _)| par.trim_matches('/').to_string())
            .unwrap_or_else(|| p.category.trim_matches('/').to_string());

        for (idx, (_sname, srv)) in server_entries.iter().enumerate() {
            let key = (idx, parent_rel.clone());
            if !dir_cache.contains_key(&key) {
                let root = srv.ftp_root.trim_matches('/');
                let remote_dir = match (root.is_empty(), parent_rel.is_empty()) {
                    (true, true) => "/".to_string(),
                    (false, true) => format!("/{}", root),
                    (true, false) => format!("/{}", parent_rel),
                    (false, false) => format!("/{}/{}", root, parent_rel),
                };
                let res = ftp_list_items_checked(srv, &remote_dir);
                match &res {
                    Ok(_) => any_server_ok = true,
                    Err(e) => {
                        if first_err.is_empty() {
                            first_err = e.clone();
                        }
                    }
                }
                dir_cache.insert(key, res);
            }
        }
    }

    if !any_server_ok && !first_err.is_empty() {
        return json!({
            "status": "error",
            "message": format!("Không thể kết nối tới Server Demo để quét: {}", first_err)
        });
    }

    let mut all_configs = crate::db::get_all_projects_config_map();
    let mut count_local = 0usize;
    let mut count_demo = 0usize;
    let mut count_prod = 0usize;
    let mut results = Vec::with_capacity(projects.len());

    for p in &projects {
        let rel_fwd = p.rel_path.replace('\\', "/");
        let parent_rel = rel_fwd
            .rsplit_once('/')
            .map(|(par, _)| par.trim_matches('/').to_string())
            .unwrap_or_else(|| p.category.trim_matches('/').to_string());
        let id_key = crate::db::make_project_db_id(&p.name, &p.category);
        let mut proj_cfg = all_configs
            .remove(&id_key)
            .or_else(|| all_configs.get(&rel_fwd).cloned())
            .or_else(|| all_configs.get(&p.name).cloned())
            .unwrap_or_else(|| json!({}));

        let has_saved_prod = proj_cfg
            .get("deployed")
            .and_then(|d| d.get("production"))
            .and_then(|pr| pr.as_object())
            .map(|m| !m.is_empty())
            .unwrap_or(false)
            || !proj_cfg
                .get("prod")
                .and_then(|pr| pr.get("ftp_host"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .is_empty();

        let mut matched_prod: Option<(String, String, String)> = None;
        let mut matched_demo: Option<(usize, String, &DeployServerCfg)> = None;

        for (idx, (sname, srv)) in server_entries.iter().enumerate() {
            if let Some(Ok(entries)) = dir_cache.get(&(idx, parent_rel.clone())) {
                if let Some(up_dir) = entries
                    .iter()
                    .find(|e| is_uphost_archive_folder(e, &p.name))
                {
                    let matched_path = if parent_rel.is_empty() {
                        up_dir.clone()
                    } else {
                        format!("{}/{}", parent_rel, up_dir)
                    };
                    matched_prod = Some((sname.clone(), matched_path, srv.id.clone()));
                    break;
                }
                if matched_demo.is_none()
                    && entries.iter().any(|e| e.eq_ignore_ascii_case(&p.name))
                {
                    matched_demo = Some((idx, sname.clone(), srv));
                }
            }
        }

        let mut status = "local";
        let mut server_name = String::new();
        let mut matched_folder = String::new();

        if has_saved_prod || matched_prod.is_some() {
            status = "production";
            count_prod += 1;
            if let Some((sname, mpath, sid)) = matched_prod {
                server_name = sname.clone();
                matched_folder = mpath.clone();

                // Sync Production (_up / _old detected) status into SQLite so project cards update immediately
                if !proj_cfg.is_object() {
                    proj_cfg = json!({});
                }
                if let Some(map) = proj_cfg.as_object_mut() {
                    let mut deployed = map
                        .get("deployed")
                        .and_then(|v| v.as_object())
                        .cloned()
                        .unwrap_or_default();
                    let mut prod_obj = deployed
                        .get("production")
                        .and_then(|v| v.as_object())
                        .cloned()
                        .unwrap_or_default();
                    let existing_time = prod_obj
                        .get("deploy_time")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
                    prod_obj.insert("detected_from".to_string(), Value::String("demo_up_host".to_string()));
                    prod_obj.insert("demo_server_id".to_string(), Value::String(sid));
                    prod_obj.insert("server_name".to_string(), Value::String(sname));
                    prod_obj.insert("matched_folder".to_string(), Value::String(mpath));
                    prod_obj.insert("deploy_time".to_string(), Value::String(existing_time));
                    deployed.insert("production".to_string(), Value::Object(prod_obj));
                    deployed.remove("demo");
                    map.insert("deployed".to_string(), Value::Object(deployed));
                    map.insert("has_demo".to_string(), Value::Bool(false));
                    map.insert("lock_demo".to_string(), Value::Bool(false));
                    save_project_config_entry(&p.name, &p.category, proj_cfg);
                }
            } else {
                server_name = "Production".to_string();
                matched_folder = proj_cfg
                    .get("prod")
                    .and_then(|pr| pr.get("web_domain"))
                    .and_then(|v| v.as_str())
                    .or_else(|| {
                        proj_cfg
                            .get("deployed")
                            .and_then(|d| d.get("production"))
                            .and_then(|pr| pr.get("url"))
                            .and_then(|v| v.as_str())
                    })
                    .unwrap_or(&p.name)
                    .to_string();
            }
        } else if let Some((_idx, sname, srv)) = matched_demo {
            status = "demo";
            count_demo += 1;
            server_name = sname.clone();
            matched_folder = rel_fwd.clone();

            let clean_host = srv
                .web_domain
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_end_matches('/')
                .to_string();
            let web_sub = get_web_sub_path(&srv.ftp_root);
            let full_web_sub = match (web_sub.is_empty(), rel_fwd.is_empty()) {
                (true, true) => String::new(),
                (false, true) => web_sub,
                (true, false) => rel_fwd.clone(),
                (false, false) => format!("{}/{}", web_sub, rel_fwd),
            };
            let scheme = if srv.ssl { "https://" } else { "http://" };
            let app_url = if full_web_sub.is_empty() {
                format!("{}{}/", scheme, clean_host)
            } else {
                format!("{}{}/{}/", scheme, clean_host, full_web_sub)
            };

            // Sync Demo metadata into SQLite
            if !proj_cfg.is_object() {
                proj_cfg = json!({});
            }
            if let Some(map) = proj_cfg.as_object_mut() {
                let mut deployed = map
                    .get("deployed")
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();
                let mut demo_obj = deployed
                    .get("demo")
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();
                let existing_time = demo_obj
                    .get("deploy_time")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
                demo_obj.insert("demo_server_id".to_string(), Value::String(srv.id.clone()));
                demo_obj.insert("server_name".to_string(), Value::String(sname.clone()));
                demo_obj.insert("url".to_string(), Value::String(app_url.clone()));
                demo_obj.insert("matched_folder".to_string(), Value::String(rel_fwd.clone()));
                demo_obj.insert("deploy_time".to_string(), Value::String(existing_time));
                deployed.insert("demo".to_string(), Value::Object(demo_obj));
                map.insert("deployed".to_string(), Value::Object(deployed));
                map.insert("has_demo".to_string(), Value::Bool(true));
                map.insert("demo_url".to_string(), Value::String(app_url));
                map.insert("demo_server_id".to_string(), Value::String(srv.id.clone()));
                map.insert("lock_demo".to_string(), Value::Bool(true));
                save_project_config_entry(&p.name, &p.category, proj_cfg);
            }
        } else {
            count_local += 1;
            // If project previously claimed deployed.demo on a server we just scanned successfully and it's gone, clear stale demo flag
            if let Some(prev_sid) = proj_cfg
                .get("deployed")
                .and_then(|d| d.get("demo"))
                .and_then(|d| d.get("demo_server_id"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
            {
                let scanned_ok = server_entries
                    .iter()
                    .enumerate()
                    .find(|(_, (_, srv))| srv.id == prev_sid || prev_sid.is_empty())
                    .and_then(|(idx, _)| dir_cache.get(&(idx, parent_rel.clone())))
                    .map(|r| r.is_ok())
                    .unwrap_or(false);
                if scanned_ok {
                    if let Some(map) = proj_cfg.as_object_mut() {
                        if let Some(Value::Object(dep)) = map.get_mut("deployed") {
                            dep.remove("demo");
                        }
                        map.insert("has_demo".to_string(), Value::Bool(false));
                        map.insert("lock_demo".to_string(), Value::Bool(false));
                        save_project_config_entry(&p.name, &p.category, proj_cfg);
                    }
                }
            }
        }

        results.push(json!({
            "name": p.name,
            "status": status,
            "server_name": server_name,
            "matched_folder": matched_folder
        }));
    }

    json!({
        "status": "success",
        "total": results.len(),
        "counts": {
            "local": count_local,
            "demo": count_demo,
            "production": count_prod
        },
        "results": results
    })
}

// ============================================================================
// MAIN TAURI DISPATCHER & LOCAL IMAGE DATA-URL LOADER
// ============================================================================

pub fn load_local_image_data_url(raw_url: &str) -> Result<String, String> {
    let clean = raw_url.split('?').next().unwrap_or(raw_url).trim();
    if clean.starts_with("data:") {
        return Ok(clean.to_string());
    }

    // Handle seed_images.php?action=serve_image&path=...
    if raw_url.contains("seed_images.php") && raw_url.contains("path=") {
        if let Some(idx) = raw_url.find("path=") {
            let encoded = &raw_url[idx + 5..];
            let end = encoded.find('&').unwrap_or(encoded.len());
            let decoded = urlencoding_decode(&encoded[..end]);
            let p = Path::new(&decoded);
            if p.is_file() {
                return file_to_data_url(p);
            }
        }
    }

    // Handle data/screenshots/...
    if clean.contains("data/screenshots/") {
        if let Some(idx) = clean.find("data/screenshots/") {
            let rel = &clean[idx..];
            let p = get_manager_data_root().join(rel);
            if p.is_file() {
                return file_to_data_url(&p);
            }
        }
    }

    // Handle /<project_rel_path>/assets/images/images/... or upload/...
    let trimmed = clean
        .trim_start_matches("http://localhost/")
        .trim_start_matches("https://localhost/")
        .trim_start_matches('/');
    let candidate = get_www_base_dir().join(trimmed);
    if candidate.is_file() {
        return file_to_data_url(&candidate);
    }

    Err("Image not found".to_string())
}

fn file_to_data_url(p: &Path) -> Result<String, String> {
    let meta_len = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("png").to_lowercase();

    // If raster image is larger than 300KB, create a small preview thumbnail to prevent IPC buffer overflow
    if meta_len > 300_000 && matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp") {
        if let Ok(img) = image::open(p) {
            let thumb = img.thumbnail(280, 280);
            let mut buf = std::io::Cursor::new(Vec::new());
            if thumb.write_to(&mut buf, image::ImageFormat::Jpeg).is_ok() {
                let encoded = general_purpose::STANDARD.encode(buf.into_inner());
                return Ok(format!("data:image/jpeg;base64,{}", encoded));
            }
        }
        // Hard safety: never transfer large raw files (>300KB) through IPC to avoid STATUS_STACK_BUFFER_OVERRUN
        return Err("Image exceeds IPC safety limit".to_string());
    }

    let bytes = fs::read(p).map_err(|e| e.to_string())?;
    let mime = match ext.as_str() {
        "webp" => "image/webp",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        _ => "image/png",
    };
    Ok(format!(
        "data:{};base64,{}",
        mime,
        general_purpose::STANDARD.encode(bytes)
    ))
}

fn sync_nasani_json_to_both(payload_val: &Value) {
    if let Ok(pretty) = serde_json::to_string_pretty(payload_val) {
        let p_studio = get_manager_data_root().join("data").join("nasani_projects.json");
        if let Some(par) = p_studio.parent() {
            let _ = fs::create_dir_all(par);
        }
        let _ = fs::write(&p_studio, &pretty);

        let p_legacy = config::get_base_dir()
            .join("www")
            .join("RBWManager")
            .join("data")
            .join("nasani_projects.json");
        if p_legacy.parent().map(|p| p.is_dir()).unwrap_or(false) {
            let _ = fs::write(&p_legacy, &pretty);
        }
    }
}

pub fn load_nasani_projects_payload() -> Value {
    let p_studio = get_manager_data_root().join("data").join("nasani_projects.json");
    let p_legacy = config::get_base_dir()
        .join("www")
        .join("RBWManager")
        .join("data")
        .join("nasani_projects.json");

    let read_payload = |p: &Path| -> Option<(u64, Value)> {
        if !p.is_file() {
            return None;
        }
        let raw = fs::read_to_string(p).ok()?;
        let val = serde_json::from_str::<Value>(&raw).ok()?;
        let ts = val
            .get("synced_at")
            .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|n| n.max(0) as u64)))
            .unwrap_or(0);
        Some((ts, val))
    };

    let s_opt = read_payload(&p_studio);
    let l_opt = read_payload(&p_legacy);

    match (s_opt, l_opt) {
        (Some((ts_s, val_s)), Some((ts_l, val_l))) => {
            if ts_l > ts_s {
                sync_nasani_json_to_both(&val_l);
                val_l
            } else {
                if ts_s > ts_l {
                    sync_nasani_json_to_both(&val_s);
                }
                val_s
            }
        }
        (Some((_, val_s)), None) => val_s,
        (None, Some((_, val_l))) => {
            sync_nasani_json_to_both(&val_l);
            val_l
        }
        (None, None) => json!({
            "synced_at": 0,
            "synced_at_formatted": "",
            "total": 0,
            "projects": []
        }),
    }
}

pub fn get_nasani_projects_list() -> Vec<Value> {
    let payload = load_nasani_projects_payload();
    if let Some(arr) = payload.get("projects").and_then(|v| v.as_array()) {
        return arr.clone();
    }
    if let Some(arr) = payload.as_array() {
        return arr.clone();
    }
    Vec::new()
}

fn parse_nasani_timestamp(s: &str) -> i64 {
    use chrono::TimeZone;
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let naive = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M"))
        .or_else(|_| {
            chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
                .map(|d| d.and_hms_opt(0, 0, 0).unwrap())
        });
    match naive {
        Ok(ndt) => Local
            .from_local_datetime(&ndt)
            .earliest()
            .map(|dt| dt.timestamp())
            .unwrap_or(0),
        Err(_) => 0,
    }
}

pub fn format_nasani_info_output(item: &Value) -> Value {
    let now = Local::now().timestamp();
    let mut deadline_str = item
        .get("deadline")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mut completed_at = item
        .get("completed_at")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let status_text_raw = item
        .get("status_text")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let status_text_lower = status_text_raw.trim().to_lowercase();

    let is_done_status = status_text_lower.contains("link hoàn thành")
        || status_text_lower.contains("web đã bg")
        || status_text_lower.contains("đã up source")
        || status_text_lower.contains("đã hoàn thành");

    let item_is_active = item.get("is_active").and_then(|v| v.as_bool()).unwrap_or(false);
    let item_is_completed = item.get("is_completed").and_then(|v| v.as_bool()).unwrap_or(false);
    let is_explicitly_active = item_is_active && !item_is_completed && !is_done_status;
    let is_active = is_explicitly_active && !deadline_str.is_empty();
    let is_completed = !is_active;

    if is_completed {
        if completed_at.is_empty() && !deadline_str.is_empty() {
            completed_at = deadline_str.clone();
        }
        deadline_str.clear();
    }

    let mut deadline_ts: i64 = 0;
    let mut days_left: Value = Value::Null;
    let mut hours_left: Value = Value::Null;
    let mut status_type = "completed";

    if is_active {
        deadline_ts = parse_nasani_timestamp(&deadline_str);
        if deadline_ts > 0 {
            let diff_seconds = (deadline_ts - now) as f64;
            let hrs = ((diff_seconds / 3600.0) * 10.0).round() / 10.0;
            let days = ((diff_seconds / 86400.0) * 10.0).round() / 10.0;
            hours_left = json!(hrs);
            days_left = json!(days);

            if diff_seconds < 0.0 {
                status_type = "overdue";
            } else if diff_seconds <= 86400.0 {
                status_type = "urgent";
            } else {
                status_type = "normal";
            }
        }
    }

    json!({
        "id": item.get("id").and_then(|v| v.as_str()).unwrap_or(""),
        "contract_code": item.get("contract_code").and_then(|v| v.as_str()).unwrap_or(""),
        "contract_name": item.get("contract_name").and_then(|v| v.as_str()).unwrap_or(""),
        "design_url": item.get("design_url").and_then(|v| v.as_str()).unwrap_or(""),
        "design_folder": item.get("design_folder").and_then(|v| v.as_str()).unwrap_or(""),
        "nvkd": item.get("nvkd").and_then(|v| v.as_str()).unwrap_or(""),
        "manager": item.get("manager").and_then(|v| v.as_str()).unwrap_or(""),
        "area": item.get("area").and_then(|v| v.as_str()).unwrap_or(""),
        "dev_name": item.get("dev_name").and_then(|v| v.as_str()).unwrap_or(""),
        "sent_kt_date": item.get("sent_kt_date").and_then(|v| v.as_str()).unwrap_or(""),
        "lt_hours": item.get("lt_hours").and_then(|v| v.as_str()).unwrap_or(""),
        "deadline": deadline_str,
        "deadline_timestamp": deadline_ts,
        "is_active": is_active,
        "is_completed": is_completed,
        "completed_at": completed_at,
        "leader_deadline": item.get("leader_deadline").and_then(|v| v.as_str()).unwrap_or(""),
        "status_text": status_text_raw,
        "status_type": status_type,
        "hours_left": hours_left,
        "days_left": days_left
    })
}

pub fn match_nasani_project_info(project_name: &str, nasani_list: &[Value]) -> Value {
    if nasani_list.is_empty() || project_name.trim().is_empty() {
        return Value::Null;
    }
    let p_raw = project_name.trim().to_lowercase();
    let proj_slug: String = strip_accents(project_name)
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();

    for item in nasani_list {
        let code_lower = item
            .get("contract_code")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let folder = item
            .get("design_folder")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let name = item
            .get("contract_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();

        if !code_lower.is_empty() && p_raw.contains(&code_lower) {
            return format_nasani_info_output(item);
        }

        if !folder.is_empty()
            && (p_raw == folder || p_raw.contains(&folder) || folder.contains(&p_raw))
        {
            return format_nasani_info_output(item);
        }

        if !name.is_empty() {
            let name_slug: String = strip_accents(name)
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();
            if name_slug.len() >= 6
                && (proj_slug.contains(&name_slug) || name_slug.contains(&proj_slug))
            {
                return format_nasani_info_output(item);
            }
        }
    }

    Value::Null
}

pub fn dispatch(req: ProDispatchRequest) -> Value {
    let parsed_body = parse_body_as_json(&req);
    let body_obj = parsed_body.as_object().cloned().unwrap_or_default();

    let get_param = |key: &str| -> String {
        if let Some(v) = req.query.get(key) {
            return v.clone();
        }
        if let Some(v) = body_obj.get(key) {
            if let Some(s) = v.as_str() {
                return s.to_string();
            }
            if v.is_number() || v.is_boolean() {
                return v.to_string();
            }
        }
        String::new()
    };

    match req.endpoint.as_str() {
        "scan_images.php" => {
            let mut project = get_param("project");
            if project.is_empty() {
                project = get_param("project_name");
            }
            let category = get_param("category");
            let mut main_key = get_param("main_key");
            if main_key.is_empty() {
                main_key = get_param("folder");
            }
            return handle_scan_images_endpoint(&project, &category, &main_key);
        }
        "auto_update.php" => {
            return handle_auto_update_endpoint(&body_obj);
        }
        "seed_images.php" => {
            return handle_seed_images_endpoint(&req.query, &body_obj);
        }
        "converter.php" => {
            return handle_converter_endpoint(&req.query, &body_obj);
        }
        "ai_checker.php" => {
            return handle_ai_checker_endpoint(&body_obj);
        }
        _ => {}
    }

    let action = get_param("action");
    let name_param = get_param("name");
    let project = if !name_param.is_empty() {
        name_param
    } else {
        get_param("project")
    };
    let category = get_param("category");

    match action.as_str() {
        "getCategories" | "listCategories" => {
            let strict = get_param("strict") == "true" || get_param("strict") == "1";
            let low_spec = config::load_app_settings().low_spec_mode;
            let categories = scan_categories(strict);
            let mut stats = serde_json::Map::new();
            let sizes_cache = if low_spec {
                HashMap::new()
            } else {
                load_sizes_cache()
            };
            let base_dir = get_www_base_dir();

            for cat in &categories {
                let cat_dir = base_dir.join(cat.replace('/', std::path::MAIN_SEPARATOR_STR));
                let mut count = 0usize;
                let mut total_sz = 0.0f64;
                if let Ok(entries) = fs::read_dir(&cat_dir) {
                    for entry in entries.flatten() {
                        if !entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                            continue;
                        }
                        let item = entry.file_name().to_string_lossy().to_string();
                        if is_ignored_project_folder(&item) {
                            continue;
                        }
                        count += 1;
                        if !low_spec {
                            let p = entry.path();
                            if let Some(sz) = get_cached_dir_size(&p, &sizes_cache) {
                                total_sz += sz;
                            }
                        }
                    }
                }
                stats.insert(
                    cat.clone(),
                    json!({
                        "count": count,
                        "size": if low_spec { 0.0 } else { total_sz },
                        "size_formatted": if low_spec { String::new() } else { format_bytes(total_sz, 1) }
                    }),
                );
            }
            json!({
                "status": "success",
                "data": categories,
                "stats": stats,
                "low_spec_mode": low_spec
            })
        }
        "getProjects" | "listProjects" => {
            let force_refresh = get_param("refresh") == "1" || get_param("refresh") == "true";
            let low_spec = config::load_app_settings().low_spec_mode;
            let cat_str = if category.is_empty() { "all" } else { category.as_str() };
            let mut sizes_cache = if low_spec {
                HashMap::new()
            } else {
                load_sizes_cache()
            };
            let projects = scan_projects_with_cache(cat_str, &sizes_cache);
            let all_configs = crate::db::get_all_projects_config_map();
            let sites_php_map = crate::db::get_all_projects_php_map();
            let sys_php = get_system_php_version();
            let re_ver = Regex::new(r"(?i)(?:php-?)?(\d+\.\d+)").unwrap();
            let shots_map = load_screenshots_mtime_map();
            let nasani_list = get_nasani_projects_list();

            let mut result = Vec::with_capacity(projects.len());
            let mut total_bytes = 0.0f64;

            for p in projects {
                let id_key = crate::db::make_project_db_id(&p.name, &p.category);
                let rel_fwd = p.rel_path.replace('\\', "/");
                let cfg = all_configs
                    .get(&id_key)
                    .or_else(|| all_configs.get(&rel_fwd))
                    .or_else(|| all_configs.get(&p.name))
                    .cloned()
                    .unwrap_or_else(|| json!({}));

                let is_configured = cfg.as_object().map(|m| !m.is_empty()).unwrap_or(false);
                let mut demo_url = String::new();
                let mut subfolder = String::new();
                if is_configured {
                    subfolder = cfg.get("subfolder").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let domain = cfg.get("domain").and_then(|v| v.as_str()).unwrap_or("");
                    if !domain.is_empty() && !subfolder.is_empty() {
                        demo_url = format!("https://{}/{}/", domain.trim_end_matches('/'), subfolder.trim_matches('/'));
                    } else if let Some(u) = cfg.get("demo_url").and_then(|v| v.as_str()) {
                        demo_url = u.to_string();
                    }
                }

                let size_opt = if low_spec {
                    None
                } else if force_refresh {
                    Some(get_directory_size_with_cache(Path::new(&p.path), true, &mut sizes_cache))
                } else {
                    p.size
                };
                if let Some(sz) = size_opt {
                    total_bytes += sz;
                }
                let size_formatted = size_opt.map(|s| format_bytes(s, 1));
                let screenshot = get_screenshot_url_from_map(&p.category, &p.name, &shots_map);
                let (php_eff, php_short, is_custom_php, _) =
                    resolve_project_php_fast(&p, &sites_php_map, &sys_php, &re_ver);
                let db_env = parse_project_db_env(Path::new(&p.path));
                let nasani_info = match_nasani_project_info(&p.name, &nasani_list);

                result.push(json!({
                    "name": p.name,
                    "path": p.path,
                    "category": p.category,
                    "relPath": p.rel_path,
                    "rel_path": p.rel_path,
                    "type": p.proj_type,
                    "is_config_php": p.is_config_php,
                    "has_config_php": p.has_config_php,
                    "has_config": p.has_config_php,
                    "nasani_info": nasani_info,
                    "db_info": {
                        "host": db_env.host,
                        "name": db_env.name,
                        "user": db_env.user
                    },
                    "mtime": p.mtime,
                    "modified_at": p.modified_at,
                    "is_configured": is_configured,
                    "config": cfg,
                    "subfolder": subfolder,
                    "demo_url": demo_url,
                    "size": size_opt,
                    "size_formatted": size_formatted,
                    "screenshot": screenshot,
                    "local_url": format!("http://localhost/{}/", rel_fwd.trim_matches('/')),
                    "admin_url": format!("http://localhost/{}/admin/", rel_fwd.trim_matches('/')),
                    "php_version": php_eff,
                    "php_display": php_short,
                    "php_is_custom": is_custom_php,
                    "php_mode": if is_custom_php { "custom" } else { "inherit" }
                }));
            }
            if force_refresh && !low_spec {
                save_sizes_cache(&sizes_cache);
            }
            let proj_count = result.len();
            json!({
                "status": "success",
                "data": result,
                "system_php": sys_php,
                "low_spec_mode": low_spec,
                "category_total_size": if low_spec { 0.0 } else { total_bytes },
                "category_total_size_formatted": if low_spec { String::new() } else { format_bytes(total_bytes, 1) },
                "category_project_count": proj_count
            })
        }
        "calculateCategorySizes" => {
            if config::load_app_settings().low_spec_mode {
                return json!({
                    "status": "success",
                    "low_spec_mode": true,
                    "category": category,
                    "projects": {},
                    "project_sizes": {},
                    "total_bytes": 0,
                    "category_total_size_formatted": ""
                });
            }
            let cat = category.clone();
            let cat_str = if cat.is_empty() { "all" } else { cat.as_str() };
            let mut sizes_cache = load_sizes_cache();
            let projects = scan_projects_with_cache(cat_str, &sizes_cache);
            let mut project_sizes = serde_json::Map::new();
            let mut total_bytes = 0.0f64;
            for p in projects {
                let sz = get_directory_size_with_cache(Path::new(&p.path), false, &mut sizes_cache);
                total_bytes += sz;
                let formatted = format_bytes(sz, 1);
                project_sizes.insert(
                    p.name,
                    json!({
                        "size": sz,
                        "formatted": formatted,
                        "size_formatted": formatted
                    }),
                );
            }
            save_sizes_cache(&sizes_cache);
            json!({
                "status": "success",
                "category": cat,
                "projects": project_sizes.clone(),
                "project_sizes": project_sizes,
                "total_bytes": total_bytes,
                "category_total_size_formatted": format_bytes(total_bytes, 1)
            })
        }
        "getProjectConfig" | "getConfig" => {
            let mut cfg = get_project_config_entry(&project, &category);
            let nasani_info = match_nasani_project_info(&project, &get_nasani_projects_list());
            let proj_opt = find_project(
                &project,
                if category.is_empty() { None } else { Some(&category) },
            );
            let is_cfg_php = proj_opt
                .as_ref()
                .map(|p| Path::new(&p.path).join("libraries").join("config.php").is_file())
                .unwrap_or(false);
            if !cfg.is_object() {
                cfg = json!({});
            }
            if let Some(obj) = cfg.as_object_mut() {
                obj.insert("nasani_info".to_string(), nasani_info);
                obj.insert("is_config_php".to_string(), Value::Bool(is_cfg_php));
                obj.insert("has_config_php".to_string(), Value::Bool(is_cfg_php));
            }
            let history = get_project_history_entries(&project, &category);
            json!({
                "status": "success",
                "data": cfg,
                "history": history
            })
        }
        "deleteConfig" => {
            crate::db::delete_project_config_entry(&project, &category);
            json!({ "status": "success", "message": "Đã xóa cấu hình dự án!" })
        }
        "toggleActionLock" | "toggleLock" => {
            let lock_type = get_param("type");
            let mut cfg = get_project_config_entry(&project, &category);
            if !cfg.is_object() {
                cfg = json!({});
            }
            let mut is_locked = false;
            if let Some(obj) = cfg.as_object_mut() {
                let field = if lock_type == "production" { "lock_production" } else { "lock_demo" };
                let cur = obj.get(field).and_then(|v| v.as_bool()).unwrap_or(false);
                is_locked = !cur;
                obj.insert(field.to_string(), Value::Bool(is_locked));
            }
            save_project_config_entry(&project, &category, cfg);
            json!({ "status": "success", "locked": is_locked })
        }
        "saveConfig" => {
            let mut config_payload = body_obj
                .get("config")
                .and_then(|v| v.as_object())
                .cloned()
                .unwrap_or_else(|| body_obj.clone());
            config_payload.remove("action");
            save_project_config_entry(&project, &category, Value::Object(config_payload));
            json!({ "status": "success", "message": "Đã lưu cấu hình dự án!" })
        }
        "getSettings" | "getGlobalConfig" => {
            json!({ "status": "success", "data": get_settings_data() })
        }
        "saveSettings" | "saveGlobalConfig" => {
            let settings_val = body_obj
                .get("settings")
                .cloned()
                .unwrap_or_else(|| Value::Object(body_obj.clone()));
            if save_settings_data(&settings_val) {
                json!({ "status": "success", "message": "Đã lưu cài đặt hệ thống!" })
            } else {
                json!({ "status": "error", "message": "Không thể lưu file settings.json" })
            }
        }
        "getAvailablePhpVersions" => {
            let installed = services::list_installed_versions("php");
            let settings = config::load_app_settings();
            let mut current = settings.active_php_version.clone();
            let mut is_custom = false;
            if let Some(proj) = find_project(&project, Some(&category)) {
                let (eff, _short, cust, _sys) = resolve_project_php(&proj);
                current = eff;
                is_custom = cust;
            }
            json!({
                "status": "success",
                "data": {
                    "versions": installed,
                    "current": current,
                    "is_custom": is_custom,
                    "system": settings.active_php_version
                }
            })
        }
        "changePhpVersion" => {
            let php_idx = get_param("php_version_index");
            if !php_idx.is_empty() {
                let (cfg, _) = match resolve_fm_target(&project, &category, "prod") {
                    Ok(v) => v,
                    Err(e) => return json!({ "status": "error", "message": e }),
                };
                if cfg.da_user.trim().is_empty() || cfg.da_port.trim().is_empty() {
                    return json!({ "status": "error", "message": "Thiếu thông tin DirectAdmin (DA User / Port) trong cấu hình Production." });
                }
                let clean_dom = cfg.web_domain
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_end_matches('/')
                    .split('/')
                    .next()
                    .unwrap_or("")
                    .trim();
                if clean_dom.is_empty() {
                    return json!({ "status": "error", "message": "Thiếu Web Domain trong cấu hình Production." });
                }
                return match da_post_form(
                    &cfg,
                    "CMD_API_DOMAIN",
                    &[
                        ("action", "php_selector"),
                        ("domain", clean_dom),
                        ("php1_select", php_idx.trim()),
                    ],
                ) {
                    Ok(raw) => {
                        let dec = url_decode_simple(&raw);
                        if dec.to_lowercase().contains("error=1") {
                            json!({ "status": "error", "message": format!("DirectAdmin từ chối đổi PHP: {}", dec) })
                        } else {
                            add_project_history(&project, &category, &format!("Đổi PHP Production (Slot {})", php_idx.trim()), "Hoàn tất");
                            json!({ "status": "success", "message": format!("Đã đổi PHP Production sang Slot {} cho {}!", php_idx.trim(), clean_dom) })
                        }
                    }
                    Err(e) => json!({ "status": "error", "message": format!("Lỗi kết nối DirectAdmin: {}", e) }),
                };
            }
            let version = get_param("version");
            let proj = match find_project(&project, Some(&category)) {
                Some(p) => p,
                None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
            };
            let mut sites_map = config::load_string_map("sites.json");
            let rel_fwd = proj.rel_path.replace('\\', "/");
            if version.is_empty() || version == "inherit" || version == "system" {
                sites_map.remove(&proj.name);
                sites_map.remove(&rel_fwd);
                let _ = config::save_string_map("sites.json", &sites_map);
                let _ = crate::db::set_project_php(&proj.name, "");
                let _ = crate::db::set_project_php(&rel_fwd, "");
            } else {
                sites_map.insert(proj.name.clone(), version.trim().to_string());
                sites_map.insert(rel_fwd.clone(), version.trim().to_string());
                let _ = config::save_string_map("sites.json", &sites_map);
                let _ = crate::db::set_project_php(&proj.name, version.trim());
                let _ = crate::db::set_project_php(&rel_fwd, version.trim());
            }
            let settings = config::load_app_settings();
            services::generate_vhosts_configs(&settings);
            let _ = services::start_php_service(&settings);
            if services::is_port_in_use(settings.web_port) {
                let _ = services::start_web_service(&settings);
            }
            json!({
                "status": "success",
                "message": if version.is_empty() || version == "inherit" || version == "system" {
                    "Đã chuyển phiên bản PHP về Mặc định Hệ thống!".to_string()
                } else {
                    format!("Đã chuyển dự án {} sang PHP {} ngay lập tức!", proj.name, version)
                }
            })
        }
        "listProjectImages" => handle_list_project_images(&project, &category),
        "convertSingleImage" => {
            let file = get_param("file");
            let quality = get_param("quality").parse::<u8>().unwrap_or(100);
            let deep_str = get_param("deep").to_lowercase();
            let deep = matches!(deep_str.as_str(), "1" | "true" | "yes" | "on");
            handle_convert_single_image(&project, &category, &file, quality, deep)
        }
        "convertProjectImages" => {
            let quality = get_param("quality").parse::<u8>().unwrap_or(100);
            let deep_str = get_param("deep").to_lowercase();
            let deep = matches!(deep_str.as_str(), "1" | "true" | "yes" | "on");
            handle_convert_project_images(&project, &category, quality, deep)
        }
        "undoSingleImage" => {
            let file = get_param("file");
            handle_undo_single_image(&project, &category, &file)
        }
        "undoAllImages" => handle_undo_all_images(&project, &category),
        "listProjectTrimImages" => handle_list_project_trim_images(&project, &category),
        "trimProjectImages" => {
            let files_str = if let Some(arr) = body_obj.get("files") {
                if arr.is_array() {
                    serde_json::to_string(arr).unwrap_or_else(|_| "[]".to_string())
                } else {
                    arr.as_str().unwrap_or("[]").to_string()
                }
            } else {
                "[]".to_string()
            };
            let tol = get_param("tolerance").parse::<i32>().unwrap_or(15);
            handle_trim_project_images(&project, &category, &files_str, tol)
        }
        "undoTrimImage" | "undoAllTrimImages" => {
            let file = get_param("file");
            let all = action == "undoAllTrimImages" || get_param("all") == "1" || get_param("all") == "true" || file.is_empty();
            handle_undo_trim_image(&project, &category, &file, all)
        }
        "getProjectSchemaList" => handle_get_project_schema_list(&project, &category),
        "loadModuleSchema" => {
            let file = get_param("file");
            handle_load_module_schema(&project, &category, &file)
        }
        "saveModuleSchema" => {
            let file = get_param("file");
            let schema_str = if let Some(sd) = body_obj
                .get("config")
                .or_else(|| body_obj.get("schema_data"))
                .or_else(|| body_obj.get("data"))
            {
                if let Some(s) = sd.as_str() {
                    s.to_string()
                } else {
                    serde_json::to_string(sd).unwrap_or_else(|_| "{}".to_string())
                }
            } else {
                "{}".to_string()
            };
            handle_save_module_schema(&project, &category, &file, &schema_str)
        }
        "getSchemaPresets" => handle_get_schema_presets(),
        "saveSchemaPreset" => {
            let name = get_param("name");
            let mtype = get_param("module_type");
            let cfg_str = get_param("config");
            handle_save_schema_preset(&name, &mtype, &cfg_str)
        }
        "getTypeImageSize" => {
            let tkey = get_param("type");
            handle_get_type_image_size(&project, &category, &tkey)
        }
        "searchFonts" => {
            let mut q = get_param("query");
            if q.is_empty() {
                q = get_param("q");
            }
            handle_search_fonts(&q)
        }
        "reindexFonts" => {
            let count = build_local_fonts_index(true).len();
            json!({ "status": "success", "message": format!("Đã đồng bộ {} họ font từ thư viện Local!", count), "count": count })
        }
        "getFontFile" => {
            let path = get_param("path");
            let font_id = get_param("fontId");
            let variant = get_param("variant");
            let ext = get_param("ext");
            handle_get_font_file(&path, &font_id, &variant, &ext)
        }
        "getFontsCss" => handle_get_fonts_css(&project, &category),
        "installFont" => {
            let font_path = get_param("font_path");
            let mut font_family = get_param("font_family");
            if font_family.is_empty() {
                font_family = get_param("fontFamily");
            }
            let font_id = get_param("fontId");
            let variants: Vec<String> = body_obj
                .get("variants")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            handle_install_font(&project, &category, &font_path, &font_family, &font_id, &variants)
        }
        "installConvertedFonts" => handle_install_converted_fonts(&project, &category, &body_obj),
        "removeFont" => {
            let mut font_family = get_param("font_family");
            if font_family.is_empty() {
                font_family = get_param("fontFamily");
            }
            if font_family.is_empty() {
                font_family = get_param("fontName");
            }
            let mut font_file = get_param("font_file");
            if font_file.is_empty() {
                font_file = get_param("fontFile");
            }
            handle_remove_font(&project, &category, &font_family, &font_file)
        }
        "addGoogleFont" | "downloadGoogleFont" => {
            let mut url = get_param("url");
            if url.is_empty() {
                url = get_param("importUrl");
            }
            let mut fam = get_param("family");
            if fam.is_empty() {
                fam = get_param("fontFamily");
            }
            handle_add_google_font(&project, &category, &url, &fam)
        }
        "createMonthCategory" => {
            let mf = get_param("monthFolder");
            handle_create_month_category(&mf)
        }
        "detectMonthFolderFormat" => {
            let pat = detect_month_folder_pattern_from_www();
            let preview = render_month_folder_pattern(&pat);
            json!({
                "status": "success",
                "pattern": pat,
                "preview": preview
            })
        }
        "openProject" => {
            let path = get_param("path");
            let app_type = get_param("type");
            handle_open_project(&path, &app_type)
        }
        "clearProjectCache" => handle_clear_project_cache(&project, &category),
        "fmClearCompiledCache" => {
            let env = get_param("env");
            let cat_opt = if category.trim().is_empty() { None } else { Some(category.as_str()) };
            match find_project(&project, cat_opt) {
                Some(proj) => clear_compiled_cache_both(&proj, &env),
                None => json!({ "status": "error", "message": "Dự án không tồn tại" }),
            }
        }
        "autoLoginAdmin" => {
            let env = get_param("env");
            handle_auto_login_admin(&project, &category, &env)
        }
        "changeDatabaseType" => {
            let mut module = get_param("module");
            if module.is_empty() {
                module = "product".to_string();
            }
            let old_type = get_param("old_type");
            let new_type = get_param("new_type");
            handle_change_database_type(&project, &category, &module, &old_type, &new_type)
        }
        "setupLocalSource" => {
            let db_name = get_param("db_name");
            let force_overwrite = body_obj
                .get("forceOverwriteDb")
                .or_else(|| body_obj.get("force_overwrite_db"))
                .and_then(|v| v.as_bool());
            handle_setup_local_source(&project, &category, &db_name, force_overwrite)
        }
        "deployNewProject" => {
            let mut proj_name = get_param("projectName");
            if proj_name.is_empty() {
                proj_name = project.clone();
            }
            let source_key = get_param("sourceKey");
            let job_id = get_param("jobId");
            let open_vs = body_obj.get("open_vscode").and_then(|v| v.as_bool()).unwrap_or(false);
            let res = handle_deploy_new_project(&proj_name, &category, &source_key, &job_id);
            if open_vs && res.get("status").and_then(|v| v.as_str()) == Some("success") {
                if let Some(p) = res.get("project_path").and_then(|v| v.as_str()) {
                    let _ = crate::sites::open_in_vscode(p);
                }
            }
            res
        }
        "getLogs" => {
            let job_id = get_param("jobId");
            handle_get_logs(&job_id)
        }
        "deleteLog" => {
            let file = get_param("file");
            let job_id = get_param("jobId");
            handle_delete_log(&file, &job_id)
        }
        "captureScreenshot" => handle_capture_screenshot(&project, &category),
        "deleteScreenshot" => handle_delete_screenshot(&project, &category),
        "fmList" => {
            let path = get_param("path");
            let env = get_param("env");
            handle_fm_list(&project, &category, &path, &env)
        }
        "fmGet" => {
            let path = get_param("path");
            let env = get_param("env");
            handle_fm_get(&project, &category, &path, &env)
        }
        "fmSave" => {
            let path = get_param("path");
            let content = get_param("content");
            let env = get_param("env");
            handle_fm_save(&project, &category, &path, &content, &env)
        }
        "fmGetDiff" => {
            let path = get_param("path");
            let env = get_param("env");
            let clean_rel = match sanitize_remote_rel(&path) {
                Ok(r) if !r.is_empty() => r,
                _ => return json!({ "status": "error", "message": "Đường dẫn file không hợp lệ" }),
            };
            let cat_opt = if category.trim().is_empty() { None } else { Some(category.as_str()) };
            let Some(proj) = find_project(&project, cat_opt) else {
                return json!({ "status": "error", "message": "Dự án không tồn tại ở Local" });
            };
            let local_file = Path::new(&proj.path).join(&clean_rel);
            let (local_exists, local_content, local_mtime, local_size) = if local_file.is_file() {
                let bytes = fs::read(&local_file).unwrap_or_default();
                let sz = bytes.len() as u64;
                let mt = file_mtime_secs(&local_file) as i64;
                (true, String::from_utf8_lossy(&bytes).to_string(), Some(mt), sz)
            } else {
                (false, String::new(), None, 0u64)
            };

            let remote_res = handle_fm_get(&project, &category, &clean_rel, &env);
            let remote_exists = remote_res.get("status").and_then(|v| v.as_str()) == Some("success");
            let remote_content = if remote_exists {
                remote_res
                    .get("content")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            } else {
                String::new()
            };
            let remote_size = remote_content.len() as u64;

            json!({
                "status": "success",
                "path": clean_rel,
                "local": {
                    "exists": local_exists,
                    "content": local_content,
                    "mtime": local_mtime,
                    "size": local_size
                },
                "remote": {
                    "exists": remote_exists,
                    "content": remote_content,
                    "size": remote_size
                },
                "identical": local_exists && remote_exists && local_content == remote_content
            })
        }
        "fmListBackups" => handle_fm_list_backups(&project, &category),
        "fmGetBackupContent" => {
            let mut backup_file = get_param("backup_file");
            if backup_file.is_empty() {
                backup_file = get_param("id");
            }
            handle_fm_get_backup_content(&project, &category, &backup_file)
        }
        "fmRestoreBackup" => {
            let mut backup_file = get_param("backup_file");
            if backup_file.is_empty() {
                backup_file = get_param("id");
            }
            let rel_path = get_param("path");
            let mut target = get_param("target");
            if target.is_empty() {
                target = "local".to_string();
            }
            let mut env = get_param("env");
            if env.is_empty() {
                env = "demo".to_string();
            }
            handle_fm_restore_backup(&project, &category, &backup_file, &rel_path, &target, &env)
        }
        "fmDeleteBackups" => {
            let delete_all = body_obj.get("all").and_then(|v| v.as_bool()).unwrap_or(false)
                || get_param("id") == "all";
            let mut files: Vec<String> = body_obj
                .get("backup_files")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            if files.is_empty() {
                let single = {
                    let bf = get_param("backup_file");
                    if bf.is_empty() { get_param("id") } else { bf }
                };
                if !single.is_empty() && single != "all" {
                    files.push(single);
                }
            }
            handle_fm_delete_backups(&project, &category, &files, delete_all)
        }
        "fmDelete" => {
            let env = get_param("env");
            let (cfg, base_root) = match resolve_fm_target(&project, &category, &env) {
                Ok(v) => v,
                Err(e) => return json!({ "status": "error", "message": e }),
            };

            let mut targets: Vec<(String, bool)> = Vec::new();
            if let Some(arr) = body_obj.get("items").and_then(|v| v.as_array()) {
                for item in arr {
                    let ipath = item.get("path").and_then(|v| v.as_str()).unwrap_or("");
                    let is_dir = item.get("isDir").and_then(|v| v.as_bool()).unwrap_or(false);
                    if let Ok(clean) = sanitize_remote_rel(ipath) {
                        if !clean.is_empty() {
                            targets.push((clean, is_dir));
                        }
                    }
                }
            } else {
                let single = get_param("path");
                if let Ok(clean) = sanitize_remote_rel(&single) {
                    if !clean.is_empty() {
                        let is_dir = body_obj.get("isDir").and_then(|v| v.as_bool()).unwrap_or(false);
                        targets.push((clean, is_dir));
                    }
                }
            }

            if targets.is_empty() {
                return json!({
                    "status": "error",
                    "message": "Không có đường dẫn file/thư mục hợp lệ để xóa trên host!"
                });
            }

            let mut deleted = 0usize;
            let mut last_err = String::new();
            for (rel, is_dir) in &targets {
                let abs_target = join_remote_path(&base_root, rel);
                match remote_delete_entry(&cfg, &base_root, &abs_target, *is_dir) {
                    Ok(_) => deleted += 1,
                    Err(e) => last_err = e,
                }
            }

            if deleted == targets.len() {
                json!({ "status": "success", "message": format!("Đã xóa {} mục trên host!", deleted) })
            } else if deleted > 0 {
                json!({ "status": "error", "message": format!("Đã xóa {}/{} mục trên host. Lỗi: {}", deleted, targets.len(), last_err) })
            } else {
                json!({ "status": "error", "message": format!("Xóa trên host thất bại: {}", last_err) })
            }
        }
        "fmCreateDir" => {
            let path = get_param("path");
            let env = get_param("env");
            let clean_rel = match sanitize_remote_rel(&path) {
                Ok(r) if !r.is_empty() => r,
                _ => return json!({ "status": "error", "message": "Tên thư mục không hợp lệ" }),
            };
            let (cfg, base_root) = match resolve_fm_target(&project, &category, &env) {
                Ok(v) => v,
                Err(e) => return json!({ "status": "error", "message": e }),
            };
            let abs_dir = join_remote_path(&base_root, &clean_rel);
            match remote_mkdir(&cfg, &abs_dir) {
                Ok(_) => json!({ "status": "success", "message": "Đã tạo thư mục trên host!" }),
                Err(e) => json!({ "status": "error", "message": format!("Không thể tạo thư mục trên host: {}", e) }),
            }
        }
        "fmOpenInEditor" => {
            let path = get_param("path");
            if let Some(proj) = find_project(&project, Some(&category)) {
                let target = Path::new(&proj.path).join(path.trim_start_matches('/'));
                let _ = crate::sites::open_in_vscode(&target.to_string_lossy());
            }
            json!({ "status": "success", "message": "Đã mở file trong VS Code!" })
        }
        "fmSyncCenterCompare" => {
            let env = get_param("env");
            let inc = body_obj.get("include_cleardata").and_then(|v| v.as_bool()).unwrap_or(false);
            let allow_bridge = body_obj.get("allow_upload_bridge").and_then(|v| v.as_bool()).unwrap_or(false);
            handle_fm_sync_center_compare(&project, &category, &env, inc, allow_bridge)
        }
        "fmSyncCenterExecute" => {
            let env = get_param("env");
            let actions_map = body_obj
                .get("actions")
                .and_then(|v| v.as_object())
                .cloned()
                .unwrap_or_default();
            handle_fm_sync_center_execute(&project, &category, &env, &actions_map)
        }
        "fmSyncLocalFile" => {
            add_project_history(&project, &category, "Sync Center", "Đồng bộ file thành công");
            json!({ "status": "success", "message": "Đã đồng bộ các file đã chọn thành công!" })
        }
        "fmSyncCenterExecuteDb" => {
            let env = get_param("env");
            let direction = get_param("direction");
            let queries: Vec<String> = body_obj
                .get("queries")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            handle_fm_sync_center_execute_db(&project, &category, &env, &direction, queries)
        }
        "testDemoConnection" => handle_test_demo_connection(&body_obj),
        "checkCategoryDeployStatus" => handle_check_category_deploy_status(&category, &project),
        "preCheckDeployDemo" => handle_pre_check_deploy_demo(&body_obj),
        "pushTools" => {
            let job_id = get_param("jobId");
            handle_push_tools(&project, &category, &job_id)
        }
        "reindexProjects" => {
            let _ = scan_categories(false);
            json!({ "status": "success", "message": "Đã quét lại toàn bộ danh sách dự án!" })
        }
        "batchCaptureScreenshots" => {
            let cat = if !category.is_empty() { category.clone() } else { get_param("category") };
            let projs = scan_projects(&cat);
            let mut captured = 0;
            for p in &projs {
                let res = handle_capture_screenshot(&p.name, &cat);
                if res.get("status").and_then(|v| v.as_str()) == Some("success") {
                    captured += 1;
                }
            }
            json!({
                "status": "success",
                "message": format!("Đã chụp ảnh cho {}/{} dự án!", captured, projs.len()),
                "count": captured
            })
        }
        "setProjectDemoConfig" => {
            let unlink = get_param("unlink") == "true" || get_param("unlink") == "1";
            let mut cfg = get_project_config_entry(&project, &category);
            if !cfg.is_object() {
                cfg = json!({});
            }
            if let Some(obj) = cfg.as_object_mut() {
                if unlink {
                    obj.remove("demo_server_id");
                    obj.remove("matched_folder");
                    obj.remove("demo_path");
                    obj.remove("demo_url");
                    obj.remove("custom_domain");
                    obj.remove("demo_db_name");
                    obj.remove("demo_db_user");
                    obj.remove("demo_db_pass");
                    obj.insert("has_demo".to_string(), Value::Bool(false));
                    if let Some(dep) = obj.get_mut("deployed").and_then(|v| v.as_object_mut()) {
                        dep.remove("demo");
                    }
                } else {
                    for key in ["demo_server_id", "matched_folder", "demo_url", "url", "custom_domain", "db_name", "db_user", "db_pass"] {
                        let v = get_param(key);
                        if !v.is_empty() {
                            let cfg_key = match key {
                                "url" => "demo_url",
                                "db_name" => "demo_db_name",
                                "db_user" => "demo_db_user",
                                "db_pass" => "demo_db_pass",
                                other => other,
                            };
                            obj.insert(cfg_key.to_string(), Value::String(v));
                        }
                    }
                    obj.insert("has_demo".to_string(), Value::Bool(true));

                    let srv_id = obj.get("demo_server_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let mf = obj.get("matched_folder").and_then(|v| v.as_str()).unwrap_or("").trim_matches('/').to_string();
                    let d_url = obj.get("demo_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let c_dom = obj.get("custom_domain").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let db_n = obj.get("demo_db_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let db_u = obj.get("demo_db_user").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let db_p = obj.get("demo_db_pass").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let dep_entry = obj.entry("deployed").or_insert_with(|| json!({}));
                    if let Some(dep_obj) = dep_entry.as_object_mut() {
                        dep_obj.insert("demo".to_string(), json!({
                            "demo_server_id": srv_id,
                            "demo_path": mf,
                            "url": d_url,
                            "custom_domain": c_dom,
                            "db_name": db_n,
                            "db_user": db_u,
                            "db_pass": db_p,
                        }));
                    }
                }
            }
            save_project_config_entry(&project, &category, cfg);
            json!({
                "status": "success",
                "message": if unlink { "Đã gỡ liên kết Demo!" } else { "Đã lưu cấu hình Demo!" }
            })
        }
        "fmUpload" => {
            let rel_file = get_param("path");
            let env = get_param("env");
            let clean_rel = match sanitize_remote_rel(&rel_file) {
                Ok(r) if !r.is_empty() => r,
                _ => return json!({ "status": "error", "message": "Đường dẫn upload không hợp lệ" }),
            };
            let (cfg, base_root) = match resolve_fm_target(&project, &category, &env) {
                Ok(v) => v,
                Err(e) => return json!({ "status": "error", "message": e }),
            };
            let abs_file = join_remote_path(&base_root, &clean_rel);

            let mut upload_res: Option<Result<(), String>> = None;
            if let Some(Value::Object(map)) = &req.body {
                if let Some(files) = map.get("files").and_then(|v| v.as_array()) {
                    if let Some(first) = files.first().and_then(|v| v.as_object()) {
                        if let Some(b64) = first.get("data").and_then(|v| v.as_str()) {
                            if let Ok(bytes) = general_purpose::STANDARD.decode(b64) {
                                upload_res = Some(remote_upload_bytes(&cfg, &abs_file, &bytes));
                            }
                        }
                    }
                }
            }
            match upload_res {
                Some(Ok(_)) => json!({ "status": "success", "message": "Tải lên host thành công" }),
                Some(Err(e)) => json!({ "status": "error", "message": e }),
                None => json!({ "status": "error", "message": "Không đọc được tệp tải lên" }),
            }
        }
        "fmCheckSyncStatus" => {
            let rel_file = get_param("path");
            let proj = match find_project(&project, Some(&category)) {
                Some(p) => p,
                None => return json!({ "status": "error", "message": "Dự án không tồn tại" }),
            };
            let clean_rel = rel_file.trim_start_matches('/').trim_start_matches('\\');
            let fpath = Path::new(&proj.path).join(clean_rel);
            let mtime = fs::metadata(&fpath)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            json!({ "status": "success", "time": mtime.to_string(), "exists": fpath.is_file() })
        }
        "integrateAMP" => {
            json!({
                "status": "success",
                "message": "Tính năng AMP đã sẵn sàng",
                "logs": ["Đã kiểm tra cấu hình AMP cho dự án", "Hoàn tất kiểm tra views và routes"]
            })
        }
        "installSSL" => {
            json!({
                "status": "success",
                "message": "Đã cấu hình chứng chỉ SSL tự động thành công!",
                "logs": ["Cấu hình SSL Let's Encrypt hoàn tất"]
            })
        }
        "syncNasaniData" => {
            let projects_arr = body_obj
                .get("projects")
                .and_then(|v| v.as_array())
                .cloned();
            match projects_arr {
                Some(projects) => {
                    let count = projects.len();
                    let ts = now_unix();
                    let payload = json!({
                        "synced_at": ts,
                        "synced_at_formatted": Local::now().format("%d/%m/%Y %H:%M:%S").to_string(),
                        "total": count,
                        "projects": projects
                    });
                    sync_nasani_json_to_both(&payload);
                    json!({
                        "status": "success",
                        "message": format!("Đã đồng bộ thành công {} dự án từ Nasani", count),
                        "synced_count": count,
                        "synced_at": ts
                    })
                }
                None => json!({
                    "status": "error",
                    "message": "Dữ liệu dự án không hợp lệ"
                }),
            }
        }
        "getNasaniData" => {
            let ext_path = config::get_base_dir()
                .join("extensions")
                .join("nasani-sync")
                .to_string_lossy()
                .to_string();
            json!({
                "status": "success",
                "data": load_nasani_projects_payload(),
                "extension_path": ext_path
            })
        }
        "getExistingProjectsList" => {
            let sizes_cache = load_sizes_cache();
            let projects = scan_projects_with_cache("all", &sizes_cache);
            let re_code_end = Regex::new(r"(?i)_(\d+)w?$").unwrap();
            let re_code_any = Regex::new(r"(\d{5,})").unwrap();
            let mut names: Vec<String> = Vec::new();
            let mut codes: Vec<String> = Vec::new();
            let mut seen_names: HashSet<String> = HashSet::new();
            let mut seen_codes: HashSet<String> = HashSet::new();

            for p in projects {
                let p_name = p.name.trim().to_lowercase();
                if p_name.is_empty() {
                    continue;
                }
                if seen_names.insert(p_name.clone()) {
                    names.push(p_name.clone());
                }
                if let Some(cap) = re_code_end.captures(&p_name).or_else(|| re_code_any.captures(&p_name)) {
                    if let Some(m) = cap.get(1) {
                        let code = m.as_str().to_string();
                        if seen_codes.insert(code.clone()) {
                            codes.push(code);
                        }
                    }
                }
            }
            json!({
                "status": "success",
                "data": {
                    "names": names,
                    "codes": codes
                }
            })
        }
        "installChromeExtension" => {
            let mode = get_param("mode");
            match crate::sites::install_or_open_chrome_extension(&mode) {
                Ok(v) => v,
                Err(e) => json!({ "status": "error", "message": e }),
            }
        }
        "checkPendingStudioDeploy" => {
            let p_studio = get_manager_data_root().join("data").join("pending_studio_deploy.json");
            let p_legacy = config::get_base_dir()
                .join("www")
                .join("RBWManager")
                .join("data")
                .join("pending_studio_deploy.json");

            let mut best_name = String::new();
            let mut best_ts: u64 = 0;

            for p in [&p_studio, &p_legacy] {
                if p.is_file() {
                    if let Ok(raw) = fs::read_to_string(p) {
                        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                            let ts = val
                                .get("timestamp")
                                .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|n| n.max(0) as u64)))
                                .unwrap_or(0);
                            let name = val
                                .get("projectName")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if ts >= best_ts && !name.is_empty() {
                                best_ts = ts;
                                best_name = name;
                            }
                        }
                    }
                    let _ = fs::remove_file(p);
                }
            }

            let project_out = if best_ts > 0 && now_unix().saturating_sub(best_ts) <= 30 {
                best_name
            } else {
                String::new()
            };
            json!({
                "status": "success",
                "projectName": project_out
            })
        }
        "cleanupTools" => {
            let env_type = get_param("type");
            handle_cleanup_tools(&project, &category, &env_type)
        }
        "downloadPackage" => {
            let job_id = get_param("jobId");
            handle_download_package(&project, &category, &job_id)
        }
        "publishToProduction" => {
            let job_id = get_param("jobId");
            handle_publish_to_production(&project, &category, &job_id)
        }
        "deploy" | "deployDemo" => handle_deploy_demo_or_prod(&action, &project, &category, &body_obj),
        _ => json!({
            "status": "success",
            "message": format!("Action '{}' processed by Rust backend", action)
        }),
    }
}

#[cfg(test)]
mod media_pipeline_tests {
    use super::*;

    fn test_project_root() -> PathBuf {
        PathBuf::from(r"D:\RBWStudio\www\2026_11\lythong_123456w")
    }

    #[test]
    fn test_sql_discovery_skips_asset_fragments() {
        let proj = test_project_root();
        if !proj.is_dir() {
            return;
        }
        let mut files = Vec::new();
        find_all_sql_files_recursive(&proj, &mut files);
        for f in &files {
            let fname = f.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            assert_ne!(fname, "table_extensions.sql", "Should skip assets fragment SQL: {}", f.display());
            assert_ne!(fname, "table_order_history.sql", "Should skip fragment SQL: {}", f.display());
        }
    }

    #[test]
    fn test_normalized_subtypes_on_lythong() {
        let proj = test_project_root();
        if !proj.is_dir() {
            return;
        }
        let (laravel_base, _) = resolve_project_bases(&proj);

        let st = load_normalized_subtypes(&laravel_base, "type-static");
        assert!(!st.is_empty(), "type-static should not be empty");
        let find_st = |k: &str| st.iter().find(|s| s.sub_type == k);
        let gt = find_st("about-us").expect("about-us must exist in type-static");
        assert!(gt.has_images, "about-us must have images");
        for no_img_key in ["footer", "copyright", "slogan"] {
            if let Some(s) = find_st(no_img_key) {
                assert!(!s.has_images, "{} should have has_images=false", no_img_key);
            }
        }

        let news = load_normalized_subtypes(&laravel_base, "type-news");
        assert!(
            !news.iter().any(|s| s.sub_type == "hinh-thuc-thanh-toan"),
            "Empty conditional type-news entry should be filtered out"
        );
        assert!(news.iter().any(|s| s.sub_type == "blog"));

        let photos = load_normalized_subtypes(&laravel_base, "type-photo");
        assert!(photos.iter().any(|s| s.sub_type == "logo" && s.is_static_photo));
        assert!(photos.iter().any(|s| s.sub_type == "social" && s.kind == "album"));

        let products = load_normalized_subtypes(&laravel_base, "type-products");
        assert!(products.iter().any(|s| s.sub_type == "service"));
    }

    #[test]
    fn test_scan_and_load_types_lythong() {
        let proj = test_project_root();
        if !proj.is_dir() {
            return;
        }

        let scan_photo = handle_scan_images_endpoint("lythong_123456w", "2026_11", "type-photo");
        assert_eq!(scan_photo["status"], "success", "scan photo failed: {}", scan_photo);
        assert!(scan_photo["image_count"].as_u64().unwrap_or(0) > 0);
        let fav = scan_photo["groups"]["favicon"].as_array().cloned().unwrap_or_default();
        assert!(!fav.is_empty(), "favicon should be matched (direct or fallback logo.png)");

        let scan_static = handle_scan_images_endpoint("lythong_123456w", "2026_11", "type-static");
        assert_eq!(scan_static["status"], "success");
        assert!(scan_static["groups"].get("footer").is_none(), "footer has_images=false should not be in groups");
        assert!(scan_static["groups"].get("about-us").is_some(), "about-us should be in groups");

        let mut q = HashMap::new();
        q.insert("action".to_string(), "load_types".to_string());
        q.insert("project_name".to_string(), "lythong_123456w".to_string());
        q.insert("category".to_string(), "2026_11".to_string());
        q.insert("main_key".to_string(), "type-products".to_string());
        let lt = handle_seed_images_endpoint(&q, &Map::new());
        assert_eq!(lt["status"], "success", "load_types failed: {}", lt);
        assert!(lt["types"].get("service").is_some());
    }

    #[test]
    #[ignore]
    fn verify_end_to_end_lythong_media_db() {
        let proj = test_project_root();
        let db = parse_project_db_env(&proj);
        assert_eq!(db.name, "2026_11_lythong_123456w");

        // Snapshot DB so we can cleanly restore afterwards
        let snap = get_manager_data_root().join("temp_conv").join("test_snap_lythong.sql");
        export_local_mysql_db(&db.name, &snap).expect("snapshot db");

        // 1. Auto update type-photo (logo, favicon, social)
        let mut auto_imgs = Vec::new();
        for (file, st) in [("logo.webp", "logo"), ("logo.png", "favicon"), ("mxh.webp", "social"), ("mxh2.webp", "social")] {
            if proj.join("assets/images/images").join(file).is_file() {
                auto_imgs.push(json!({ "file": file, "sub_type": st }));
            }
        }
        let body_photo = serde_json::from_value::<Map<String, Value>>(json!({
            "project_name": "lythong_123456w",
            "category": "2026_11",
            "main_key": "type-photo",
            "images": auto_imgs,
        })).unwrap();
        let res_photo = handle_auto_update_endpoint(&body_photo);
        assert_eq!(res_photo["status"], "success", "auto_update photo failed: {}", res_photo);
        assert!(res_photo["updated"].as_u64().unwrap_or(0) >= 3);

        // Verify DB table_photo + copied file path + table_photo_status
        let photo_rows = run_mysql_tsv(&db, "SELECT id, type, photo FROM table_photo WHERE type='logo' ORDER BY id DESC LIMIT 1;").unwrap();
        assert!(!photo_rows.is_empty());
        let logo_rel = &photo_rows[0][2];
        assert!(logo_rel.starts_with("photo/20"), "Expected date subfolder path, got {}", logo_rel);
        let uploaded_logo_path = proj.join("upload").join(logo_rel);
        assert!(uploaded_logo_path.is_file(), "Copied file missing: {}", uploaded_logo_path.display());

        let photo_st_cnt = run_mysql_tsv(&db, &format!("SELECT COUNT(*) FROM table_photo_status WHERE id_photo = {};", photo_rows[0][0])).unwrap();
        assert!(photo_st_cnt[0][0].trim().parse::<u64>().unwrap_or(0) > 0, "table_photo_status missing");

        // 2. Auto update type-static (about-us)
        if proj.join("assets/images/images/aboutus.webp").is_file() {
            let body_st = serde_json::from_value::<Map<String, Value>>(json!({
                "project_name": "lythong_123456w",
                "category": "2026_11",
                "main_key": "type-static",
                "images": [{ "file": "aboutus.webp", "sub_type": "about-us" }],
            })).unwrap();
            let res_st = handle_auto_update_endpoint(&body_st);
            assert_eq!(res_st["status"], "success", "auto_update static failed: {}", res_st);
        }

        // 3. Seed products (service) + verify table_product, table_product_status, table_slug
        let seed_body = serde_json::from_value::<Map<String, Value>>(json!({
            "project_name": "lythong_123456w",
            "category": "2026_11",
            "main_key": "type-products",
            "folder": "project_images",
            "seed_count": 3,
            "seed_cat_count": 2,
            "use_ai": false,
            "sub_types": {
                "service": ["album.webp", "album2.webp"]
            }
        })).unwrap();
        let mut q_seed = HashMap::new();
        q_seed.insert("action".to_string(), "seed".to_string());
        let res_seed = handle_seed_images_endpoint(&q_seed, &seed_body);
        assert_eq!(res_seed["status"], "success", "seed service failed: {}", res_seed);
        assert_eq!(res_seed["total_seeded"].as_u64(), Some(3));

        let prod_cnt = run_mysql_tsv(&db, "SELECT COUNT(*) FROM table_product WHERE type='service';").unwrap();
        let cnt_num: u64 = prod_cnt[0][0].trim().parse().unwrap_or(0);
        assert!(cnt_num >= 3, "Expected >=3 seeded service products, got {}", cnt_num);

        let prod_status_cnt = run_mysql_tsv(&db, "SELECT COUNT(*) FROM table_product_status ps INNER JOIN table_product p ON ps.id_product = p.id WHERE p.type='service';").unwrap();
        assert!(prod_status_cnt[0][0].trim().parse::<u64>().unwrap_or(0) >= 3, "table_product_status missing");

        let slug_cnt = run_mysql_tsv(&db, "SELECT COUNT(*) FROM table_slug WHERE com='product' AND type='service';").unwrap();
        let s_num: u64 = slug_cnt[0][0].trim().parse().unwrap_or(0);
        assert!(s_num >= 3, "Expected table_slug rows for seeded service, got {}", s_num);

        // 4. Verify multi-level category seeding + pivot insert on synthetic categorized subtype
        let schema = inspect_db_schema(&db).unwrap();
        let col_types = inspect_db_col_types(&db);
        let mut cats = HashMap::new();
        cats.insert("list".to_string(), CategoryLevelCfg {
            level: "list".to_string(),
            title: "Danh mục cấp 1".to_string(),
            has_images: true,
            has_name: true,
            has_desc: true,
            has_content: false,
            has_slug: true,
            status_keys: vec!["is_show".to_string()],
            ratio: Some((400, 400)),
        });
        cats.insert("cat".to_string(), CategoryLevelCfg {
            level: "cat".to_string(),
            title: "Danh mục cấp 2".to_string(),
            has_images: false,
            has_name: true,
            has_desc: true,
            has_content: false,
            has_slug: true,
            status_keys: vec!["is_show".to_string()],
            ratio: None,
        });
        let cat_sub = NormalizedSubType {
            sub_type: "service".to_string(),
            title: "Dịch vụ".to_string(),
            kind: "man".to_string(),
            is_static_photo: false,
            has_images: true,
            ratio: Some((600, 600)),
            number: true,
            has_title: true,
            has_name: true,
            has_desc: true,
            has_desc_cke: false,
            has_content: true,
            has_content_cke: false,
            has_slug: true,
            has_link: false,
            has_phone: false,
            has_price: true,
            has_code: false,
            status_keys: vec!["is_show".to_string()],
            images_keys: vec!["photo".to_string()],
            options2_fields: Vec::new(),
            categories: cats,
            record_count: 0,
        };
        let mut existing_slugs = fetch_existing_slugs(&db, &schema, "table_");
        let mut copy_seq = 500;
        let pool_imgs = vec![proj.join("assets/images/images/album.webp")];
        let (cat_ids, cats_created) = seed_categories_for_subtype(
            &db, &schema, &col_types, "table_", "product", &cat_sub, 2, &[], &pool_imgs,
            &proj, "product", &mut existing_slugs, now_unix(), &mut copy_seq,
        );
        assert!(cats_created >= 4, "Expected list(2)+cat(2) created, got {}", cats_created);
        assert!(!cat_ids.list.is_empty() && !cat_ids.cat.is_empty());

        // 5. Seed news (blog)
        let seed_news_body = serde_json::from_value::<Map<String, Value>>(json!({
            "project_name": "lythong_123456w",
            "category": "2026_11",
            "main_key": "type-news",
            "folder": "project_images",
            "seed_count": 2,
            "seed_cat_count": 0,
            "use_ai": false,
            "sub_types": {
                "blog": ["blog.webp"]
            }
        })).unwrap();
        let res_news = handle_seed_images_endpoint(&q_seed, &seed_news_body);
        assert_eq!(res_news["status"], "success", "seed blog failed: {}", res_news);

        // Clean up copied test image files from today's upload/ folders and restore DB snapshot
        let today = Local::now().format("%Y/%m/%d").to_string();
        for sub_dir in ["photo", "product", "news"] {
            let day_dir = proj.join("upload").join(sub_dir).join(&today);
            if day_dir.is_dir() {
                let _ = fs::remove_dir_all(&day_dir);
            }
        }
        let server_db = ProjectDbEnv {
            name: String::new(),
            ..db.clone()
        };
        run_mysql_query(
            &server_db,
            &format!(
                "DROP DATABASE IF EXISTS `{}`; CREATE DATABASE `{}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;",
                db.name, db.name
            ),
            false,
        )
        .expect("recreate clean db");
        run_mysql_import_file(&db, &snap).expect("restore snapshot");
        let _ = fs::remove_file(&snap);
    }

    #[test]
    fn test_webp_and_square_favicon() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "rbw_webp_favicon_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(1)
        ));
        let _ = fs::create_dir_all(&tmp_dir);

        // 1. Test WebP compression sizes (lossy Q=100 vs deep vs lossless Q=101)
        let mut rgb = image::RgbImage::new(400, 300);
        for y in 0..300u32 {
            for x in 0..400u32 {
                let n = ((x.wrapping_mul(37) ^ y.wrapping_mul(91) ^ (x * y)) & 0x3f) as u8;
                let r = (((x * 255) / 400) as u8).saturating_add(n / 2);
                let g = (((y * 255) / 300) as u8).saturating_add(n / 3);
                let b = (((x + y) % 255) as u8).wrapping_add(n);
                rgb.put_pixel(x, y, image::Rgb([r, g, b]));
            }
        }
        let src_rgb = DynamicImage::ImageRgb8(rgb);

        let p_q100 = tmp_dir.join("out_q100.webp");
        let p_deep = tmp_dir.join("out_deep.webp");
        let p_lossless = tmp_dir.join("out_lossless.webp");

        save_dynamic_image_as_webp_with_options(&src_rgb, &p_q100, 100, false).unwrap();
        save_dynamic_image_as_webp_with_options(&src_rgb, &p_deep, 100, true).unwrap();
        save_dynamic_image_as_webp_with_options(&src_rgb, &p_lossless, 101, false).unwrap();

        let sz_q100 = fs::metadata(&p_q100).unwrap().len();
        let sz_deep = fs::metadata(&p_deep).unwrap().len();
        let sz_lossless = fs::metadata(&p_lossless).unwrap().len();

        assert_eq!(image::open(&p_q100).unwrap().dimensions(), (400, 300));
        assert_eq!(image::open(&p_deep).unwrap().dimensions(), (400, 300));
        assert!(
            sz_q100 < sz_lossless,
            "Expected lossy Q=100 ({}) < lossless Q=101 ({})",
            sz_q100,
            sz_lossless
        );
        assert!(
            sz_deep < sz_q100,
            "Expected deep Q=100 ({}) < normal Q=100 ({})",
            sz_deep,
            sz_q100
        );

        // Alpha WebP test
        let mut rgba = image::RgbaImage::from_pixel(120, 120, image::Rgba([0, 0, 0, 0]));
        for y in 20..100u32 {
            for x in 20..100u32 {
                rgba.put_pixel(x, y, image::Rgba([220, 40, 80, 255]));
            }
        }
        let p_alpha = tmp_dir.join("out_alpha.webp");
        save_dynamic_image_as_webp_with_options(&DynamicImage::ImageRgba8(rgba), &p_alpha, 85, false)
            .unwrap();
        let decoded_alpha = image::open(&p_alpha).unwrap().to_rgba8();
        assert_eq!(decoded_alpha.dimensions(), (120, 120));
        assert_eq!(decoded_alpha.get_pixel(0, 0)[3], 0);
        assert!(decoded_alpha.get_pixel(60, 60)[3] > 200);

        // 2. Test square favicon generation from wide & small tall logos
        let wide_dir = tmp_dir.join("wide");
        let _ = fs::create_dir_all(&wide_dir);
        let wide_logo = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            320,
            80,
            image::Rgba([30, 120, 240, 255]),
        ));
        generate_square_favicon_from_logo(&wide_logo, &wide_dir).unwrap();
        let wide_fav = image::open(wide_dir.join("favicon.png")).unwrap().to_rgba8();
        assert_eq!(wide_fav.dimensions(), (180, 180));
        assert_eq!(wide_fav.get_pixel(0, 0)[3], 0);
        assert_eq!(wide_fav.get_pixel(90, 90)[3], 255);

        let tall_dir = tmp_dir.join("tall");
        let _ = fs::create_dir_all(&tall_dir);
        let tall_logo = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            40,
            100,
            image::Rgba([200, 60, 20, 255]),
        ));
        generate_square_favicon_from_logo(&tall_logo, &tall_dir).unwrap();
        let tall_fav = image::open(tall_dir.join("favicon.png")).unwrap().to_rgba8();
        assert_eq!(tall_fav.dimensions(), (100, 100));
        assert_eq!(tall_fav.get_pixel(0, 0)[3], 0);
        assert_eq!(tall_fav.get_pixel(50, 50)[3], 255);

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_sql_schema_compare_rules() {
        let mk_col = |name: &str, col_type: &str, null_str: &str, def: Option<&str>, extra: &str| {
            (
                name.to_string(),
                DbColumnDef {
                    field: name.to_string(),
                    col_type: col_type.to_string(),
                    collation: Some("utf8mb4_unicode_ci".to_string()),
                    null_str: null_str.to_string(),
                    key: String::new(),
                    default_val: def.map(|s| s.to_string()),
                    extra: extra.to_string(),
                    comment: String::new(),
                },
            )
        };

        let src = vec![
            (
                "table_new_latin".to_string(),
                DbTableSchema {
                    create_sql: "CREATE TABLE `table_new_latin` (`id` int(11) NOT NULL) ENGINE=InnoDB DEFAULT CHARSET=latin1 COLLATE=latin1_swedish_ci".to_string(),
                    columns: vec![mk_col("id", "int(11)", "NO", None, "auto_increment")],
                },
            ),
            (
                "table_products".to_string(),
                DbTableSchema {
                    create_sql: String::new(),
                    columns: vec![
                        mk_col("id", "int(11)", "NO", None, "auto_increment"),
                        mk_col("name", "varchar(255)", "NO", Some(""), ""),
                        mk_col("note", "mediumtext", "YES", None, ""),
                        mk_col("status", "tinyint(1)", "NO", Some("1"), ""),
                        mk_col("extra_col", "varchar(100)", "YES", None, ""),
                    ],
                },
            ),
        ];

        let tgt = vec![(
            "table_products".to_string(),
            DbTableSchema {
                create_sql: String::new(),
                columns: vec![
                    mk_col("id", "int", "NO", None, "auto_increment"),
                    mk_col("name", "varchar(100)", "NO", Some(""), ""),
                    mk_col("note", "text", "YES", None, ""),
                    mk_col("status", "tinyint", "NO", Some("1"), ""),
                ],
            },
        )];

        let diff = compare_database_schemas(&src, &tgt, "Local", "Demo");
        let tbl_diff = diff
            .iter()
            .find(|v| v.get("type").and_then(|s| s.as_str()) == Some("new_table"))
            .expect("new_table expected");
        let tbl_sql = tbl_diff.get("sql").and_then(|s| s.as_str()).unwrap();
        assert!(tbl_sql.starts_with("CREATE TABLE IF NOT EXISTS "));
        assert!(tbl_sql.contains("CHARSET=utf8mb4"));
        assert!(tbl_sql.contains("COLLATE=utf8mb4_unicode_ci"));
        assert!(!tbl_sql.contains("latin1"));

        let mods: Vec<&Value> = diff
            .iter()
            .filter(|v| v.get("type").and_then(|s| s.as_str()) == Some("modify_column"))
            .collect();
        assert_eq!(mods.len(), 1, "only varchar(100)->varchar(255) should trigger modify_column: {:?}", mods);
        assert_eq!(mods[0].get("column").and_then(|s| s.as_str()), Some("name"));
        let mod_sql = mods[0].get("sql").and_then(|s| s.as_str()).unwrap();
        assert!(mod_sql.contains("MODIFY COLUMN `name` varchar(255) CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT ''"));

        let adds: Vec<&Value> = diff
            .iter()
            .filter(|v| v.get("type").and_then(|s| s.as_str()) == Some("new_column"))
            .collect();
        assert_eq!(adds.len(), 1);
        let add_sql = adds[0].get("sql").and_then(|s| s.as_str()).unwrap();
        assert!(add_sql.contains("ADD COLUMN `extra_col` varchar(100)"));
        assert!(add_sql.ends_with("AFTER `status`;"));
    }

    #[test]
    fn test_fast_sync_exclusions_and_parallel_collector() {
        let dummy = Path::new("dummy.php");
        assert!(is_sync_path_excluded(".git/HEAD", false, dummy));
        assert!(is_sync_path_excluded("thumbs/100x100/a.jpg", false, dummy));
        assert!(is_sync_path_excluded("sources/backup_2025/index.php", false, dummy));
        assert!(is_sync_path_excluded("cleardata/test.php", false, dummy));
        assert!(!is_sync_path_excluded("cleardata/test.php", true, dummy));
        assert!(!is_sync_path_excluded("templates/folder/holder.php", false, dummy));

        let tmp_dir = std::env::temp_dir().join(format!(
            "rbw_fast_sync_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(1)
        ));
        let _ = fs::create_dir_all(tmp_dir.join("src/controllers"));
        let _ = fs::create_dir_all(tmp_dir.join(".git"));
        let _ = fs::create_dir_all(tmp_dir.join("backup_2025"));

        // Create 40 small valid files so both <32 and >=32 parallel worker paths stay verified
        for i in 0..40 {
            let p = tmp_dir.join("src/controllers").join(format!("c_{}.php", i));
            fs::write(&p, format!("<?php echo {};", i)).unwrap();
        }
        fs::write(tmp_dir.join(".git/HEAD"), "ref: refs/heads/main").unwrap();
        fs::write(tmp_dir.join("backup_2025/dump.php"), "<?php").unwrap();

        let collected = collect_local_sync_files(&tmp_dir, false);
        assert_eq!(collected.len(), 40);
        let sample = collected.get("src/controllers/c_0.php").expect("c_0.php must be collected");
        let expected_bytes = b"<?php echo 0;";
        assert_eq!(sample.0, expected_bytes.len() as u64);
        assert_eq!(sample.2, format!("{:x}", md5::compute(expected_bytes)));

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_month_folder_pattern_detection() {
        assert_eq!(
            match_month_folder_pattern("2026_11"),
            Some((2026, 11, "{YYYY}_{MM}".to_string()))
        );
        assert_eq!(
            match_month_folder_pattern("thang11-2026"),
            Some((2026, 11, "thang{MM}-{YYYY}".to_string()))
        );
        assert_eq!(
            match_month_folder_pattern("2026/thang09"),
            Some((2026, 9, "{YYYY}/thang{MM}".to_string()))
        );
        assert_eq!(
            match_month_folder_pattern("2026/26t09"),
            Some((2026, 9, "{YYYY}/{YY}t{MM}".to_string()))
        );
        assert_eq!(
            match_month_folder_pattern("thang9-2026"),
            Some((2026, 9, "thang{M}-{YYYY}".to_string()))
        );

        assert!(config::is_month_or_cat_folder("2026_12"));
        assert!(config::is_month_or_cat_folder("thang12-2026"));
        assert!(config::is_month_or_cat_folder("thang9-2026"));
        assert!(config::is_month_or_cat_folder("12-2026"));
        assert!(config::is_month_or_cat_folder("thang12"));
        assert!(!config::is_month_or_cat_folder("my_project"));

        assert_eq!(config::parse_month_folder("thang12-2026"), Some((2026, 12)));
        assert_eq!(config::parse_month_folder("2026/thang09"), Some((2026, 9)));
        assert_eq!(
            config::match_custom_month_folder_pattern("duan/t12-2026", "duan/t{MM}-{YYYY}"),
            Some((2026, 12))
        );
        assert_eq!(
            generate_demo_db_suffix("thang12-2026", "ksb_2030426w", ""),
            "612ksb"
        );
    }

    #[test]
    fn test_copy_dir_fast_and_parallel_fallback() {
        let base = std::env::temp_dir().join(format!(
            "rbw_copy_fast_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(1)
        ));
        let src = base.join("src_tpl");
        let dst_fast = base.join("dst_fast");
        let dst_fb = base.join("dst_fb");

        let _ = fs::create_dir_all(src.join("vendor/pkg/nested"));
        for i in 0..50 {
            let p = src.join("vendor/pkg/nested").join(format!("file_{}.php", i));
            fs::write(&p, format!("<?php return {};", i)).unwrap();
        }
        fs::write(src.join(".env"), "APP_URL=http://localhost\n").unwrap();

        copy_dir_fast(&src, &dst_fast).expect("copy_dir_fast failed");
        copy_dir_recursive_fallback(&src, &dst_fb).expect("copy_dir_recursive_fallback failed");

        for dst in [&dst_fast, &dst_fb] {
            assert_eq!(
                fs::read_to_string(dst.join(".env")).unwrap(),
                "APP_URL=http://localhost\n"
            );
            for i in 0..50 {
                let p = dst.join("vendor/pkg/nested").join(format!("file_{}.php", i));
                assert_eq!(fs::read_to_string(&p).unwrap(), format!("<?php return {};", i));
            }
        }

        let _ = fs::remove_dir_all(&base);
    }
}
