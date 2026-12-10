use crate::{services, MainWindow};
use serde::{Deserialize, Serialize};
use slint::{SharedString, Weak};
use std::fs::{self, File};
use std::io::{Read, Write};
use zip::ZipArchive;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseVersionEntry {
    pub version: String,
    pub edition_label: String,
    pub published_at: String,
    pub release_notes: String,
    pub download_url: String,
    pub asset_download_url: Option<String>,
    pub is_current: bool,
    pub is_newer: bool,
    pub is_latest: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_notes: String,
    pub download_url: String,
    pub published_at: String,
    pub asset_name: Option<String>,
    pub asset_download_url: Option<String>,
    pub asset_size: Option<u64>,
    pub versions: Vec<ReleaseVersionEntry>,
}

const MIN_RELEASE_FLOOR: &str = "2.0.1";

fn parse_version_numbers(v: &str) -> Vec<u64> {
    v.trim_start_matches('v')
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|s| s.parse::<u64>().ok())
        .collect()
}

pub fn is_version_newer(latest: &str, current: &str) -> bool {
    let l_nums = parse_version_numbers(latest);
    let c_nums = parse_version_numbers(current);
    if l_nums.is_empty() || c_nums.is_empty() {
        return false;
    }
    for (l, c) in l_nums.iter().zip(c_nums.iter()) {
        if l > c {
            return true;
        }
        if l < c {
            return false;
        }
    }
    l_nums.len() > c_nums.len()
}

fn is_version_at_least(ver: &str, floor: &str) -> bool {
    let v_nums = parse_version_numbers(ver);
    let f_nums = parse_version_numbers(floor);
    !v_nums.is_empty() && (v_nums == f_nums || is_version_newer(ver, floor))
}

fn extract_release_asset(val: &serde_json::Value) -> (Option<String>, Option<String>, Option<u64>) {
    let mut asset_name = None;
    let mut asset_download_url = None;
    let mut asset_size = None;
    let is_macos = cfg!(target_os = "macos");
    let arch = std::env::consts::ARCH;

    if let Some(assets) = val.get("assets").and_then(|a| a.as_array()) {
        for asset in assets {
            let name = asset.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let lower = name.to_lowercase();

            if is_macos {
                let is_mac_pkg = lower.ends_with(".dmg")
                    || lower.ends_with(".app.tar.gz")
                    || lower.ends_with(".tar.gz");
                if is_mac_pkg {
                    let match_arch = if arch == "aarch64" {
                        lower.contains("aarch64") || lower.contains("arm64") || lower.contains("apple")
                    } else {
                        lower.contains("x86_64") || lower.contains("x64") || lower.contains("intel")
                    };
                    if match_arch || asset_download_url.is_none() {
                        asset_name = Some(name.to_string());
                        asset_download_url = asset
                            .get("browser_download_url")
                            .and_then(|u| u.as_str())
                            .map(|s| s.to_string());
                        asset_size = asset.get("size").and_then(|s| s.as_u64());
                        if match_arch {
                            break;
                        }
                    }
                }
            } else if lower.ends_with(".exe") || lower.ends_with(".zip") {
                asset_name = Some(name.to_string());
                asset_download_url = asset
                    .get("browser_download_url")
                    .and_then(|u| u.as_str())
                    .map(|s| s.to_string());
                asset_size = asset.get("size").and_then(|s| s.as_u64());
                if lower.ends_with(".exe") {
                    break;
                }
            }
        }
    }
    (asset_name, asset_download_url, asset_size)
}

pub fn check_github_update_blocking() -> ReleaseInfo {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let client = reqwest::blocking::Client::builder()
        .user_agent("RBWStudio-App")
        .timeout(std::time::Duration::from_secs(10))
        .build();

    if let Ok(client) = client {
        let mut raw_list: Vec<serde_json::Value> = Vec::new();

        if let Ok(resp) = client
            .get("https://api.github.com/repos/rambowoon/RBWStudio/releases?per_page=30")
            .send()
        {
            if resp.status().is_success() {
                if let Ok(list) = resp.json::<Vec<serde_json::Value>>() {
                    raw_list = list;
                }
            }
        }

        if raw_list.is_empty() {
            if let Ok(resp) = client
                .get("https://api.github.com/repos/rambowoon/RBWStudio/releases/latest")
                .send()
            {
                if resp.status().is_success() {
                    if let Ok(val) = resp.json::<serde_json::Value>() {
                        raw_list.push(val);
                    }
                }
            }
        }

        let mut versions: Vec<ReleaseVersionEntry> = Vec::new();
        let mut first_release_meta: Option<(String, String, String, String, Option<String>, Option<String>, Option<u64>)> = None;

        for val in &raw_list {
            if val.get("draft").and_then(|v| v.as_bool()).unwrap_or(false) {
                continue;
            }
            let tag = val
                .get("tag_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim_start_matches('v')
                .trim()
                .to_string();
            if tag.is_empty() || !is_version_at_least(&tag, MIN_RELEASE_FLOOR) {
                continue;
            }
            let notes = val
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("Phiên bản từ GitHub Releases.")
                .to_string();
            let html_url = val
                .get("html_url")
                .and_then(|v| v.as_str())
                .unwrap_or("https://github.com/rambowoon/RBWStudio/releases")
                .to_string();
            let pub_at = val
                .get("published_at")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let (asset_name, asset_download_url, asset_size) = extract_release_asset(val);
            let major = parse_version_numbers(&tag).into_iter().next().unwrap_or(3);
            let edition_label = if major >= 3 {
                "Slint Native".to_string()
            } else {
                "Tauri Classic".to_string()
            };
            let is_current = parse_version_numbers(&tag) == parse_version_numbers(&current);
            let is_newer = is_version_newer(&tag, &current);
            let is_latest = versions.is_empty();

            if first_release_meta.is_none() {
                first_release_meta = Some((
                    tag.clone(),
                    notes.clone(),
                    html_url.clone(),
                    pub_at.clone(),
                    asset_name.clone(),
                    asset_download_url.clone(),
                    asset_size,
                ));
            }

            versions.push(ReleaseVersionEntry {
                version: tag,
                edition_label,
                published_at: pub_at.chars().take(10).collect(),
                release_notes: notes,
                download_url: html_url,
                asset_download_url,
                is_current,
                is_newer,
                is_latest,
            });
        }

        if let Some((tag, notes, html_url, pub_at, asset_name, asset_download_url, asset_size)) = first_release_meta {
            if !versions.iter().any(|v| v.is_current) {
                let major = parse_version_numbers(&current).into_iter().next().unwrap_or(3);
                versions.push(ReleaseVersionEntry {
                    version: current.clone(),
                    edition_label: if major >= 3 { "Slint Native".to_string() } else { "Tauri Classic".to_string() },
                    published_at: "".to_string(),
                    release_notes: "Phiên bản hiện đang chạy trên máy.".to_string(),
                    download_url: "https://github.com/rambowoon/RBWStudio/releases".to_string(),
                    asset_download_url: None,
                    is_current: true,
                    is_newer: false,
                    is_latest: false,
                });
            }
            versions.sort_by(|a, b| {
                b.is_current
                    .cmp(&a.is_current)
                    .then_with(|| parse_version_numbers(&b.version).cmp(&parse_version_numbers(&a.version)))
            });
            let has_update = is_version_newer(&tag, &current);
            return ReleaseInfo {
                current_version: current,
                latest_version: tag,
                has_update,
                release_notes: notes,
                download_url: html_url,
                published_at: pub_at,
                asset_name,
                asset_download_url,
                asset_size,
                versions,
            };
        }
    }

    ReleaseInfo {
        current_version: current.clone(),
        latest_version: current,
        has_update: false,
        release_notes: "Không thể kết nối GitHub hoặc chưa có bản phát hành nào từ v2.0.1 trở lên.".to_string(),
        download_url: "https://github.com/rambowoon/RBWStudio/releases".to_string(),
        published_at: "".to_string(),
        asset_name: None,
        asset_download_url: None,
        asset_size: None,
        versions: Vec::new(),
    }
}

pub fn download_and_apply_update_async(weak: Weak<MainWindow>, download_url: String) {
    std::thread::spawn(move || {
        let emit_progress = |pct: u8, st: &str, done: bool, err: &str| {
            let st_s = if err.is_empty() { st.to_string() } else { format!("{} ({})", st, err) };
            let w_ui = weak.clone();
            let _ = w_ui.upgrade_in_event_loop(move |win| {
                win.set_update_percent(pct as f32);
                win.set_update_progress_status(SharedString::from(st_s));
                win.set_is_updating(!done);
                if done && pct == 100 {
                    win.set_update_ready_restart(true);
                }
            });
        };

        emit_progress(2, "Đang kết nối GitHub Releases...", false, "");

        let client = match reqwest::blocking::Client::builder()
            .user_agent("RBWStudio-Updater")
            .timeout(std::time::Duration::from_secs(300))
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                emit_progress(0, "Lỗi khởi tạo mạng", true, &e.to_string());
                return;
            }
        };

        let mut resp = match client.get(&download_url).send() {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                emit_progress(0, "Lỗi tải về", true, &format!("HTTP {}", r.status()));
                return;
            }
            Err(e) => {
                emit_progress(0, "Lỗi kết nối", true, &e.to_string());
                return;
            }
        };

        let total_size = resp.content_length().unwrap_or(0);
        let temp_dir = std::env::temp_dir().join("rbwstudio_update");
        let _ = fs::create_dir_all(&temp_dir);
        let temp_file_path = temp_dir.join("update_package.bin");

        let mut file = match File::create(&temp_file_path) {
            Ok(f) => f,
            Err(e) => {
                emit_progress(0, "Lỗi ghi đĩa", true, &e.to_string());
                return;
            }
        };

        let mut downloaded: u64 = 0;
        let mut buffer = [0u8; 64 * 1024];
        let mut last_percent: u8 = 5;

        loop {
            match resp.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(e) = file.write_all(&buffer[..n]) {
                        emit_progress(0, "Lỗi ghi đĩa", true, &e.to_string());
                        return;
                    }
                    downloaded += n as u64;
                    if total_size > 0 {
                        let pct = (5 + ((downloaded as f64 / total_size as f64) * 75.0) as u8).min(80);
                        if pct > last_percent {
                            last_percent = pct;
                            emit_progress(
                                pct,
                                &format!(
                                    "Đang tải: {:.1} MB / {:.1} MB ({}%)",
                                    downloaded as f64 / 1_048_576.0,
                                    total_size as f64 / 1_048_576.0,
                                    pct
                                ),
                                false,
                                "",
                            );
                        }
                    }
                }
                Err(e) => {
                    emit_progress(0, "Lỗi tải về", true, &e.to_string());
                    return;
                }
            }
        }
        drop(file);

        emit_progress(85, "Đang xử lý gói cài đặt...", false, "");

        #[cfg(target_os = "macos")]
        {
            let lower_url = download_url.to_lowercase();
            if lower_url.ends_with(".dmg") {
                let _ = std::process::Command::new("open").arg(&temp_file_path).spawn();
                emit_progress(100, "Đã mở DMG! Kéo RBWStudio vào Applications để hoàn tất.", true, "");
                return;
            } else if lower_url.ends_with(".tar.gz") || lower_url.ends_with(".tgz") {
                let status = std::process::Command::new("tar")
                    .args(["-xzf", &temp_file_path.to_string_lossy(), "-C", "/Applications"])
                    .status();
                if let Ok(st) = status {
                    if st.success() {
                        let _ = std::process::Command::new("codesign")
                            .args(["--force", "--deep", "-s", "-", "/Applications/RBWStudio.app"])
                            .status();
                        let _ = fs::remove_file(&temp_file_path);
                        emit_progress(100, "Cập nhật thành công! Hãy nhấn Khởi động lại ứng dụng.", true, "");
                        return;
                    }
                }
                let _ = std::process::Command::new("open").arg(&temp_file_path).spawn();
                emit_progress(100, "Đã tải xong gói cập nhật macOS!", true, "");
                return;
            }
        }

        let current_exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                emit_progress(0, "Lỗi hệ thống", true, &e.to_string());
                return;
            }
        };

        let is_zip = download_url.to_lowercase().ends_with(".zip");
        let new_binary_path = if is_zip {
            emit_progress(88, "Đang giải nén tập tin...", false, "");
            let zip_file = match File::open(&temp_file_path) {
                Ok(f) => f,
                Err(e) => {
                    emit_progress(0, "Lỗi mở file", true, &e.to_string());
                    return;
                }
            };
            let mut archive = match ZipArchive::new(zip_file) {
                Ok(a) => a,
                Err(e) => {
                    emit_progress(0, "Lỗi giải nén", true, &e.to_string());
                    return;
                }
            };
            let extracted_exe = temp_dir.join("RBWStudio_extracted.exe");
            let mut found_exe = false;
            for i in 0..archive.len() {
                if let Ok(mut item) = archive.by_index(i) {
                    if item.name().to_lowercase().ends_with(".exe") {
                        if let Ok(mut out_f) = File::create(&extracted_exe) {
                            let _ = std::io::copy(&mut item, &mut out_f);
                            found_exe = true;
                            break;
                        }
                    }
                }
            }
            if !found_exe {
                emit_progress(0, "Lỗi gói cập nhật", true, "Không tìm thấy .exe trong zip");
                return;
            }
            extracted_exe
        } else {
            temp_file_path.clone()
        };

        emit_progress(95, "Đang áp dụng bản cập nhật mới...", false, "");
        let old_exe = current_exe.with_extension("exe.old");
        if old_exe.exists() {
            let _ = fs::remove_file(&old_exe);
        }
        if let Err(e) = fs::rename(&current_exe, &old_exe) {
            emit_progress(0, "Lỗi ghi đè", true, &e.to_string());
            return;
        }
        if let Err(e) = fs::copy(&new_binary_path, &current_exe) {
            let _ = fs::rename(&old_exe, &current_exe);
            emit_progress(0, "Lỗi cài đặt", true, &e.to_string());
            return;
        }
        let _ = fs::remove_file(&temp_file_path);

        emit_progress(100, "Cập nhật hoàn tất! Hãy nhấn Khởi động lại ứng dụng.", true, "");
    });
}

pub fn restart_app() {
    std::thread::spawn(|| {
        let _ = services::stop_web_service();
        let _ = services::stop_php_service();
        let _ = services::stop_mysql_service();

        if let Ok(exe_path) = std::env::current_exe() {
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                const DETACHED_PROCESS: u32 = 0x00000008;
                let _ = std::process::Command::new(exe_path)
                    .creation_flags(DETACHED_PROCESS)
                    .spawn();
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = std::process::Command::new(exe_path).spawn();
            }
        }
        let _ = slint::invoke_from_event_loop(|| {
            let _ = slint::quit_event_loop();
        });
    });
}
