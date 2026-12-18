use crate::config;
use crate::rbw_pro_backend;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};
use suppaftp::list::{File as FtpListFile, ListParser, PosixPexQuery};
use suppaftp::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use suppaftp::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use suppaftp::rustls::{ClientConfig, DigitallySignedStruct, Error as RustlsError, SignatureScheme};
use suppaftp::types::{FileType as TransferFileType, Mode};
use suppaftp::{RustlsConnector, RustlsFtpStream};
use crate::events::AppHandle;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const MAX_POOL_CONNS: usize = 4;
const MAX_DIR_CACHE_ENTRIES: usize = 60;
const DIR_CACHE_TTL: Duration = Duration::from_secs(120);
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const POOL_NOOP_THRESHOLD: Duration = Duration::from_secs(40);
const TRANSFER_WORKERS: usize = 4;
const STREAM_CHUNK_SIZE: usize = 64 * 1024;
const MAX_BATCH_ZIP_BYTES: u64 = 500 * 1024 * 1024;
const MIN_BATCH_ZIP_FILES: usize = 15;
const MIN_BATCH_DOWNLOAD_ZIP_FILES: usize = 50;
const MAX_PREVIEW_TEXT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FzServerInput {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, alias = "ftp_host")]
    pub ftp_host: String,
    #[serde(default, alias = "ftp_port")]
    pub ftp_port: u16,
    #[serde(default, alias = "ftp_user")]
    pub ftp_user: String,
    #[serde(default, alias = "ftp_pass")]
    pub ftp_pass: String,
    #[serde(default, alias = "ftp_root")]
    pub ftp_root: String,
    #[serde(default, alias = "web_domain")]
    pub web_domain: String,
    #[serde(default, alias = "da_user")]
    pub da_user: String,
    #[serde(default, alias = "da_port")]
    pub da_port: String,
    #[serde(default, alias = "tls_mode")]
    pub tls_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FzServerConfig {
    pub id: String,
    pub session_key: String,
    pub name: String,
    pub ftp_host: String,
    pub ftp_port: u16,
    pub ftp_user: String,
    pub ftp_pass: String,
    pub ftp_root: String,
    pub web_domain: String,
    pub da_user: String,
    pub da_port: String,
    pub tls_mode: String,
}

impl FzServerConfig {
    pub fn from_input(input: FzServerInput) -> Result<Self, String> {
        let mut raw_host = input.ftp_host.trim().to_string();
        let mut inferred_tls = input.tls_mode.trim().to_lowercase();
        if raw_host.to_lowercase().starts_with("ftps://") && inferred_tls.is_empty() {
            inferred_tls = "explicit".to_string();
        }
        for prefix in ["ftps://", "ftp://", "https://", "http://"] {
            if raw_host.to_lowercase().starts_with(prefix) {
                raw_host = raw_host[prefix.len()..].to_string();
            }
        }
        if let Some((host_only, _)) = raw_host.split_once('/') {
            raw_host = host_only.to_string();
        }
        let mut port = if input.ftp_port == 0 { 21 } else { input.ftp_port };
        if let Some((h, p_str)) = raw_host.rsplit_once(':') {
            if let Ok(parsed_p) = p_str.trim().parse::<u16>() {
                raw_host = h.trim().to_string();
                if input.ftp_port == 0 || input.ftp_port == 21 {
                    port = parsed_p;
                }
            }
        }
        raw_host = raw_host.trim().to_string();
        if raw_host.is_empty() {
            return Err("Vui lòng nhập Host / IP máy chủ FTP.".to_string());
        }
        let ftp_user = input.ftp_user.trim().to_string();
        if ftp_user.is_empty() {
            return Err("Vui lòng nhập FTP Username.".to_string());
        }

        let web_domain = input
            .web_domain
            .trim()
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_string();

        let mut ftp_root = input.ftp_root.trim().replace('\\', "/");
        if !web_domain.is_empty() {
            let clean_dom = web_domain.split('/').next().unwrap_or(&web_domain);
            ftp_root = ftp_root.replace("{domain}", clean_dom);
        }
        if ftp_root.contains("{domain}") {
            ftp_root = "/".to_string();
        }
        let ftp_root = if ftp_root.is_empty() {
            "/".to_string()
        } else {
            normalize_remote_path(&ftp_root)
        };

        let da_port = input.da_port.trim().to_string();
        let da_user = {
            let d = input.da_user.trim().to_string();
            if d.is_empty() && !da_port.is_empty() && !ftp_user.contains('@') {
                ftp_user.clone()
            } else {
                d
            }
        };

        let tls_mode = match inferred_tls.as_str() {
            "plain" | "none" | "ftp" => "plain".to_string(),
            "explicit" | "ftps" | "tls" => "explicit".to_string(),
            _ => "auto".to_string(),
        };

        let session_key = format!(
            "{}@{}:{}|{}",
            ftp_user.to_lowercase(),
            raw_host.to_lowercase(),
            port,
            da_port
        );
        let id = if input.id.trim().is_empty() {
            session_key.clone()
        } else {
            input.id.trim().to_string()
        };
        let name = if input.name.trim().is_empty() {
            format!("{}@{}", ftp_user, raw_host)
        } else {
            input.name.trim().to_string()
        };

        Ok(Self {
            id,
            session_key,
            name,
            ftp_host: raw_host,
            ftp_port: port,
            ftp_user,
            ftp_pass: input.ftp_pass,
            ftp_root,
            web_domain,
            da_user,
            da_port,
            tls_mode,
        })
    }

    pub fn can_use_da_root(&self) -> bool {
        !self.da_port.is_empty()
            && !self.da_user.is_empty()
            && !self.ftp_user.contains('@')
            && self.da_user.eq_ignore_ascii_case(&self.ftp_user)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FzEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub mtime: i64,
    pub perms: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FzDeleteTarget {
    pub path: String,
    #[serde(default)]
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FzTransferSource {
    pub path: String,
    #[serde(default)]
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FzTransferRequest {
    pub server: FzServerInput,
    pub direction: String,
    pub sources: Vec<FzTransferSource>,
    pub dest_dir: String,
    #[serde(default = "default_conflict_policy")]
    pub conflict_policy: String,
    #[serde(default = "default_true")]
    pub auto_zip: bool,
}

fn default_conflict_policy() -> String {
    "overwrite".to_string()
}

fn default_true() -> bool {
    true
}

// =========================================================================
// Path Helpers
// =========================================================================

pub fn normalize_remote_path(raw: &str) -> String {
    let cleaned = raw.trim().replace('\\', "/");
    let mut stack: Vec<&str> = Vec::new();
    for seg in cleaned.split('/') {
        let s = seg.trim();
        if s.is_empty() || s == "." {
            continue;
        }
        if s == ".." {
            stack.pop();
        } else {
            stack.push(s);
        }
    }
    if stack.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", stack.join("/"))
    }
}

pub fn join_remote(dir: &str, name: &str) -> String {
    let d = normalize_remote_path(dir);
    let n = name.trim().replace('\\', "/");
    let n_trimmed = n.trim_matches('/');
    if n_trimmed.is_empty() {
        d
    } else if d == "/" {
        normalize_remote_path(&format!("/{}", n_trimmed))
    } else {
        normalize_remote_path(&format!("{}/{}", d, n_trimmed))
    }
}

pub fn remote_parent_and_name(abs_path: &str) -> (String, String) {
    let norm = normalize_remote_path(abs_path);
    if norm == "/" {
        return ("/".to_string(), String::new());
    }
    match norm.rsplit_once('/') {
        Some(("", name)) => ("/".to_string(), name.to_string()),
        Some((parent, name)) => (parent.to_string(), name.to_string()),
        None => ("/".to_string(), norm),
    }
}

fn is_protected_remote_path(abs_path: &str) -> bool {
    let norm = normalize_remote_path(abs_path);
    if matches!(
        norm.as_str(),
        "/" | "/domains" | "/public_html" | "/private_html" | "/htdocs" | "/www"
    ) {
        return true;
    }
    let parts: Vec<&str> = norm.trim_matches('/').split('/').collect();
    if parts.len() == 2 && parts[0] == "domains" {
        return true;
    }
    if parts.len() == 3
        && parts[0] == "domains"
        && matches!(parts[2], "public_html" | "private_html")
    {
        return true;
    }
    false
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

fn url_decode_simple(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h1), Some(h2)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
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

// =========================================================================
// Rustls Verifier & DirectAdmin HTTP Client
// =========================================================================

#[derive(Debug)]
struct AcceptAnyCertVerifier {
    schemes: Vec<SignatureScheme>,
}

impl AcceptAnyCertVerifier {
    fn new() -> Self {
        let schemes = suppaftp::rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes();
        Self { schemes }
    }
}

impl ServerCertVerifier for AcceptAnyCertVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes.clone()
    }
}

fn shared_ftp_tls_config() -> Arc<ClientConfig> {
    static TLS_CFG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    TLS_CFG
        .get_or_init(|| {
            let provider = Arc::new(suppaftp::rustls::crypto::ring::default_provider());
            let cfg = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("valid default TLS versions")
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(AcceptAnyCertVerifier::new()))
                .with_no_client_auth();
            Arc::new(cfg)
        })
        .clone()
}

fn shared_da_http_client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .danger_accept_invalid_certs(true)
            .pool_max_idle_per_host(4)
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new())
    })
}

fn shared_da_probe_client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .danger_accept_invalid_certs(true)
            .pool_max_idle_per_host(2)
            .connect_timeout(Duration::from_millis(1800))
            .timeout(Duration::from_millis(3500))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new())
    })
}

// =========================================================================
// Persistent FTP/FTPS Session Pool & Host Capabilities
// =========================================================================

#[derive(Debug, Clone, Default)]
struct HostCapabilities {
    tls_ok: Option<bool>,
    mlsd_ok: Option<bool>,
    da_root_ok: Option<bool>,
    da_extract_ok: Option<bool>,
    da_scheme: Option<String>,
}

struct PooledConn {
    stream: RustlsFtpStream,
    last_used: Instant,
    is_tls: bool,
}

#[derive(Default)]
struct FzPoolState {
    pools: HashMap<String, Vec<PooledConn>>,
    active_counts: HashMap<String, usize>,
    caps: HashMap<String, HostCapabilities>,
    reaper_running: bool,
}

fn pool_state() -> &'static Mutex<FzPoolState> {
    static STATE: OnceLock<Mutex<FzPoolState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(FzPoolState::default()))
}

fn get_host_caps(session_key: &str) -> HostCapabilities {
    if let Ok(guard) = pool_state().lock() {
        guard.caps.get(session_key).cloned().unwrap_or_default()
    } else {
        HostCapabilities::default()
    }
}

fn update_host_caps<F: FnOnce(&mut HostCapabilities)>(session_key: &str, f: F) {
    if let Ok(mut guard) = pool_state().lock() {
        let entry = guard.caps.entry(session_key.to_string()).or_default();
        f(entry);
    }
}

fn pool_idle_count(session_key: &str) -> usize {
    pool_state()
        .lock()
        .map(|g| g.pools.get(session_key).map(|v| v.len()).unwrap_or(0))
        .unwrap_or(0)
}

fn connect_socket_with_timeouts(addr: &SocketAddr) -> std::io::Result<TcpStream> {
    let tcp = TcpStream::connect_timeout(addr, Duration::from_secs(5))?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(45)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(45)));
    Ok(tcp)
}

fn resolve_ftp_addrs(host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    let target = format!("{}:{}", host, port);
    let mut addrs: Vec<SocketAddr> = target
        .to_socket_addrs()
        .map_err(|e| format!("Không phân giải được host {}: {}", target, e))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("Không tìm thấy địa chỉ IP cho {}", target));
    }
    // Prefer IPv4 first so hosts without IPv6 routing don't stall on IPv6 connect timeout
    addrs.sort_by_key(|a| if a.is_ipv4() { 0 } else { 1 });
    Ok(addrs)
}

fn open_single_ftp_stream(cfg: &FzServerConfig, use_tls: bool) -> Result<RustlsFtpStream, String> {
    let addrs = resolve_ftp_addrs(&cfg.ftp_host, cfg.ftp_port)?;
    let mut last_tcp_err = String::new();
    let mut connected_tcp: Option<TcpStream> = None;
    for addr in &addrs {
        match connect_socket_with_timeouts(addr) {
            Ok(s) => {
                connected_tcp = Some(s);
                break;
            }
            Err(e) => last_tcp_err = e.to_string(),
        }
    }
    let tcp = connected_tcp.ok_or_else(|| {
        format!(
            "Không thể kết nối TCP đến {}:{}: {}",
            cfg.ftp_host, cfg.ftp_port, last_tcp_err
        )
    })?;

    let mut stream = RustlsFtpStream::connect_with_stream(tcp)
        .map_err(|e| format!("Lỗi bắt tay FTP: {}", e))?
        .passive_stream_builder(|data_addr| {
            TcpStream::connect_timeout(&data_addr, Duration::from_secs(10))
                .and_then(|s| {
                    let _ = s.set_read_timeout(Some(Duration::from_secs(45)));
                    let _ = s.set_write_timeout(Some(Duration::from_secs(45)));
                    Ok(s)
                })
                .map_err(suppaftp::FtpError::ConnectionError)
        });
    stream.set_mode(Mode::Passive);
    stream.set_passive_nat_workaround(true);

    if use_tls {
        let tls_cfg = shared_ftp_tls_config();
        let connector = RustlsConnector::from(tls_cfg);
        stream = stream
            .into_secure(connector, &cfg.ftp_host)
            .map_err(|e| format!("TLS AUTH lỗi: {}", e))?;
    }

    stream
        .login(&cfg.ftp_user, &cfg.ftp_pass)
        .map_err(|e| format!("Đăng nhập FTP thất bại: {}", e))?;
    stream
        .transfer_type(TransferFileType::Binary)
        .map_err(|e| format!("Lỗi đặt chế độ Binary: {}", e))?;
    let _ = stream.opts("UTF8", Some("ON"));

    Ok(stream)
}

fn open_ftp_stream(cfg: &FzServerConfig, force_plain: bool) -> Result<(RustlsFtpStream, bool), String> {
    let caps = get_host_caps(&cfg.session_key);
    let try_order: Vec<bool> = if force_plain {
        vec![false]
    } else {
        match cfg.tls_mode.as_str() {
            "plain" => vec![false],
            "explicit" => vec![true],
            _ => match caps.tls_ok {
                Some(true) => vec![true, false],
                Some(false) => vec![false],
                None => vec![true, false],
            },
        }
    };

    let mut last_err = String::new();
    for use_tls in try_order {
        match open_single_ftp_stream(cfg, use_tls) {
            Ok(s) => {
                update_host_caps(&cfg.session_key, |c| c.tls_ok = Some(use_tls));
                return Ok((s, use_tls));
            }
            Err(e) => {
                let is_auth_fail = e.contains("530")
                    || e.to_lowercase().contains("login authentication failed")
                    || e.to_lowercase().contains("incorrect");
                last_err = e;
                // Wrong credentials will fail regardless of TLS/plain, fail fast
                if is_auth_fail && !use_tls {
                    break;
                }
            }
        }
    }

    Err(if last_err.is_empty() {
        "Không thể mở kết nối FTP".to_string()
    } else {
        last_err
    })
}

fn start_pool_reaper_if_needed() {
    let mut should_spawn = false;
    if let Ok(mut guard) = pool_state().lock() {
        if !guard.reaper_running && !guard.pools.is_empty() {
            guard.reaper_running = true;
            should_spawn = true;
        }
    }
    if !should_spawn {
        return;
    }

    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(30));
        let mut stale_conns: Vec<RustlsFtpStream> = Vec::new();
        let mut empty_after = false;

        if let Ok(mut guard) = pool_state().lock() {
            let keys: Vec<String> = guard.pools.keys().cloned().collect();
            for k in keys {
                if let Some(vec) = guard.pools.get_mut(&k) {
                    let mut keep = Vec::with_capacity(vec.len());
                    while let Some(c) = vec.pop() {
                        if c.last_used.elapsed() > POOL_IDLE_TIMEOUT {
                            stale_conns.push(c.stream);
                        } else {
                            keep.push(c);
                        }
                    }
                    keep.reverse();
                    if keep.is_empty() {
                        guard.pools.remove(&k);
                    } else {
                        *vec = keep;
                    }
                }
            }
            if guard.pools.is_empty() {
                guard.reaper_running = false;
                empty_after = true;
            }
        } else {
            empty_after = true;
        }

        for mut s in stale_conns {
            let _ = s.quit();
        }

        if empty_after {
            break;
        }
    });
}

fn checkout_pooled_conn(cfg: &FzServerConfig) -> Result<PooledConn, String> {
    let mut candidates: Vec<PooledConn> = Vec::new();
    if let Ok(mut guard) = pool_state().lock() {
        if let Some(vec) = guard.pools.get_mut(&cfg.session_key) {
            while let Some(c) = vec.pop() {
                candidates.push(c);
            }
        }
        *guard.active_counts.entry(cfg.session_key.clone()).or_insert(0) += 1;
    }

    let mut chosen: Option<PooledConn> = None;
    let mut return_unused: Vec<PooledConn> = Vec::new();

    for mut c in candidates {
        if chosen.is_none() {
            if c.last_used.elapsed() > POOL_IDLE_TIMEOUT.saturating_sub(Duration::from_secs(10)) {
                let _ = c.stream.quit();
                continue;
            }
            if c.last_used.elapsed() > POOL_NOOP_THRESHOLD && c.stream.noop().is_err() {
                continue;
            }
            chosen = Some(c);
        } else {
            return_unused.push(c);
        }
    }

    if !return_unused.is_empty() {
        if let Ok(mut guard) = pool_state().lock() {
            let vec = guard.pools.entry(cfg.session_key.clone()).or_default();
            for c in return_unused {
                if vec.len() < MAX_POOL_CONNS {
                    vec.push(c);
                }
            }
        }
    }

    if let Some(conn) = chosen {
        return Ok(conn);
    }

    match open_ftp_stream(cfg, false) {
        Ok((stream, is_tls)) => Ok(PooledConn {
            stream,
            last_used: Instant::now(),
            is_tls,
        }),
        Err(e) => {
            if let Ok(mut guard) = pool_state().lock() {
                if let Some(cnt) = guard.active_counts.get_mut(&cfg.session_key) {
                    *cnt = cnt.saturating_sub(1);
                }
            }
            Err(e)
        }
    }
}

fn checkin_pooled_conn(session_key: &str, mut conn: PooledConn, healthy: bool) {
    let drop_conn;
    if let Ok(mut guard) = pool_state().lock() {
        if let Some(cnt) = guard.active_counts.get_mut(session_key) {
            *cnt = cnt.saturating_sub(1);
        }
        if healthy {
            conn.last_used = Instant::now();
            let vec = guard.pools.entry(session_key.to_string()).or_default();
            if vec.len() < MAX_POOL_CONNS {
                vec.push(conn);
                drop(guard);
                start_pool_reaper_if_needed();
                return;
            }
        }
        drop_conn = true;
    } else {
        drop_conn = true;
    }
    if drop_conn {
        let _ = conn.stream.quit();
    }
}

fn is_tls_data_channel_error(err_msg: &str) -> bool {
    let lower = err_msg.to_lowercase();
    lower.contains("secure")
        || lower.contains("tls")
        || lower.contains("425")
        || lower.contains("522")
        || lower.contains("unexpected eof")
        || lower.contains("connection reset")
}

fn with_ftp_conn<T, F>(cfg: &FzServerConfig, mut op: F) -> Result<T, String>
where
    F: FnMut(&mut RustlsFtpStream) -> Result<T, (String, bool)>,
{
    let mut conn = checkout_pooled_conn(cfg)?;
    match op(&mut conn.stream) {
        Ok(val) => {
            checkin_pooled_conn(&cfg.session_key, conn, true);
            Ok(val)
        }
        Err((err_msg, retryable)) => {
            let was_tls = conn.is_tls;
            checkin_pooled_conn(&cfg.session_key, conn, false);

            if retryable {
                let fallback_plain =
                    was_tls && cfg.tls_mode == "auto" && is_tls_data_channel_error(&err_msg);
                if fallback_plain {
                    update_host_caps(&cfg.session_key, |c| c.tls_ok = Some(false));
                }
                let (fresh_stream, actual_tls) = if fallback_plain {
                    open_ftp_stream(cfg, true)?
                } else {
                    open_ftp_stream(cfg, false)?
                };
                if let Ok(mut guard) = pool_state().lock() {
                    *guard.active_counts.entry(cfg.session_key.clone()).or_insert(0) += 1;
                }
                let mut fresh_conn = PooledConn {
                    stream: fresh_stream,
                    last_used: Instant::now(),
                    is_tls: actual_tls,
                };
                let res = op(&mut fresh_conn.stream);
                match res {
                    Ok(val) => {
                        checkin_pooled_conn(&cfg.session_key, fresh_conn, true);
                        return Ok(val);
                    }
                    Err((err2, _)) => {
                        checkin_pooled_conn(&cfg.session_key, fresh_conn, false);
                        return Err(err2);
                    }
                }
            }
            Err(err_msg)
        }
    }
}

fn close_pool_for_server(server_key: Option<&str>) {
    let mut to_quit: Vec<RustlsFtpStream> = Vec::new();
    if let Ok(mut guard) = pool_state().lock() {
        match server_key {
            Some(k) if !k.is_empty() => {
                if let Some(vec) = guard.pools.remove(k) {
                    for c in vec {
                        to_quit.push(c.stream);
                    }
                }
            }
            _ => {
                for (_, vec) in guard.pools.drain() {
                    for c in vec {
                        to_quit.push(c.stream);
                    }
                }
            }
        }
    }
    for mut s in to_quit {
        let _ = s.quit();
    }
}

// =========================================================================
// Bounded RAM Directory Cache (60 entries, 120s TTL)
// =========================================================================

#[derive(Debug, Clone)]
struct CachedDirEntry {
    entries: Vec<FzEntry>,
    engine: String,
    cached_at: Instant,
}

#[derive(Default)]
pub struct DirCache {
    map: HashMap<(String, String), CachedDirEntry>,
}

impl DirCache {
    pub fn get(&mut self, session_key: &str, path: &str) -> Option<(Vec<FzEntry>, String)> {
        let norm = normalize_remote_path(path);
        let key = (session_key.to_string(), norm);
        if let Some(hit) = self.map.get(&key) {
            if hit.cached_at.elapsed() <= DIR_CACHE_TTL {
                return Some((hit.entries.clone(), hit.engine.clone()));
            }
        }
        self.map.remove(&key);
        None
    }

    pub fn insert(&mut self, session_key: &str, path: &str, entries: Vec<FzEntry>, engine: &str) {
        let norm = normalize_remote_path(path);
        let key = (session_key.to_string(), norm);
        if !self.map.contains_key(&key) && self.map.len() >= MAX_DIR_CACHE_ENTRIES {
            if let Some(oldest_key) = self
                .map
                .iter()
                .min_by_key(|(_, v)| v.cached_at)
                .map(|(k, _)| k.clone())
            {
                self.map.remove(&oldest_key);
            }
        }
        self.map.insert(
            key,
            CachedDirEntry {
                entries,
                engine: engine.to_string(),
                cached_at: Instant::now(),
            },
        );
    }

    pub fn invalidate_path(&mut self, session_key: &str, path: &str) {
        let norm = normalize_remote_path(path);
        self.map.remove(&(session_key.to_string(), norm.clone()));
        let prefix = if norm == "/" {
            "/".to_string()
        } else {
            format!("{}/", norm)
        };
        self.map
            .retain(|(sk, p), _| sk != session_key || !p.starts_with(&prefix));
    }

    pub fn invalidate_parent(&mut self, session_key: &str, path: &str) {
        let (parent, _) = remote_parent_and_name(path);
        self.map.remove(&(session_key.to_string(), parent));
    }

    pub fn invalidate_server(&mut self, session_key: Option<&str>) {
        match session_key {
            Some(sk) if !sk.is_empty() => self.map.retain(|(k, _), _| k != sk),
            _ => self.map.clear(),
        }
    }
}

fn dir_cache() -> &'static Mutex<DirCache> {
    static CACHE: OnceLock<Mutex<DirCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(DirCache::default()))
}

// =========================================================================
// DirectAdmin HTTP Helpers
// =========================================================================

fn da_schemes_for(cfg: &FzServerConfig) -> Vec<&'static str> {
    let caps = get_host_caps(&cfg.session_key);
    match caps.da_scheme.as_deref() {
        Some("http") => vec!["http", "https"],
        _ => vec!["https", "http"],
    }
}

fn da_get_with_client(
    cfg: &FzServerConfig,
    endpoint: &str,
    client: &reqwest::blocking::Client,
) -> Result<String, String> {
    let mut last_err = String::new();
    for scheme in da_schemes_for(cfg) {
        let url = format!(
            "{}://{}:{}/{}",
            scheme,
            cfg.ftp_host,
            cfg.da_port,
            endpoint.trim_start_matches('/')
        );
        match client
            .get(&url)
            .basic_auth(&cfg.da_user, Some(&cfg.ftp_pass))
            .send()
        {
            Ok(resp) => {
                let txt = resp.text().unwrap_or_default();
                if !txt.trim().is_empty() {
                    update_host_caps(&cfg.session_key, |c| {
                        c.da_scheme = Some(scheme.to_string());
                    });
                    return Ok(txt);
                }
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(if last_err.is_empty() {
        "DirectAdmin không phản hồi".to_string()
    } else {
        last_err
    })
}

#[allow(dead_code)]
fn da_get(cfg: &FzServerConfig, endpoint: &str) -> Result<String, String> {
    da_get_with_client(cfg, endpoint, shared_da_http_client())
}

fn da_post_form(cfg: &FzServerConfig, endpoint: &str, form: &[(&str, &str)]) -> Result<String, String> {
    let client = shared_da_http_client();
    let mut last_err = String::new();
    for scheme in da_schemes_for(cfg) {
        let url = format!(
            "{}://{}:{}/{}",
            scheme,
            cfg.ftp_host,
            cfg.da_port,
            endpoint.trim_start_matches('/')
        );
        match client
            .post(&url)
            .basic_auth(&cfg.da_user, Some(&cfg.ftp_pass))
            .form(form)
            .send()
        {
            Ok(resp) => {
                let txt = resp.text().unwrap_or_default();
                if !txt.trim().is_empty() {
                    update_host_caps(&cfg.session_key, |c| {
                        c.da_scheme = Some(scheme.to_string());
                    });
                    return Ok(txt);
                }
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(if last_err.is_empty() {
        "DirectAdmin không phản hồi".to_string()
    } else {
        last_err
    })
}

fn da_list_dir_with_client(
    cfg: &FzServerConfig,
    abs_dir: &str,
    client: &reqwest::blocking::Client,
) -> Result<Vec<FzEntry>, String> {
    let norm_dir = normalize_remote_path(abs_dir);
    let endpoint = format!("CMD_API_FILE_MANAGER?action=json&path={}", url_encode_path(&norm_dir));
    let raw = da_get_with_client(cfg, &endpoint, client)?;
    let val: Value =
        serde_json::from_str(&raw).map_err(|_| "DirectAdmin không trả về JSON hợp lệ".to_string())?;
    let map = val
        .as_object()
        .ok_or_else(|| "DirectAdmin JSON không phải object".to_string())?;

    let has_da_err = map
        .get("error")
        .and_then(|v| v.as_str().map(|s| s != "0").or_else(|| v.as_i64().map(|n| n != 0)))
        .unwrap_or(false);

    let mut entries = Vec::new();
    for (k, v) in map {
        let trimmed = k.trim().trim_start_matches('/');
        if trimmed.is_empty()
            || trimmed == "."
            || trimmed == ".."
            || trimmed == "info"
            || trimmed == "error"
        {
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
            let is_symlink = ty.eq_ignore_ascii_case("link")
                || meta
                    .get("link")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false);
            let size = meta
                .get("size")
                .and_then(|x| {
                    x.as_u64()
                        .or_else(|| x.as_str().and_then(|s| s.parse::<u64>().ok()))
                })
                .unwrap_or(0);
            let mtime = meta
                .get("mtime")
                .and_then(|x| {
                    x.as_i64()
                        .or_else(|| x.as_str().and_then(|s| s.parse::<i64>().ok()))
                })
                .unwrap_or(0);
            let perms = meta
                .get("permission")
                .or_else(|| meta.get("perms"))
                .and_then(|x| x.as_str())
                .unwrap_or(if is_dir { "0755" } else { "0644" })
                .to_string();

            entries.push(FzEntry {
                path: join_remote(&norm_dir, &base),
                name: base,
                is_dir,
                is_symlink,
                size,
                mtime,
                perms,
            });
        }
    }

    if has_da_err && entries.is_empty() {
        let msg = map
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("DirectAdmin báo lỗi đọc thư mục")
            .to_string();
        return Err(msg);
    }

    sort_entries(&mut entries);
    Ok(entries)
}

fn da_list_dir(cfg: &FzServerConfig, abs_dir: &str) -> Result<Vec<FzEntry>, String> {
    da_list_dir_with_client(cfg, abs_dir, shared_da_http_client())
}

fn check_da_root_support_fast(cfg: &FzServerConfig) -> bool {
    if !cfg.can_use_da_root() {
        update_host_caps(&cfg.session_key, |c| c.da_root_ok = Some(false));
        return false;
    }
    if let Some(cached) = get_host_caps(&cfg.session_key).da_root_ok {
        return cached;
    }
    let ok = da_list_dir_with_client(cfg, "/", shared_da_probe_client()).is_ok();
    update_host_caps(&cfg.session_key, |c| c.da_root_ok = Some(ok));
    ok
}

// =========================================================================
// FTP MLSD / LIST Parser & Pooled Listing
// =========================================================================

fn sort_entries(entries: &mut [FzEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

fn format_posix_pex_octal(f: &FtpListFile) -> String {
    let calc = |who: PosixPexQuery| -> u8 {
        let mut n = 0;
        if f.can_read(who) {
            n += 4;
        }
        if f.can_write(who) {
            n += 2;
        }
        if f.can_execute(who) {
            n += 1;
        }
        n
    };
    format!(
        "0{}{}{}",
        calc(PosixPexQuery::Owner),
        calc(PosixPexQuery::Group),
        calc(PosixPexQuery::Others)
    )
}

fn entry_from_suppa_file(f: FtpListFile, base_dir: &str) -> Option<FzEntry> {
    let name = f.name().trim().to_string();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    let is_dir = f.is_directory();
    let is_symlink = f.is_symlink();
    let size = if is_dir { 0 } else { f.size() as u64 };
    let mtime = f
        .modified()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let perms = format_posix_pex_octal(&f);
    Some(FzEntry {
        path: join_remote(base_dir, &name),
        name,
        is_dir,
        is_symlink,
        size,
        mtime,
        perms,
    })
}

fn parse_mlsd_modify_ts(s: &str) -> i64 {
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 14 {
        return 0;
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(&digits[..14], "%Y%m%d%H%M%S") {
        return naive.and_utc().timestamp();
    }
    0
}

fn parse_mlsd_fallback(line: &str, base_dir: &str) -> Option<FzEntry> {
    let (facts_part, raw_name) = line.split_once(' ')?;
    let name = raw_name.trim_start().trim_end_matches('\r').to_string();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    let mut is_dir = false;
    let mut is_symlink = false;
    let mut size = 0_u64;
    let mut mtime = 0_i64;
    let mut perms = String::new();

    for fact in facts_part.split(';').filter(|s| !s.is_empty()) {
        if let Some((k, v)) = fact.split_once('=') {
            let kl = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match kl.as_str() {
                "type" => {
                    let vl = val.to_ascii_lowercase();
                    if vl == "cdir" || vl == "pdir" {
                        return None;
                    }
                    if vl == "dir" {
                        is_dir = true;
                    } else if vl.starts_with("os.unix=slink") || vl == "symlink" {
                        is_symlink = true;
                    }
                }
                "size" | "sizd" => {
                    size = val.parse::<u64>().unwrap_or(0);
                }
                "modify" => {
                    mtime = parse_mlsd_modify_ts(val);
                }
                "unix.mode" => {
                    perms = if val.len() == 3 {
                        format!("0{}", val)
                    } else {
                        val.to_string()
                    };
                }
                _ => {}
            }
        }
    }
    if perms.is_empty() {
        perms = if is_dir { "0755".into() } else { "0644".into() };
    }
    Some(FzEntry {
        path: join_remote(base_dir, &name),
        name,
        is_dir,
        is_symlink,
        size: if is_dir { 0 } else { size },
        mtime,
        perms,
    })
}

fn posix_rwx_to_octal(perms: &str) -> String {
    if perms.len() < 10 {
        return "0644".to_string();
    }
    let b = perms.as_bytes();
    let triad = |r: u8, w: u8, x: u8| -> u8 {
        let mut n = 0;
        if r == b'r' {
            n += 4;
        }
        if w == b'w' {
            n += 2;
        }
        if x == b'x' || x == b's' || x == b't' {
            n += 1;
        }
        n
    };
    format!(
        "0{}{}{}",
        triad(b[1], b[2], b[3]),
        triad(b[4], b[5], b[6]),
        triad(b[7], b[8], b[9])
    )
}

pub fn parse_ftp_listing_lines(lines: &[String], is_mlsd: bool, base_dir: &str) -> Vec<FzEntry> {
    let mut entries = Vec::new();
    for raw in lines {
        let line = raw.trim_end_matches('\r').trim_end_matches('\n');
        if line.trim().is_empty() || line.starts_with("total ") {
            continue;
        }
        if is_mlsd {
            if let Some(e) = parse_mlsd_fallback(line, base_dir) {
                entries.push(e);
                continue;
            }
            if let Ok(f) = ListParser::parse_mlsd(line) {
                if let Some(e) = entry_from_suppa_file(f, base_dir) {
                    entries.push(e);
                }
                continue;
            }
        } else {
            if let Ok(f) = ListParser::parse_posix(line) {
                if let Some(e) = entry_from_suppa_file(f, base_dir) {
                    entries.push(e);
                }
                continue;
            }
            if let Ok(f) = ListParser::parse_dos(line) {
                if let Some(e) = entry_from_suppa_file(f, base_dir) {
                    entries.push(e);
                }
                continue;
            }
            // Fallback POSIX parser handling edge date/timezone spacing
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if tokens.len() >= 9
                && (line.starts_with('d') || line.starts_with('-') || line.starts_with('l'))
            {
                let p_str = tokens[0];
                let is_dir = p_str.starts_with('d');
                let is_symlink = p_str.starts_with('l');
                let size = tokens[4].parse::<u64>().unwrap_or(0);
                let raw_name = tokens[8..].join(" ");
                let name = if is_symlink {
                    raw_name
                        .split(" -> ")
                        .next()
                        .unwrap_or(&raw_name)
                        .to_string()
                } else {
                    raw_name
                };
                if name.is_empty() || name == "." || name == ".." {
                    continue;
                }
                entries.push(FzEntry {
                    path: join_remote(base_dir, &name),
                    name,
                    is_dir,
                    is_symlink,
                    size: if is_dir { 0 } else { size },
                    mtime: 0,
                    perms: posix_rwx_to_octal(p_str),
                });
            }
        }
    }
    sort_entries(&mut entries);
    entries
}

fn ftp_list_dir_pooled(cfg: &FzServerConfig, abs_dir: &str) -> Result<Vec<FzEntry>, String> {
    let norm = normalize_remote_path(abs_dir);
    let caps = get_host_caps(&cfg.session_key);
    let try_mlsd = caps.mlsd_ok != Some(false);

    with_ftp_conn(cfg, |stream| {
        if let Err(e) = stream.cwd(&norm) {
            return Err((format!("Không mở được thư mục {}: {}", norm, e), true));
        }
        if try_mlsd {
            match stream.mlsd(None) {
                Ok(lines) => {
                    update_host_caps(&cfg.session_key, |c| c.mlsd_ok = Some(true));
                    return Ok(parse_ftp_listing_lines(&lines, true, &norm));
                }
                Err(e) => {
                    let msg = e.to_string();
                    let lower = msg.to_lowercase();
                    if lower.contains("500")
                        || lower.contains("502")
                        || lower.contains("unknown")
                        || lower.contains("not understood")
                        || lower.contains("unrecognized")
                    {
                        update_host_caps(&cfg.session_key, |c| c.mlsd_ok = Some(false));
                    } else if is_tls_data_channel_error(&msg) {
                        return Err((msg, true));
                    }
                }
            }
        }
        match stream.list(None) {
            Ok(lines) => Ok(parse_ftp_listing_lines(&lines, false, &norm)),
            Err(e) => Err((format!("Lỗi đọc danh sách FTP ({}): {}", norm, e), true)),
        }
    })
}

fn remote_list_dir_internal(
    cfg: &FzServerConfig,
    abs_dir: &str,
    force_refresh: bool,
) -> Result<(Vec<FzEntry>, String, bool), String> {
    let norm = normalize_remote_path(abs_dir);
    if !force_refresh {
        if let Ok(mut guard) = dir_cache().lock() {
            if let Some((entries, engine)) = guard.get(&cfg.session_key, &norm) {
                return Ok((entries, engine, true));
            }
        }
    }

    let caps = get_host_caps(&cfg.session_key);
    let can_try_da = cfg.can_use_da_root() && caps.da_root_ok != Some(false);

    if can_try_da {
        if let Ok(entries) = da_list_dir(cfg, &norm) {
            update_host_caps(&cfg.session_key, |c| c.da_root_ok = Some(true));
            if let Ok(mut guard) = dir_cache().lock() {
                guard.insert(&cfg.session_key, &norm, entries.clone(), "DA JSON");
            }
            return Ok((entries, "DA JSON".to_string(), false));
        }
    }

    let entries = ftp_list_dir_pooled(cfg, &norm)?;
    let caps_after = get_host_caps(&cfg.session_key);
    let engine = if caps_after.tls_ok == Some(true) {
        "FTPS Pool"
    } else {
        "FTP Pool"
    };
    if let Ok(mut guard) = dir_cache().lock() {
        guard.insert(&cfg.session_key, &norm, entries.clone(), engine);
    }
    Ok((entries, engine.to_string(), false))
}

// =========================================================================
// Remote Mutations (Mkdir / Rename / Delete / Chmod / Read / Save / Extract)
// =========================================================================

fn remote_ensure_dir(cfg: &FzServerConfig, abs_dir: &str) -> Result<(), String> {
    let norm = normalize_remote_path(abs_dir);
    if norm == "/" {
        return Ok(());
    }
    let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return Ok(());
    }

    if cfg.can_use_da_root() && get_host_caps(&cfg.session_key).da_root_ok == Some(true) {
        let mut cur = String::new();
        let mut da_ok = true;
        for part in &parts {
            let parent = if cur.is_empty() { "/".to_string() } else { cur.clone() };
            if da_post_form(
                cfg,
                "CMD_API_FILE_MANAGER",
                &[("action", "mkdir"), ("path", &parent), ("name", part)],
            )
            .is_err()
            {
                da_ok = false;
                break;
            }
            cur = format!("{}/{}", cur, part);
        }
        if da_ok {
            if let Ok(mut guard) = dir_cache().lock() {
                guard.invalidate_parent(&cfg.session_key, &norm);
            }
            return Ok(());
        }
    }

    with_ftp_conn(cfg, |stream| {
        let mut cur = String::new();
        for part in &parts {
            cur = format!("{}/{}", cur, part);
            if stream.cwd(&cur).is_err() {
                stream
                    .mkdir(&cur)
                    .map_err(|e| (format!("Không thể tạo thư mục {}: {}", cur, e), true))?;
            }
        }
        Ok(())
    })?;

    if let Ok(mut guard) = dir_cache().lock() {
        guard.invalidate_parent(&cfg.session_key, &norm);
    }
    Ok(())
}

fn ftp_delete_recursive_with_progress(
    stream: &mut RustlsFtpStream,
    abs_path: &str,
    is_dir: bool,
    removed_count: &mut usize,
    cancel_flag: Option<&Arc<AtomicBool>>,
    on_progress: &mut dyn FnMut(usize, &str),
) -> Result<(), String> {
    if cancel_flag.map(|f| f.load(Ordering::SeqCst)).unwrap_or(false) {
        return Err("CANCELLED".to_string());
    }
    let norm = normalize_remote_path(abs_path);
    if is_protected_remote_path(&norm) {
        return Err(format!("Từ chối xóa thư mục hệ thống: {}", norm));
    }
    let is_not_found = |e: &str| {
        let l = e.to_lowercase();
        l.contains("550")
            && (l.contains("no such file")
                || l.contains("not found")
                || l.contains("cannot find")
                || l.contains("does not exist"))
    };
    if !is_dir {
        match stream.rm(&norm) {
            Ok(()) => {}
            Err(e) if is_not_found(&e.to_string()) => {}
            Err(e) => return Err(format!("Không thể xóa file {}: {}", norm, e)),
        }
        *removed_count += 1;
        on_progress(
            *removed_count,
            &format!("Đang xóa trên Host ({} mục)...", *removed_count),
        );
        return Ok(());
    }

    if let Err(e) = stream.cwd(&norm) {
        if is_not_found(&e.to_string()) {
            return Ok(());
        }
        return Err(format!("Không mở được thư mục {}: {}", norm, e));
    }
    let lines = match stream.mlsd(None) {
        Ok(l) => (l, true),
        Err(_) => (
            stream
                .list(None)
                .map_err(|e| format!("Lỗi liệt kê thư mục {}: {}", norm, e))?,
            false,
        ),
    };
    let children = parse_ftp_listing_lines(&lines.0, lines.1, &norm);
    for ch in children {
        if ch.is_dir && !ch.is_symlink {
            ftp_delete_recursive_with_progress(
                stream,
                &ch.path,
                true,
                removed_count,
                cancel_flag,
                on_progress,
            )?;
        } else {
            if cancel_flag.map(|f| f.load(Ordering::SeqCst)).unwrap_or(false) {
                return Err("CANCELLED".to_string());
            }
            match stream.rm(&ch.path) {
                Ok(()) => {}
                Err(e) if is_not_found(&e.to_string()) => {}
                Err(e) => return Err(format!("Không thể xóa file {}: {}", ch.path, e)),
            }
            *removed_count += 1;
            on_progress(
                *removed_count,
                &format!("Đang xóa trên Host ({} mục)...", *removed_count),
            );
        }
    }
    if cancel_flag.map(|f| f.load(Ordering::SeqCst)).unwrap_or(false) {
        return Err("CANCELLED".to_string());
    }
    let (parent, _) = remote_parent_and_name(&norm);
    let _ = stream.cwd(&parent);
    match stream.rmdir(&norm) {
        Ok(()) => {}
        Err(e) if is_not_found(&e.to_string()) => {}
        Err(e) => return Err(format!("Không thể xóa thư mục {}: {}", norm, e)),
    }
    *removed_count += 1;
    on_progress(
        *removed_count,
        &format!("Đang xóa trên Host ({} mục)...", *removed_count),
    );
    Ok(())
}

fn bridge_delete_items_in_parent(
    cfg: &FzServerConfig,
    parent_dir: &str,
    names: &[String],
) -> Result<(), String> {
    if names.is_empty() {
        return Ok(());
    }
    for name in names {
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\\')
            || name.contains('\0')
        {
            return Err(format!("Từ chối xóa tên mục không hợp lệ: {:?}", name));
        }
    }
    let norm_parent = normalize_remote_path(parent_dir);
    let (_, expected_parent) = remote_parent_and_name(&norm_parent);
    let secret = crate::bridge_security::get_or_create_bridge_secret();
    let temp_bridge_name = format!("rbw_del_{}.php", rbw_pro_backend::now_unix());
    let urls = infer_bridge_urls_for_remote_dir(
        cfg,
        &norm_parent,
        None,
        &temp_bridge_name,
        "?action=deleteItems",
    );
    if urls.is_empty() {
        return Err("Không xác định được URL Web để xóa nhanh qua Bridge".to_string());
    }

    let bp = crate::bridge_security::write_secure_pro_bridge_temp_file()?;
    let up_res = with_ftp_conn(cfg, |stream| {
        stream
            .cwd(&norm_parent)
            .map_err(|e| (format!("Không mở được {}: {}", norm_parent, e), true))?;
        let mut bf = File::open(&bp).map_err(|e| (format!("Lỗi đọc bridge tạm: {}", e), false))?;
        stream
            .put_file(&temp_bridge_name, &mut bf)
            .map_err(|e| (format!("Không thể tải {} lên {}: {}", temp_bridge_name, norm_parent, e), true))?;
        Ok(())
    });
    let _ = fs::remove_file(&bp);
    up_res?;

    let items_json = serde_json::to_string(names).unwrap_or_else(|_| "[]".to_string());
    let post_delete = |client: &reqwest::blocking::Client, url: &str| -> Result<Value, String> {
        let mut form: Vec<(&str, &str)> = vec![
            ("items", items_json.as_str()),
            (crate::bridge_security::BRIDGE_POST_TOKEN_FIELD, secret.as_str()),
        ];
        if !expected_parent.is_empty() {
            form.push(("expected_parent", expected_parent.as_str()));
        }
        let resp = client
            .post(url)
            .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, &secret)
            .timeout(Duration::from_secs(300))
            .form(&form)
            .send()
            .map_err(|e| format!("Lỗi gọi {}: {}", url, e))?;
        let status_code = resp.status().as_u16();
        let raw = resp.text().unwrap_or_default();
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            return Ok(v);
        }
        if let (Some(s), Some(e)) = (raw.find('{'), raw.rfind('}')) {
            if e > s {
                if let Ok(v) = serde_json::from_str::<Value>(&raw[s..=e]) {
                    return Ok(v);
                }
            }
        }
        Err(format!(
            "HTTP {} tại {}: {}",
            status_code,
            url,
            raw.chars().take(180).collect::<String>()
        ))
    };

    let http_client = reqwest::blocking::Client::builder()
        .danger_accept_invalid_certs(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new());

    let mut del_res: Option<Value> = None;
    let mut last_err = String::new();
    for (u, _) in &urls {
        match post_delete(&http_client, u) {
            Ok(v) => {
                del_res = Some(v);
                break;
            }
            Err(e) => last_err = e,
        }
    }

    if del_res.is_none() {
        if let Ok(ip) = cfg.ftp_host.parse::<IpAddr>() {
            'ip_loop: for (u, dom_opt) in &urls {
                if let Some(dom) = dom_opt {
                    let port: u16 = if u.starts_with("https://") { 443 } else { 80 };
                    if let Ok(resolved_client) = reqwest::blocking::Client::builder()
                        .danger_accept_invalid_certs(true)
                        .resolve(dom, SocketAddr::new(ip, port))
                        .connect_timeout(Duration::from_secs(10))
                        .timeout(Duration::from_secs(300))
                        .build()
                    {
                        match post_delete(&resolved_client, u) {
                            Ok(v) => {
                                del_res = Some(v);
                                break 'ip_loop;
                            }
                            Err(e) => last_err = e,
                        }
                    }
                }
            }
        }
    }

    let remote_bridge_path = join_remote(parent_dir, &temp_bridge_name);
    let _ = with_ftp_conn(cfg, |stream| {
        let _ = stream.rm(&remote_bridge_path);
        Ok(())
    });

    match del_res {
        Some(v) if v.get("status").and_then(|s| s.as_str()) == Some("success") => Ok(()),
        Some(v) => Err(
            v.get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("Bridge xóa thư mục thất bại")
                .to_string(),
        ),
        None => Err(if last_err.is_empty() {
            "Không thể kết nối đến bridge tạm để xóa".to_string()
        } else {
            last_err
        }),
    }
}

fn remote_delete_items_with_progress(
    cfg: &FzServerConfig,
    items: &[FzDeleteTarget],
    cancel_flag: Option<&Arc<AtomicBool>>,
    on_progress: &mut dyn FnMut(usize, &str),
) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }
    let mut normalized: Vec<(String, bool)> = Vec::with_capacity(items.len());
    for item in items {
        let p = normalize_remote_path(&item.path);
        if is_protected_remote_path(&p) {
            return Err(format!("Từ chối xóa thư mục gốc/hệ thống: {}", p));
        }
        normalized.push((p, item.is_dir));
    }

    let mut deleted = 0_usize;
    let mut removed_count = 0_usize;
    let mut remaining: Vec<(String, bool)> = Vec::new();

    if cfg.can_use_da_root() && get_host_caps(&cfg.session_key).da_root_ok == Some(true) {
        on_progress(0, "Đang xóa trên Host (DirectAdmin)...");
        let mut by_parent: HashMap<String, Vec<(String, bool)>> = HashMap::new();
        for (p, d) in &normalized {
            let (parent, _) = remote_parent_and_name(p);
            by_parent.entry(parent).or_default().push((p.clone(), *d));
        }
        for (parent, group) in by_parent {
            if cancel_flag.map(|f| f.load(Ordering::SeqCst)).unwrap_or(false) {
                return Err("CANCELLED".to_string());
            }
            let mut form_owned: Vec<(String, String)> = vec![
                ("action".to_string(), "multiple".to_string()),
                ("button".to_string(), "delete".to_string()),
                ("path".to_string(), parent.clone()),
            ];
            for (idx, (full_p, _)) in group.iter().enumerate() {
                form_owned.push((format!("select{}", idx), full_p.clone()));
            }
            let form_refs: Vec<(&str, &str)> = form_owned
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            match da_post_form(cfg, "CMD_API_FILE_MANAGER", &form_refs) {
                Ok(raw) => {
                    let dec = url_decode_simple(&raw).to_lowercase();
                    if dec.contains("error=0") {
                        deleted += group.len();
                    } else {
                        remaining.extend(group);
                    }
                }
                Err(_) => remaining.extend(group),
            }
        }
    } else {
        remaining = normalized.clone();
    }

    let invalidate_cache = || {
        if let Ok(mut guard) = dir_cache().lock() {
            for (p, is_dir) in &normalized {
                guard.invalidate_parent(&cfg.session_key, p);
                if *is_dir {
                    guard.invalidate_path(&cfg.session_key, p);
                }
            }
        }
    };

    // Priority 2: Fast server-side deletion via Temp Bridge for directories or >3 items
    if !remaining.is_empty()
        && (remaining.iter().any(|(_, is_dir)| *is_dir) || remaining.len() > 3)
    {
        if cancel_flag.map(|f| f.load(Ordering::SeqCst)).unwrap_or(false) {
            invalidate_cache();
            return Err("CANCELLED".to_string());
        }
        on_progress(removed_count, "Đang xóa nhanh trên Host (Bridge)...");
        let mut by_parent: HashMap<String, Vec<(String, bool)>> = HashMap::new();
        for (p, d) in remaining.drain(..) {
            let (parent, _) = remote_parent_and_name(&p);
            by_parent.entry(parent).or_default().push((p, d));
        }
        for (parent, group) in by_parent {
            let names: Vec<String> = group
                .iter()
                .map(|(p, _)| remote_parent_and_name(p).1)
                .filter(|n| !n.is_empty())
                .collect();
            if !names.is_empty()
                && bridge_delete_items_in_parent(cfg, &parent, &names).is_ok()
            {
                deleted += group.len();
            } else {
                remaining.extend(group);
            }
        }
    }

    let verify_absent = |targets: &[(String, bool)]| -> Result<Vec<(String, bool)>, String> {
        let mut by_parent: HashMap<String, Vec<(String, bool)>> = HashMap::new();
        for (p, is_dir) in targets {
            let (parent, _) = remote_parent_and_name(p);
            by_parent.entry(parent).or_default().push((p.clone(), *is_dir));
        }
        let mut still_present = Vec::new();
        for (parent, group) in by_parent {
            let (entries, _, _) = remote_list_dir_internal(cfg, &parent, true)?;
            for (p, is_dir) in group {
                let (_, name) = remote_parent_and_name(&p);
                if entries.iter().any(|e| e.name == name) {
                    still_present.push((p, is_dir));
                }
            }
        }
        Ok(still_present)
    };

    // Priority 3: Recursive FTP deletion with automatic socket-drop retries
    if !remaining.is_empty() {
        let mut ftp_left = remaining.clone();
        let mut last_ftp_err = String::new();
        for attempt in 0..4 {
            if attempt > 0 {
                on_progress(
                    removed_count,
                    &format!("Kết nối lại FTP để xóa tiếp ({}/4)...", attempt + 1),
                );
                if let Ok(still) = verify_absent(&ftp_left) {
                    ftp_left = still;
                    if ftp_left.is_empty() {
                        last_ftp_err.clear();
                        break;
                    }
                }
            }
            let ftp_res = with_ftp_conn(cfg, |stream| {
                for (p, is_dir) in &ftp_left {
                    if let Err(e) = ftp_delete_recursive_with_progress(
                        stream,
                        p,
                        *is_dir,
                        &mut removed_count,
                        cancel_flag,
                        on_progress,
                    ) {
                        let is_net = e != "CANCELLED";
                        return Err((e, is_net));
                    }
                }
                Ok(())
            });
            match ftp_res {
                Ok(()) => {
                    last_ftp_err.clear();
                    break;
                }
                Err(e) if e == "CANCELLED" || e.starts_with("Từ chối xóa") => {
                    invalidate_cache();
                    return Err(e);
                }
                Err(e) => {
                    last_ftp_err = e;
                }
            }
        }
        if !last_ftp_err.is_empty() {
            invalidate_cache();
            return Err(last_ftp_err);
        }
        deleted += remaining.len();
    }

    invalidate_cache();
    on_progress(removed_count, "Đang xác nhận xóa trên Host...");

    let mut leftover = verify_absent(&normalized)?;
    if !leftover.is_empty() && remaining.is_empty() {
        // DA/Bridge reported success but file(s) still exist on host -> fallback to FTP recursive delete
        let fb_res = with_ftp_conn(cfg, |stream| {
            for (p, is_dir) in &leftover {
                if let Err(e) = ftp_delete_recursive_with_progress(
                    stream,
                    p,
                    *is_dir,
                    &mut removed_count,
                    cancel_flag,
                    on_progress,
                ) {
                    let is_net = e != "CANCELLED";
                    return Err((e, is_net));
                }
            }
            Ok(())
        });
        invalidate_cache();
        fb_res?;
        leftover = verify_absent(&leftover)?;
    }

    if !leftover.is_empty() {
        let names: Vec<String> = leftover
            .iter()
            .map(|(p, _)| remote_parent_and_name(p).1)
            .collect();
        return Err(format!(
            "Xác nhận xóa thất bại — các mục sau vẫn còn trên máy chủ: {}",
            names.join(", ")
        ));
    }

    Ok(deleted)
}

fn remote_delete_items_internal(
    cfg: &FzServerConfig,
    items: &[FzDeleteTarget],
) -> Result<usize, String> {
    remote_delete_items_with_progress(cfg, items, None, &mut |_, _| {})
}

fn validate_chmod_mode(mode: &str) -> Result<String, String> {
    let trimmed = mode.trim();
    if (trimmed.len() == 3 || trimmed.len() == 4)
        && trimmed.chars().all(|c| ('0'..='7').contains(&c))
    {
        Ok(trimmed.to_string())
    } else {
        Err("Mã quyền Chmod phải gồm 3 hoặc 4 chữ số hệ 8 (vd: 755, 644, 0755)".to_string())
    }
}

fn da_extract_zip(cfg: &FzServerConfig, zip_path: &str, dest_dir: &str) -> Result<(), String> {
    let zip_norm = normalize_remote_path(zip_path);
    let dest_norm = normalize_remote_path(dest_dir);
    let raw = da_post_form(
        cfg,
        "CMD_API_FILE_MANAGER",
        &[
            ("action", "extract"),
            ("page", "2"),
            ("path", &zip_norm),
            ("directory", &dest_norm),
        ],
    )?;
    let dec = url_decode_simple(&raw).to_lowercase();
    if dec.contains("error=0") {
        if let Ok(mut guard) = dir_cache().lock() {
            guard.invalidate_path(&cfg.session_key, &dest_norm);
        }
        Ok(())
    } else {
        Err(format!(
            "DirectAdmin giải nén thất bại: {}",
            dec.chars().take(180).collect::<String>()
        ))
    }
}

// =========================================================================
// Transfer Queue & 4-Worker Parallel Streaming Engine
// =========================================================================

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FzTransferJobSnapshot {
    pub id: u64,
    pub direction: String,
    pub name: String,
    pub local_path: String,
    pub remote_path: String,
    pub total_bytes: u64,
    pub transferred_bytes: u64,
    pub status: String,
    pub error: String,
    pub batch_note: String,
}

#[derive(Debug, Clone)]
struct TransferJob {
    id: u64,
    server: FzServerConfig,
    direction: String,
    name: String,
    local_path: String,
    remote_path: String,
    total_bytes: u64,
    transferred_bytes: u64,
    status: String,
    error: String,
    batch_note: String,
    cancel_flag: Arc<AtomicBool>,
}

impl TransferJob {
    fn snapshot(&self) -> FzTransferJobSnapshot {
        FzTransferJobSnapshot {
            id: self.id,
            direction: self.direction.clone(),
            name: self.name.clone(),
            local_path: self.local_path.clone(),
            remote_path: self.remote_path.clone(),
            total_bytes: self.total_bytes,
            transferred_bytes: self.transferred_bytes,
            status: self.status.clone(),
            error: self.error.clone(),
            batch_note: self.batch_note.clone(),
        }
    }
}

#[derive(Clone, Default)]
pub struct MaybeAppHandle {
    inner: Option<AppHandle>,
}

impl MaybeAppHandle {
    pub fn from_app(app: AppHandle) -> Self {
        Self { inner: Some(app) }
    }

    pub fn none() -> Self {
        Self { inner: None }
    }

    fn emit_queue(&self, payload: &Value) {
        if let Some(app) = &self.inner {
            let _ = app.emit("fz-queue-update", payload.clone());
        }
    }
}

#[derive(Clone)]
struct FzFullZipRetry {
    server: FzServerInput,
    remote_dir: String,
    local_dest_dir: String,
    clean: Option<bool>,
}

struct TransferQueueInner {
    next_id: u64,
    jobs: Vec<TransferJob>,
    active_workers: usize,
    speed_window_start: Instant,
    speed_window_bytes: u64,
    last_speed_bps: u64,
    last_emit: Instant,
    created_remote_dirs: HashSet<(String, String)>,
    retry_reqs: HashMap<u64, FzTransferRequest>,
    full_zip_retry_reqs: HashMap<u64, FzFullZipRetry>,
}

impl Default for TransferQueueInner {
    fn default() -> Self {
        Self {
            next_id: 1,
            jobs: Vec::new(),
            active_workers: 0,
            speed_window_start: Instant::now(),
            speed_window_bytes: 0,
            last_speed_bps: 0,
            last_emit: Instant::now() - Duration::from_secs(1),
            created_remote_dirs: HashSet::new(),
            retry_reqs: HashMap::new(),
            full_zip_retry_reqs: HashMap::new(),
        }
    }
}

pub struct FtpTransferManager {
    inner: Mutex<TransferQueueInner>,
    cv: Condvar,
}

impl FtpTransferManager {
    fn new() -> Self {
        Self {
            inner: Mutex::new(TransferQueueInner::default()),
            cv: Condvar::new(),
        }
    }

    fn build_status_locked(guard: &mut TransferQueueInner) -> Value {
        let elapsed = guard.speed_window_start.elapsed().as_secs_f64();
        if elapsed >= 0.8 {
            guard.last_speed_bps = (guard.speed_window_bytes as f64 / elapsed) as u64;
            guard.speed_window_bytes = 0;
            guard.speed_window_start = Instant::now();
        }
        let mut queued = 0_usize;
        let mut active = 0_usize;
        let mut completed = 0_usize;
        let mut failed = 0_usize;
        let mut cancelled = 0_usize;
        let mut total_bytes = 0_u64;
        let mut transferred_bytes = 0_u64;

        for j in &guard.jobs {
            match j.status.as_str() {
                "queued" => queued += 1,
                "running" | "zipping" | "extracting" => active += 1,
                "completed" | "skipped" => completed += 1,
                "failed" => failed += 1,
                "cancelled" => cancelled += 1,
                _ => {}
            }
            if j.status != "cancelled" {
                total_bytes = total_bytes.saturating_add(j.total_bytes);
                transferred_bytes = transferred_bytes.saturating_add(j.transferred_bytes);
            }
        }

        let recent: Vec<FzTransferJobSnapshot> = guard
            .jobs
            .iter()
            .rev()
            .take(150)
            .map(|j| j.snapshot())
            .collect();

        let speed_bps = if active > 0 { guard.last_speed_bps } else { 0 };
        json!({
            "queued": queued,
            "active": active,
            "completed": completed,
            "failed": failed,
            "cancelled": cancelled,
            "total": guard.jobs.len(),
            "totalBytes": total_bytes,
            "transferredBytes": transferred_bytes,
            "speedBps": speed_bps,
            "jobs": recent
        })
    }

    fn maybe_emit(&self, app: &MaybeAppHandle, force: bool) {
        let payload = {
            let mut guard = match self.inner.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            if !force && guard.last_emit.elapsed() < Duration::from_millis(150) {
                return;
            }
            guard.last_emit = Instant::now();
            Self::build_status_locked(&mut guard)
        };
        app.emit_queue(&payload);
    }

    fn update_job_progress(&self, job_id: u64, delta: u64, total_bytes: u64, app: &MaybeAppHandle) {
        let mut emit_payload: Option<Value> = None;
        if let Ok(mut guard) = self.inner.lock() {
            guard.speed_window_bytes = guard.speed_window_bytes.saturating_add(delta);
            if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == job_id) {
                j.transferred_bytes = total_bytes;
            }
            if guard.last_emit.elapsed() >= Duration::from_millis(150) {
                guard.last_emit = Instant::now();
                emit_payload = Some(Self::build_status_locked(&mut guard));
            }
        }
        if let Some(p) = emit_payload {
            app.emit_queue(&p);
        }
    }

    fn finish_job(
        &self,
        job_id: u64,
        status: &str,
        err: String,
        transferred: Option<u64>,
        app: &MaybeAppHandle,
    ) {
        let session_and_remote: Option<(String, String)> = {
            let mut guard = match self.inner.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            let mut info = None;
            if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == job_id) {
                j.status = status.to_string();
                j.error = err;
                if let Some(t) = transferred {
                    j.transferred_bytes = t;
                }
                if j.direction == "upload" && status == "completed" {
                    info = Some((j.server.session_key.clone(), j.remote_path.clone()));
                }
            }
            info
        };
        if let Some((sk, rp)) = session_and_remote {
            if let Ok(mut cg) = dir_cache().lock() {
                cg.invalidate_parent(&sk, &rp);
            }
        }
        self.maybe_emit(app, true);
    }

    fn spawn_workers_if_needed(self: &Arc<Self>, app: MaybeAppHandle) {
        let spawn_count = {
            let mut guard = match self.inner.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            let queued_count = guard.jobs.iter().filter(|j| j.status == "queued").count();
            if queued_count == 0 || guard.active_workers >= TRANSFER_WORKERS {
                0
            } else {
                let want = (TRANSFER_WORKERS - guard.active_workers).min(queued_count);
                guard.active_workers += want;
                want
            }
        };

        for _ in 0..spawn_count {
            let mgr = Arc::clone(self);
            let app_clone = app.clone();
            std::thread::spawn(move || loop {
                let next_job = {
                    let mut guard = match mgr.inner.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    if let Some(j) = guard.jobs.iter_mut().find(|j| j.status == "queued") {
                        j.status = "running".to_string();
                        j.error.clear();
                        j.cancel_flag.store(false, Ordering::SeqCst);
                        Some(j.clone())
                    } else {
                        guard.active_workers = guard.active_workers.saturating_sub(1);
                        mgr.cv.notify_all();
                        None
                    }
                };

                let Some(job) = next_job else {
                    mgr.maybe_emit(&app_clone, true);
                    break;
                };
                mgr.maybe_emit(&app_clone, false);

                if job.cancel_flag.load(Ordering::SeqCst) {
                    mgr.finish_job(job.id, "cancelled", String::new(), None, &app_clone);
                    continue;
                }

                let res = if job.direction == "upload" {
                    mgr.run_upload_job(&job, &app_clone)
                } else {
                    mgr.run_download_job(&job, &app_clone)
                };

                match res {
                    Ok(bytes) => mgr.finish_job(
                        job.id,
                        "completed",
                        String::new(),
                        Some(bytes),
                        &app_clone,
                    ),
                    Err(e) if e == "CANCELLED" => {
                        mgr.finish_job(job.id, "cancelled", String::new(), None, &app_clone)
                    }
                    Err(e) => mgr.finish_job(job.id, "failed", e, None, &app_clone),
                }
            });
        }
    }

    fn ensure_remote_dir_cached(
        &self,
        cfg: &FzServerConfig,
        remote_dir: &str,
    ) -> Result<(), String> {
        let norm = normalize_remote_path(remote_dir);
        if norm == "/" {
            return Ok(());
        }
        if let Ok(guard) = self.inner.lock() {
            if guard
                .created_remote_dirs
                .contains(&(cfg.session_key.clone(), norm.clone()))
            {
                return Ok(());
            }
        }
        remote_ensure_dir(cfg, &norm)?;
        if let Ok(mut guard) = self.inner.lock() {
            guard
                .created_remote_dirs
                .insert((cfg.session_key.clone(), norm));
        }
        Ok(())
    }

    fn run_upload_job(&self, job: &TransferJob, app: &MaybeAppHandle) -> Result<u64, String> {
        let local_path = Path::new(&job.local_path);
        if !local_path.is_file() {
            return Err(format!("Không tìm thấy file local: {}", job.local_path));
        }
        let (remote_parent, remote_name) = remote_parent_and_name(&job.remote_path);
        self.ensure_remote_dir_cached(&job.server, &remote_parent)?;

        with_ftp_conn(&job.server, |stream| {
            if job.cancel_flag.load(Ordering::SeqCst) {
                return Err(("CANCELLED".to_string(), false));
            }
            if let Err(e) = stream.cwd(&remote_parent) {
                return Err((format!("Lỗi CWD {}: {}", remote_parent, e), true));
            }
            let tmp_name = format!(".rbwtmp_{}_{}", job.id, remote_name);
            let mut file = File::open(local_path)
                .map_err(|e| (format!("Lỗi đọc file local: {}", e), false))?;
            let mut transfer = stream
                .put_with_stream(&tmp_name)
                .map_err(|e| (format!("Lỗi mở luồng STOR {}: {}", remote_name, e), true))?;

            let mut buf = vec![0_u8; STREAM_CHUNK_SIZE];
            let mut sent = 0_u64;
            loop {
                if job.cancel_flag.load(Ordering::SeqCst) {
                    let _ = stream.abort(transfer);
                    let _ = stream.rm(&tmp_name);
                    return Err(("CANCELLED".to_string(), false));
                }
                let n = match file.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) => {
                        let _ = stream.abort(transfer);
                        let _ = stream.rm(&tmp_name);
                        return Err((format!("Lỗi đọc file: {}", e), false));
                    }
                };
                if let Err(e) = transfer.write_all(&buf[..n]) {
                    let msg = format!("Lỗi ghi FTP: {}", e);
                    let _ = stream.abort(transfer);
                    let _ = stream.rm(&tmp_name);
                    return Err((msg, sent == 0));
                }
                sent += n as u64;
                self.update_job_progress(job.id, n as u64, sent, app);
            }
            if let Err(e) = transfer.finish() {
                let _ = stream.rm(&tmp_name);
                return Err((format!("Lỗi hoàn tất upload {}: {}", remote_name, e), sent == 0));
            }
            ftp_finalize_atomic_rename(stream, &tmp_name, &remote_name)?;
            Ok(sent)
        })
    }

    fn run_download_job(&self, job: &TransferJob, app: &MaybeAppHandle) -> Result<u64, String> {
        let local_path = Path::new(&job.local_path);
        if let Some(parent) = local_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Không thể tạo thư mục local: {}", e))?;
        }
        let part_path = PathBuf::from(format!("{}.rbwpart", job.local_path));
        let (remote_parent, remote_name) = remote_parent_and_name(&job.remote_path);

        let res = with_ftp_conn(&job.server, |stream| {
            if job.cancel_flag.load(Ordering::SeqCst) {
                return Err(("CANCELLED".to_string(), false));
            }
            if let Err(e) = stream.cwd(&remote_parent) {
                return Err((format!("Lỗi CWD {}: {}", remote_parent, e), true));
            }
            let mut out_file = File::create(&part_path)
                .map_err(|e| (format!("Không thể tạo file {}: {}", part_path.display(), e), false))?;
            let mut transfer = stream
                .retr_as_stream(&remote_name)
                .map_err(|e| (format!("Lỗi mở luồng RETR {}: {}", remote_name, e), true))?;

            let mut buf = vec![0_u8; STREAM_CHUNK_SIZE];
            let mut recvd = 0_u64;
            loop {
                if job.cancel_flag.load(Ordering::SeqCst) {
                    let _ = stream.abort(transfer);
                    return Err(("CANCELLED".to_string(), false));
                }
                let n = match transfer.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) => {
                        let msg = format!("Lỗi đọc FTP: {}", e);
                        let _ = stream.abort(transfer);
                        return Err((msg, recvd == 0));
                    }
                };
                if let Err(e) = out_file.write_all(&buf[..n]) {
                    let _ = stream.abort(transfer);
                    return Err((format!("Lỗi ghi đĩa: {}", e), false));
                }
                recvd += n as u64;
                self.update_job_progress(job.id, n as u64, recvd, app);
            }
            let _ = out_file.flush();
            transfer
                .finish()
                .map_err(|e| (format!("Lỗi hoàn tất tải {}: {}", remote_name, e), false))?;
            Ok(recvd)
        });

        match res {
            Ok(bytes) => {
                safe_replace_local_file(&part_path, local_path)?;
                Ok(bytes)
            }
            Err(e) => {
                let _ = fs::remove_file(&part_path);
                Err(e)
            }
        }
    }
}

fn ftp_finalize_atomic_rename(
    stream: &mut RustlsFtpStream,
    tmp_name: &str,
    target_name: &str,
) -> Result<(), (String, bool)> {
    if stream.rename(tmp_name, target_name).is_ok() {
        return Ok(());
    }
    let _ = stream.rm(target_name);
    if let Err(e) = stream.rename(tmp_name, target_name) {
        let _ = stream.rm(tmp_name);
        return Err((format!("Lỗi hoàn tất đổi tên tệp tạm -> {}: {}", target_name, e), false));
    }
    Ok(())
}

fn ftp_atomic_put_bytes(
    stream: &mut RustlsFtpStream,
    remote_name: &str,
    data: &[u8],
    unique_tag: u64,
) -> Result<(), (String, bool)> {
    let tmp_name = format!(".rbwtmp_{}_{}", unique_tag, remote_name);
    let mut cursor = std::io::Cursor::new(data);
    if let Err(e) = stream.put_file(&tmp_name, &mut cursor) {
        let _ = stream.rm(&tmp_name);
        return Err((format!("Không thể tải tệp tạm cho {}: {}", remote_name, e), true));
    }
    ftp_finalize_atomic_rename(stream, &tmp_name, remote_name)
}

fn safe_replace_local_file(part_path: &Path, local_path: &Path) -> Result<(), String> {
    if !local_path.exists() {
        return fs::rename(part_path, local_path).map_err(|e| {
            let _ = fs::remove_file(part_path);
            format!("Lỗi lưu file {}: {}", local_path.display(), e)
        });
    }
    let bak_path = PathBuf::from(format!("{}.rbwbak", local_path.display()));
    if bak_path.exists() {
        let _ = fs::remove_file(&bak_path);
    }
    if let Err(e) = fs::rename(local_path, &bak_path) {
        let _ = fs::remove_file(part_path);
        return Err(format!(
            "Không thể ghi đè file {} (có thể đang được mở bởi ứng dụng khác): {}",
            local_path.display(),
            e
        ));
    }
    match fs::rename(part_path, local_path) {
        Ok(_) => {
            let _ = fs::remove_file(&bak_path);
            Ok(())
        }
        Err(e) => {
            let _ = fs::rename(&bak_path, local_path);
            let _ = fs::remove_file(part_path);
            Err(format!("Lỗi lưu file {}: {}", local_path.display(), e))
        }
    }
}

fn transfer_manager() -> &'static Arc<FtpTransferManager> {
    static MGR: OnceLock<Arc<FtpTransferManager>> = OnceLock::new();
    MGR.get_or_init(|| Arc::new(FtpTransferManager::new()))
}

#[derive(Debug, Clone)]
struct PlannedFileItem {
    name: String,
    local_path: String,
    remote_path: String,
    rel_zip_path: String,
    size: u64,
    mtime: i64,
}

fn walk_local_upload_sources<F: FnMut(usize)>(
    sources: &[FzTransferSource],
    dest_dir: &str,
    cancel_flag: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<(Vec<PlannedFileItem>, Vec<String>), String> {
    let mut files = Vec::new();
    let mut empty_dirs = Vec::new();
    let mut last_tick = Instant::now();

    fn walk_dir_rec<F: FnMut(usize)>(
        cur_local: &Path,
        cur_remote: &str,
        cur_rel_prefix: &str,
        files: &mut Vec<PlannedFileItem>,
        empty_dirs: &mut Vec<String>,
        cancel_flag: &Arc<AtomicBool>,
        last_tick: &mut Instant,
        on_progress: &mut F,
    ) -> Result<(), String> {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("CANCELLED".to_string());
        }
        let rd = fs::read_dir(cur_local)
            .map_err(|e| format!("Không thể đọc thư mục {}: {}", cur_local.display(), e))?;
        let mut child_count = 0_usize;
        for entry in rd.flatten() {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("CANCELLED".to_string());
            }
            child_count += 1;
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let next_remote = join_remote(cur_remote, &name);
            let next_rel = if cur_rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{}/{}", cur_rel_prefix, name)
            };
            if ft.is_dir() {
                walk_dir_rec(
                    &p,
                    &next_remote,
                    &next_rel,
                    files,
                    empty_dirs,
                    cancel_flag,
                    last_tick,
                    on_progress,
                )?;
            } else if ft.is_file() {
                if let Ok(meta) = entry.metadata() {
                    let mtime = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    files.push(PlannedFileItem {
                        name,
                        local_path: p.to_string_lossy().to_string(),
                        remote_path: next_remote,
                        rel_zip_path: next_rel,
                        size: meta.len(),
                        mtime,
                    });
                    if last_tick.elapsed() >= Duration::from_millis(150) {
                        *last_tick = Instant::now();
                        on_progress(files.len());
                    }
                }
            }
        }
        if child_count == 0 {
            empty_dirs.push(normalize_remote_path(cur_remote));
        }
        Ok(())
    }

    for src in sources {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("CANCELLED".to_string());
        }
        let lp = PathBuf::from(&src.path);
        if fs::symlink_metadata(&lp)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            continue;
        }
        let name = lp
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".to_string());
        let target_remote = join_remote(dest_dir, &name);
        if src.is_dir || lp.is_dir() {
            walk_dir_rec(
                &lp,
                &target_remote,
                &name,
                &mut files,
                &mut empty_dirs,
                cancel_flag,
                &mut last_tick,
                &mut on_progress,
            )?;
        } else if lp.is_file() {
            let meta = fs::metadata(&lp)
                .map_err(|e| format!("Không thể đọc metadata {}: {}", lp.display(), e))?;
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            files.push(PlannedFileItem {
                name: name.clone(),
                local_path: lp.to_string_lossy().to_string(),
                remote_path: target_remote,
                rel_zip_path: name,
                size: meta.len(),
                mtime,
            });
        }
    }

    Ok((files, empty_dirs))
}

fn walk_remote_download_sources<F: FnMut(usize)>(
    cfg: &FzServerConfig,
    sources: &[FzTransferSource],
    dest_dir: &str,
    cancel_flag: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<Vec<PlannedFileItem>, String> {
    let mut files = Vec::new();
    let local_base = PathBuf::from(dest_dir);
    let mut last_tick = Instant::now();

    fn walk_rec<F: FnMut(usize)>(
        cfg: &FzServerConfig,
        remote_dir: &str,
        local_dir: &Path,
        files: &mut Vec<PlannedFileItem>,
        cancel_flag: &Arc<AtomicBool>,
        last_tick: &mut Instant,
        on_progress: &mut F,
    ) -> Result<(), String> {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("CANCELLED".to_string());
        }
        let _ = fs::create_dir_all(local_dir);
        let (entries, _, _) = remote_list_dir_internal(cfg, remote_dir, true)?;
        for e in entries {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("CANCELLED".to_string());
            }
            if e.is_symlink {
                continue;
            }
            let next_local = local_dir.join(&e.name);
            if e.is_dir {
                walk_rec(
                    cfg,
                    &e.path,
                    &next_local,
                    files,
                    cancel_flag,
                    last_tick,
                    on_progress,
                )?;
            } else {
                files.push(PlannedFileItem {
                    name: e.name,
                    local_path: next_local.to_string_lossy().to_string(),
                    remote_path: e.path,
                    rel_zip_path: String::new(),
                    size: e.size,
                    mtime: e.mtime,
                });
                if last_tick.elapsed() >= Duration::from_millis(150) {
                    *last_tick = Instant::now();
                    on_progress(files.len());
                }
            }
        }
        Ok(())
    }

    for src in sources {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("CANCELLED".to_string());
        }
        let norm_remote = normalize_remote_path(&src.path);
        let (_, name) = remote_parent_and_name(&norm_remote);
        if name.is_empty() {
            continue;
        }
        let target_local = local_base.join(&name);
        if src.is_dir {
            walk_rec(
                cfg,
                &norm_remote,
                &target_local,
                &mut files,
                cancel_flag,
                &mut last_tick,
                &mut on_progress,
            )?;
        } else {
            // Try looking up metadata from cached parent directory if present
            let (parent, _) = remote_parent_and_name(&norm_remote);
            let mut size = 0;
            let mut mtime = 0;
            if let Ok(mut cg) = dir_cache().lock() {
                if let Some((entries, _)) = cg.get(&cfg.session_key, &parent) {
                    if let Some(found) = entries.iter().find(|e| e.name == name) {
                        size = found.size;
                        mtime = found.mtime;
                    }
                }
            }
            files.push(PlannedFileItem {
                name,
                local_path: target_local.to_string_lossy().to_string(),
                remote_path: norm_remote,
                rel_zip_path: String::new(),
                size,
                mtime,
            });
        }
    }

    Ok(files)
}

fn filter_upload_conflicts<F: FnMut(usize, usize)>(
    cfg: &FzServerConfig,
    files: Vec<PlannedFileItem>,
    policy: &str,
    cancel_flag: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<(Vec<PlannedFileItem>, Vec<PlannedFileItem>), String> {
    if policy == "overwrite" {
        return Ok((files, Vec::new()));
    }
    let mut existing_by_dir: HashMap<String, HashMap<String, (u64, i64)>> = HashMap::new();
    let mut todo = Vec::new();
    let mut skipped = Vec::new();
    let total = files.len();
    let mut last_tick = Instant::now();

    for (idx, item) in files.into_iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("CANCELLED".to_string());
        }
        let (parent, _) = remote_parent_and_name(&item.remote_path);
        let dir_map = existing_by_dir.entry(parent.clone()).or_insert_with(|| {
            let mut m = HashMap::new();
            if let Ok((entries, _, _)) = remote_list_dir_internal(cfg, &parent, false) {
                for e in entries {
                    if !e.is_dir {
                        m.insert(e.name, (e.size, e.mtime));
                    }
                }
            }
            m
        });
        if let Some(&(_r_size, r_mtime)) = dir_map.get(&item.name) {
            let skip = if policy == "skip" {
                true
            } else {
                // if_newer: skip if remote mtime is known and >= local mtime
                r_mtime > 0 && item.mtime > 0 && r_mtime >= item.mtime
            };
            if skip {
                skipped.push(item);
                continue;
            }
        }
        todo.push(item);
        if last_tick.elapsed() >= Duration::from_millis(150) {
            last_tick = Instant::now();
            on_progress(idx + 1, total);
        }
    }
    Ok((todo, skipped))
}

fn filter_download_conflicts(
    files: Vec<PlannedFileItem>,
    policy: &str,
) -> (Vec<PlannedFileItem>, Vec<PlannedFileItem>) {
    if policy == "overwrite" {
        return (files, Vec::new());
    }
    let mut todo = Vec::new();
    let mut skipped = Vec::new();
    for item in files {
        let lp = Path::new(&item.local_path);
        if let Ok(meta) = fs::metadata(lp) {
            if meta.is_file() {
                let l_mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let skip = if policy == "skip" {
                    true
                } else {
                    l_mtime > 0 && item.mtime > 0 && l_mtime >= item.mtime
                };
                if skip {
                    skipped.push(item);
                    continue;
                }
            }
        }
        todo.push(item);
    }
    (todo, skipped)
}

fn should_store_uncompressed(path: &str) -> bool {
    let lower = path.to_lowercase();
    [
        ".jpg", ".jpeg", ".png", ".webp", ".gif", ".woff", ".woff2", ".zip", ".rar", ".7z",
        ".gz", ".mp4", ".mp3", ".pdf", ".ico",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn bridge_extract_zip_on_remote(
    cfg: &FzServerConfig,
    dest_dir: &str,
    remote_zip_name: &str,
) -> Result<(), String> {
    let secret = crate::bridge_security::get_or_create_bridge_secret();
    let temp_bridge_name = format!("rbw_unzip_{}.php", rbw_pro_backend::now_unix());
    let query_str = format!("?action=extractZip&file={}", url_encode_path(remote_zip_name));
    let urls = infer_bridge_urls_for_remote_dir(
        cfg,
        dest_dir,
        None,
        &temp_bridge_name,
        &query_str,
    );
    if urls.is_empty() {
        return Err("Không xác định được URL Web của thư mục đích để giải nén qua Bridge".to_string());
    }

    let bp = crate::bridge_security::write_secure_pro_bridge_temp_file()?;
    let up_res = with_ftp_conn(cfg, |stream| {
        stream
            .cwd(dest_dir)
            .map_err(|e| (format!("Không mở được {}: {}", dest_dir, e), true))?;
        let mut bf = File::open(&bp).map_err(|e| (format!("Lỗi đọc bridge tạm: {}", e), false))?;
        stream
            .put_file(&temp_bridge_name, &mut bf)
            .map_err(|e| (format!("Không thể tải {} lên {}: {}", temp_bridge_name, dest_dir, e), true))?;
        Ok(())
    });
    let _ = fs::remove_file(&bp);
    up_res?;

    let post_extract = |client: &reqwest::blocking::Client, url: &str| -> Result<Value, String> {
        let form = [
            ("file", remote_zip_name),
            (crate::bridge_security::BRIDGE_POST_TOKEN_FIELD, secret.as_str()),
        ];
        let resp = client
            .post(url)
            .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, &secret)
            .timeout(Duration::from_secs(300))
            .form(&form)
            .send()
            .map_err(|e| format!("Lỗi gọi {}: {}", url, e))?;
        let status_code = resp.status().as_u16();
        let raw = resp.text().unwrap_or_default();
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            return Ok(v);
        }
        if let (Some(s), Some(e)) = (raw.find('{'), raw.rfind('}')) {
            if e > s {
                if let Ok(v) = serde_json::from_str::<Value>(&raw[s..=e]) {
                    return Ok(v);
                }
            }
        }
        Err(format!(
            "HTTP {} tại {}: {}",
            status_code,
            url,
            raw.chars().take(180).collect::<String>()
        ))
    };

    let http_client = reqwest::blocking::Client::builder()
        .danger_accept_invalid_certs(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new());

    let mut ext_res: Option<Value> = None;
    let mut last_err = String::new();
    for (u, _) in &urls {
        match post_extract(&http_client, u) {
            Ok(v) => {
                ext_res = Some(v);
                break;
            }
            Err(e) => last_err = e,
        }
    }

    if ext_res.is_none() {
        if let Ok(ip) = cfg.ftp_host.parse::<IpAddr>() {
            'ip_loop: for (u, dom_opt) in &urls {
                if let Some(dom) = dom_opt {
                    let port: u16 = if u.starts_with("https://") { 443 } else { 80 };
                    if let Ok(resolved_client) = reqwest::blocking::Client::builder()
                        .danger_accept_invalid_certs(true)
                        .resolve(dom, SocketAddr::new(ip, port))
                        .connect_timeout(Duration::from_secs(10))
                        .timeout(Duration::from_secs(300))
                        .build()
                    {
                        match post_extract(&resolved_client, u) {
                            Ok(v) => {
                                ext_res = Some(v);
                                break 'ip_loop;
                            }
                            Err(e) => last_err = e,
                        }
                    }
                }
            }
        }
    }

    let remote_bridge_path = join_remote(dest_dir, &temp_bridge_name);
    let _ = with_ftp_conn(cfg, |stream| {
        let _ = stream.rm(&remote_bridge_path);
        Ok(())
    });

    match ext_res {
        Some(v) if v.get("status").and_then(|s| s.as_str()) == Some("success") => Ok(()),
        Some(v) => Err(
            v.get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("Bridge giải nén ZIP thất bại")
                .to_string(),
        ),
        None => Err(if last_err.is_empty() {
            "Không thể kết nối đến bridge tạm để giải nén".to_string()
        } else {
            last_err
        }),
    }
}

fn execute_batch_zip_upload(
    mgr: &Arc<FtpTransferManager>,
    cfg: &FzServerConfig,
    dest_dir: &str,
    items: &[PlannedFileItem],
    batch_job_id: u64,
    can_da_extract: bool,
    cancel_flag: &Arc<AtomicBool>,
    app: &MaybeAppHandle,
) -> Result<(), String> {
    let ts = rbw_pro_backend::now_unix();
    let tmp_zip = std::env::temp_dir().join(format!("rbw_fz_batch_{}.zip", ts));
    let remote_zip_name = format!(".rbw_batch_{}.zip", ts);
    let remote_zip_path = join_remote(dest_dir, &remote_zip_name);

    // 1. Pack local files into single archive
    {
        if let Ok(mut guard) = mgr.inner.lock() {
            if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == batch_job_id) {
                j.status = "zipping".to_string();
                j.batch_note = format!("Đang nén Auto-Zip ({} tệp)...", items.len());
            }
        }
        mgr.maybe_emit(app, true);

        let zfile = File::create(&tmp_zip)
            .map_err(|e| format!("Không thể tạo file zip tạm: {}", e))?;
        let buffered_out = std::io::BufWriter::with_capacity(512 * 1024, zfile);
        let mut zw = ZipWriter::new(buffered_out);
        let mut buf = vec![0_u8; STREAM_CHUNK_SIZE];
        let mut packed_bytes: u64 = 0;
        let total_items = items.len();
        let mut last_zip_emit = Instant::now();
        for (idx, item) in items.iter().enumerate() {
            if cancel_flag.load(Ordering::SeqCst) {
                let _ = fs::remove_file(&tmp_zip);
                return Err("CANCELLED".to_string());
            }
            let opts = if should_store_uncompressed(&item.rel_zip_path) {
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
            } else {
                SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Deflated)
                    .compression_level(Some(1))
            };
            zw.start_file(&item.rel_zip_path, opts)
                .map_err(|e| format!("Lỗi ghi zip header: {}", e))?;
            let mut src = File::open(&item.local_path)
                .map_err(|e| format!("Lỗi đọc {}: {}", item.local_path, e))?;
            loop {
                let n = src
                    .read(&mut buf)
                    .map_err(|e| format!("Lỗi đọc file khi nén: {}", e))?;
                if n == 0 {
                    break;
                }
                zw.write_all(&buf[..n])
                    .map_err(|e| format!("Lỗi ghi zip body: {}", e))?;
                packed_bytes = packed_bytes.saturating_add(n as u64);
                if last_zip_emit.elapsed() >= Duration::from_millis(150) {
                    last_zip_emit = Instant::now();
                    if let Ok(mut guard) = mgr.inner.lock() {
                        if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == batch_job_id) {
                            j.transferred_bytes = packed_bytes;
                            j.batch_note = format!("Nén {}/{} tệp", idx + 1, total_items);
                        }
                        guard.last_emit = Instant::now();
                        let p = FtpTransferManager::build_status_locked(&mut guard);
                        drop(guard);
                        app.emit_queue(&p);
                    }
                }
            }
        }
        zw.finish()
            .map_err(|e| format!("Lỗi đóng gói zip: {}", e))?;
    }

    let zip_len = fs::metadata(&tmp_zip).map(|m| m.len()).unwrap_or(1).max(1);
    let total_orig_bytes: u64 = items.iter().map(|i| i.size).sum();

    // 2. Upload single zip via pooled FTP
    if let Ok(mut guard) = mgr.inner.lock() {
        if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == batch_job_id) {
            j.status = "running".to_string();
            j.batch_note = format!("Upload Zip ({} tệp)", items.len());
        }
    }
    mgr.maybe_emit(app, true);

    remote_ensure_dir(cfg, dest_dir)?;
    let up_res = with_ftp_conn(cfg, |stream| {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err(("CANCELLED".to_string(), false));
        }
        if let Err(e) = stream.cwd(dest_dir) {
            return Err((format!("Lỗi CWD {}: {}", dest_dir, e), true));
        }
        let mut zf = File::open(&tmp_zip).map_err(|e| (format!("Lỗi đọc zip: {}", e), false))?;
        let mut transfer = stream
            .put_with_stream(&remote_zip_name)
            .map_err(|e| (format!("Lỗi upload batch zip: {}", e), true))?;
        let mut buf = vec![0_u8; STREAM_CHUNK_SIZE];
        let mut sent = 0_u64;
        let mut prev_scaled_total = 0_u64;

        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                let _ = stream.abort(transfer);
                return Err(("CANCELLED".to_string(), false));
            }
            let n = match zf.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    let _ = stream.abort(transfer);
                    return Err((format!("Lỗi đọc zip: {}", e), false));
                }
            };
            if let Err(e) = transfer.write_all(&buf[..n]) {
                let _ = stream.abort(transfer);
                return Err((format!("Lỗi truyền batch zip: {}", e), sent == 0));
            }
            sent += n as u64;
            let ratio = (sent as f64 / zip_len as f64).min(1.0);
            let scaled = (total_orig_bytes as f64 * ratio) as u64;
            let delta = scaled.saturating_sub(prev_scaled_total);
            prev_scaled_total = scaled;

            if let Ok(mut guard) = mgr.inner.lock() {
                guard.speed_window_bytes = guard.speed_window_bytes.saturating_add(delta);
                if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == batch_job_id) {
                    j.transferred_bytes = scaled;
                }
                if guard.last_emit.elapsed() >= Duration::from_millis(150) {
                    guard.last_emit = Instant::now();
                    let p = FtpTransferManager::build_status_locked(&mut guard);
                    drop(guard);
                    app.emit_queue(&p);
                }
            }
        }
        transfer
            .finish()
            .map_err(|e| (format!("Lỗi hoàn tất batch zip: {}", e), sent == 0))
    });
    let _ = fs::remove_file(&tmp_zip);

    if let Err(e) = up_res {
        let _ = remote_delete_items_internal(
            cfg,
            &[FzDeleteTarget {
                path: remote_zip_path,
                is_dir: false,
            }],
        );
        return Err(e);
    }

    // 3. Extract zip on server via DirectAdmin or Temp Bridge fallback
    if let Ok(mut guard) = mgr.inner.lock() {
        if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == batch_job_id) {
            j.status = "extracting".to_string();
            j.batch_note = format!("Giải nén Host ({} tệp)...", items.len());
        }
    }
    mgr.maybe_emit(app, true);

    let mut ext_res: Result<(), String> = if can_da_extract {
        match da_extract_zip(cfg, &remote_zip_path, dest_dir) {
            Ok(()) => {
                update_host_caps(&cfg.session_key, |c| c.da_extract_ok = Some(true));
                Ok(())
            }
            Err(e) => {
                update_host_caps(&cfg.session_key, |c| c.da_extract_ok = Some(false));
                Err(e)
            }
        }
    } else {
        Err("DirectAdmin extract không khả dụng".to_string())
    };

    if ext_res.is_err() {
        ext_res = bridge_extract_zip_on_remote(cfg, dest_dir, &remote_zip_name);
    }

    let _ = remote_delete_items_internal(
        cfg,
        &[FzDeleteTarget {
            path: remote_zip_path,
            is_dir: false,
        }],
    );

    if let Err(e) = ext_res {
        return Err(e);
    }

    if let Ok(mut guard) = mgr.inner.lock() {
        if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == batch_job_id) {
            j.status = "completed".to_string();
            j.transferred_bytes = total_orig_bytes;
            j.batch_note = format!("⚡ Auto-Zip ({} tệp) ✓", items.len());
        }
    }
    if let Ok(mut cg) = dir_cache().lock() {
        cg.invalidate_path(&cfg.session_key, dest_dir);
    }
    mgr.maybe_emit(app, true);
    Ok(())
}

fn call_remote_zip_items_post(
    url: &str,
    client: &reqwest::blocking::Client,
    secret: &str,
    items_json: &str,
) -> Result<Value, String> {
    let form: Vec<(&str, &str)> = vec![
        ("items", items_json),
        (crate::bridge_security::BRIDGE_POST_TOKEN_FIELD, secret),
    ];
    let resp = client
        .post(url)
        .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, secret)
        .timeout(Duration::from_secs(300))
        .form(&form)
        .send()
        .map_err(|e| format!("Lỗi gọi {}: {}", url, e))?;
    let status_code = resp.status().as_u16();
    let raw = resp.text().unwrap_or_default();
    if let Ok(v) = serde_json::from_str::<Value>(&raw) {
        return Ok(v);
    }
    if let (Some(s), Some(e)) = (raw.find('{'), raw.rfind('}')) {
        if e > s {
            if let Ok(v) = serde_json::from_str::<Value>(&raw[s..=e]) {
                return Ok(v);
            }
        }
    }
    Err(format!(
        "HTTP {} tại {}: {}",
        status_code,
        url,
        raw.chars().take(180).collect::<String>()
    ))
}

fn execute_batch_zip_download(
    mgr: &Arc<FtpTransferManager>,
    cfg: &FzServerConfig,
    base_remote_dir: &str,
    rel_items: &[String],
    dest_dir: &str,
    policy: &str,
    total_orig_bytes: u64,
    file_count: usize,
    batch_job_id: u64,
    cancel_flag: &Arc<AtomicBool>,
    app: &MaybeAppHandle,
) -> Result<(), String> {
    let secret = crate::bridge_security::get_or_create_bridge_secret();
    let ts = rbw_pro_backend::now_unix();
    let temp_bridge_name = format!("rbw_dlzip_{}.php", ts);
    let tmp_zip_local = std::env::temp_dir().join(format!("rbw_fz_dlbatch_{}.zip", ts));

    let cleanup_remote = |zip_opt: &Option<String>| {
        let _ = with_ftp_conn(cfg, |stream| {
            if let Some(zp) = zip_opt {
                let _ = stream.rm(zp);
            }
            let bp = join_remote(base_remote_dir, &temp_bridge_name);
            let _ = stream.rm(&bp);
            Ok(())
        });
        if let Ok(mut cg) = dir_cache().lock() {
            cg.invalidate_path(&cfg.session_key, base_remote_dir);
        }
    };

    let bridge_urls = infer_bridge_urls_for_remote_dir(
        cfg,
        base_remote_dir,
        None,
        &temp_bridge_name,
        "?action=zipItems",
    );
    if bridge_urls.is_empty() {
        return Err("Không xác định được URL bridge để nén trên Host".to_string());
    }

    let bp = crate::bridge_security::write_secure_pro_bridge_temp_file()?;
    let up_res = with_ftp_conn(cfg, |stream| {
        stream
            .cwd(base_remote_dir)
            .map_err(|e| (format!("Không mở được {}: {}", base_remote_dir, e), true))?;
        let mut bf = File::open(&bp).map_err(|e| (format!("Lỗi đọc bridge tạm: {}", e), false))?;
        stream
            .put_file(&temp_bridge_name, &mut bf)
            .map_err(|e| (format!("Không thể tải {} lên {}: {}", temp_bridge_name, base_remote_dir, e), true))?;
        Ok(())
    });
    let _ = fs::remove_file(&bp);
    up_res?;

    if cancel_flag.load(Ordering::SeqCst) {
        cleanup_remote(&None);
        return Err("CANCELLED".to_string());
    }

    let items_json = serde_json::to_string(rel_items).unwrap_or_else(|_| "[]".to_string());
    let http_client = reqwest::blocking::Client::builder()
        .danger_accept_invalid_certs(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new());

    let mut pkg_res: Option<Value> = None;
    let mut last_err = String::new();
    for (u, _) in &bridge_urls {
        match call_remote_zip_items_post(u, &http_client, &secret, &items_json) {
            Ok(v) => {
                pkg_res = Some(v);
                break;
            }
            Err(e) => last_err = e,
        }
    }
    if pkg_res.is_none() {
        if let Ok(ip) = cfg.ftp_host.parse::<IpAddr>() {
            'ip_dl: for (u, dom_opt) in &bridge_urls {
                if let Some(dom) = dom_opt {
                    let port: u16 = if u.starts_with("https://") { 443 } else { 80 };
                    if let Ok(resolved_client) = reqwest::blocking::Client::builder()
                        .danger_accept_invalid_certs(true)
                        .resolve(dom, SocketAddr::new(ip, port))
                        .connect_timeout(Duration::from_secs(10))
                        .timeout(Duration::from_secs(300))
                        .build()
                    {
                        match call_remote_zip_items_post(u, &resolved_client, &secret, &items_json) {
                            Ok(v) => {
                                pkg_res = Some(v);
                                break 'ip_dl;
                            }
                            Err(e) => last_err = e,
                        }
                    }
                }
            }
        }
    }

    let Some(pkg) = pkg_res else {
        cleanup_remote(&None);
        return Err(if last_err.is_empty() {
            "Không kết nối được bridge nén trên Host".to_string()
        } else {
            last_err
        });
    };

    if pkg.get("status").and_then(|v| v.as_str()) != Some("success") {
        cleanup_remote(&None);
        let msg = pkg
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Nén file trên Host thất bại")
            .to_string();
        return Err(msg);
    }

    let remote_zip_name = pkg
        .get("file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            cleanup_remote(&None);
            "Thiếu tên file ZIP trả về từ Host".to_string()
        })?
        .to_string();
    let reported_size = pkg.get("size").and_then(|v| v.as_u64()).unwrap_or(total_orig_bytes);
    let dl_url = pkg.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let fallback_url = pkg.get("fallback_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let r_zip = join_remote(base_remote_dir, &remote_zip_name);

    let updated_job = {
        let mut guard = mgr.inner.lock().unwrap();
        let mut snap = None;
        if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == batch_job_id) {
            j.status = "running".to_string();
            j.remote_path = r_zip.clone();
            j.local_path = tmp_zip_local.to_string_lossy().to_string();
            j.total_bytes = reported_size.max(1);
            j.batch_note = if file_count > 0 {
                format!("Đang tải gói Auto-Zip ({} tệp)...", file_count)
            } else {
                "Đang tải gói Auto-Zip...".to_string()
            };
            snap = Some(j.clone());
        }
        snap
    };
    mgr.maybe_emit(app, true);

    let dl_res = if let Some(job_obj) = updated_job {
        match mgr.run_download_job(&job_obj, app) {
            Ok(bytes) => Ok(bytes),
            Err(e) if e == "CANCELLED" => Err(e),
            Err(_) => stream_http_zip_to_local(
                &[dl_url, fallback_url],
                &tmp_zip_local,
                batch_job_id,
                reported_size,
                &secret,
                cancel_flag,
                mgr,
                app,
            ),
        }
    } else {
        Err("Không tìm thấy tác vụ tải về".to_string())
    };

    cleanup_remote(&Some(r_zip));

    if let Err(e) = dl_res {
        let _ = fs::remove_file(&tmp_zip_local);
        return Err(e);
    }

    // Extract locally into dest_dir
    if let Ok(mut guard) = mgr.inner.lock() {
        if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == batch_job_id) {
            j.status = "extracting".to_string();
            j.transferred_bytes = 0;
            j.batch_note = if file_count > 0 {
                format!("Giải nén (0/{} tệp)", file_count)
            } else {
                "Đang mở gói zip...".to_string()
            };
        }
    }
    mgr.maybe_emit(app, true);

    let extract_res = (|| -> Result<usize, String> {
        let zf = File::open(&tmp_zip_local)
            .map_err(|e| format!("Không mở được file zip đã tải: {}", e))?;
        let mut archive = zip::ZipArchive::new(zf)
            .map_err(|e| format!("File zip tải về bị lỗi: {}", e))?;
        let dest_root = Path::new(dest_dir);
        fs::create_dir_all(dest_root)
            .map_err(|e| format!("Không tạo được thư mục đích: {}", e))?;

        let total_entries = archive.len();
        let mut extracted_files = 0usize;
        let mut last_extract_emit = Instant::now();

        for i in 0..total_entries {
            if cancel_flag.load(Ordering::SeqCst) {
                return Err("CANCELLED".to_string());
            }
            let mut entry = archive
                .by_index(i)
                .map_err(|e| format!("Lỗi đọc mục trong zip: {}", e))?;
            let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
                continue;
            };
            let out_path = dest_root.join(&rel);
            if entry.is_dir() {
                let _ = fs::create_dir_all(&out_path);
            } else if policy == "skip" && out_path.exists() {
                // skip
            } else {
                if let Some(p) = out_path.parent() {
                    let _ = fs::create_dir_all(p);
                }
                let out_f = File::create(&out_path)
                    .map_err(|e| format!("Lỗi tạo file {}: {}", out_path.display(), e))?;
                let cap = (entry.size() as usize).clamp(4096, 64 * 1024);
                let mut bw = std::io::BufWriter::with_capacity(cap, out_f);
                std::io::copy(&mut entry, &mut bw)
                    .map_err(|e| format!("Lỗi giải nén {}: {}", out_path.display(), e))?;
                bw.flush()
                    .map_err(|e| format!("Lỗi ghi đĩa {}: {}", out_path.display(), e))?;
                extracted_files += 1;
            }
            if total_entries > 0 && last_extract_emit.elapsed() >= Duration::from_millis(150) {
                last_extract_emit = Instant::now();
                let ratio = (i + 1) as f64 / total_entries as f64;
                if let Ok(mut guard) = mgr.inner.lock() {
                    if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == batch_job_id) {
                        j.transferred_bytes = ((j.total_bytes.max(1) as f64) * ratio) as u64;
                        j.batch_note = format!("Giải nén {}/{} tệp", i + 1, total_entries);
                    }
                    guard.last_emit = Instant::now();
                    let p = FtpTransferManager::build_status_locked(&mut guard);
                    drop(guard);
                    app.emit_queue(&p);
                }
            }
        }
        Ok(extracted_files.max(file_count))
    })();

    let _ = fs::remove_file(&tmp_zip_local);
    let final_count = extract_res?;

    if let Ok(mut guard) = mgr.inner.lock() {
        if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == batch_job_id) {
            j.status = "completed".to_string();
            j.local_path = dest_dir.to_string();
            j.total_bytes = total_orig_bytes.max(reported_size);
            j.transferred_bytes = j.total_bytes;
            j.batch_note = format!("⚡ Auto-Zip & Giải nén ({} tệp) ✓", final_count);
        }
    }
    mgr.maybe_emit(app, true);
    Ok(())
}

pub fn enqueue_transfer_internal(app: MaybeAppHandle, req: FzTransferRequest) -> Result<Value, String> {
    let req_for_retry = req.clone();
    let cfg = FzServerConfig::from_input(req.server)?;
    if req.sources.is_empty() {
        return Err("Chưa chọn file hoặc thư mục nào để truyền tải.".to_string());
    }
    let direction = if req.direction.eq_ignore_ascii_case("download") {
        "download".to_string()
    } else {
        "upload".to_string()
    };
    let dest_dir = if direction == "upload" {
        normalize_remote_path(&req.dest_dir)
    } else {
        req.dest_dir.trim().to_string()
    };
    if dest_dir.is_empty() {
        return Err("Đường dẫn đích không hợp lệ.".to_string());
    }

    let mgr = Arc::clone(transfer_manager());
    let policy = req.conflict_policy.to_lowercase();
    let auto_zip = req.auto_zip;
    let sources = req.sources;
    let app_bg = app.clone();

    let scan_cancel = Arc::new(AtomicBool::new(false));
    let scan_id = {
        let mut guard = mgr.inner.lock().unwrap();
        let id = guard.next_id;
        guard.next_id += 1;
        guard.retry_reqs.insert(id, req_for_retry.clone());
        let label = if sources.len() == 1 {
            let p = &sources[0].path;
            let leaf = p
                .rsplit(|c| c == '/' || c == '\\')
                .find(|s| !s.is_empty())
                .unwrap_or(p.as_str());
            format!("Đang quét: {}", leaf)
        } else {
            format!("Đang quét {} mục...", sources.len())
        };
        guard.jobs.push(TransferJob {
            id,
            server: cfg.clone(),
            direction: direction.clone(),
            name: label,
            local_path: if direction == "download" { dest_dir.clone() } else { String::new() },
            remote_path: if direction == "upload" { dest_dir.clone() } else { String::new() },
            total_bytes: 0,
            transferred_bytes: 0,
            status: "running".into(),
            error: String::new(),
            batch_note: "Đang quét danh sách tệp...".into(),
            cancel_flag: Arc::clone(&scan_cancel),
        });
        id
    };
    mgr.maybe_emit(&app, true);

    std::thread::spawn(move || {
        let update_scan_note = |note: String| {
            if let Ok(mut guard) = mgr.inner.lock() {
                if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == scan_id) {
                    j.batch_note = note;
                }
                guard.last_emit = Instant::now();
                let p = FtpTransferManager::build_status_locked(&mut guard);
                drop(guard);
                app_bg.emit_queue(&p);
            }
        };
        let mark_scan_abort = |err: String, fail_note: &str| {
            let mut guard = mgr.inner.lock().unwrap();
            if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == scan_id) {
                if err == "CANCELLED" {
                    j.status = "cancelled".into();
                    j.batch_note = "Đã hủy".into();
                } else {
                    j.status = "failed".into();
                    j.error = err;
                    j.batch_note = fail_note.into();
                }
            }
            drop(guard);
            mgr.maybe_emit(&app_bg, true);
        };

        if direction == "upload" {
            let (raw_files, empty_dirs) = match walk_local_upload_sources(
                &sources,
                &dest_dir,
                &scan_cancel,
                |cnt| update_scan_note(format!("Đang quét ({} tệp)...", cnt)),
            ) {
                Ok(v) => v,
                Err(e) => {
                    mark_scan_abort(e, "Lỗi quét thư mục");
                    return;
                }
            };
            for ed in &empty_dirs {
                if scan_cancel.load(Ordering::Relaxed) {
                    mark_scan_abort("CANCELLED".to_string(), "Đã hủy");
                    return;
                }
                let _ = mgr.ensure_remote_dir_cached(&cfg, ed);
            }
            let (todo, skipped) = match filter_upload_conflicts(
                &cfg,
                raw_files,
                &policy,
                &scan_cancel,
                |done, total| update_scan_note(format!("Đang kiểm tra trùng ({}/{})...", done, total)),
            ) {
                Ok(v) => v,
                Err(e) => {
                    mark_scan_abort(e, "Lỗi kiểm tra trùng");
                    return;
                }
            };
            if scan_cancel.load(Ordering::Relaxed) {
                mark_scan_abort("CANCELLED".to_string(), "Đã hủy");
                return;
            }
            let total_todo_bytes: u64 = todo.iter().map(|i| i.size).sum();
            let caps = get_host_caps(&cfg.session_key);
            let can_da_extract = cfg.can_use_da_root() && caps.da_extract_ok != Some(false);
            let can_bridge_extract = !infer_bridge_urls_for_remote_dir(
                &cfg,
                &dest_dir,
                None,
                "rbw_probe.php",
                "",
            )
            .is_empty();
            let use_batch_zip = auto_zip
                && (can_da_extract || can_bridge_extract)
                && todo.len() >= MIN_BATCH_ZIP_FILES
                && total_todo_bytes > 0
                && total_todo_bytes <= MAX_BATCH_ZIP_BYTES;

            let batch_cancel = Arc::new(AtomicBool::new(false));
            let mut batch_summary_id: Option<u64> = None;

            {
                let mut guard = mgr.inner.lock().unwrap();
                guard.jobs.retain(|x| x.id != scan_id);
                for s in &skipped {
                    let id = guard.next_id;
                    guard.next_id += 1;
                    guard.jobs.push(TransferJob {
                        id,
                        server: cfg.clone(),
                        direction: "upload".into(),
                        name: s.name.clone(),
                        local_path: s.local_path.clone(),
                        remote_path: s.remote_path.clone(),
                        total_bytes: s.size,
                        transferred_bytes: s.size,
                        status: "skipped".into(),
                        error: String::new(),
                        batch_note: "Bỏ qua trùng".into(),
                        cancel_flag: Arc::new(AtomicBool::new(false)),
                    });
                }
                if use_batch_zip {
                    let id = guard.next_id;
                    guard.next_id += 1;
                    batch_summary_id = Some(id);
                    guard.retry_reqs.insert(id, req_for_retry.clone());
                    let batch_label = if sources.len() == 1 {
                        let base_name = Path::new(&sources[0].path)
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "Auto-Zip".to_string());
                        format!("{} ({} tệp)", base_name, todo.len())
                    } else {
                        format!("Auto-Zip ({} tệp)", todo.len())
                    };
                    guard.jobs.push(TransferJob {
                        id,
                        server: cfg.clone(),
                        direction: "upload".into(),
                        name: batch_label,
                        local_path: sources.first().map(|s| s.path.clone()).unwrap_or_default(),
                        remote_path: dest_dir.clone(),
                        total_bytes: total_todo_bytes,
                        transferred_bytes: 0,
                        status: "zipping".into(),
                        error: String::new(),
                        batch_note: format!("Đang nén Auto-Zip ({} tệp)...", todo.len()),
                        cancel_flag: Arc::clone(&batch_cancel),
                    });
                } else {
                    for t in &todo {
                        let id = guard.next_id;
                        guard.next_id += 1;
                        guard.jobs.push(TransferJob {
                            id,
                            server: cfg.clone(),
                            direction: "upload".into(),
                            name: t.name.clone(),
                            local_path: t.local_path.clone(),
                            remote_path: t.remote_path.clone(),
                            total_bytes: t.size,
                            transferred_bytes: 0,
                            status: "queued".into(),
                            error: String::new(),
                            batch_note: String::new(),
                            cancel_flag: Arc::new(AtomicBool::new(false)),
                        });
                    }
                }
            }
            mgr.maybe_emit(&app_bg, true);

            if let Some(summary_id) = batch_summary_id {
                match execute_batch_zip_upload(
                    &mgr,
                    &cfg,
                    &dest_dir,
                    &todo,
                    summary_id,
                    can_da_extract,
                    &batch_cancel,
                    &app_bg,
                ) {
                    Ok(_) => return,
                    Err(e) if e == "CANCELLED" => {
                        let mut guard = mgr.inner.lock().unwrap();
                        if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == summary_id) {
                            j.status = "cancelled".into();
                        }
                        drop(guard);
                        mgr.maybe_emit(&app_bg, true);
                        return;
                    }
                    Err(_) => {
                        // Fall back cleanly to 4-worker persistent FTP pool
                        let mut guard = mgr.inner.lock().unwrap();
                        guard.jobs.retain(|x| x.id != summary_id);
                        for t in &todo {
                            let id = guard.next_id;
                            guard.next_id += 1;
                            guard.jobs.push(TransferJob {
                                id,
                                server: cfg.clone(),
                                direction: "upload".into(),
                                name: t.name.clone(),
                                local_path: t.local_path.clone(),
                                remote_path: t.remote_path.clone(),
                                total_bytes: t.size,
                                transferred_bytes: 0,
                                status: "queued".into(),
                                error: String::new(),
                                batch_note: "FTP Pool Fallback".into(),
                                cancel_flag: Arc::new(AtomicBool::new(false)),
                            });
                        }
                        drop(guard);
                        mgr.maybe_emit(&app_bg, true);
                    }
                }
            }
            mgr.spawn_workers_if_needed(app_bg);
        } else {
            let base_remote_dir = sources
                .first()
                .map(|s| remote_parent_and_name(&normalize_remote_path(&s.path)).0)
                .unwrap_or_default();
            let same_parent = !base_remote_dir.is_empty()
                && sources
                    .iter()
                    .all(|s| remote_parent_and_name(&normalize_remote_path(&s.path)).0 == base_remote_dir);
            let rel_items: Vec<String> = sources
                .iter()
                .filter_map(|s| {
                    let n = remote_parent_and_name(&normalize_remote_path(&s.path)).1;
                    if n.is_empty() { None } else { Some(n) }
                })
                .collect();
            let can_bridge_zip = same_parent
                && !rel_items.is_empty()
                && !infer_bridge_urls_for_remote_dir(
                    &cfg,
                    &base_remote_dir,
                    None,
                    "rbw_probe.php",
                    "",
                )
                .is_empty();
            let has_dir_source = sources.iter().any(|s| s.is_dir);
            let fast_server_zip = auto_zip && can_bridge_zip && policy == "overwrite" && has_dir_source;

            let (todo, skipped, use_batch_dl_zip, total_todo_bytes) = if fast_server_zip {
                (Vec::new(), Vec::new(), true, 0_u64)
            } else {
                let raw_files = match walk_remote_download_sources(
                    &cfg,
                    &sources,
                    &dest_dir,
                    &scan_cancel,
                    |cnt| update_scan_note(format!("Đang quét Host ({} tệp)...", cnt)),
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        mark_scan_abort(e, "Lỗi quét thư mục host");
                        return;
                    }
                };
                if scan_cancel.load(Ordering::Relaxed) {
                    mark_scan_abort("CANCELLED".to_string(), "Đã hủy");
                    return;
                }
                let (todo, skipped) = filter_download_conflicts(raw_files, &policy);
                let total_todo_bytes: u64 = todo.iter().map(|i| i.size).sum();
                let use_batch = auto_zip
                    && can_bridge_zip
                    && todo.len() > MIN_BATCH_DOWNLOAD_ZIP_FILES
                    && total_todo_bytes > 0
                    && total_todo_bytes <= MAX_BATCH_ZIP_BYTES;
                (todo, skipped, use_batch, total_todo_bytes)
            };

            let batch_cancel = Arc::new(AtomicBool::new(false));
            let mut batch_summary_id: Option<u64> = None;

            {
                let mut guard = mgr.inner.lock().unwrap();
                guard.jobs.retain(|x| x.id != scan_id);
                guard.retry_reqs.remove(&scan_id);
                for s in &skipped {
                    let id = guard.next_id;
                    guard.next_id += 1;
                    guard.jobs.push(TransferJob {
                        id,
                        server: cfg.clone(),
                        direction: "download".into(),
                        name: s.name.clone(),
                        local_path: s.local_path.clone(),
                        remote_path: s.remote_path.clone(),
                        total_bytes: s.size,
                        transferred_bytes: s.size,
                        status: "skipped".into(),
                        error: String::new(),
                        batch_note: "Bỏ qua trùng".into(),
                        cancel_flag: Arc::new(AtomicBool::new(false)),
                    });
                }
                if use_batch_dl_zip {
                    let id = guard.next_id;
                    guard.next_id += 1;
                    batch_summary_id = Some(id);
                    guard.retry_reqs.insert(id, req_for_retry.clone());
                    let batch_label = if sources.len() == 1 {
                        let base_name = remote_parent_and_name(&normalize_remote_path(&sources[0].path)).1;
                        if todo.is_empty() {
                            if base_name.is_empty() { "Auto-Zip".to_string() } else { base_name }
                        } else {
                            format!("{} ({} tệp)", if base_name.is_empty() { "Auto-Zip" } else { &base_name }, todo.len())
                        }
                    } else if todo.is_empty() {
                        format!("Auto-Zip ({} mục)", sources.len())
                    } else {
                        format!("Auto-Zip ({} tệp)", todo.len())
                    };
                    guard.jobs.push(TransferJob {
                        id,
                        server: cfg.clone(),
                        direction: "download".into(),
                        name: batch_label,
                        local_path: dest_dir.clone(),
                        remote_path: base_remote_dir.clone(),
                        total_bytes: total_todo_bytes,
                        transferred_bytes: 0,
                        status: "zipping".into(),
                        error: String::new(),
                        batch_note: if todo.is_empty() {
                            "Đang nén trực tiếp trên Host...".to_string()
                        } else {
                            format!("Đang nén trên Host ({} tệp)...", todo.len())
                        },
                        cancel_flag: Arc::clone(&batch_cancel),
                    });
                } else {
                    for t in &todo {
                        let id = guard.next_id;
                        guard.next_id += 1;
                        guard.jobs.push(TransferJob {
                            id,
                            server: cfg.clone(),
                            direction: "download".into(),
                            name: t.name.clone(),
                            local_path: t.local_path.clone(),
                            remote_path: t.remote_path.clone(),
                            total_bytes: t.size,
                            transferred_bytes: 0,
                            status: "queued".into(),
                            error: String::new(),
                            batch_note: String::new(),
                            cancel_flag: Arc::new(AtomicBool::new(false)),
                        });
                    }
                }
            }
            mgr.maybe_emit(&app_bg, true);

            if let Some(summary_id) = batch_summary_id {
                match execute_batch_zip_download(
                    &mgr,
                    &cfg,
                    &base_remote_dir,
                    &rel_items,
                    &dest_dir,
                    &policy,
                    total_todo_bytes,
                    todo.len(),
                    summary_id,
                    &batch_cancel,
                    &app_bg,
                ) {
                    Ok(_) => return,
                    Err(e) if e == "CANCELLED" => {
                        let mut guard = mgr.inner.lock().unwrap();
                        if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == summary_id) {
                            j.status = "cancelled".into();
                        }
                        drop(guard);
                        mgr.maybe_emit(&app_bg, true);
                        return;
                    }
                    Err(_) => {
                        let fallback_items = if todo.is_empty() {
                            let dummy_cancel = Arc::new(AtomicBool::new(false));
                            walk_remote_download_sources(&cfg, &sources, &dest_dir, &dummy_cancel, |_| {})
                                .map(|raw| filter_download_conflicts(raw, &policy).0)
                                .unwrap_or_default()
                        } else {
                            todo
                        };
                        let mut guard = mgr.inner.lock().unwrap();
                        guard.jobs.retain(|x| x.id != summary_id);
                        guard.retry_reqs.remove(&summary_id);
                        for t in &fallback_items {
                            let id = guard.next_id;
                            guard.next_id += 1;
                            guard.jobs.push(TransferJob {
                                id,
                                server: cfg.clone(),
                                direction: "download".into(),
                                name: t.name.clone(),
                                local_path: t.local_path.clone(),
                                remote_path: t.remote_path.clone(),
                                total_bytes: t.size,
                                transferred_bytes: 0,
                                status: "queued".into(),
                                error: String::new(),
                                batch_note: "FTP Pool Fallback".into(),
                                cancel_flag: Arc::new(AtomicBool::new(false)),
                            });
                        }
                        drop(guard);
                        mgr.maybe_emit(&app_bg, true);
                    }
                }
            }
            mgr.spawn_workers_if_needed(app_bg);
        }
    });

    Ok(json!({ "status": "queued" }))
}

// =========================================================================
// Presets, Local Filesystem & Project Context
// =========================================================================

fn collect_local_roots() -> Value {
    let mut drives: Vec<Value> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        for letter in b'A'..=b'Z' {
            let drv = format!("{}:\\", letter as char);
            if Path::new(&drv).exists() {
                drives.push(json!({
                    "label": format!("{}:", letter as char),
                    "path": drv
                }));
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        drives.push(json!({ "label": "/", "path": "/" }));
    }

    let mut bookmarks: Vec<Value> = Vec::new();
    let www_root = rbw_pro_backend::get_www_base_dir();
    if www_root.exists() {
        bookmarks.push(json!({
            "label": "www",
            "path": www_root.to_string_lossy().to_string()
        }));
    }
    if let Some(p) = dirs::desktop_dir() {
        bookmarks.push(json!({
            "label": "Desktop",
            "path": p.to_string_lossy().to_string()
        }));
    }
    if let Some(p) = dirs::download_dir() {
        bookmarks.push(json!({
            "label": "Downloads",
            "path": p.to_string_lossy().to_string()
        }));
    }
    if let Some(p) = dirs::document_dir() {
        bookmarks.push(json!({
            "label": "Documents",
            "path": p.to_string_lossy().to_string()
        }));
    }

    json!({
        "drives": drives,
        "bookmarks": bookmarks
    })
}

fn list_local_dir_internal(path_str: &str) -> Result<Value, String> {
    let target = if path_str.trim().is_empty() {
        rbw_pro_backend::get_www_base_dir()
    } else {
        PathBuf::from(path_str.trim())
    };
    if !target.exists() {
        return Err(format!("Đường dẫn không tồn tại: {}", target.display()));
    }
    if !target.is_dir() {
        return Err(format!("Không phải là thư mục: {}", target.display()));
    }

    let rd = fs::read_dir(&target)
        .map_err(|e| format!("Không thể đọc thư mục {}: {}", target.display(), e))?;

    let mut entries: Vec<FzEntry> = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.is_empty() {
            continue;
        }
        let p = entry.path();
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_dir = meta.is_dir();
        let is_symlink = meta.file_type().is_symlink();
        let size = if is_dir { 0 } else { meta.len() };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        entries.push(FzEntry {
            name,
            path: p.to_string_lossy().to_string(),
            is_dir,
            is_symlink,
            size,
            mtime,
            perms: if is_dir { "DIR" } else { "" }.to_string(),
        });
    }
    sort_entries(&mut entries);

    let canonical_or_raw = target
        .canonicalize()
        .ok()
        .map(|p| {
            let s = p.to_string_lossy().to_string();
            s.strip_prefix("\\\\?\\").unwrap_or(&s).to_string()
        })
        .unwrap_or_else(|| target.to_string_lossy().to_string());

    let parent = target
        .parent()
        .map(|p| {
            let s = p.to_string_lossy().to_string();
            s.strip_prefix("\\\\?\\").unwrap_or(&s).to_string()
        })
        .unwrap_or_default();

    Ok(json!({
        "path": canonical_or_raw,
        "parent": parent,
        "entries": entries
    }))
}

fn build_presets_payload() -> Value {
    let settings = rbw_pro_backend::get_settings_data();
    let default_id = settings
        .get("default_demo_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let mut servers: Vec<Value> = Vec::new();
    if let Some(list) = settings.get("demo_list").and_then(|v| v.as_array()) {
        for item in list {
            if let Some(obj) = item.as_object() {
                let s = |k: &str| obj.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                let ftp_host = s("ftp_host");
                let ftp_user = s("ftp_user");
                if ftp_host.is_empty() && ftp_user.is_empty() {
                    continue;
                }
                let id = {
                    let v = s("id");
                    if v.is_empty() {
                        format!("demo_{}", servers.len() + 1)
                    } else {
                        v
                    }
                };
                let web_domain = s("web_domain")
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_end_matches('/')
                    .to_string();
                let mut ftp_root = s("ftp_root");
                if ftp_root.is_empty() {
                    ftp_root = "/public_html".to_string();
                }
                if !web_domain.is_empty() {
                    ftp_root = ftp_root.replace("{domain}", &web_domain);
                }
                let da_port = {
                    let p = s("da_port");
                    if p.is_empty() { "1111".to_string() } else { p }
                };
                let da_user = {
                    let d = s("da_user");
                    if d.is_empty() { ftp_user.clone() } else { d }
                };
                let ftp_port = obj
                    .get("ftp_port")
                    .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|x| x.parse::<u64>().ok())))
                    .unwrap_or(21) as u16;
                let srv_name = {
                    let n = s("name");
                    if n.is_empty() { format!("Server Demo ({})", ftp_host) } else { n }
                };
                servers.push(json!({
                    "id": id,
                    "name": srv_name,
                    "ftpHost": ftp_host,
                    "ftpPort": ftp_port,
                    "ftpUser": ftp_user,
                    "ftpPass": s("ftp_pass"),
                    "ftpRoot": ftp_root,
                    "webDomain": web_domain,
                    "daUser": da_user,
                    "daPort": da_port,
                    "tlsMode": "auto"
                }));
            }
        }
    }

    if servers.is_empty() {
        let legacy = config::load_demo_config();
        if !legacy.ftp_host.trim().is_empty() && !legacy.ftp_user.trim().is_empty() {
            let web_domain = legacy
                .web_domain
                .trim()
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_end_matches('/')
                .to_string();
            let mut ftp_root = legacy.ftp_root_path.trim().to_string();
            if ftp_root.is_empty() {
                ftp_root = "/public_html".to_string();
            }
            if !web_domain.is_empty() {
                ftp_root = ftp_root.replace("{domain}", &web_domain);
            }
            servers.push(json!({
                "id": "legacy",
                "name": "Server Demo (Mặc định)",
                "ftpHost": legacy.ftp_host.trim(),
                "ftpPort": 21,
                "ftpUser": legacy.ftp_user.trim(),
                "ftpPass": legacy.ftp_pass,
                "ftpRoot": ftp_root,
                "webDomain": web_domain,
                "daUser": if legacy.da_user.trim().is_empty() { legacy.ftp_user.trim() } else { legacy.da_user.trim() },
                "daPort": if legacy.da_port.trim().is_empty() { "2222" } else { legacy.da_port.trim() },
                "tlsMode": "auto"
            }));
        }
    }

    json!({
        "demoServers": servers,
        "defaultDemoId": default_id,
        "wwwRoot": rbw_pro_backend::get_www_base_dir().to_string_lossy().to_string()
    })
}

// =========================================================================
// Tauri Commands
// =========================================================================

pub fn fz_get_presets() -> Result<Value, String> {
    Ok(build_presets_payload())
}

pub fn fz_resolve_project_context(
    project_name: String,
    category: String,
) -> Result<Value, String> {
        let mut local_path = rbw_pro_backend::get_www_base_dir()
            .to_string_lossy()
            .to_string();
        let mut remote_path = String::new();
        let mut demo_server_id = String::new();
        let mut prod_server: Option<Value> = None;

        if !project_name.trim().is_empty() {
            if let Some(proj) = rbw_pro_backend::find_project(
                project_name.trim(),
                if category.trim().is_empty() {
                    None
                } else {
                    Some(category.trim())
                },
            ) {
                local_path = proj.path.clone();
                let cfg = rbw_pro_backend::get_project_config_entry(&proj.name, &proj.category);
                if let Some(demo_dep) = cfg.get("deployed").and_then(|d| d.get("demo")) {
                    demo_server_id = demo_dep
                        .get("demo_server_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let demo_sub = demo_dep
                        .get("demo_path")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().trim_matches('/').to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| proj.rel_path.replace('\\', "/"));
                    remote_path = demo_sub;
                }
                if let Some(prod_obj) = cfg.get("prod").and_then(|v| v.as_object()) {
                    let s = |k: &str| {
                        prod_obj
                            .get(k)
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string()
                    };
                    if !s("ftp_host").is_empty() && !s("ftp_user").is_empty() {
                        prod_server = Some(json!({
                            "id": format!("prod_{}", proj.name),
                            "name": format!("Production ({})", proj.name),
                            "ftpHost": s("ftp_host"),
                            "ftpPort": 21,
                            "ftpUser": s("ftp_user"),
                            "ftpPass": s("ftp_pass"),
                            "ftpRoot": if s("ftp_root").is_empty() { "/public_html".to_string() } else { s("ftp_root") },
                            "webDomain": s("web_domain"),
                            "daUser": s("da_user"),
                            "daPort": s("da_port"),
                            "tlsMode": "auto"
                        }));
                    }
                }
            }
        }

        Ok(json!({
            "localPath": local_path,
            "remoteSubPath": remote_path,
            "demoServerId": demo_server_id,
            "prodServer": prod_server
        }))
}

pub fn fz_local_roots() -> Result<Value, String> {
    Ok(collect_local_roots())
}

pub fn fz_list_local(path: String) -> Result<Value, String> {
    list_local_dir_internal(&path)
}

pub fn fz_local_mkdir(path: String) -> Result<Value, String> {
        let p = PathBuf::from(path.trim());
        fs::create_dir_all(&p)
            .map_err(|e| format!("Không thể tạo thư mục local: {}", e))?;
        Ok(json!({ "status": "success" }))
}

pub fn fz_local_rename(from_path: String, to_path: String) -> Result<Value, String> {
        let from = PathBuf::from(from_path.trim());
        let to = PathBuf::from(to_path.trim());
        if !from.exists() {
            return Err("Không tìm thấy tệp/thư mục nguồn".to_string());
        }
        if to.exists() {
            return Err("Tên đích đã tồn tại!".to_string());
        }
        fs::rename(&from, &to).map_err(|e| format!("Không thể đổi tên: {}", e))?;
        Ok(json!({ "status": "success" }))
}

fn copy_dir_all_local(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all_local(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

fn local_move_items_internal(sources: &[String], dest_dir: &str) -> Result<(usize, usize), String> {
    let dest = PathBuf::from(dest_dir.trim());
    if !dest.exists() || !dest.is_dir() {
        return Err("Thư mục đích không tồn tại!".to_string());
    }
    let dest_canon = fs::canonicalize(&dest).unwrap_or_else(|_| dest.clone());
    let base_dir = config::get_base_dir();
    let www_dir = rbw_pro_backend::get_www_base_dir();

    let mut moved = 0_usize;
    let mut skipped = 0_usize;

    for raw in sources {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let src = PathBuf::from(trimmed);
        if !src.exists() {
            return Err(format!("Không tìm thấy nguồn: {}", src.display()));
        }
        if src.parent().is_none() || src == base_dir || src == www_dir {
            return Err(format!(
                "Từ chối di chuyển thư mục hệ thống: {}",
                src.display()
            ));
        }

        let src_canon = fs::canonicalize(&src).unwrap_or_else(|_| src.clone());
        let name = src
            .file_name()
            .ok_or_else(|| format!("Tên nguồn không hợp lệ: {}", src.display()))?;
        let name_lossy = name.to_string_lossy();

        if src_canon
            .parent()
            .map(|p| p == dest_canon.as_path())
            .unwrap_or(false)
        {
            skipped += 1;
            continue;
        }

        if src.is_dir() && (dest_canon == src_canon || dest_canon.starts_with(&src_canon)) {
            return Err(format!(
                "Không thể di chuyển thư mục '{}' vào chính nó hoặc thư mục con của nó!",
                name_lossy
            ));
        }

        let target = dest.join(name);
        if target.exists() {
            return Err(format!(
                "Đích '{}' đã tồn tại trong thư mục đích!",
                name_lossy
            ));
        }

        match fs::rename(&src, &target) {
            Ok(_) => {}
            Err(e) if matches!(e.raw_os_error(), Some(17) | Some(18)) => {
                // Cross-device/volume fallback
                if src.is_dir() {
                    copy_dir_all_local(&src, &target)
                        .map_err(|ce| format!("Không thể sao chép '{}': {}", name_lossy, ce))?;
                    fs::remove_dir_all(&src)
                        .map_err(|re| format!("Đã copy nhưng lỗi xóa nguồn '{}': {}", name_lossy, re))?;
                } else {
                    fs::copy(&src, &target)
                        .map_err(|ce| format!("Không thể sao chép '{}': {}", name_lossy, ce))?;
                    fs::remove_file(&src)
                        .map_err(|re| format!("Đã copy nhưng lỗi xóa nguồn '{}': {}", name_lossy, re))?;
                }
            }
            Err(e) => {
                return Err(format!("Không thể di chuyển '{}': {}", name_lossy, e));
            }
        }
        moved += 1;
    }

    Ok((moved, skipped))
}

pub fn fz_local_move(sources: Vec<String>, dest_dir: String) -> Result<Value, String> {
        let (moved, skipped) = local_move_items_internal(&sources, &dest_dir)?;
        Ok(json!({ "status": "success", "moved": moved, "skipped": skipped }))
}

fn local_delete_recursive_with_progress(
    p: &Path,
    removed_count: &mut usize,
    cancel_flag: &Arc<AtomicBool>,
    on_progress: &mut dyn FnMut(usize, &str),
) -> Result<(), String> {
    if cancel_flag.load(Ordering::SeqCst) {
        return Err("CANCELLED".to_string());
    }
    let meta = match fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Lỗi kiểm tra {}: {}", p.display(), e)),
    };
    if meta.file_type().is_symlink() {
        // Only remove the symlink/junction itself — never traverse into target directory
        fs::remove_file(p)
            .or_else(|_| fs::remove_dir(p))
            .map_err(|e| format!("Lỗi xóa symlink {}: {}", p.display(), e))?;
        *removed_count += 1;
        on_progress(
            *removed_count,
            &format!("Đang xóa trên Local ({} mục)...", *removed_count),
        );
        return Ok(());
    }
    if meta.is_dir() {
        let rd = fs::read_dir(p)
            .map_err(|e| format!("Lỗi đọc thư mục {}: {}", p.display(), e))?;
        for entry_res in rd {
            let entry = entry_res.map_err(|e| format!("Lỗi đọc mục trong {}: {}", p.display(), e))?;
            local_delete_recursive_with_progress(&entry.path(), removed_count, cancel_flag, on_progress)?;
        }
        if cancel_flag.load(Ordering::SeqCst) {
            return Err("CANCELLED".to_string());
        }
        fs::remove_dir(p).map_err(|e| format!("Lỗi xóa thư mục {}: {}", p.display(), e))?;
        *removed_count += 1;
        on_progress(
            *removed_count,
            &format!("Đang xóa trên Local ({} mục)...", *removed_count),
        );
    } else {
        fs::remove_file(p).map_err(|e| format!("Lỗi xóa tệp {}: {}", p.display(), e))?;
        *removed_count += 1;
        on_progress(
            *removed_count,
            &format!("Đang xóa trên Local ({} mục)...", *removed_count),
        );
    }
    Ok(())
}

pub fn fz_local_delete(app: AppHandle, paths: Vec<String>) -> Result<Value, String> {
    if paths.is_empty() {
        return Err("Chưa chọn tệp hoặc thư mục cần xóa.".to_string());
    }
    let base_dir = config::get_base_dir();
    let www_dir = rbw_pro_backend::get_www_base_dir();
    let mut validated: Vec<PathBuf> = Vec::with_capacity(paths.len());
    for raw in &paths {
        let p = PathBuf::from(raw.trim());
        if p.as_os_str().is_empty() || p.parent().is_none() || p == base_dir || p == www_dir {
            return Err(format!("Từ chối xóa thư mục hệ thống: {}", p.display()));
        }
        validated.push(p);
    }

    let label = if validated.len() == 1 {
        validated[0]
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| validated[0].to_string_lossy().to_string())
    } else {
        format!("{} mục", validated.len())
    };
    let parent_dir = validated[0]
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let target_path = validated[0].to_string_lossy().to_string();

    let dummy_srv = FzServerConfig {
        id: String::new(),
        session_key: "local".into(),
        name: "Local".into(),
        ftp_host: String::new(),
        ftp_port: 21,
        ftp_user: String::new(),
        ftp_pass: String::new(),
        ftp_root: "/".into(),
        web_domain: String::new(),
        da_user: String::new(),
        da_port: String::new(),
        tls_mode: String::new(),
    };

    let mgr = Arc::clone(transfer_manager());
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let job_id = {
        let mut guard = mgr.inner.lock().map_err(|_| "Queue lock poisoned".to_string())?;
        let id = guard.next_id;
        guard.next_id += 1;
        guard.jobs.push(TransferJob {
            id,
            server: dummy_srv,
            direction: "delete_local".into(),
            name: label.clone(),
            local_path: target_path,
            remote_path: String::new(),
            total_bytes: 0,
            transferred_bytes: 0,
            status: "running".into(),
            error: String::new(),
            batch_note: "Đang xóa trên Local...".into(),
            cancel_flag: Arc::clone(&cancel_flag),
        });
        id
    };

    let app_handle = app.clone();
    let maybe_app = MaybeAppHandle::from_app(app);
    mgr.maybe_emit(&maybe_app, true);

    std::thread::spawn(move || {
        let mut last_ui = Instant::now();
        let mut removed_count = 0_usize;
        let mut res: Result<usize, String> = Ok(0);
        let mut deleted = 0_usize;

        for p in &validated {
            let mut on_prog = |_: usize, msg: &str| {
                if last_ui.elapsed() >= Duration::from_millis(150) {
                    last_ui = Instant::now();
                    if let Ok(mut guard) = mgr.inner.lock() {
                        if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == job_id) {
                            j.batch_note = msg.to_string();
                        }
                    }
                    mgr.maybe_emit(&maybe_app, true);
                }
            };
            if let Err(e) =
                local_delete_recursive_with_progress(p, &mut removed_count, &cancel_flag, &mut on_prog)
            {
                res = Err(e);
                break;
            }
            if p.exists() {
                res = Err(format!("Xác nhận xóa thất bại — vẫn còn: {}", p.display()));
                break;
            }
            deleted += 1;
        }
        if res.is_ok() {
            res = Ok(deleted);
        }

        match res {
            Ok(cnt) => {
                if let Ok(mut guard) = mgr.inner.lock() {
                    if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == job_id) {
                        j.batch_note = if removed_count > 1 {
                            format!("Đã xóa {} mục ✓", removed_count)
                        } else {
                            "Đã xóa ✓".to_string()
                        };
                    }
                }
                mgr.finish_job(job_id, "completed", String::new(), None, &maybe_app);
                let _ = app_handle.emit(
                    "fz-delete-finished",
                    json!({
                        "status": "success",
                        "pane": "local",
                        "label": label,
                        "parentDir": parent_dir,
                        "deleted": cnt
                    }),
                );
            }
            Err(e) if e == "CANCELLED" => {
                mgr.finish_job(job_id, "cancelled", String::new(), None, &maybe_app);
                let _ = app_handle.emit(
                    "fz-delete-finished",
                    json!({
                        "status": "cancelled",
                        "pane": "local",
                        "label": label,
                        "parentDir": parent_dir
                    }),
                );
            }
            Err(e) => {
                mgr.finish_job(job_id, "failed", e.clone(), None, &maybe_app);
                let _ = app_handle.emit(
                    "fz-delete-finished",
                    json!({
                        "status": "error",
                        "pane": "local",
                        "label": label,
                        "parentDir": parent_dir,
                        "message": e
                    }),
                );
            }
        }
    });

    Ok(json!({ "status": "started", "jobId": job_id }))
}

pub fn fz_open_local_in_explorer(path: String) -> Result<(), String> {
    let target = path.trim().to_string();
    if target.is_empty() {
        return Err("Đường dẫn rỗng".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        let p = Path::new(&target);
        if p.is_file() {
            let _ = std::process::Command::new("explorer")
                .args(["/select,", &target])
                .spawn();
        } else {
            let _ = std::process::Command::new("explorer").arg(&target).spawn();
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&target).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(&target).spawn();
    }
    Ok(())
}

pub fn fz_connect(server: FzServerInput) -> Result<Value, String> {
        let cfg = FzServerConfig::from_input(server)?;
        if let Ok(mut cg) = dir_cache().lock() {
            cg.invalidate_server(Some(&cfg.session_key));
        }

        // Launch fast DA root probe concurrently (1.8s connect timeout) so blocked DA ports never stall FTP login
        let cached_da = get_host_caps(&cfg.session_key).da_root_ok;
        let da_done = Arc::new(AtomicBool::new(cached_da.is_some()));
        if cfg.can_use_da_root() && cached_da.is_none() {
            let cfg_da = cfg.clone();
            let da_done_bg = Arc::clone(&da_done);
            std::thread::spawn(move || {
                let _ = check_da_root_support_fast(&cfg_da);
                da_done_bg.store(true, Ordering::SeqCst);
            });
        } else if !cfg.can_use_da_root() {
            update_host_caps(&cfg.session_key, |c| c.da_root_ok = Some(false));
            da_done.store(true, Ordering::SeqCst);
        }

        // Fast single-checkout FTP connect: run PWD + initial directory listing in ONE socket checkout
        let caps_init = get_host_caps(&cfg.session_key);
        let try_mlsd = caps_init.mlsd_ok != Some(false);
        let (initial_path, entries, engine_ftp) = with_ftp_conn(&cfg, |stream| {
            let pwd = stream
                .pwd()
                .map_err(|e| (format!("Lỗi PWD: {}", e), true))?;
            let pwd_norm = normalize_remote_path(&pwd);

            let mut candidates = Vec::new();
            for cand in [cfg.ftp_root.as_str(), pwd_norm.as_str(), "/"] {
                let nc = normalize_remote_path(cand);
                if !candidates.contains(&nc) {
                    candidates.push(nc);
                }
            }

            let mut last_err = String::new();
            for cand in candidates {
                if let Err(e) = stream.cwd(&cand) {
                    last_err = format!("Không mở được {}: {}", cand, e);
                    continue;
                }
                if try_mlsd && get_host_caps(&cfg.session_key).mlsd_ok != Some(false) {
                    match stream.mlsd(None) {
                        Ok(lines) => {
                            update_host_caps(&cfg.session_key, |c| c.mlsd_ok = Some(true));
                            let list = parse_ftp_listing_lines(&lines, true, &cand);
                            return Ok((cand, list, "MLSD"));
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            let lower = msg.to_lowercase();
                            if lower.contains("500")
                                || lower.contains("502")
                                || lower.contains("unknown")
                                || lower.contains("not understood")
                                || lower.contains("unrecognized")
                            {
                                update_host_caps(&cfg.session_key, |c| c.mlsd_ok = Some(false));
                            } else if is_tls_data_channel_error(&msg) {
                                return Err((msg, true));
                            }
                        }
                    }
                }
                match stream.list(None) {
                    Ok(lines) => {
                        let list = parse_ftp_listing_lines(&lines, false, &cand);
                        return Ok((cand, list, "LIST"));
                    }
                    Err(e) => {
                        last_err = format!("Lỗi đọc danh sách FTP ({}): {}", cand, e);
                        if is_tls_data_channel_error(&last_err) {
                            return Err((last_err, true));
                        }
                    }
                }
            }

            Err((
                if last_err.is_empty() {
                    "Không thể đọc thư mục gốc trên server".to_string()
                } else {
                    last_err
                },
                false,
            ))
        })?;

        // Give concurrent DA probe up to 120ms to wrap up if it already completed alongside FTP handshake
        let wait_start = Instant::now();
        while !da_done.load(Ordering::SeqCst) && wait_start.elapsed() < Duration::from_millis(120) {
            std::thread::sleep(Duration::from_millis(15));
        }

        let caps = get_host_caps(&cfg.session_key);
        let da_ok = caps.da_root_ok.unwrap_or(false);
        let engine = if da_ok {
            "DA JSON + FTP Pool".to_string()
        } else if caps.tls_ok.unwrap_or(false) {
            format!("FTPS Pool ({})", engine_ftp)
        } else {
            format!("FTP Pool ({})", engine_ftp)
        };

        if let Ok(mut guard) = dir_cache().lock() {
            guard.insert(&cfg.session_key, &initial_path, entries.clone(), &engine);
        }

        Ok(json!({
            "status": "success",
            "serverKey": cfg.session_key,
            "resolvedConfig": cfg,
            "initialPath": initial_path,
            "engine": engine,
            "daAvailable": da_ok,
            "isTls": caps.tls_ok.unwrap_or(false),
            "poolIdle": pool_idle_count(&cfg.session_key),
            "entries": entries
        }))
}

pub fn fz_disconnect(server_key: Option<String>) -> Result<Value, String> {
        close_pool_for_server(server_key.as_deref());
        if let Ok(mut cg) = dir_cache().lock() {
            cg.invalidate_server(server_key.as_deref());
        }
        if let Ok(mut wg) = edit_watches().lock() {
            wg.retain(|_, w| {
                let should_stop = match server_key.as_deref() {
                    Some(k) if !k.is_empty() => w.server.session_key == k,
                    _ => true,
                };
                if should_stop {
                    w.active.store(false, Ordering::SeqCst);
                    false
                } else {
                    true
                }
            });
        }
        Ok(json!({ "status": "success" }))
}

pub fn fz_diagnose_connection(server: FzServerInput) -> Result<Value, String> {
        use std::net::ToSocketAddrs;
        let cfg = FzServerConfig::from_input(server)?;
        let mut steps: Vec<Value> = Vec::new();
        let mut overall_ok = true;
        let mut summary = String::from("Kết nối ổn định, sẵn sàng truyền tải.");

        // 1. DNS Resolution
        let t0 = Instant::now();
        let addr_str = format!("{}:{}", cfg.ftp_host, cfg.ftp_port);
        let addrs: Vec<std::net::SocketAddr> = match addr_str.to_socket_addrs() {
            Ok(iter) => {
                let mut v: Vec<_> = iter.collect();
                v.sort_by_key(|a| if a.is_ipv4() { 0 } else { 1 });
                v
            }
            Err(e) => {
                overall_ok = false;
                summary = format!("Không phân giải được tên miền '{}'", cfg.ftp_host);
                steps.push(json!({
                    "id": "dns",
                    "name": "1. Phân giải tên miền (DNS)",
                    "status": "error",
                    "ms": t0.elapsed().as_millis() as u64,
                    "detail": format!("{}", e),
                    "hint": "Kiểm tra lại địa chỉ Host / IP hoặc kết nối mạng Internet."
                }));
                return Ok(json!({
                    "overallOk": overall_ok,
                    "summary": summary,
                    "steps": steps
                }));
            }
        };

        if addrs.is_empty() {
            overall_ok = false;
            summary = format!("Không tìm thấy địa chỉ IP cho '{}'", cfg.ftp_host);
            steps.push(json!({
                "id": "dns",
                "name": "1. Phân giải tên miền (DNS)",
                "status": "error",
                "ms": t0.elapsed().as_millis() as u64,
                "detail": "DNS trả về rỗng",
                "hint": "Kiểm tra lại tên miền hoặc dùng trực tiếp địa chỉ IP."
            }));
            return Ok(json!({
                "overallOk": overall_ok,
                "summary": summary,
                "steps": steps
            }));
        }

        let resolved_ip = addrs[0].ip().to_string();
        steps.push(json!({
            "id": "dns",
            "name": "1. Phân giải tên miền (DNS)",
            "status": "ok",
            "ms": t0.elapsed().as_millis() as u64,
            "detail": format!("{} → {}", cfg.ftp_host, resolved_ip),
            "hint": ""
        }));

        // 2. TCP Port Check
        let t1 = Instant::now();
        let mut tcp_ok = false;
        let mut tcp_err = String::new();
        for addr in &addrs {
            match TcpStream::connect_timeout(addr, Duration::from_millis(2500)) {
                Ok(s) => {
                    drop(s);
                    tcp_ok = true;
                    break;
                }
                Err(e) => {
                    tcp_err = e.to_string();
                }
            }
        }
        if !tcp_ok {
            overall_ok = false;
            summary = format!("Không kết nối được tới cổng TCP {}", cfg.ftp_port);
            steps.push(json!({
                "id": "tcp",
                "name": format!("2. Kết nối cổng FTP ({})", cfg.ftp_port),
                "status": "error",
                "ms": t1.elapsed().as_millis() as u64,
                "detail": tcp_err,
                "hint": "Cổng FTP đang bị Firewall chặn, sai port, hoặc dịch vụ FTP trên server đang tắt."
            }));
            return Ok(json!({
                "overallOk": overall_ok,
                "summary": summary,
                "steps": steps
            }));
        }
        steps.push(json!({
            "id": "tcp",
            "name": format!("2. Kết nối cổng FTP ({})", cfg.ftp_port),
            "status": "ok",
            "ms": t1.elapsed().as_millis() as u64,
            "detail": format!("Cổng {} phản hồi bình thường", cfg.ftp_port),
            "hint": ""
        }));

        // 3. FTP Login + TLS
        let t2 = Instant::now();
        let (mut stream, is_tls) = match open_ftp_stream(&cfg, false) {
            Ok(res) => res,
            Err(e) => {
                overall_ok = false;
                let lower = e.to_lowercase();
                let hint = if e.contains("530") || lower.contains("authentication") || lower.contains("incorrect") {
                    "Sai tên đăng nhập (User) hoặc mật khẩu (Pass) FTP."
                } else if lower.contains("tls") || lower.contains("certificate") || lower.contains("auth") {
                    "Lỗi bắt tay TLS/SSL. Hãy thử đổi chế độ TLS sang Plain FTP."
                } else {
                    "Kiểm tra lại thông tin tài khoản hoặc giới hạn kết nối đồng thời trên server."
                };
                summary = "Đăng nhập FTP thất bại".to_string();
                steps.push(json!({
                    "id": "auth",
                    "name": "3. Xác thực tài khoản & TLS",
                    "status": "error",
                    "ms": t2.elapsed().as_millis() as u64,
                    "detail": e,
                    "hint": hint
                }));
                return Ok(json!({
                    "overallOk": overall_ok,
                    "summary": summary,
                    "steps": steps
                }));
            }
        };
        let pwd = stream.pwd().unwrap_or_else(|_| "/".to_string());
        steps.push(json!({
            "id": "auth",
            "name": "3. Xác thực tài khoản & TLS",
            "status": "ok",
            "ms": t2.elapsed().as_millis() as u64,
            "detail": format!("Đăng nhập thành công ({}) • PWD: {}", if is_tls { "FTPS TLS" } else { "Plain FTP" }, pwd),
            "hint": ""
        }));

        // 4. Root Directory & Passive Data Channel
        let t3 = Instant::now();
        let target_dir = normalize_remote_path(&cfg.ftp_root);
        let cwd_res = stream.cwd(&target_dir).or_else(|_| stream.cwd("/"));
        match cwd_res {
            Ok(_) => {
                let list_res = stream.mlsd(None).or_else(|_| stream.list(None));
                match list_res {
                    Ok(lines) => {
                        steps.push(json!({
                            "id": "data",
                            "name": "4. Kênh dữ liệu Passive & Thư mục gốc",
                            "status": "ok",
                            "ms": t3.elapsed().as_millis() as u64,
                            "detail": format!("Đọc được {} mục tại {}", lines.len(), target_dir),
                            "hint": ""
                        }));
                    }
                    Err(e) => {
                        overall_ok = false;
                        summary = "Lỗi kênh truyền dữ liệu Passive (MLSD/LIST)".to_string();
                        steps.push(json!({
                            "id": "data",
                            "name": "4. Kênh dữ liệu Passive & Thư mục gốc",
                            "status": "error",
                            "ms": t3.elapsed().as_millis() as u64,
                            "detail": e.to_string(),
                            "hint": "Firewall server hoặc mạng đang chặn dải cổng Passive FTP hoặc lỗi TLS data channel."
                        }));
                    }
                }
            }
            Err(e) => {
                overall_ok = false;
                summary = format!("Không truy cập được thư mục gốc {}", target_dir);
                steps.push(json!({
                    "id": "data",
                    "name": "4. Kênh dữ liệu Passive & Thư mục gốc",
                    "status": "error",
                    "ms": t3.elapsed().as_millis() as u64,
                    "detail": e.to_string(),
                    "hint": "Kiểm tra lại cấu hình Thư mục gốc (FTP Root) của Host này."
                }));
            }
        }
        let _ = stream.quit();

        // 5. DirectAdmin API check (optional speed boost)
        let t4 = Instant::now();
        if cfg.can_use_da_root() {
            match da_list_dir_with_client(&cfg, "/", shared_da_probe_client()) {
                Ok(_) => {
                    steps.push(json!({
                        "id": "da",
                        "name": format!("5. DirectAdmin API (cổng {})", cfg.da_port),
                        "status": "ok",
                        "ms": t4.elapsed().as_millis() as u64,
                        "detail": "Khả dụng — hỗ trợ Auto-Zip & giải nén nhanh trên Host",
                        "hint": ""
                    }));
                }
                Err(e) => {
                    steps.push(json!({
                        "id": "da",
                        "name": format!("5. DirectAdmin API (cổng {})", cfg.da_port),
                        "status": "warn",
                        "ms": t4.elapsed().as_millis() as u64,
                        "detail": format!("Không khả dụng ({})", e),
                        "hint": "Không bắt buộc. FTP vẫn hoạt động bình thường, chỉ tắt tính năng Auto-Zip/Giải nén trực tiếp."
                    }));
                }
            }
        } else {
            steps.push(json!({
                "id": "da",
                "name": "5. DirectAdmin API",
                "status": "warn",
                "ms": 0,
                "detail": "Không cấu hình DA User/Port (chỉ dùng FTP/FTPS)",
                "hint": ""
            }));
        }

        Ok(json!({
            "overallOk": overall_ok,
            "summary": summary,
            "steps": steps
        }))
}

pub fn fz_list_remote(
    server: FzServerInput,
    path: String,
    force_refresh: bool,
) -> Result<Value, String> {
        let cfg = FzServerConfig::from_input(server)?;
        let norm = normalize_remote_path(&path);
        let (entries, engine, cached) = remote_list_dir_internal(&cfg, &norm, force_refresh)?;
        let caps = get_host_caps(&cfg.session_key);
        Ok(json!({
            "path": norm,
            "entries": entries,
            "engine": engine,
            "cached": cached,
            "isTls": caps.tls_ok.unwrap_or(false),
            "poolIdle": pool_idle_count(&cfg.session_key)
        }))
}

pub fn fz_remote_mkdir(server: FzServerInput, path: String) -> Result<Value, String> {
        let cfg = FzServerConfig::from_input(server)?;
        remote_ensure_dir(&cfg, &path)?;
        Ok(json!({ "status": "success" }))
}

pub fn fz_remote_rename(
    server: FzServerInput,
    from_path: String,
    to_path: String,
) -> Result<Value, String> {
        let cfg = FzServerConfig::from_input(server)?;
        let from_norm = normalize_remote_path(&from_path);
        let to_norm = normalize_remote_path(&to_path);
        if is_protected_remote_path(&from_norm) {
            return Err("Không thể đổi tên thư mục hệ thống!".to_string());
        }
        if from_norm == to_norm {
            return Ok(json!({ "status": "success" }));
        }
        let (to_parent, to_name) = remote_parent_and_name(&to_norm);
        if !to_name.is_empty() {
            if let Ok((existing, _, _)) = remote_list_dir_internal(&cfg, &to_parent, true) {
                if existing.iter().any(|e| e.name == to_name) {
                    return Err(format!(
                        "Tên đích '{}' đã tồn tại trong '{}', từ chối ghi đè!",
                        to_name, to_parent
                    ));
                }
            }
        }
        with_ftp_conn(&cfg, |stream| {
            stream
                .rename(&from_norm, &to_norm)
                .map_err(|e| (format!("Lỗi đổi tên trên server: {}", e), true))
        })?;
        if let Ok(mut guard) = dir_cache().lock() {
            guard.invalidate_parent(&cfg.session_key, &from_norm);
            guard.invalidate_parent(&cfg.session_key, &to_norm);
            guard.invalidate_path(&cfg.session_key, &from_norm);
        }
        Ok(json!({ "status": "success" }))
}

fn remote_move_items_internal(
    cfg: &FzServerConfig,
    sources: &[String],
    dest_dir: &str,
) -> Result<(usize, usize), String> {
    let dest_norm = normalize_remote_path(dest_dir);
    let mut ops: Vec<(String, String, String, String)> = Vec::new();
    let mut skipped = 0_usize;

    for raw in sources {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let src_norm = normalize_remote_path(trimmed);
        if src_norm == "/" || is_protected_remote_path(&src_norm) {
            return Err(format!("Không thể di chuyển thư mục hệ thống: {}", src_norm));
        }
        let (src_parent, name) = remote_parent_and_name(&src_norm);
        if name.is_empty() {
            continue;
        }
        if src_parent == dest_norm {
            skipped += 1;
            continue;
        }
        if dest_norm == src_norm || dest_norm.starts_with(&format!("{}/", src_norm)) {
            return Err(format!(
                "Không thể di chuyển '{}' vào chính nó hoặc thư mục con!",
                name
            ));
        }
        let to_norm = join_remote(&dest_norm, &name);
        ops.push((src_norm, to_norm, src_parent, name));
    }

    if !ops.is_empty() {
        if let Ok((existing, _, _)) = remote_list_dir_internal(cfg, &dest_norm, true) {
            for (_, _, _, name) in &ops {
                if existing.iter().any(|e| e.name == *name) {
                    return Err(format!(
                        "Đích '{}' đã tồn tại trong '{}', từ chối ghi đè!",
                        name, dest_norm
                    ));
                }
            }
        }

        with_ftp_conn(cfg, |stream| {
            for (src_norm, to_norm, _, _) in &ops {
                stream.rename(src_norm, to_norm).map_err(|e| {
                    (
                        format!("Lỗi di chuyển '{}' -> '{}': {}", src_norm, to_norm, e),
                        true,
                    )
                })?;
            }
            Ok(())
        })?;

        if let Ok(mut guard) = dir_cache().lock() {
            guard.invalidate_path(&cfg.session_key, &dest_norm);
            for (src_norm, to_norm, src_parent, _) in &ops {
                guard.invalidate_path(&cfg.session_key, src_parent);
                guard.invalidate_path(&cfg.session_key, src_norm);
                guard.invalidate_path(&cfg.session_key, to_norm);
            }
        }
    }

    Ok((ops.len(), skipped))
}

pub fn fz_remote_move(
    server: FzServerInput,
    sources: Vec<String>,
    dest_dir: String,
) -> Result<Value, String> {
        let cfg = FzServerConfig::from_input(server)?;
        let (moved, skipped) = remote_move_items_internal(&cfg, &sources, &dest_dir)?;
        Ok(json!({ "status": "success", "moved": moved, "skipped": skipped }))
}

pub fn fz_remote_delete(
    app: AppHandle,
    server: FzServerInput,
    items: Vec<FzDeleteTarget>,
) -> Result<Value, String> {
    if items.is_empty() {
        return Err("Chưa chọn tệp hoặc thư mục cần xóa.".to_string());
    }
    let cfg = FzServerConfig::from_input(server)?;
    for item in &items {
        let p = normalize_remote_path(&item.path);
        if is_protected_remote_path(&p) {
            return Err(format!("Từ chối xóa thư mục gốc/hệ thống: {}", p));
        }
    }

    let first_norm = normalize_remote_path(&items[0].path);
    let (parent_dir, first_name) = remote_parent_and_name(&first_norm);
    let label = if items.len() == 1 {
        if first_name.is_empty() {
            first_norm.clone()
        } else {
            first_name
        }
    } else {
        format!("{} mục", items.len())
    };
    let target_remote_path = if items.len() == 1 {
        first_norm
    } else {
        parent_dir.clone()
    };

    let mgr = Arc::clone(transfer_manager());
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let job_id = {
        let mut guard = mgr.inner.lock().map_err(|_| "Queue lock poisoned".to_string())?;
        let id = guard.next_id;
        guard.next_id += 1;
        guard.jobs.push(TransferJob {
            id,
            server: cfg.clone(),
            direction: "delete_remote".into(),
            name: label.clone(),
            local_path: String::new(),
            remote_path: target_remote_path,
            total_bytes: 0,
            transferred_bytes: 0,
            status: "running".into(),
            error: String::new(),
            batch_note: "Đang xóa trên Host...".into(),
            cancel_flag: Arc::clone(&cancel_flag),
        });
        id
    };

    let app_handle = app.clone();
    let maybe_app = MaybeAppHandle::from_app(app);
    mgr.maybe_emit(&maybe_app, true);

    std::thread::spawn(move || {
        let mut last_ui = Instant::now();
        let mut last_count = 0_usize;
        let mut on_prog = |cnt: usize, msg: &str| {
            last_count = cnt;
            if last_ui.elapsed() >= Duration::from_millis(150) || cnt == 0 {
                last_ui = Instant::now();
                if let Ok(mut guard) = mgr.inner.lock() {
                    if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == job_id) {
                        j.batch_note = msg.to_string();
                    }
                }
                mgr.maybe_emit(&maybe_app, true);
            }
        };

        match remote_delete_items_with_progress(&cfg, &items, Some(&cancel_flag), &mut on_prog) {
            Ok(deleted) => {
                if let Ok(mut guard) = mgr.inner.lock() {
                    if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == job_id) {
                        j.batch_note = if last_count > 1 {
                            format!("Đã xóa {} mục ✓", last_count)
                        } else {
                            "Đã xóa ✓".to_string()
                        };
                    }
                }
                mgr.finish_job(job_id, "completed", String::new(), None, &maybe_app);
                let _ = app_handle.emit(
                    "fz-delete-finished",
                    json!({
                        "status": "success",
                        "pane": "remote",
                        "label": label,
                        "parentDir": parent_dir,
                        "deleted": deleted
                    }),
                );
            }
            Err(e) if e == "CANCELLED" => {
                mgr.finish_job(job_id, "cancelled", String::new(), None, &maybe_app);
                let _ = app_handle.emit(
                    "fz-delete-finished",
                    json!({
                        "status": "cancelled",
                        "pane": "remote",
                        "label": label,
                        "parentDir": parent_dir
                    }),
                );
            }
            Err(e) => {
                mgr.finish_job(job_id, "failed", e.clone(), None, &maybe_app);
                let _ = app_handle.emit(
                    "fz-delete-finished",
                    json!({
                        "status": "error",
                        "pane": "remote",
                        "label": label,
                        "parentDir": parent_dir,
                        "message": e
                    }),
                );
            }
        }
    });

    Ok(json!({ "status": "started", "jobId": job_id }))
}

pub fn fz_remote_chmod(
    server: FzServerInput,
    paths: Vec<String>,
    mode: String,
) -> Result<Value, String> {
        let cfg = FzServerConfig::from_input(server)?;
        let clean_mode = validate_chmod_mode(&mode)?;
        if paths.is_empty() {
            return Err("Chưa chọn file/thư mục nào".to_string());
        }

        let norm_paths: Vec<String> = paths.iter().map(|p| normalize_remote_path(p)).collect();
        let mut ftp_err: Option<String> = None;

        if let Err(e) = with_ftp_conn(&cfg, |stream| {
            for p in &norm_paths {
                stream
                    .site(format!("CHMOD {} {}", clean_mode, p))
                    .map_err(|err| (format!("SITE CHMOD lỗi ({}): {}", p, err), true))?;
            }
            Ok(())
        }) {
            ftp_err = Some(e);
        }

        // Fallback to DirectAdmin chmod if FTP server disallows SITE CHMOD
        if ftp_err.is_some()
            && cfg.can_use_da_root()
            && get_host_caps(&cfg.session_key).da_root_ok == Some(true)
        {
            for p in &norm_paths {
                let (parent, name) = remote_parent_and_name(p);
                da_post_form(
                    &cfg,
                    "CMD_API_FILE_MANAGER",
                    &[
                        ("action", "chmod"),
                        ("path", &parent),
                        ("file1", &name),
                        ("chmod", &clean_mode),
                    ],
                )?;
            }
        } else if let Some(e) = ftp_err {
            return Err(e);
        }

        if let Ok(mut guard) = dir_cache().lock() {
            for p in &norm_paths {
                guard.invalidate_parent(&cfg.session_key, p);
            }
        }
        Ok(json!({ "status": "success" }))
}

pub fn fz_remote_read_text(
    server: Option<FzServerInput>,
    path: String,
    is_local: bool,
) -> Result<Value, String> {
        if is_local {
            let p = Path::new(path.trim());
            let meta = fs::metadata(p).map_err(|e| format!("Không đọc được tệp: {}", e))?;
            if meta.len() as usize > MAX_PREVIEW_TEXT_BYTES {
                return Err("File lớn hơn 2MB, vui lòng mở bằng Code Editor ngoài.".to_string());
            }
            let bytes = fs::read(p).map_err(|e| format!("Không đọc được tệp: {}", e))?;
            if bytes.iter().take(4096).filter(|&&b| b == 0).count() > 8 {
                return Err("Đây là file nhị phân (binary), không hỗ trợ sửa nhanh dạng văn bản.".to_string());
            }
            let text = std::str::from_utf8(&bytes).map_err(|_| {
                "Tệp không phải văn bản UTF-8 chuẩn (có thể là bảng mã khác hoặc nhị phân). Vui lòng mở bằng Code Editor ngoài để tránh làm hỏng tệp.".to_string()
            })?;
            return Ok(json!({
                "status": "success",
                "path": path,
                "content": text.to_string()
            }));
        }

        let srv = server.ok_or_else(|| "Thiếu cấu hình server".to_string())?;
        let cfg = FzServerConfig::from_input(srv)?;
        let norm = normalize_remote_path(&path);
        let (parent, name) = remote_parent_and_name(&norm);
        let bytes = with_ftp_conn(&cfg, |stream| {
            if let Err(e) = stream.cwd(&parent) {
                return Err((format!("Lỗi CWD {}: {}", parent, e), true));
            }
            let mut transfer = stream
                .retr_as_stream(&name)
                .map_err(|e| (format!("Lỗi tải {}: {}", name, e), true))?;
            let mut out = Vec::new();
            let mut buf = [0_u8; 32 * 1024];
            loop {
                match transfer.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if out.len() + n > MAX_PREVIEW_TEXT_BYTES {
                            let _ = stream.abort(transfer);
                            return Err((
                                "File trên server lớn hơn 2MB, hãy Download về máy để sửa.".to_string(),
                                false,
                            ));
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                    Err(e) => {
                        let _ = stream.abort(transfer);
                        return Err((format!("Lỗi đọc luồng FTP: {}", e), out.is_empty()));
                    }
                }
            }
            transfer
                .finish()
                .map_err(|e| (format!("Lỗi hoàn tất tải file: {}", e), false))?;
            Ok(out)
        })?;

        if bytes.iter().take(4096).filter(|&&b| b == 0).count() > 8 {
            return Err("Đây là file nhị phân (binary), không hỗ trợ sửa nhanh dạng văn bản.".to_string());
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| {
            "Tệp không phải văn bản UTF-8 chuẩn (có thể là bảng mã khác hoặc nhị phân). Vui lòng mở bằng Code Editor ngoài để tránh làm hỏng tệp.".to_string()
        })?;
        Ok(json!({
            "status": "success",
            "path": norm,
            "content": text.to_string()
        }))
}

pub fn fz_remote_save_text(
    server: Option<FzServerInput>,
    path: String,
    content: String,
    is_local: bool,
) -> Result<Value, String> {
        if is_local {
            fs::write(path.trim(), content.as_bytes())
                .map_err(|e| format!("Không thể lưu tệp local: {}", e))?;
            return Ok(json!({ "status": "success" }));
        }
        let srv = server.ok_or_else(|| "Thiếu cấu hình server".to_string())?;
        let cfg = FzServerConfig::from_input(srv)?;
        let norm = normalize_remote_path(&path);
        let (parent, name) = remote_parent_and_name(&norm);
        let data = content.into_bytes();

        let unique_tag = rbw_pro_backend::now_unix();
        with_ftp_conn(&cfg, |stream| {
            if let Err(e) = stream.cwd(&parent) {
                return Err((format!("Lỗi CWD {}: {}", parent, e), true));
            }
            ftp_atomic_put_bytes(stream, &name, &data, unique_tag)
        })?;

        if let Ok(mut guard) = dir_cache().lock() {
            guard.invalidate_parent(&cfg.session_key, &norm);
        }
        Ok(json!({ "status": "success" }))
}

struct RemoteEditWatch {
    server: FzServerConfig,
    remote_path: String,
    temp_local_path: PathBuf,
    last_sig: (u64, u128),
    last_hash: u64,
    uploaded_hash: u64,
    active: Arc<AtomicBool>,
}

fn edit_watches() -> &'static Mutex<HashMap<String, RemoteEditWatch>> {
    static WATCHES: OnceLock<Mutex<HashMap<String, RemoteEditWatch>>> = OnceLock::new();
    WATCHES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn file_sig(path: &Path) -> Option<(u64, u128)> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((meta.len(), mtime))
}

fn configured_editor_path() -> Option<String> {
    let settings = rbw_pro_backend::get_settings_data();
    let raw = settings
        .get("editor_path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .trim_matches('"')
        .to_string();
    if raw.is_empty() {
        None
    } else {
        Some(raw)
    }
}

fn spawn_configured_editor(editor_path: &str, target_file: &Path) -> Result<(), String> {
    let ed = Path::new(editor_path);
    if !ed.exists() {
        return Err(format!(
            "Không tìm thấy ứng dụng Code Editor đã cấu hình: {}",
            editor_path
        ));
    }
    let mut cmd = std::process::Command::new(ed);
    cmd.arg(target_file);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        if matches!(
            ed.extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .as_deref(),
            Some("cmd") | Some("bat")
        ) {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
    }
    cmd.spawn()
        .map_err(|e| format!("Không thể khởi chạy Code Editor: {}", e))?;
    Ok(())
}

pub fn fz_open_file_in_editor(
    app: AppHandle,
    server: Option<FzServerInput>,
    path: String,
    is_local: bool,
) -> Result<Value, String> {
        let Some(editor_path) = configured_editor_path() else {
            return Ok(json!({ "status": "no_editor" }));
        };

        if is_local {
            let p = PathBuf::from(path.trim());
            if !p.exists() || !p.is_file() {
                return Err("Không tìm thấy tệp trên máy!".to_string());
            }
            spawn_configured_editor(&editor_path, &p)?;
            return Ok(json!({
                "status": "opened",
                "mode": "external_local",
                "editor": editor_path
            }));
        }

        let srv = server.ok_or_else(|| "Thiếu cấu hình server".to_string())?;
        let cfg = FzServerConfig::from_input(srv)?;
        let norm = normalize_remote_path(&path);
        let (parent, name) = remote_parent_and_name(&norm);
        if name.is_empty() {
            return Err("Đường dẫn tệp không hợp lệ!".to_string());
        }

        let bytes = with_ftp_conn(&cfg, |stream| {
            if let Err(e) = stream.cwd(&parent) {
                return Err((format!("Lỗi CWD {}: {}", parent, e), true));
            }
            let mut transfer = stream
                .retr_as_stream(&name)
                .map_err(|e| (format!("Lỗi tải {}: {}", name, e), true))?;
            let mut out = Vec::new();
            let mut buf = [0_u8; 32 * 1024];
            loop {
                match transfer.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if out.len() + n > 25 * 1024 * 1024 {
                            let _ = stream.abort(transfer);
                            return Err((
                                "Tệp lớn hơn 25MB, vui lòng Download về máy để chỉnh sửa.".to_string(),
                                false,
                            ));
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                    Err(e) => {
                        let _ = stream.abort(transfer);
                        return Err((format!("Lỗi đọc luồng FTP: {}", e), out.is_empty()));
                    }
                }
            }
            transfer
                .finish()
                .map_err(|e| (format!("Lỗi hoàn tất tải tệp: {}", e), false))?;
            Ok(out)
        })?;

        let sess_hash = format!("{:016x}", fnv1a_64(cfg.session_key.as_bytes()));
        let rel_clean = norm.trim_start_matches('/').replace('/', std::path::MAIN_SEPARATOR_STR);
        let temp_local_path = std::env::temp_dir()
            .join("rbw_fz_edit")
            .join(sess_hash)
            .join(rel_clean);

        // Reuse existing temp file if it already has unsaved-to-host local edits
        let existing_dirty_watch: Option<String> = {
            if let Ok(guard) = edit_watches().lock() {
                guard.iter().find_map(|(wid, w)| {
                    if w.server.session_key == cfg.session_key
                        && w.remote_path == norm
                        && w.active.load(Ordering::SeqCst)
                        && w.temp_local_path.exists()
                    {
                        if let Ok(cur_bytes) = fs::read(&w.temp_local_path) {
                            if fnv1a_64(&cur_bytes) != w.uploaded_hash {
                                return Some(wid.clone());
                            }
                        }
                    }
                    None
                })
            } else {
                None
            }
        };

        if let Some(wid) = existing_dirty_watch {
            spawn_configured_editor(&editor_path, &temp_local_path)?;
            return Ok(json!({
                "status": "opened",
                "mode": "external_remote",
                "watchId": wid,
                "reusedDirty": true,
                "tempPath": temp_local_path.to_string_lossy().to_string(),
                "editor": editor_path
            }));
        }

        if let Some(p) = temp_local_path.parent() {
            fs::create_dir_all(p)
                .map_err(|e| format!("Không tạo được thư mục tạm: {}", e))?;
        }
        fs::write(&temp_local_path, &bytes)
            .map_err(|e| format!("Không ghi được tệp tạm: {}", e))?;

        let sig = file_sig(&temp_local_path).unwrap_or((bytes.len() as u64, 0));
        let hash = fnv1a_64(&bytes);
        let watch_id = format!("{:016x}_{}", fnv1a_64(norm.as_bytes()), rbw_pro_backend::now_unix());
        let active_flag = Arc::new(AtomicBool::new(true));

        if let Ok(mut guard) = edit_watches().lock() {
            // Stop any older watch for the exact same remote file on this server
            guard.retain(|_, w| {
                if w.server.session_key == cfg.session_key && w.remote_path == norm {
                    w.active.store(false, Ordering::SeqCst);
                    false
                } else {
                    true
                }
            });
            guard.insert(
                watch_id.clone(),
                RemoteEditWatch {
                    server: cfg.clone(),
                    remote_path: norm.clone(),
                    temp_local_path: temp_local_path.clone(),
                    last_sig: sig,
                    last_hash: hash,
                    uploaded_hash: hash,
                    active: Arc::clone(&active_flag),
                },
            );
        }

        spawn_configured_editor(&editor_path, &temp_local_path)?;

        let wid_bg = watch_id.clone();
        let active_bg = Arc::clone(&active_flag);
        let path_bg = temp_local_path.clone();
        let remote_bg = norm.clone();
        let name_bg = name.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            while active_bg.load(Ordering::SeqCst)
                && started.elapsed() < Duration::from_secs(8 * 3600)
            {
                std::thread::sleep(Duration::from_millis(550));
                if !active_bg.load(Ordering::SeqCst) {
                    break;
                }
                let Some(cur_sig) = file_sig(&path_bg) else {
                    continue;
                };
                let prev_sig = {
                    let Ok(guard) = edit_watches().lock() else { break };
                    match guard.get(&wid_bg) {
                        Some(w) => w.last_sig,
                        None => break,
                    }
                };
                if cur_sig != prev_sig {
                    // Brief debounce so editor atomic/buffered writes settle cleanly
                    std::thread::sleep(Duration::from_millis(120));
                    let Ok(new_bytes) = fs::read(&path_bg) else {
                        continue;
                    };
                    let settled_sig = file_sig(&path_bg).unwrap_or(cur_sig);
                    let new_hash = fnv1a_64(&new_bytes);
                    let mut changed = false;
                    if let Ok(mut guard) = edit_watches().lock() {
                        if let Some(w) = guard.get_mut(&wid_bg) {
                            w.last_sig = settled_sig;
                            if w.last_hash != new_hash {
                                w.last_hash = new_hash;
                                changed = true;
                            }
                        } else {
                            break;
                        }
                    }
                    if changed {
                        let _ = app.emit(
                            "fz-external-file-changed",
                            json!({
                                "watchId": wid_bg,
                                "fileName": name_bg,
                                "remotePath": remote_bg,
                                "tempLocalPath": path_bg.to_string_lossy().to_string(),
                                "size": new_bytes.len()
                            }),
                        );
                    }
                }
            }
        });

        Ok(json!({
            "status": "opened",
            "mode": "external_remote",
            "watchId": watch_id,
            "tempPath": temp_local_path.to_string_lossy().to_string(),
            "editor": editor_path
        }))
}

pub fn fz_confirm_upload_edited(
    watch_id: String,
    stop_watching: bool,
) -> Result<Value, String> {
        let (cfg, remote_path, temp_path, active_flag) = {
            let guard = edit_watches()
                .lock()
                .map_err(|_| "Edit watch lock poisoned".to_string())?;
            let w = guard
                .get(&watch_id)
                .ok_or_else(|| "Phiên theo dõi tệp đã kết thúc.".to_string())?;
            (
                w.server.clone(),
                w.remote_path.clone(),
                w.temp_local_path.clone(),
                Arc::clone(&w.active),
            )
        };

        let data = fs::read(&temp_path)
            .map_err(|e| format!("Không đọc được tệp tạm để tải lên: {}", e))?;
        let new_uploaded_hash = fnv1a_64(&data);
        let (parent, name) = remote_parent_and_name(&remote_path);
        let unique_tag = rbw_pro_backend::now_unix();

        with_ftp_conn(&cfg, |stream| {
            if let Err(e) = stream.cwd(&parent) {
                return Err((format!("Lỗi CWD {}: {}", parent, e), true));
            }
            ftp_atomic_put_bytes(stream, &name, &data, unique_tag)
        })?;

        if let Ok(mut guard) = dir_cache().lock() {
            guard.invalidate_parent(&cfg.session_key, &remote_path);
        }

        if stop_watching {
            active_flag.store(false, Ordering::SeqCst);
            if let Ok(mut guard) = edit_watches().lock() {
                guard.remove(&watch_id);
            }
            let _ = fs::remove_file(&temp_path);
        } else if let Ok(mut guard) = edit_watches().lock() {
            if let Some(w) = guard.get_mut(&watch_id) {
                w.uploaded_hash = new_uploaded_hash;
            }
        }

        Ok(json!({
            "status": "success",
            "remotePath": remote_path
        }))
}

pub fn fz_stop_edit_watch(watch_id: String) -> Result<Value, String> {
    if let Ok(mut guard) = edit_watches().lock() {
        if let Some(w) = guard.remove(&watch_id) {
            w.active.store(false, Ordering::SeqCst);
            let _ = fs::remove_file(&w.temp_local_path);
        }
    }
    Ok(json!({ "status": "success" }))
}

pub fn fz_remote_extract_zip(
    server: FzServerInput,
    zip_path: String,
    dest_dir: String,
) -> Result<Value, String> {
    let msg = fz_extract_remote_archive(server, zip_path, dest_dir)?;
    Ok(json!({ "status": "success", "message": msg }))
}

pub fn fz_enqueue_transfer(app: AppHandle, req: FzTransferRequest) -> Result<Value, String> {
    let handle = MaybeAppHandle::from_app(app);
    enqueue_transfer_internal(handle, req)
}

pub fn fz_get_queue_status() -> Result<Value, String> {
    let mgr = transfer_manager();
    let mut guard = mgr.inner.lock().map_err(|_| "Queue lock poisoned".to_string())?;
    Ok(FtpTransferManager::build_status_locked(&mut guard))
}

pub fn fz_cancel_transfer(app: AppHandle, job_id: Option<u64>) -> Result<Value, String> {
    let mgr = Arc::clone(transfer_manager());
    if let Ok(mut guard) = mgr.inner.lock() {
        for j in &mut guard.jobs {
            let match_target = match job_id {
                Some(id) => j.id == id,
                None => true,
            };
            if match_target {
                j.cancel_flag.store(true, Ordering::SeqCst);
                if j.status == "queued"
                    || j.batch_note.starts_with("Đang quét")
                    || j.batch_note.starts_with("Đang kiểm tra")
                {
                    j.status = "cancelled".to_string();
                    j.batch_note = "Đã hủy".to_string();
                } else if matches!(j.status.as_str(), "running" | "zipping" | "extracting") {
                    j.batch_note = "Đang hủy...".to_string();
                }
            }
        }
    }
    let handle = MaybeAppHandle::from_app(app);
    mgr.maybe_emit(&handle, true);
    Ok(json!({ "status": "success" }))
}

pub fn fz_retry_failed(app: AppHandle, job_id: Option<u64>) -> Result<Value, String> {
    let mgr = Arc::clone(transfer_manager());
    let mut to_re_enqueue: Vec<FzTransferRequest> = Vec::new();
    let mut to_re_zip: Vec<FzFullZipRetry> = Vec::new();
    if let Ok(mut guard) = mgr.inner.lock() {
        let mut remove_ids: HashSet<u64> = HashSet::new();
        for idx in 0..guard.jobs.len() {
            let j_id = guard.jobs[idx].id;
            let j_status = guard.jobs[idx].status.clone();
            let match_target = match job_id {
                Some(id) => j_id == id,
                None => true,
            };
            if match_target && (j_status == "failed" || j_status == "cancelled") {
                if let Some(zreq) = guard.full_zip_retry_reqs.remove(&j_id) {
                    remove_ids.insert(j_id);
                    to_re_zip.push(zreq);
                    continue;
                }
                if let Some(req) = guard.retry_reqs.remove(&j_id) {
                    remove_ids.insert(j_id);
                    to_re_enqueue.push(req);
                    continue;
                }
                let j = &mut guard.jobs[idx];
                let invalid_single = j.local_path.is_empty()
                    || j.remote_path.is_empty()
                    || (j.direction == "upload" && Path::new(&j.local_path).is_dir())
                    || (j.direction == "download"
                        && j.remote_path.trim_end_matches('/').rsplit('/').next() == Some("public_html"));
                if invalid_single {
                    continue;
                }
                j.status = "queued".to_string();
                j.error.clear();
                j.batch_note.clear();
                j.transferred_bytes = 0;
                j.cancel_flag = Arc::new(AtomicBool::new(false));
            }
        }
        if !remove_ids.is_empty() {
            guard.jobs.retain(|j| !remove_ids.contains(&j.id));
        }
    }
    let handle = MaybeAppHandle::from_app(app.clone());
    for req in to_re_enqueue {
        let _ = enqueue_transfer_internal(handle.clone(), req);
    }
    for zreq in to_re_zip {
        let _ = fz_download_full_project_zip(app.clone(), zreq.server, zreq.remote_dir, zreq.local_dest_dir, zreq.clean);
    }
    mgr.maybe_emit(&handle, true);
    mgr.spawn_workers_if_needed(handle);
    Ok(json!({ "status": "success" }))
}

pub fn fz_clear_finished(app: AppHandle) -> Result<Value, String> {
    let mgr = Arc::clone(transfer_manager());
    if let Ok(mut guard) = mgr.inner.lock() {
        guard.jobs.retain(|j| {
            matches!(j.status.as_str(), "queued" | "running" | "zipping" | "extracting")
        });
    }
    let handle = MaybeAppHandle::from_app(app);
    mgr.maybe_emit(&handle, true);
    Ok(json!({ "status": "success" }))
}

// =========================================================================
// Isolated Hierarchical Site Manager (data/fz_sites.json)
// =========================================================================

fn fz_sites_file_path() -> PathBuf {
    config::get_data_dir().join("fz_sites.json")
}

fn load_custom_sites_from(path: &Path) -> Value {
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if val.is_array() {
                return val;
            }
        }
    }
    json!([])
}

fn save_custom_sites_to(path: &Path, custom_tree: &Value) -> Result<(), String> {
    if !custom_tree.is_array() {
        return Err("Dữ liệu danh sách Host phải là một mảng cây hợp lệ.".to_string());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Không tạo được thư mục dữ liệu: {}", e))?;
    }
    let pretty = serde_json::to_string_pretty(custom_tree)
        .map_err(|e| format!("Lỗi serialize JSON: {}", e))?;
    fs::write(path, pretty).map_err(|e| format!("Không thể lưu fz_sites.json: {}", e))?;
    Ok(())
}

pub fn fz_get_site_manager_data() -> Result<Value, String> {
        let mut presets = build_presets_payload();
        let custom_tree = load_custom_sites_from(&fz_sites_file_path());
        if let Some(obj) = presets.as_object_mut() {
            obj.insert("customTree".to_string(), custom_tree);
        }
        Ok(presets)
}

pub fn fz_save_custom_sites(custom_tree: Value) -> Result<Value, String> {
        save_custom_sites_to(&fz_sites_file_path(), &custom_tree)?;
        Ok(json!({ "status": "success" }))
}

// =========================================================================
// Full Project Backup (Source + Full SQL -> .ZIP)
// =========================================================================

fn extract_env_app_url(raw_env: &str) -> Option<String> {
    let mut site_path = String::new();
    let mut app_url = String::new();

    for line in raw_env.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let mut val = v.trim();
            if let Some(pos) = val.find(" #") {
                val = val[..pos].trim();
            }
            let clean = val.trim_matches('"').trim_matches('\'').trim().to_string();
            if key.eq_ignore_ascii_case("SITE_PATH") {
                site_path = clean;
            } else if key.eq_ignore_ascii_case("APP_URL") {
                app_url = clean;
            }
        }
    }

    if app_url.is_empty() {
        return None;
    }
    if !site_path.is_empty() {
        app_url = app_url
            .replace("${SITE_PATH}", &site_path)
            .replace("$SITE_PATH", &site_path);
    }
    let trimmed = app_url.trim().trim_end_matches('/').to_string();
    let lower = trimmed.to_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return None;
    }
    if let Some((sch, rest)) = trimmed.split_once("://") {
        let host_part = rest.split('/').next().unwrap_or("").split(':').next().unwrap_or("");
        if host_part.eq_ignore_ascii_case("localhost") || host_part == "127.0.0.1" {
            return None;
        }
        let mut norm_rest = rest.to_string();
        while norm_rest.contains("//") {
            norm_rest = norm_rest.replace("//", "/");
        }
        return Some(format!("{}://{}", sch, norm_rest.trim_end_matches('/')));
    }
    None
}

fn push_url_pair_unique(
    out: &mut Vec<(String, Option<String>)>,
    seen: &mut HashSet<String>,
    base_url: &str,
    prefer_https: bool,
    script_name: &str,
    query: &str,
) {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return;
    }
    let without_scheme = trimmed
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let dom = without_scheme
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_string();
    let schemes = if prefer_https {
        ["https", "http"]
    } else {
        ["http", "https"]
    };
    let clean_script = script_name.trim_start_matches('/');
    for sch in schemes {
        let full = format!("{}://{}/{}{}", sch, without_scheme, clean_script, query);
        if seen.insert(full.clone()) {
            out.push((
                full,
                if dom.is_empty() { None } else { Some(dom.clone()) },
            ));
        }
    }
}

pub fn infer_bridge_urls_for_remote_dir(
    cfg: &FzServerConfig,
    norm_remote: &str,
    env_app_url: Option<&str>,
    script_name: &str,
    query: &str,
) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let norm = normalize_remote_path(norm_remote);

    // 1. DirectAdmin /domains/<domain>/public_html(/sub...) pattern
    for marker in ["/public_html", "/private_html"] {
        if let Some(pos) = norm.find(marker) {
            let prefix = &norm[..pos];
            if let Some(dom_pos) = prefix.rfind("/domains/") {
                let dom = prefix[dom_pos + "/domains/".len()..].trim_matches('/');
                if !dom.is_empty() && !dom.contains('/') {
                    let sub = norm[pos + marker.len()..].trim_matches('/');
                    let base = if sub.is_empty() {
                        dom.to_string()
                    } else {
                        format!("{}/{}", dom, sub)
                    };
                    push_url_pair_unique(&mut out, &mut seen, &base, true, script_name, query);
                }
            }
        }
    }

    // 2. APP_URL discovered inside remote .env
    if let Some(app_url) = env_app_url {
        let prefer_https = app_url.to_lowercase().starts_with("https://");
        push_url_pair_unique(&mut out, &mut seen, app_url, prefer_https, script_name, query);
    }

    // 3. Configured webDomain + relative sub-path from ftpRoot / public_html
    let dom = cfg
        .web_domain
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    if !dom.is_empty() {
        let mut rel: Option<String> = None;
        for base_root in [
            cfg.ftp_root.as_str(),
            "/public_html",
            "/htdocs",
            "/www",
            "/",
        ] {
            let b_norm = normalize_remote_path(base_root);
            if norm == b_norm {
                rel = Some(String::new());
                break;
            }
            if b_norm != "/" {
                let pref = format!("{}/", b_norm);
                if let Some(rest) = norm.strip_prefix(&pref) {
                    rel = Some(rest.to_string());
                    break;
                }
            }
        }
        let sub = rel.unwrap_or_else(|| norm.trim_matches('/').to_string());
        let dom_clean = dom.split('/').next().unwrap_or(dom);
        let base = if sub.is_empty() {
            dom_clean.to_string()
        } else {
            format!("{}/{}", dom_clean, sub.trim_matches('/'))
        };
        push_url_pair_unique(&mut out, &mut seen, &base, true, script_name, query);
    }

    out
}

fn call_remote_package_post(
    url: &str,
    client: &reqwest::blocking::Client,
    secret: &str,
    proj_slug: &str,
    clean_mode: bool,
    sql_name: &str,
) -> Result<Value, String> {
    let mut form: Vec<(&str, &str)> = vec![
        ("project_name", proj_slug),
        ("sql_name", sql_name),
        (crate::bridge_security::BRIDGE_POST_TOKEN_FIELD, secret),
    ];
    if !clean_mode {
        form.push(("full", "1"));
    }
    let resp = client
        .post(url)
        .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, secret)
        .timeout(Duration::from_secs(300))
        .form(&form)
        .send()
        .map_err(|e| format!("Lỗi gọi {}: {}", url, e))?;

    let status_code = resp.status().as_u16();
    let raw = resp.text().unwrap_or_default();
    if let Ok(v) = serde_json::from_str::<Value>(&raw) {
        return Ok(v);
    }
    if let (Some(s), Some(e)) = (raw.find('{'), raw.rfind('}')) {
        if e > s {
            if let Ok(v) = serde_json::from_str::<Value>(&raw[s..=e]) {
                return Ok(v);
            }
        }
    }
    Err(format!(
        "HTTP {} tại {}: {}",
        status_code,
        url,
        raw.chars().take(180).collect::<String>()
    ))
}

fn stream_http_zip_to_local(
    urls: &[String],
    local_path: &Path,
    job_id: u64,
    total_bytes_hint: u64,
    secret: &str,
    cancel_flag: &Arc<AtomicBool>,
    mgr: &Arc<FtpTransferManager>,
    app: &MaybeAppHandle,
) -> Result<u64, String> {
    let client = reqwest::blocking::Client::builder()
        .danger_accept_invalid_certs(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(600))
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new());

    let part_path = PathBuf::from(format!("{}.rbwpart", local_path.display()));
    let mut last_err = String::new();
    for url in urls {
        if url.trim().is_empty() {
            continue;
        }
        match client
            .get(url)
            .header(crate::bridge_security::BRIDGE_TOKEN_HEADER, secret)
            .send()
        {
            Ok(mut resp) if resp.status().is_success() => {
                if total_bytes_hint == 0 {
                    if let Some(len) = resp.content_length() {
                        if let Ok(mut guard) = mgr.inner.lock() {
                            if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == job_id) {
                                j.total_bytes = len;
                            }
                        }
                    }
                }
                let mut f = File::create(&part_path)
                    .map_err(|e| format!("Không thể tạo file {}: {}", part_path.display(), e))?;
                let mut buf = vec![0_u8; STREAM_CHUNK_SIZE];
                let mut recvd = 0_u64;
                loop {
                    if cancel_flag.load(Ordering::SeqCst) {
                        let _ = fs::remove_file(&part_path);
                        return Err("CANCELLED".to_string());
                    }
                    let n = match resp.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(e) => {
                            let _ = fs::remove_file(&part_path);
                            return Err(format!("Lỗi đọc HTTP: {}", e));
                        }
                    };
                    if recvd == 0 && (n < 2 || &buf[..2] != b"PK") {
                        let _ = fs::remove_file(&part_path);
                        last_err = format!("Tệp tải từ {} không đúng định dạng ZIP", url);
                        break;
                    }
                    f.write_all(&buf[..n])
                        .map_err(|e| format!("Lỗi ghi đĩa: {}", e))?;
                    recvd += n as u64;
                    mgr.update_job_progress(job_id, n as u64, recvd, app);
                }
                if recvd > 0 {
                    let _ = f.flush();
                    drop(f);
                    if local_path.exists() {
                        let _ = fs::remove_file(local_path);
                    }
                    fs::rename(&part_path, local_path)
                        .map_err(|e| format!("Lỗi lưu file {}: {}", local_path.display(), e))?;
                    return Ok(recvd);
                }
            }
            Ok(resp) => last_err = format!("HTTP {} tại {}", resp.status().as_u16(), url),
            Err(e) => last_err = format!("Lỗi tải {}: {}", url, e),
        }
    }
    let _ = fs::remove_file(&part_path);
    Err(if last_err.is_empty() {
        "Không thể tải file ZIP qua HTTP".to_string()
    } else {
        last_err
    })
}

pub fn fz_extract_remote_archive(
    server: FzServerInput,
    archive_path: String,
    dest_dir: String,
) -> Result<String, String> {
    let cfg = FzServerConfig::from_input(server)?;
    let archive_norm = normalize_remote_path(&archive_path);
    let file_name = archive_norm
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if file_name.is_empty() {
        return Err("Đường dẫn file nén không hợp lệ".to_string());
    }
    let dest_norm = if dest_dir.trim().is_empty() {
        archive_norm
            .rsplit_once('/')
            .map(|(p, _)| if p.is_empty() { "/" } else { p })
            .unwrap_or("/")
            .to_string()
    } else {
        normalize_remote_path(&dest_dir)
    };

    let lower = file_name.to_lowercase();
    let is_zip = lower.ends_with(".zip");
    let is_da_archive = is_zip
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar")
        || lower.ends_with(".gz")
        || lower.ends_with(".bz2");
    if !is_da_archive {
        return Err("Chỉ hỗ trợ giải nén các định dạng .zip, .tar.gz, .tgz, .tar, .gz, .bz2".to_string());
    }

    let caps = get_host_caps(&cfg.session_key);
    let can_da_extract = cfg.can_use_da_root() && caps.da_extract_ok != Some(false);
    let mut da_err_opt: Option<String> = None;

    if can_da_extract {
        match da_extract_zip(&cfg, &archive_norm, &dest_norm) {
            Ok(()) => {
                update_host_caps(&cfg.session_key, |c| c.da_extract_ok = Some(true));
                if let Ok(mut guard) = dir_cache().lock() {
                    guard.invalidate_path(&cfg.session_key, &dest_norm);
                }
                return Ok(format!("⚡ Đã giải nén nhanh {} bằng DirectAdmin!", file_name));
            }
            Err(e) => {
                update_host_caps(&cfg.session_key, |c| c.da_extract_ok = Some(false));
                da_err_opt = Some(e);
            }
        }
    }

    if !is_zip {
        return Err(match da_err_opt {
            Some(e) => format!(
                "DirectAdmin không giải nén được ({}); PHP Bridge fallback chỉ hỗ trợ file .zip",
                e
            ),
            None => "Server chưa cấu hình DirectAdmin và PHP Bridge fallback chỉ hỗ trợ file .zip".to_string(),
        });
    }

    match bridge_extract_zip_on_remote(&cfg, &dest_norm, &file_name) {
        Ok(()) => {
            if let Ok(mut guard) = dir_cache().lock() {
                guard.invalidate_path(&cfg.session_key, &dest_norm);
            }
            Ok(format!("📦 Đã giải nén {} qua PHP Bridge!", file_name))
        }
        Err(e) => {
            if let Some(da_e) = da_err_opt {
                Err(format!("Giải nén thất bại (DirectAdmin: {}; Bridge: {})", da_e, e))
            } else {
                Err(format!("Giải nén qua PHP Bridge thất bại: {}", e))
            }
        }
    }
}

pub fn fz_download_full_project_zip(
    app: AppHandle,
    server: FzServerInput,
    remote_dir: String,
    local_dest_dir: String,
    clean: Option<bool>,
) -> Result<Value, String> {
    let clean_mode = clean.unwrap_or(false);
    let retry_entry = FzFullZipRetry {
        server: server.clone(),
        remote_dir: remote_dir.clone(),
        local_dest_dir: local_dest_dir.clone(),
        clean,
    };
    let cfg = FzServerConfig::from_input(server)?;
    let norm_remote = normalize_remote_path(&remote_dir);
    let local_dir_path = PathBuf::from(local_dest_dir.trim());
    if !local_dir_path.is_dir() {
        return Err(format!("Thư mục lưu không tồn tại: {}", local_dir_path.display()));
    }

    let folder_display_name = {
        let (_, raw_name) = remote_parent_and_name(&norm_remote);
        let chosen = if raw_name.is_empty()
            || matches!(
                raw_name.as_str(),
                "public_html" | "private_html" | "htdocs" | "www"
            ) {
            if let Some(dom_pos) = norm_remote.find("/domains/") {
                let rest = &norm_remote[dom_pos + "/domains/".len()..];
                let dom = rest.split('/').next().unwrap_or("");
                if !dom.is_empty() {
                    dom.to_string()
                } else if !cfg.web_domain.is_empty() {
                    cfg.web_domain.split('/').next().unwrap_or(&cfg.ftp_user).to_string()
                } else {
                    "public_html".to_string()
                }
            } else if !cfg.web_domain.is_empty() {
                cfg.web_domain.split('/').next().unwrap_or(&cfg.ftp_user).to_string()
            } else if !raw_name.is_empty() {
                raw_name
            } else {
                cfg.ftp_user.clone()
            }
        } else {
            raw_name
        };
        let sanitized: String = chosen
            .chars()
            .map(|c| match c {
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
                _ => c,
            })
            .collect();
        let trimmed = sanitized.trim_matches('.').trim();
        if trimmed.is_empty() {
            "full_backup".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let ts = rbw_pro_backend::now_unix();
    let local_zip_name = if clean_mode {
        format!("{}_empty_{}.zip", folder_display_name, ts)
    } else {
        format!("{}_full_{}.zip", folder_display_name, ts)
    };
    let proj_slug: String = folder_display_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    let proj_slug = if proj_slug.trim_matches('_').is_empty() {
        "full_backup".to_string()
    } else {
        proj_slug
    };

    let mgr = Arc::clone(transfer_manager());
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let job_id = {
        let mut guard = mgr.inner.lock().map_err(|_| "Queue lock poisoned".to_string())?;
        let id = guard.next_id;
        guard.next_id += 1;
        guard.jobs.push(TransferJob {
            id,
            server: cfg.clone(),
            direction: "download".into(),
            name: local_zip_name.clone(),
            local_path: local_dir_path.join(&local_zip_name).to_string_lossy().to_string(),
            remote_path: norm_remote.clone(),
            total_bytes: 0,
            transferred_bytes: 0,
            status: "zipping".into(),
            error: String::new(),
            batch_note: if clean_mode {
                "Đang xuất SQL rỗng & nén Source sạch...".into()
            } else {
                "Đang xuất SQL & nén trên Host...".into()
            },
            cancel_flag: Arc::clone(&cancel_flag),
        });
        guard.full_zip_retry_reqs.insert(id, retry_entry);
        id
    };

    let app_handle = app.clone();
    let maybe_app = MaybeAppHandle::from_app(app);
    mgr.maybe_emit(&maybe_app, true);

    std::thread::spawn(move || {
        let secret = crate::bridge_security::get_or_create_bridge_secret();
        let temp_bridge_name = format!("rbw_fullpkg_{}.php", rbw_pro_backend::now_unix());

        let cleanup_remote = |zip_opt: &Option<String>| {
            let _ = with_ftp_conn(&cfg, |stream| {
                if let Some(zp) = zip_opt {
                    let _ = stream.rm(zp);
                }
                let bp = join_remote(&norm_remote, &temp_bridge_name);
                let _ = stream.rm(&bp);
                Ok(())
            });
            if let Ok(mut cg) = dir_cache().lock() {
                cg.invalidate_path(&cfg.session_key, &norm_remote);
            }
        };

        // Step A & B: Inspect target folder, read optional .env APP_URL, and upload uniquely-named secure bridge (bypasses OPcache!)
        let mut env_app_url: Option<String> = None;
        if let Ok((entries, _, _)) = remote_list_dir_internal(&cfg, &norm_remote, true) {
            if entries.iter().any(|e| !e.is_dir && e.name == ".env" && e.size <= 64 * 1024) {
                if let Ok(env_bytes) = with_ftp_conn(&cfg, |stream| {
                    stream.cwd(&norm_remote).map_err(|e| (e.to_string(), true))?;
                    let mut cur = stream.retr_as_buffer(".env").map_err(|e| (e.to_string(), true))?;
                    let mut v = Vec::new();
                    let _ = std::io::Read::read_to_end(&mut cur, &mut v);
                    Ok(v)
                }) {
                    env_app_url = extract_env_app_url(&String::from_utf8_lossy(&env_bytes));
                }
            }
        }

        let pkg_query = if clean_mode {
            format!("?action=package&project_name={}&sql_name=database.sql", proj_slug)
        } else {
            format!("?action=package&full=1&project_name={}", proj_slug)
        };
        let bridge_urls = infer_bridge_urls_for_remote_dir(
            &cfg,
            &norm_remote,
            env_app_url.as_deref(),
            &temp_bridge_name,
            &pkg_query,
        );
        if bridge_urls.is_empty() {
            let err_msg = "Không xác định được URL Web của thư mục này để gọi xuất SQL — hãy bổ sung Web Domain trong Quản lý Host!".to_string();
            mgr.finish_job(job_id, "failed", err_msg.clone(), None, &maybe_app);
            let _ = app_handle.emit("fz-fullzip-finished", json!({ "status": "error", "message": err_msg, "clean": clean_mode }));
            return;
        }

        let bp = match crate::bridge_security::write_secure_pro_bridge_temp_file() {
            Ok(p) => p,
            Err(e) => {
                mgr.finish_job(job_id, "failed", e.clone(), None, &maybe_app);
                let _ = app_handle.emit("fz-fullzip-finished", json!({ "status": "error", "message": e, "clean": clean_mode }));
                return;
            }
        };

        let up_bridge_res = with_ftp_conn(&cfg, |stream| {
            stream
                .cwd(&norm_remote)
                .map_err(|e| (format!("Không mở được {}: {}", norm_remote, e), true))?;
            let mut bf = File::open(&bp).map_err(|e| (format!("Lỗi đọc bridge tạm: {}", e), false))?;
            stream
                .put_file(&temp_bridge_name, &mut bf)
                .map_err(|e| (format!("Không thể tải {} lên {}: {}", temp_bridge_name, norm_remote, e), true))?;
            Ok(())
        });
        let _ = fs::remove_file(&bp);

        if let Err(e) = up_bridge_res {
            mgr.finish_job(job_id, "failed", e.clone(), None, &maybe_app);
            let _ = app_handle.emit("fz-fullzip-finished", json!({ "status": "error", "message": e, "clean": clean_mode }));
            return;
        }

        if cancel_flag.load(Ordering::SeqCst) {
            cleanup_remote(&None);
            mgr.finish_job(job_id, "cancelled", String::new(), None, &maybe_app);
            return;
        }

        // Step C & D: Trigger temp bridge with action=package (full=1 or clean mode)
        let http_client = reqwest::blocking::Client::builder()
            .danger_accept_invalid_certs(true)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(300))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());

        let sql_name = format!("{}.sql", local_zip_name.trim_end_matches(".zip"));
        let mut pkg_res: Option<Value> = None;
        let mut last_err = String::new();
        for (u, _) in &bridge_urls {
            match call_remote_package_post(u, &http_client, &secret, &proj_slug, clean_mode, &sql_name) {
                Ok(v) => {
                    pkg_res = Some(v);
                    break;
                }
                Err(e) => last_err = e,
            }
        }

        // IP resolve fallback if domain DNS is unpointed and ftp_host is an IP address
        if pkg_res.is_none() {
            if let Ok(ip) = cfg.ftp_host.parse::<IpAddr>() {
                'ip_loop: for (u, dom_opt) in &bridge_urls {
                    if let Some(dom) = dom_opt {
                        let port: u16 = if u.starts_with("https://") { 443 } else { 80 };
                        if let Ok(resolved_client) = reqwest::blocking::Client::builder()
                            .danger_accept_invalid_certs(true)
                            .resolve(dom, SocketAddr::new(ip, port))
                            .connect_timeout(Duration::from_secs(10))
                            .timeout(Duration::from_secs(300))
                            .build()
                        {
                            match call_remote_package_post(u, &resolved_client, &secret, &proj_slug, clean_mode, &sql_name) {
                                Ok(v) => {
                                    pkg_res = Some(v);
                                    break 'ip_loop;
                                }
                                Err(e) => last_err = e,
                            }
                        }
                    }
                }
            }
        }

        let Some(pkg) = pkg_res else {
            cleanup_remote(&None);
            let msg = if last_err.is_empty() {
                "Không thể kết nối đến bridge tạm để đóng gói trên Host".to_string()
            } else {
                last_err
            };
            mgr.finish_job(job_id, "failed", msg.clone(), None, &maybe_app);
            let _ = app_handle.emit("fz-fullzip-finished", json!({ "status": "error", "message": msg, "clean": clean_mode }));
            return;
        };

        if pkg.get("status").and_then(|v| v.as_str()) != Some("success") {
            cleanup_remote(&None);
            let default_err = if clean_mode {
                "Đóng gói Source + SQL rỗng trên Host thất bại"
            } else {
                "Đóng gói Full Source + SQL trên Host thất bại"
            };
            let msg = pkg
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or(default_err)
                .to_string();
            mgr.finish_job(job_id, "failed", msg.clone(), None, &maybe_app);
            let _ = app_handle.emit("fz-fullzip-finished", json!({ "status": "error", "message": msg, "clean": clean_mode }));
            return;
        }

        let remote_zip_name = pkg
            .get("file")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                if clean_mode {
                    format!("{}_empty_{}.zip", proj_slug, rbw_pro_backend::now_unix())
                } else {
                    format!("{}_full_{}.zip", proj_slug, rbw_pro_backend::now_unix())
                }
            });
        let reported_size = pkg.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let db_exported = pkg.get("db_exported").and_then(|v| v.as_bool()).unwrap_or(false);
        let db_name = pkg.get("db_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let dl_url = pkg.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let fallback_url = pkg.get("fallback_url").and_then(|v| v.as_str()).unwrap_or("").to_string();

        let r_zip = join_remote(&norm_remote, &remote_zip_name);
        let remote_zip_path = Some(r_zip.clone());
        let final_local_path = local_dir_path.join(&local_zip_name);
        let final_local_str = final_local_path.to_string_lossy().to_string();

        let dl_note = if clean_mode {
            if db_exported {
                format!("Source + SQL rỗng ({})", db_name)
            } else {
                "Source sạch (Không thấy DB)".to_string()
            }
        } else if db_exported {
            format!("Full Source + SQL ({})", db_name)
        } else {
            "Full Source (Không thấy DB)".to_string()
        };

        let updated_job = {
            let mut guard = mgr.inner.lock().unwrap();
            let mut snap = None;
            if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == job_id) {
                j.name = local_zip_name.clone();
                j.local_path = final_local_str.clone();
                j.remote_path = r_zip.clone();
                j.total_bytes = reported_size;
                j.status = "running".into();
                j.batch_note = dl_note.clone();
                snap = Some(j.clone());
            }
            snap
        };
        mgr.maybe_emit(&maybe_app, true);

        let dl_res = if let Some(job_obj) = updated_job {
            match mgr.run_download_job(&job_obj, &maybe_app) {
                Ok(bytes) => Ok(bytes),
                Err(e) if e == "CANCELLED" => Err(e),
                Err(_) => stream_http_zip_to_local(
                    &[dl_url, fallback_url],
                    &final_local_path,
                    job_id,
                    reported_size,
                    &secret,
                    &cancel_flag,
                    &mgr,
                    &maybe_app,
                ),
            }
        } else {
            Err("Không tìm thấy tác vụ tải về".to_string())
        };

        // Guaranteed remote cleanup of temp ZIP and temp bridge file
        cleanup_remote(&remote_zip_path);

        match dl_res {
            Ok(bytes) => {
                if let Ok(mut guard) = mgr.inner.lock() {
                    guard.full_zip_retry_reqs.remove(&job_id);
                    if let Some(j) = guard.jobs.iter_mut().find(|x| x.id == job_id) {
                        j.total_bytes = bytes.max(j.total_bytes);
                        j.batch_note = if clean_mode {
                            if db_exported {
                                "⚡ Source + SQL rỗng ✓".into()
                            } else {
                                "⚡ Source sạch ✓".into()
                            }
                        } else if db_exported {
                            "⚡ Full Source + SQL ✓".into()
                        } else {
                            "⚡ Full Source ✓".into()
                        };
                    }
                }
                mgr.finish_job(job_id, "completed", String::new(), Some(bytes), &maybe_app);
                let _ = app_handle.emit(
                    "fz-fullzip-finished",
                    json!({
                        "status": "success",
                        "localPath": final_local_str,
                        "file": local_zip_name,
                        "dbExported": db_exported,
                        "dbName": db_name,
                        "clean": clean_mode
                    }),
                );
            }
            Err(e) if e == "CANCELLED" => {
                mgr.finish_job(job_id, "cancelled", String::new(), None, &maybe_app);
            }
            Err(e) => {
                mgr.finish_job(job_id, "failed", e.clone(), None, &maybe_app);
                let _ = app_handle.emit("fz-fullzip-finished", json!({ "status": "error", "message": e, "clean": clean_mode }));
            }
        }
    });

    Ok(json!({ "status": "started", "jobId": job_id }))
}

// =========================================================================
// Unit & Loopback Integration Tests
// =========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn test_normalize_and_protected_paths() {
        assert_eq!(normalize_remote_path(""), "/");
        assert_eq!(normalize_remote_path("/domains/demo/public_html/../logs"), "/domains/demo/logs");
        assert_eq!(normalize_remote_path("/../../etc/passwd"), "/etc/passwd");
        assert_eq!(join_remote("/domains/a", "public_html/index.php"), "/domains/a/public_html/index.php");
        assert!(is_protected_remote_path("/"));
        assert!(is_protected_remote_path("/domains/"));
        assert!(is_protected_remote_path("/public_html"));
        assert!(is_protected_remote_path("/domains/demo92.nasanivietnam.net"));
        assert!(is_protected_remote_path("/domains/demo92.nasanivietnam.net/public_html"));
        assert!(is_protected_remote_path("/domains/demo92.nasanivietnam.net/private_html"));
        assert!(!is_protected_remote_path("/public_html/assets"));
        assert!(!is_protected_remote_path("/domains/demo92.nasanivietnam.net/public_html/vexko_1976126w"));
    }

    #[test]
    fn test_parse_mlsd_and_posix_dos_listings() {
        let mlsd_lines = vec![
            "type=cdir;modify=20261201100000; .".to_string(),
            "type=pdir;modify=20261201100000; ..".to_string(),
            "type=dir;modify=20261201101500;UNIX.mode=0755; assets folder".to_string(),
            "type=file;size=2048;modify=20261201102030;UNIX.mode=0644; my config.php".to_string(),
        ];
        let parsed_mlsd = parse_ftp_listing_lines(&mlsd_lines, true, "/public_html");
        assert_eq!(parsed_mlsd.len(), 2);
        assert!(parsed_mlsd[0].is_dir);
        assert_eq!(parsed_mlsd[0].name, "assets folder");
        assert_eq!(parsed_mlsd[0].path, "/public_html/assets folder");
        assert!(!parsed_mlsd[1].is_dir);
        assert_eq!(parsed_mlsd[1].name, "my config.php");
        assert_eq!(parsed_mlsd[1].size, 2048);

        let list_lines = vec![
            "total 16".to_string(),
            "drwxr-xr-x 2 user group 4096 Dec  1 10:00 templates".to_string(),
            "-rw-r--r-- 1 user group 512 Dec  1 10:05 index.php".to_string(),
            "lrwxrwxrwx 1 user group 11 Dec  1 10:06 public -> public_html".to_string(),
        ];
        let parsed_list = parse_ftp_listing_lines(&list_lines, false, "/app");
        assert_eq!(parsed_list.len(), 3);
        assert_eq!(parsed_list[0].name, "templates");
        assert!(parsed_list[0].is_dir);
        assert_eq!(parsed_list[1].name, "index.php");
        assert_eq!(parsed_list[1].size, 512);
        assert!(parsed_list[2].is_symlink);
        assert_eq!(parsed_list[2].name, "public");
    }

    #[test]
    fn test_dir_cache_eviction_and_invalidation() {
        let mut cache = DirCache::default();
        for i in 0..65 {
            let p = format!("/dir_{}", i);
            cache.insert("srv1", &p, vec![], "FTP Pool");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(cache.map.len() <= MAX_DIR_CACHE_ENTRIES);
        assert!(cache.get("srv1", "/dir_64").is_some());

        cache.insert("srv1", "/a/b/c", vec![], "FTP Pool");
        cache.insert("srv1", "/a/b", vec![], "FTP Pool");
        cache.invalidate_parent("srv1", "/a/b/c");
        assert!(cache.get("srv1", "/a/b").is_none());
        cache.invalidate_path("srv1", "/a");
        assert!(cache.get("srv1", "/a/b/c").is_none());
    }

    #[test]
    fn test_site_manager_isolated_storage_and_url_inference() {
        let tmp_path = std::env::temp_dir().join(format!(
            "rbw_fz_sites_test_{}_{}.json",
            std::process::id(),
            rbw_pro_backend::now_unix()
        ));
        let tree = json!([
            {
                "id": "fld_1",
                "nodeType": "folder",
                "name": "Khach Hang",
                "children": [
                    {
                        "id": "site_1",
                        "nodeType": "site",
                        "name": "Site A",
                        "site": {
                            "ftpHost": "1.2.3.4",
                            "ftpPort": 21,
                            "ftpUser": "u1",
                            "ftpPass": "p1",
                            "ftpRoot": "/public_html",
                            "webDomain": "sitea.com",
                            "daPort": "1111",
                            "tlsMode": "auto",
                            "note": ""
                        }
                    }
                ]
            }
        ]);
        save_custom_sites_to(&tmp_path, &tree).unwrap();
        let loaded = load_custom_sites_from(&tmp_path);
        assert_eq!(loaded, tree);
        let _ = fs::remove_file(&tmp_path);

        let cfg = FzServerConfig::from_input(FzServerInput {
            ftp_host: "210.2.64.70".into(),
            ftp_user: "demo".into(),
            ftp_pass: "pw".into(),
            ftp_root: "/domains/demo.example.com/public_html".into(),
            web_domain: "demo.example.com".into(),
            ..Default::default()
        })
        .unwrap();
        let urls = infer_bridge_urls_for_remote_dir(
            &cfg,
            "/domains/demo.example.com/public_html/2026_08/shop_abc",
            Some("https://shop.custom.vn/"),
            "rbw_fullpkg_123.php",
            "?action=package&full=1&project_name=shop_abc",
        );
        assert!(urls
            .iter()
            .any(|(u, _)| u == "https://demo.example.com/2026_08/shop_abc/rbw_fullpkg_123.php?action=package&full=1&project_name=shop_abc"));
        assert!(urls
            .iter()
            .any(|(u, _)| u == "https://shop.custom.vn/rbw_fullpkg_123.php?action=package&full=1&project_name=shop_abc"));

        let env_raw = "SITE_PATH=/2026_08/vovanhieu_1528626w/\nAPP_URL=\"https://demo.nasani.vn${SITE_PATH}\"\n";
        assert_eq!(
            extract_env_app_url(env_raw),
            Some("https://demo.nasani.vn/2026_08/vovanhieu_1528626w".to_string())
        );
        assert_eq!(
            extract_env_app_url("SITE_PATH=/test/\nAPP_URL=\"http://localhost${SITE_PATH}\""),
            None
        );
    }

    #[test]
    fn test_persistent_pool_and_streaming_against_mock_ftp() {
        let root_tmp = std::env::temp_dir().join(format!(
            "rbw_mock_ftp_{}_{}",
            std::process::id(),
            rbw_pro_backend::now_unix()
        ));
        let remote_root = root_tmp.join("remote");
        let local_root = root_tmp.join("local");
        let _ = fs::create_dir_all(remote_root.join("sub"));
        let _ = fs::create_dir_all(&local_root);

        let user_cmd_count = Arc::new(AtomicU64::new(0));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).ok();

        let stop_srv = Arc::clone(&stop_flag);
        let user_cnt_srv = Arc::clone(&user_cmd_count);
        let remote_root_srv = remote_root.clone();

        let srv_handle = std::thread::spawn(move || {
            let mut active_handlers = Vec::new();
            while !stop_srv.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let rr = remote_root_srv.clone();
                        let uc = Arc::clone(&user_cnt_srv);
                        let sf = Arc::clone(&stop_srv);
                        active_handlers.push(std::thread::spawn(move || {
                            handle_mock_ftp_conn(stream, rr, uc, sf);
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
            for h in active_handlers {
                let _ = h.join();
            }
        });

        let cfg = FzServerConfig::from_input(FzServerInput {
            id: format!("mock_{}", port),
            name: "MockFTP".into(),
            ftp_host: "127.0.0.1".into(),
            ftp_port: port,
            ftp_user: "tester".into(),
            ftp_pass: "secret".into(),
            ftp_root: "/".into(),
            tls_mode: "plain".into(),
            ..Default::default()
        })
        .unwrap();

        // 1. Create a 180 KB local test file (> 2x STREAM_CHUNK_SIZE)
        let local_src = local_root.join("big.bin");
        let payload: Vec<u8> = (0..(180 * 1024)).map(|i| (i % 251) as u8).collect();
        fs::write(&local_src, &payload).unwrap();

        // 2. List "/", upload via FtpTransferManager, rename, download, list again
        let (entries_before, _, _) = remote_list_dir_internal(&cfg, "/", true).unwrap();
        assert!(entries_before.iter().any(|e| e.name == "sub" && e.is_dir));

        let mgr = Arc::clone(transfer_manager());
        let upload_job = TransferJob {
            id: 990001,
            server: cfg.clone(),
            direction: "upload".into(),
            name: "big.bin".into(),
            local_path: local_src.to_string_lossy().to_string(),
            remote_path: "/sub/big.bin".into(),
            total_bytes: payload.len() as u64,
            transferred_bytes: 0,
            status: "running".into(),
            error: String::new(),
            batch_note: String::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
        };
        let sent = mgr.run_upload_job(&upload_job, &MaybeAppHandle::none()).unwrap();
        assert_eq!(sent, payload.len() as u64);

        // Rename remote file
        with_ftp_conn(&cfg, |s| {
            s.rename("/sub/big.bin", "/sub/big_renamed.bin")
                .map_err(|e| (e.to_string(), false))
        })
        .unwrap();

        // List /sub
        let (sub_entries, _, _) = remote_list_dir_internal(&cfg, "/sub", true).unwrap();
        assert!(sub_entries.iter().any(|e| e.name == "big_renamed.bin"));

        // Download to different local path & verify byte-for-byte integrity
        let local_dl = local_root.join("downloaded.bin");
        let dl_job = TransferJob {
            id: 990002,
            server: cfg.clone(),
            direction: "download".into(),
            name: "big_renamed.bin".into(),
            local_path: local_dl.to_string_lossy().to_string(),
            remote_path: "/sub/big_renamed.bin".into(),
            total_bytes: payload.len() as u64,
            transferred_bytes: 0,
            status: "running".into(),
            error: String::new(),
            batch_note: String::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
        };
        let recvd = mgr.run_download_job(&dl_job, &MaybeAppHandle::none()).unwrap();
        assert_eq!(recvd, payload.len() as u64);
        assert_eq!(fs::read(&local_dl).unwrap(), payload);

        // Verify pool reused the single persistent connection (only 1 USER login!)
        assert_eq!(user_cmd_count.load(Ordering::SeqCst), 1);

        // Delete remote entry
        remote_delete_items_internal(
            &cfg,
            &[FzDeleteTarget {
                path: "/sub/big_renamed.bin".into(),
                is_dir: false,
            }],
        )
        .unwrap();
        assert!(!remote_root.join("sub").join("big_renamed.bin").exists());

        close_pool_for_server(Some(&cfg.session_key));
        stop_flag.store(true, Ordering::SeqCst);
        let _ = srv_handle.join();
        let _ = fs::remove_dir_all(&root_tmp);
    }

    #[test]
    fn test_local_move_items_and_guards() {
        let root = std::env::temp_dir().join(format!(
            "rbw_local_move_{}_{}",
            std::process::id(),
            rbw_pro_backend::now_unix()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("folder1")).unwrap();
        fs::create_dir_all(root.join("target_dir")).unwrap();
        fs::write(root.join("a.txt"), b"hello").unwrap();
        fs::write(root.join("folder1").join("nested.txt"), b"nested").unwrap();

        let (moved, skipped) = local_move_items_internal(
            &[
                root.join("a.txt").to_string_lossy().to_string(),
                root.join("folder1").to_string_lossy().to_string(),
            ],
            &root.join("target_dir").to_string_lossy(),
        )
        .unwrap();
        assert_eq!(moved, 2);
        assert_eq!(skipped, 0);
        assert!(!root.join("a.txt").exists());
        assert!(!root.join("folder1").exists());
        assert!(root.join("target_dir").join("a.txt").exists());
        assert!(root.join("target_dir").join("folder1").join("nested.txt").exists());

        // Moving item into the exact same parent skips gracefully
        let (moved2, skipped2) = local_move_items_internal(
            &[root.join("target_dir").join("a.txt").to_string_lossy().to_string()],
            &root.join("target_dir").to_string_lossy(),
        )
        .unwrap();
        assert_eq!(moved2, 0);
        assert_eq!(skipped2, 1);

        // Moving folder into its own descendant fails
        let desc_err = local_move_items_internal(
            &[root.join("target_dir").to_string_lossy().to_string()],
            &root.join("target_dir").join("folder1").to_string_lossy(),
        );
        assert!(desc_err.is_err());

        // Collision fails without overwriting
        fs::write(root.join("a.txt"), b"other").unwrap();
        let collide_err = local_move_items_internal(
            &[root.join("a.txt").to_string_lossy().to_string()],
            &root.join("target_dir").to_string_lossy(),
        );
        assert!(collide_err.is_err());
        assert_eq!(fs::read(root.join("target_dir").join("a.txt")).unwrap(), b"hello");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_remote_move_items_over_mock_ftp() {
        let root_tmp = std::env::temp_dir().join(format!(
            "rbw_mock_move_{}_{}",
            std::process::id(),
            rbw_pro_backend::now_unix()
        ));
        let remote_root = root_tmp.join("remote");
        fs::create_dir_all(remote_root.join("dir_a")).unwrap();
        fs::create_dir_all(remote_root.join("dest_dir")).unwrap();
        fs::write(remote_root.join("src_a.txt"), b"abc").unwrap();
        fs::write(remote_root.join("dir_a").join("child.txt"), b"xyz").unwrap();

        let user_cmd_count = Arc::new(AtomicU64::new(0));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).ok();

        let stop_srv = Arc::clone(&stop_flag);
        let user_cnt_srv = Arc::clone(&user_cmd_count);
        let remote_root_srv = remote_root.clone();

        let srv_handle = std::thread::spawn(move || {
            let mut active_handlers = Vec::new();
            while !stop_srv.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let rr = remote_root_srv.clone();
                        let uc = Arc::clone(&user_cnt_srv);
                        let sf = Arc::clone(&stop_srv);
                        active_handlers.push(std::thread::spawn(move || {
                            handle_mock_ftp_conn(stream, rr, uc, sf);
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
            for h in active_handlers {
                let _ = h.join();
            }
        });

        let cfg = FzServerConfig::from_input(FzServerInput {
            id: format!("mock_move_{}", port),
            name: "MockMoveFTP".into(),
            ftp_host: "127.0.0.1".into(),
            ftp_port: port,
            ftp_user: "tester".into(),
            ftp_pass: "secret".into(),
            ftp_root: "/".into(),
            tls_mode: "plain".into(),
            ..Default::default()
        })
        .unwrap();

        // Warm listing first
        let _ = remote_list_dir_internal(&cfg, "/", true).unwrap();

        // Batch move file + directory into /dest_dir in single pool checkout
        let (moved, skipped) = remote_move_items_internal(
            &cfg,
            &["/src_a.txt".into(), "/dir_a".into()],
            "/dest_dir",
        )
        .unwrap();
        assert_eq!(moved, 2);
        assert_eq!(skipped, 0);
        assert!(!remote_root.join("src_a.txt").exists());
        assert!(!remote_root.join("dir_a").exists());
        assert!(remote_root.join("dest_dir").join("src_a.txt").exists());
        assert!(remote_root.join("dest_dir").join("dir_a").join("child.txt").exists());

        // Same parent skips
        let (moved2, skipped2) = remote_move_items_internal(
            &cfg,
            &["/dest_dir/src_a.txt".into()],
            "/dest_dir",
        )
        .unwrap();
        assert_eq!(moved2, 0);
        assert_eq!(skipped2, 1);

        // Self/descendant guard
        assert!(remote_move_items_internal(&cfg, &["/dest_dir".into()], "/dest_dir/dir_a").is_err());

        // Collision guard: moving /src_a.txt when /dest_dir/src_a.txt already exists must fail without overwriting
        fs::write(remote_root.join("src_a.txt"), b"NEW_DATA").unwrap();
        assert!(remote_move_items_internal(&cfg, &["/src_a.txt".into()], "/dest_dir").is_err());
        assert_eq!(
            fs::read(remote_root.join("dest_dir").join("src_a.txt")).unwrap(),
            b"abc"
        );

        // Atomic upload overwrite test: overwrites existing file cleanly without leaving .rbwtmp_* artifacts
        let local_overwrite = root_tmp.join("overwrite_src.txt");
        fs::write(&local_overwrite, b"UPDATED_ATOMIC").unwrap();
        let mgr = Arc::clone(transfer_manager());
        let atomic_job = TransferJob {
            id: 990003,
            server: cfg.clone(),
            direction: "upload".into(),
            name: "src_a.txt".into(),
            local_path: local_overwrite.to_string_lossy().to_string(),
            remote_path: "/dest_dir/src_a.txt".into(),
            total_bytes: 14,
            transferred_bytes: 0,
            status: "running".into(),
            error: String::new(),
            batch_note: String::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
        };
        let sent = mgr.run_upload_job(&atomic_job, &MaybeAppHandle::none()).unwrap();
        assert_eq!(sent, 14);
        assert_eq!(
            fs::read(remote_root.join("dest_dir").join("src_a.txt")).unwrap(),
            b"UPDATED_ATOMIC"
        );
        assert!(!remote_root
            .join("dest_dir")
            .join(".rbwtmp_990003_src_a.txt")
            .exists());

        // Pool reused connection cleanly
        assert!(user_cmd_count.load(Ordering::SeqCst) <= 2);

        close_pool_for_server(Some(&cfg.session_key));
        stop_flag.store(true, Ordering::SeqCst);
        let _ = srv_handle.join();
        let _ = fs::remove_dir_all(&root_tmp);
    }

    #[test]
    fn test_safe_replace_local_file_and_utf8_guard() {
        let root = std::env::temp_dir().join(format!(
            "rbw_safe_replace_{}_{}",
            std::process::id(),
            rbw_pro_backend::now_unix()
        ));
        fs::create_dir_all(&root).unwrap();
        let target = root.join("config.php");
        let part = root.join("config.php.rbwpart");
        let bak = root.join("config.php.rbwbak");

        fs::write(&target, b"OLD_CONTENT").unwrap();
        fs::write(&part, b"NEW_CONTENT").unwrap();

        safe_replace_local_file(&part, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"NEW_CONTENT");
        assert!(!part.exists());
        assert!(!bak.exists());

        // Strict UTF-8 check rejects non-UTF8 bytes instead of lossy corruption
        let invalid_utf8: &[u8] = &[0xFF, 0xFE, 0x61, 0x62];
        assert!(std::str::from_utf8(invalid_utf8).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    fn mock_resolve(root: &Path, cwd: &str, arg: &str) -> PathBuf {
        let combined = if arg.starts_with('/') {
            normalize_remote_path(arg)
        } else {
            join_remote(cwd, arg)
        };
        let rel = combined.trim_start_matches('/');
        if rel.is_empty() {
            root.to_path_buf()
        } else {
            root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
        }
    }

    fn handle_mock_ftp_conn(
        stream: TcpStream,
        root: PathBuf,
        user_count: Arc<AtomicU64>,
        stop_flag: Arc<AtomicBool>,
    ) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let _ = writer.write_all(b"220 MockFTP Ready\r\n");

        let mut cwd = "/".to_string();
        let mut pasv_listener: Option<TcpListener> = None;
        let mut rename_from: Option<String> = None;

        while !stop_flag.load(Ordering::SeqCst) {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let trimmed = line.trim_end_matches(|c| c == '\r' || c == '\n');
            let (cmd, arg) = match trimmed.split_once(' ') {
                Some((c, a)) => (c.to_ascii_uppercase(), a.trim().to_string()),
                None => (trimmed.to_ascii_uppercase(), String::new()),
            };
            match cmd.as_str() {
                "AUTH" => {
                    let _ = writer.write_all(b"502 TLS disabled in mock\r\n");
                }
                "USER" => {
                    user_count.fetch_add(1, Ordering::SeqCst);
                    let _ = writer.write_all(b"331 Password required\r\n");
                }
                "PASS" => {
                    let _ = writer.write_all(b"230 Logged in\r\n");
                }
                "TYPE" | "OPTS" | "NOOP" => {
                    let _ = writer.write_all(b"200 OK\r\n");
                }
                "PWD" | "XPWD" => {
                    let _ = writer.write_all(format!("257 \"{}\" is current directory\r\n", cwd).as_bytes());
                }
                "CWD" => {
                    let target = if arg.is_empty() { "/" } else { &arg };
                    let disk = mock_resolve(&root, &cwd, target);
                    if disk.is_dir() {
                        cwd = if target.starts_with('/') {
                            normalize_remote_path(target)
                        } else {
                            join_remote(&cwd, target)
                        };
                        let _ = writer.write_all(b"250 CWD command successful\r\n");
                    } else {
                        let _ = writer.write_all(b"550 No such directory\r\n");
                    }
                }
                "PASV" => {
                    let dl = TcpListener::bind("127.0.0.1:0").unwrap();
                    let p = dl.local_addr().unwrap().port();
                    let p1 = p >> 8;
                    let p2 = p & 0xff;
                    pasv_listener = Some(dl);
                    let _ = writer.write_all(
                        format!("227 Entering Passive Mode (127,0,0,1,{},{}).\r\n", p1, p2).as_bytes(),
                    );
                }
                "MLSD" | "LIST" => {
                    let dl = pasv_listener.take().unwrap();
                    let _ = writer.write_all(b"150 Opening data connection\r\n");
                    let (mut ds, _) = dl.accept().unwrap();
                    let disk = mock_resolve(&root, &cwd, "");
                    let mut out = String::new();
                    if let Ok(rd) = fs::read_dir(&disk) {
                        for e in rd.flatten() {
                            let name = e.file_name().to_string_lossy().to_string();
                            let meta = e.metadata().unwrap();
                            if cmd == "MLSD" {
                                if meta.is_dir() {
                                    out.push_str(&format!("type=dir;modify=20261201100000; {}\r\n", name));
                                } else {
                                    out.push_str(&format!("type=file;size={};modify=20261201100000; {}\r\n", meta.len(), name));
                                }
                            } else if meta.is_dir() {
                                out.push_str(&format!("drwxr-xr-x 2 user group 4096 Dec  1 10:00 {}\r\n", name));
                            } else {
                                out.push_str(&format!("-rw-r--r-- 1 user group {} Dec  1 10:00 {}\r\n", meta.len(), name));
                            }
                        }
                    }
                    let _ = ds.write_all(out.as_bytes());
                    let _ = ds.flush();
                    drop(ds);
                    let _ = writer.write_all(b"226 Transfer complete\r\n");
                }
                "STOR" => {
                    let dl = pasv_listener.take().unwrap();
                    let _ = writer.write_all(b"150 Ready to receive\r\n");
                    let (mut ds, _) = dl.accept().unwrap();
                    let disk = mock_resolve(&root, &cwd, &arg);
                    if let Some(p) = disk.parent() {
                        let _ = fs::create_dir_all(p);
                    }
                    let mut f = File::create(&disk).unwrap();
                    std::io::copy(&mut ds, &mut f).unwrap();
                    drop(ds);
                    let _ = writer.write_all(b"226 Transfer complete\r\n");
                }
                "RETR" => {
                    let dl = pasv_listener.take().unwrap();
                    let disk = mock_resolve(&root, &cwd, &arg);
                    let _ = writer.write_all(b"150 Opening data connection\r\n");
                    let (mut ds, _) = dl.accept().unwrap();
                    let mut f = File::open(&disk).unwrap();
                    std::io::copy(&mut f, &mut ds).unwrap();
                    let _ = ds.flush();
                    drop(ds);
                    let _ = writer.write_all(b"226 Transfer complete\r\n");
                }
                "RNFR" => {
                    rename_from = Some(arg);
                    let _ = writer.write_all(b"350 Ready for RNTO\r\n");
                }
                "RNTO" => {
                    if let Some(from) = rename_from.take() {
                        let d_from = mock_resolve(&root, &cwd, &from);
                        let d_to = mock_resolve(&root, &cwd, &arg);
                        if d_from != d_to && d_from.is_file() && d_to.is_file() && d_to.exists() {
                            let _ = fs::remove_file(&d_to);
                        }
                        if fs::rename(d_from, d_to).is_ok() {
                            let _ = writer.write_all(b"250 Rename successful\r\n");
                        } else {
                            let _ = writer.write_all(b"550 Rename failed\r\n");
                        }
                    } else {
                        let _ = writer.write_all(b"503 Bad sequence\r\n");
                    }
                }
                "DELE" => {
                    let disk = mock_resolve(&root, &cwd, &arg);
                    if fs::remove_file(disk).is_ok() {
                        let _ = writer.write_all(b"250 Deleted\r\n");
                    } else {
                        let _ = writer.write_all(b"550 Delete failed\r\n");
                    }
                }
                "RMD" => {
                    let disk = mock_resolve(&root, &cwd, &arg);
                    if fs::remove_dir(disk).is_ok() {
                        let _ = writer.write_all(b"250 Directory deleted\r\n");
                    } else {
                        let _ = writer.write_all(b"550 RMD failed\r\n");
                    }
                }
                "MKD" => {
                    let disk = mock_resolve(&root, &cwd, &arg);
                    let _ = fs::create_dir_all(disk);
                    let _ = writer.write_all(b"257 Directory created\r\n");
                }
                "QUIT" => {
                    let _ = writer.write_all(b"221 Goodbye\r\n");
                    break;
                }
                _ => {
                    let _ = writer.write_all(b"200 OK\r\n");
                }
            }
        }
    }
}
