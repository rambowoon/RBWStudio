#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge_security;
mod color_picker;
mod config;
mod db;
mod deploy;
mod downloads;
mod fonts;
mod ftp_explorer;
mod mail;
mod pro_tools;
mod rbw_pro_backend;
mod services;
mod sites;

use config::{AppSettings, DemoGlobalConfig};
use deploy::DeployInitData;
use downloads::DownloadItem;
use fonts::{GoogleFontItem, InstalledFontInfo, LocalFontFamily, LocalFontVariant};
use mail::CaughtEmail;
use serde::{Deserialize, Serialize};
use services::ServiceStatus;
use sites::SiteInfo;
use std::fs::{self, File};
use std::io::{Read, Write};
use zip::ZipArchive;
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WindowEvent,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitialAppState {
    pub settings: AppSettings,
    pub demo_config: DemoGlobalConfig,
    pub status: ServiceStatus,
    pub sites: Vec<SiteInfo>,
    pub emails: Vec<CaughtEmail>,
    pub store_items: Vec<DownloadItem>,
    pub os_platform: String,
    pub app_version: String,
}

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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgressEvent {
    pub percent: u8,
    pub status: String,
    pub done: bool,
    pub error: String,
}

#[tauri::command]
async fn get_initial_state(app: AppHandle) -> InitialAppState {
    tauri::async_runtime::spawn_blocking(move || {
        let settings = config::load_app_settings();
        let demo_config = config::load_demo_config();
        let status = services::get_service_status();
        let sites = sites::get_sites_list();
        let emails = mail::load_emails();
        let store_items = downloads::get_store_items();

        downloads::sync_online_versions_background(app);

        InitialAppState {
            settings,
            demo_config,
            status,
            sites,
            emails,
            store_items,
            os_platform: std::env::consts::OS.to_string(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    })
    .await
    .unwrap()
}

#[tauri::command]
async fn get_service_status() -> ServiceStatus {
    tauri::async_runtime::spawn_blocking(services::get_service_status)
        .await
        .unwrap()
}

#[tauri::command]
async fn save_general_settings(app: AppHandle, settings: AppSettings, demo_config: DemoGlobalConfig) -> Result<ServiceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        config::save_app_settings(&settings)?;
        config::save_demo_config(&demo_config)?;
        services::generate_vhosts_configs(&settings);
        color_picker::reload_hotkey(&app);
        Ok(services::get_service_status())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn start_color_picker(app: AppHandle) -> Result<String, String> {
    color_picker::pick_color_at_cursor(&app)
}

#[tauri::command]
fn get_color_picker_status() -> color_picker::ColorPickerStatus {
    color_picker::get_status()
}

#[tauri::command]
async fn toggle_service(service_name: String, version: String) -> Result<ServiceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut settings = config::load_app_settings();
        let status = services::get_service_status();

        match service_name.as_str() {
            "web" => {
                if !version.is_empty() {
                    if settings.default_web_server.eq_ignore_ascii_case("Nginx") {
                        settings.active_nginx_version = version;
                    } else {
                        settings.active_apache_version = version;
                    }
                    let _ = config::save_app_settings(&settings);
                }
                if status.web_running {
                    services::stop_web_service()?;
                } else {
                    services::start_web_service(&settings)?;
                }
            }
            "php" => {
                if !version.is_empty() {
                    settings.active_php_version = version;
                    let _ = config::save_app_settings(&settings);
                }
                if status.php_running {
                    services::stop_php_service()?;
                } else {
                    services::start_php_service(&settings)?;
                }
            }
            "mysql" => {
                if !version.is_empty() {
                    settings.active_mysql_version = version;
                    let _ = config::save_app_settings(&settings);
                }
                if status.mysql_running {
                    services::stop_mysql_service()?;
                } else {
                    services::start_mysql_service(&settings)?;
                }
            }
            _ => {}
        }

        std::thread::sleep(std::time::Duration::from_millis(280));
        Ok(services::get_service_status())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn wait_for_port_release(port: u16) {
    for _ in 0..30 {
        if !services::is_port_in_use(port) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[tauri::command]
async fn switch_service_version(service_name: String, version: String) -> Result<ServiceStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if version.trim().is_empty() {
            return Ok(services::get_service_status());
        }

        let mut settings = config::load_app_settings();
        let status = services::get_service_status();

        match service_name.as_str() {
            "web" => {
                if settings.default_web_server.eq_ignore_ascii_case("Nginx") {
                    settings.active_nginx_version = version;
                } else {
                    settings.active_apache_version = version;
                }
                config::save_app_settings(&settings)?;
                if status.web_running {
                    services::stop_web_service()?;
                    wait_for_port_release(settings.web_port);
                    services::start_web_service(&settings)?;
                }
            }
            "php" => {
                settings.active_php_version = version;
                config::save_app_settings(&settings)?;
                if status.php_running {
                    services::stop_php_service()?;
                    wait_for_port_release(settings.php_cgi_port);
                    services::start_php_service(&settings)?;
                }
                if status.web_running {
                    services::generate_vhosts_configs(&settings);
                }
            }
            "mysql" => {
                settings.active_mysql_version = version;
                config::save_app_settings(&settings)?;
                if status.mysql_running {
                    services::stop_mysql_service()?;
                    wait_for_port_release(settings.mysql_port);
                    services::start_mysql_service(&settings)?;
                }
            }
            _ => {}
        }

        std::thread::sleep(std::time::Duration::from_millis(280));
        Ok(services::get_service_status())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn start_all_services() -> Result<ServiceStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let settings = config::load_app_settings();
        services::start_all_services_fast(&settings);

        // Active poll up to 2 seconds for ports to become alive
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let st = services::get_service_status();
            if st.php_running && st.web_running && st.mysql_running {
                return Ok(st);
            }
        }
        Ok(services::get_service_status())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn stop_all_services() -> Result<ServiceStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let _ = services::stop_web_service();
        let _ = services::stop_php_service();
        let _ = services::stop_mysql_service();

        // Active poll up to 2 seconds for ports to be closed
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let st = services::get_service_status();
            if !st.php_running && !st.web_running && !st.mysql_running {
                return Ok(st);
            }
        }
        Ok(services::get_service_status())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn read_service_config(target: String) -> Result<(String, String), String> {
    let path = services::get_config_file_path(&target)?;
    let content = fs::read_to_string(&path).unwrap_or_default();
    Ok((path.to_string_lossy().to_string(), content))
}

#[tauri::command]
fn save_service_config(file_path: String, content: String) -> Result<(), String> {
    fs::write(file_path, content).map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_sites() -> Vec<SiteInfo> {
    tauri::async_runtime::spawn_blocking(sites::get_sites_list)
        .await
        .unwrap()
}

#[tauri::command]
async fn set_sites_root(folder_path: String) -> Result<Vec<SiteInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        config::save_text_file("sites_root.txt", &folder_path)?;
        let settings = config::load_app_settings();
        services::generate_vhosts_configs(&settings);
        if services::is_port_in_use(settings.web_port) {
            let _ = services::stop_web_service();
            wait_for_port_release(settings.web_port);
            let _ = services::start_web_service(&settings);
        }
        Ok(sites::get_sites_list())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn set_site_engine(site_name: String, engine: String) -> Result<Vec<SiteInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        sites::set_site_engine(&site_name, &engine)?;
        Ok(sites::get_sites_list())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn toggle_site_ssl(site_name: String, enabled: bool) -> Result<Vec<SiteInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        sites::toggle_site_ssl(&site_name, enabled)?;
        Ok(sites::get_sites_list())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn set_root_project(site_name: String) -> Result<Vec<SiteInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        sites::set_root_project(&site_name)?;
        Ok(sites::get_sites_list())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn save_site_vhost(site_name: String, domain: String, enable: bool) -> Result<Vec<SiteInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        sites::save_vhost(&site_name, &domain, enable)?;
        Ok(sites::get_sites_list())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn toggle_node_site(site_name: String) -> Result<Vec<SiteInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        sites::toggle_node_app(&site_name)?;
        Ok(sites::get_sites_list())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn save_node_site_config(site_name: String, autostart: bool, start_cmd: String) -> Result<Vec<SiteInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        sites::set_node_config(&site_name, autostart, &start_cmd)?;
        Ok(sites::get_sites_list())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn toggle_site_tunnel(site_name: String) -> Result<Vec<SiteInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        sites::toggle_cloudflare_tunnel(&site_name)?;
        std::thread::sleep(std::time::Duration::from_millis(600));
        Ok(sites::get_sites_list())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    sites::open_in_file_manager(&path)
}

#[tauri::command]
fn open_vscode(path: String) -> Result<(), String> {
    sites::open_in_vscode(&path)
}

#[tauri::command]
fn open_terminal(path: String) -> Result<(), String> {
    sites::open_in_terminal(&path)
}

#[tauri::command]
fn open_browser(url: String) -> Result<(), String> {
    sites::open_url_in_browser(&url)
}

#[tauri::command]
fn get_emails() -> Vec<CaughtEmail> {
    mail::load_emails()
}

#[tauri::command]
fn mark_email_read(id: String) -> Result<Vec<CaughtEmail>, String> {
    mail::mark_email_read(&id)
}

#[tauri::command]
fn delete_email(id: String) -> Result<Vec<CaughtEmail>, String> {
    mail::delete_email(&id)
}

#[tauri::command]
fn clear_emails() -> Result<Vec<CaughtEmail>, String> {
    mail::clear_all_emails()
}

#[tauri::command]
fn open_email_in_browser(id: String) -> Result<(), String> {
    let emails = mail::load_emails();
    if let Some(m) = emails.into_iter().find(|e| e.id == id) {
        let preview_path = config::get_base_dir().join("tmp/mail/preview.html");
        let _ = fs::write(&preview_path, &m.html_body);
        sites::open_url_in_browser(&preview_path.to_string_lossy())?;
    }
    Ok(())
}

#[tauri::command]
async fn scan_local_fonts(folder_path: String) -> Vec<LocalFontFamily> {
    tauri::async_runtime::spawn_blocking(move || fonts::scan_local_fonts(&folder_path))
        .await
        .unwrap()
}

#[tauri::command]
async fn get_google_fonts() -> Vec<GoogleFontItem> {
    tauri::async_runtime::spawn_blocking(fonts::fetch_google_fonts_list)
        .await
        .unwrap()
}

#[tauri::command]
async fn get_project_fonts(project_path: String) -> (String, Vec<InstalledFontInfo>) {
    tauri::async_runtime::spawn_blocking(move || fonts::get_project_fonts_info(&project_path))
        .await
        .unwrap()
}

#[tauri::command]
async fn install_local_font(
    project_path: String,
    family_name: String,
    variants: Vec<LocalFontVariant>,
    convert_woff: bool,
) -> Result<(String, Vec<InstalledFontInfo>), String> {
    tauri::async_runtime::spawn_blocking(move || {
        fonts::install_local_font_to_project(&project_path, &family_name, &variants, convert_woff)?;
        Ok(fonts::get_project_fonts_info(&project_path))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn install_google_font(
    project_path: String,
    family_name: String,
    weights: Vec<String>,
    mode: String,
) -> Result<(String, Vec<InstalledFontInfo>), String> {
    tauri::async_runtime::spawn_blocking(move || {
        fonts::install_google_font_to_project(&project_path, &family_name, &weights, &mode)?;
        Ok(fonts::get_project_fonts_info(&project_path))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn uninstall_project_font(project_path: String, family_name: String) -> Result<(String, Vec<InstalledFontInfo>), String> {
    tauri::async_runtime::spawn_blocking(move || {
        fonts::uninstall_font_from_project(&project_path, &family_name)?;
        Ok(fonts::get_project_fonts_info(&project_path))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_deploy_data(site_name: String) -> DeployInitData {
    tauri::async_runtime::spawn_blocking(move || deploy::get_deploy_init_data(&site_name))
        .await
        .unwrap()
}

#[tauri::command]
fn start_deploy_demo(
    app: AppHandle,
    site_name: String,
    ssl_enabled: bool,
    db_only: bool,
    custom_db_suffix: String,
) {
    deploy::run_deploy_demo(app, site_name, ssl_enabled, db_only, custom_db_suffix);
}

#[tauri::command]
fn toggle_lock_demo(app: AppHandle, site_name: String) {
    deploy::toggle_lock_demo(app, site_name);
}

#[tauri::command]
fn delete_demo_project(app: AppHandle, site_name: String) {
    deploy::delete_demo_project(app, site_name);
}

#[tauri::command]
async fn get_store_items() -> Vec<DownloadItem> {
    tauri::async_runtime::spawn_blocking(downloads::get_store_items)
        .await
        .unwrap()
}

#[tauri::command]
fn sync_online_store_versions(app: AppHandle) {
    downloads::sync_online_versions_background(app);
}

#[tauri::command]
fn download_and_install_item(app: AppHandle, item_id: String) {
    downloads::install_store_item(app, item_id);
}

fn parse_version_numbers(v: &str) -> Vec<u64> {
    v.trim_start_matches('v')
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|s| s.parse::<u64>().ok())
        .collect()
}

fn is_version_newer(latest: &str, current: &str) -> bool {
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

fn extract_release_asset_tauri(val: &serde_json::Value) -> (Option<String>, Option<String>, Option<u64>) {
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
                let is_mac_pkg = lower.ends_with(".dmg") || lower.ends_with(".app.tar.gz") || lower.ends_with(".tar.gz");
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

#[tauri::command]
async fn check_github_update() -> ReleaseInfo {
    tauri::async_runtime::spawn_blocking(|| {
        let current = env!("CARGO_PKG_VERSION").to_string();
        let client = reqwest::blocking::Client::builder()
            .user_agent("RBWStudio-Updater/1.0")
            .timeout(std::time::Duration::from_secs(8))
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
                if tag.is_empty() || !is_version_at_least(&tag, "2.0.1") {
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
                let (asset_name, asset_download_url, asset_size) = extract_release_asset_tauri(val);
                let major = parse_version_numbers(&tag).into_iter().next().unwrap_or(2);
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
                    let major = parse_version_numbers(&current).into_iter().next().unwrap_or(2);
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
            release_notes: "• RBWStudio chạy trên nền tảng Rust + Tauri v2 siêu nhẹ.\n• Hỗ trợ tương thích song song Windows & macOS.\n• Tích hợp sẵn máy chủ SMTP Mail Sandbox (cổng 1025).\n• Tích hợp bộ chuyển đổi TTF/OTF sang WOFF & trình tải Google Fonts.\n• Tự động đồng bộ cấu hình DirectAdmin & FTP Deploy Demo.".to_string(),
            download_url: "https://github.com/rambowoon/RBWStudio/releases".to_string(),
            published_at: "2026".to_string(),
            asset_name: None,
            asset_download_url: None,
            asset_size: None,
            versions: Vec::new(),
        }
    })
    .await
    .unwrap()
}

#[tauri::command]
fn download_and_apply_update(app: AppHandle, download_url: String) {
    std::thread::spawn(move || {
        let emit_progress = |pct: u8, msg: &str, done: bool, err: &str| {
            let _ = app.emit("app-update-progress", UpdateProgressEvent {
                percent: pct,
                status: msg.to_string(),
                done,
                error: err.to_string(),
            });
        };

        emit_progress(5, "Đang kết nối tới máy chủ cập nhật...", false, "");

        let client = match reqwest::blocking::Client::builder()
            .user_agent("RBWStudio-Updater/1.0")
            .timeout(std::time::Duration::from_secs(120))
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                emit_progress(0, "Lỗi kết nối", false, &format!("Không thể tạo kết nối HTTP: {}", e));
                return;
            }
        };

        let mut resp = match client.get(&download_url).send() {
            Ok(r) => r,
            Err(e) => {
                emit_progress(0, "Lỗi tải về", false, &format!("Không thể tải file cập nhật: {}", e));
                return;
            }
        };

        if !resp.status().is_success() {
            emit_progress(0, "Lỗi tải về", false, &format!("Máy chủ phản hồi HTTP {}", resp.status()));
            return;
        }

        let total_size = resp.content_length().unwrap_or(0);
        let temp_dir = std::env::temp_dir().join("rbwstudio_update");
        let _ = fs::create_dir_all(&temp_dir);
        let temp_file_path = temp_dir.join("update_package.bin");

        let mut file = match File::create(&temp_file_path) {
            Ok(f) => f,
            Err(e) => {
                emit_progress(0, "Lỗi ghi đĩa", false, &format!("Không thể tạo file tạm: {}", e));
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
                        emit_progress(0, "Lỗi ghi đĩa", false, &format!("Lỗi ghi file cập nhật: {}", e));
                        return;
                    }
                    downloaded += n as u64;
                    if total_size > 0 {
                        let pct = (5 + ((downloaded as f64 / total_size as f64) * 75.0) as u8).min(80);
                        if pct > last_percent {
                            last_percent = pct;
                            emit_progress(
                                pct,
                                &format!("Đang tải: {:.1} MB / {:.1} MB ({}%)", downloaded as f64 / 1_048_576.0, total_size as f64 / 1_048_576.0, pct),
                                false,
                                "",
                            );
                        }
                    }
                }
                Err(e) => {
                    emit_progress(0, "Lỗi tải về", false, &format!("Bị ngắt quãng khi tải: {}", e));
                    return;
                }
            }
        }
        drop(file);

        emit_progress(85, "Đang xử lý gói cài đặt...", false, "");

        let current_exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                emit_progress(0, "Lỗi hệ thống", false, &format!("Không lấy được đường dẫn ứng dụng: {}", e));
                return;
            }
        };

        #[cfg(target_os = "macos")]
        {
            let lower_url = download_url.to_lowercase();
            if lower_url.ends_with(".dmg") {
                emit_progress(90, "Đang mở gói cài đặt DMG...", false, "");
                let _ = std::process::Command::new("open")
                    .arg(&temp_file_path)
                    .spawn();
                emit_progress(100, "Đã mở file DMG! Hãy kéo RBWStudio vào Applications để hoàn tất.", true, "");
                return;
            } else if lower_url.ends_with(".tar.gz") || lower_url.ends_with(".tgz") {
                emit_progress(90, "Đang giải nén bộ cài macOS...", false, "");
                let target_app = std::path::Path::new("/Applications/RBWStudio.app");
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
                // Fallback mở file
                let _ = std::process::Command::new("open").arg(&temp_file_path).spawn();
                emit_progress(100, "Đã tải xong gói cập nhật macOS!", true, "");
                return;
            }
        }

        let is_zip = download_url.to_lowercase().ends_with(".zip");
        let new_binary_path = if is_zip {
            emit_progress(88, "Đang giải nén tập tin...", false, "");
            let zip_file = match File::open(&temp_file_path) {
                Ok(f) => f,
                Err(e) => {
                    emit_progress(0, "Lỗi mở file", false, &format!("Không thể mở file nén: {}", e));
                    return;
                }
            };
            let mut archive = match ZipArchive::new(zip_file) {
                Ok(a) => a,
                Err(e) => {
                    emit_progress(0, "Lỗi giải nén", false, &format!("File nén không hợp lệ: {}", e));
                    return;
                }
            };

            let extracted_exe = temp_dir.join("RBWStudio_extracted.exe");
            let mut found_exe = false;
            for i in 0..archive.len() {
                if let Ok(mut item) = archive.by_index(i) {
                    let name = item.name().to_string();
                    if name.to_lowercase().ends_with(".exe") {
                        if let Ok(mut out_f) = File::create(&extracted_exe) {
                            let _ = std::io::copy(&mut item, &mut out_f);
                            found_exe = true;
                            break;
                        }
                    }
                }
            }
            if !found_exe {
                emit_progress(0, "Lỗi gói cập nhật", false, "Không tìm thấy file thực thi .exe trong file zip.");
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
            emit_progress(0, "Lỗi ghi đè", false, &format!("Không thể di chuyển file thực thi cũ: {}", e));
            return;
        }

        if let Err(e) = fs::copy(&new_binary_path, &current_exe) {
            let _ = fs::rename(&old_exe, &current_exe);
            emit_progress(0, "Lỗi cài đặt", false, &format!("Không thể sao chép file mới: {}", e));
            return;
        }

        let _ = fs::remove_file(&temp_file_path);

        emit_progress(100, "Cập nhật hoàn tất! Hãy nhấn nút Khởi động lại ứng dụng.", true, "");
    });
}

#[tauri::command]
fn restart_app(app: AppHandle) {
    std::thread::spawn(move || {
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
        app.exit(0);
    });
}

fn hide_main_window_to_tray(app: &AppHandle) {
    let _ = app.emit("window-visibility", serde_json::json!({ "visible": false }));
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
}

#[tauri::command]
fn window_close_or_hide(app: AppHandle) {
    let settings = config::load_app_settings();
    if settings.minimize_to_tray {
        hide_main_window_to_tray(&app);
    } else {
        hide_main_window_to_tray(&app);
        std::thread::spawn(move || {
            let _ = services::stop_web_service();
            let _ = services::stop_php_service();
            let _ = services::stop_mysql_service();
            app.exit(0);
        });
    }
}

fn bring_main_window_to_front(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_always_on_top(true);
        let _ = w.set_focus();
        let _ = w.set_always_on_top(false);
    }
    let _ = app.emit("window-visibility", serde_json::json!({ "visible": true }));
}

#[tauri::command]
fn show_main_window(app: AppHandle) {
    bring_main_window_to_front(&app);
}

fn start_studio_bridge_server(app: AppHandle) {
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::time::{SystemTime, UNIX_EPOCH};

        let listener = match TcpListener::bind("127.0.0.1:47821") {
            Ok(l) => l,
            Err(_) => return,
        };

        for stream in listener.incoming().flatten() {
            let app_handle = app.clone();
            std::thread::spawn(move || {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let mut buf = [0u8; 8192];
                let n = match stream.read(&mut buf) {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let first_line = req_str.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let target = parts.next().unwrap_or("/");

                let send_http = |s: &mut std::net::TcpStream, status: &str, body: &str| {
                    let resp = format!(
                        "HTTP/1.1 {}\r\nContent-Type: application/json; charset=utf-8\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        status,
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes());
                    let _ = s.flush();
                };

                if method.eq_ignore_ascii_case("OPTIONS") {
                    send_http(&mut stream, "204 No Content", "");
                    return;
                }

                let (path, query_str) = target.split_once('?').unwrap_or((target, ""));
                if path == "/ping" {
                    send_http(&mut stream, "200 OK", r#"{"status":"ok","app":"RBWStudio"}"#);
                    return;
                }

                if path == "/deploy" {
                    let mut project_name = String::new();
                    for pair in query_str.split('&') {
                        if let Some((k, v)) = pair.split_once('=') {
                            if k == "projectName" {
                                project_name = rbw_pro_backend::urlencoding_decode(v).trim().to_string();
                                break;
                            }
                        }
                    }
                    if project_name.is_empty() {
                        if let Some((_, body_part)) = req_str.split_once("\r\n\r\n") {
                            if let Ok(val) = serde_json::from_str::<serde_json::Value>(body_part.trim()) {
                                if let Some(pn) = val.get("projectName").and_then(|v| v.as_str()) {
                                    project_name = pn.trim().to_string();
                                }
                            }
                        }
                    }

                    let ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let pending_path = rbw_pro_backend::get_manager_data_root()
                        .join("data")
                        .join("pending_studio_deploy.json");
                    if !project_name.is_empty() {
                        let payload = serde_json::json!({
                            "projectName": project_name,
                            "timestamp": ts
                        });
                        let _ = std::fs::write(&pending_path, payload.to_string());
                    }

                    bring_main_window_to_front(&app_handle);
                    let _ = app_handle.emit(
                        "studio-open-deploy",
                        serde_json::json!({ "projectName": project_name }),
                    );

                    let resp_body = serde_json::json!({
                        "status": "success",
                        "app": "RBWStudio",
                        "projectName": project_name
                    })
                    .to_string();
                    send_http(&mut stream, "200 OK", &resp_body);
                    return;
                }

                send_http(&mut stream, "404 Not Found", r#"{"status":"error","message":"Not found"}"#);
            });
        }
    });
}

#[tauri::command]
fn exit_app(app: AppHandle) {
    std::thread::spawn(move || {
        let _ = services::stop_web_service();
        let _ = services::stop_php_service();
        let _ = services::stop_mysql_service();
        app.exit(0);
    });
}

#[tauri::command]
async fn resize_tray_window(app: AppHandle, height: f64) -> Result<(), String> {
    if let Some(tray_win) = app.get_webview_window("tray") {
        let win_w = 270.0;
        let win_h = height.max(200.0);
        let _ = tray_win.set_size(tauri::Size::Logical(tauri::LogicalSize {
            width: win_w,
            height: win_h,
        }));
    }
    Ok(())
}

#[tauri::command]
async fn resize_main_window(app: AppHandle, pro_mode: bool) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        if win.is_maximized().unwrap_or(false) {
            return Ok(());
        }

        let (target_w, target_h) = if pro_mode {
            (1440.0_f64, 880.0_f64)
        } else {
            (1080.0_f64, 680.0_f64)
        };

        let (final_w, final_h) = if let Ok(Some(monitor)) = win.current_monitor() {
            let scale = monitor.scale_factor();
            let mon_w = monitor.size().width as f64 / scale;
            let mon_h = monitor.size().height as f64 / scale;
            (
                target_w.min((mon_w - 40.0).max(1080.0)),
                target_h.min((mon_h - 60.0).max(680.0)),
            )
        } else {
            (target_w, target_h)
        };

        let _ = win.set_size(tauri::Size::Logical(tauri::LogicalSize {
            width: final_w,
            height: final_h,
        }));
        let _ = win.center();
    }
    Ok(())
}

// ============================================================================
// RBW PRO TOOLS COMMANDS
// ============================================================================

#[tauri::command]
fn window_toggle_maximize(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        if w.is_maximized().unwrap_or(false) {
            let _ = w.unmaximize();
        } else {
            let _ = w.maximize();
        }
    }
}

#[tauri::command]
async fn pro_get_manager_url() -> String {
    tauri::async_runtime::spawn_blocking(pro_tools::ensure_rbwmanager_server)
        .await
        .unwrap()
}

#[tauri::command]
async fn pro_get_hosts() -> pro_tools::HostsData {
    tauri::async_runtime::spawn_blocking(pro_tools::load_hosts_data)
        .await
        .unwrap()
}

#[tauri::command]
async fn pro_save_hosts_raw(raw_content: String) -> Result<pro_tools::HostsData, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::write_hosts_content(&raw_content))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_add_host(ip: String, domain: String, comment: String) -> Result<pro_tools::HostsData, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::add_host_line(&ip, &domain, &comment))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_toggle_host(line_index: usize) -> Result<pro_tools::HostsData, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::toggle_host_line(line_index))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_delete_host(line_index: usize) -> Result<pro_tools::HostsData, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::delete_host_line(line_index))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_scan_images(site_name: String) -> Result<Vec<pro_tools::ProjectImageItem>, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::scan_project_images(&site_name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_convert_webp(
    site_name: String,
    rel_paths: Vec<String>,
    quality: u8,
    replace_original: bool,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        pro_tools::convert_project_images_webp(&site_name, rel_paths, quality, replace_original)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_trim_images(
    site_name: String,
    rel_paths: Vec<String>,
    tolerance: u8,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        pro_tools::trim_project_images(&site_name, rel_paths, tolerance)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_undo_images(site_name: String, rel_paths: Vec<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::undo_project_images(&site_name, rel_paths))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_scan_media_ratios(site_name: String) -> Result<pro_tools::MediaScanReport, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::scan_media_ratios(&site_name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_seed_sample_data(site_name: String, type_key: String, count: usize) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        pro_tools::seed_project_sample_data(&site_name, &type_key, count)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_list_schemas(site_name: String) -> Result<Vec<pro_tools::SchemaFileInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::list_project_schema_files(&site_name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_read_schema(site_name: String, rel_path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        pro_tools::read_project_schema_file(&site_name, &rel_path)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_save_schema(site_name: String, rel_path: String, content: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        pro_tools::save_project_schema_file(&site_name, &rel_path, &content)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_scan_cache() -> Vec<pro_tools::CacheStatItem> {
    tauri::async_runtime::spawn_blocking(pro_tools::scan_projects_cache)
        .await
        .unwrap()
}

#[tauri::command]
async fn pro_clean_cache(site_name: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::clean_project_cache(&site_name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_check_ai_key(provider: String, api_key: String) -> Result<pro_tools::AiCheckResult, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::check_ai_api_key(&provider, &api_key))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_scan_sync(site_name: String) -> Result<pro_tools::SyncCenterReport, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::scan_sync_center(&site_name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_sync_push(site_name: String, rel_paths: Vec<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::create_sync_snapshot(&site_name, rel_paths))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_restore_snapshot(site_name: String, backup_id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::restore_sync_snapshot(&site_name, &backup_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pro_delete_snapshot(site_name: String, backup_id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || pro_tools::delete_sync_snapshot(&site_name, &backup_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn rbw_pro_dispatch(req: rbw_pro_backend::ProDispatchRequest) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || rbw_pro_backend::dispatch(req))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn rbw_pro_load_image(url: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || rbw_pro_backend::load_local_image_data_url(&url))
        .await
        .map_err(|e| e.to_string())?
}

fn setup_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let header_title = format!("⚡ RBWStudio v{}", env!("CARGO_PKG_VERSION"));
    let header_i = MenuItem::with_id(app, "title", &header_title, false, None::<&str>)?;
    let show_i = MenuItem::with_id(app, "show", "🖥️  Mở Bảng Điều Khiển (Dashboard)", true, None::<&str>)?;

    // Service controls
    let start_all_i = MenuItem::with_id(app, "start_all", "▶  Start All Services", true, None::<&str>)?;
    let stop_all_i = MenuItem::with_id(app, "stop_all", "■  Stop All Services", true, None::<&str>)?;
    let restart_all_i = MenuItem::with_id(app, "restart_all", "🔄 Khởi động lại tất cả", true, None::<&str>)?;

    // Individual service toggles
    let toggle_web_i = MenuItem::with_id(app, "toggle_web", "🌐 Web Server (Apache/Nginx)", true, None::<&str>)?;
    let toggle_php_i = MenuItem::with_id(app, "toggle_php", "🐘 PHP FastCGI Engine", true, None::<&str>)?;
    let toggle_mysql_i = MenuItem::with_id(app, "toggle_mysql", "🗄️ MySQL / MariaDB", true, None::<&str>)?;
    let svc_sub = Submenu::with_items(app, "⚙️ Dịch vụ riêng lẻ", true, &[&toggle_web_i, &toggle_php_i, &toggle_mysql_i])?;

    // Quick Web access
    let open_localhost_i = MenuItem::with_id(app, "open_localhost", "🌍 Mở Localhost", true, None::<&str>)?;
    let open_pma_i = MenuItem::with_id(app, "open_pma", "📊 Quản trị phpMyAdmin", true, None::<&str>)?;
    let open_www_i = MenuItem::with_id(app, "open_www", "📂 Mở Thư mục Root (www)", true, None::<&str>)?;

    // Config files shortcut
    let cfg_php_i = MenuItem::with_id(app, "cfg_php", "Sửa php.ini", true, None::<&str>)?;
    let cfg_web_i = MenuItem::with_id(app, "cfg_web", "Sửa httpd.conf / nginx.conf", true, None::<&str>)?;
    let cfg_my_i = MenuItem::with_id(app, "cfg_my", "Sửa my.ini", true, None::<&str>)?;
    let cfg_sub = Submenu::with_items(app, "📝 Chỉnh sửa Cấu hình nhanh", true, &[&cfg_php_i, &cfg_web_i, &cfg_my_i])?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit_i = MenuItem::with_id(app, "quit", "❌ Thoát hoàn toàn (Exit)", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &header_i,
            &show_i,
            &sep1,
            &start_all_i,
            &stop_all_i,
            &restart_all_i,
            &svc_sub,
            &sep2,
            &open_localhost_i,
            &open_pma_i,
            &open_www_i,
            &cfg_sub,
            &sep3,
            &quit_i,
        ],
    )?;

    let mut builder = TrayIconBuilder::new()
        .tooltip("RBWStudio — Portable Web Server Manager")
        .menu(&menu);

    #[cfg(target_os = "macos")]
    {
        builder = builder.show_menu_on_left_click(true);
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder = builder.show_menu_on_left_click(false);
    }

    builder = builder
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                bring_main_window_to_front(app);
            }
            "start_all" => {
                std::thread::spawn(|| {
                    let settings = config::load_app_settings();
                    services::start_all_services_fast(&settings);
                });
            }
            "stop_all" => {
                std::thread::spawn(|| {
                    let _ = services::stop_web_service();
                    let _ = services::stop_php_service();
                    let _ = services::stop_mysql_service();
                });
            }
            "restart_all" => {
                std::thread::spawn(|| {
                    let settings = config::load_app_settings();
                    let _ = services::stop_web_service();
                    let _ = services::stop_php_service();
                    let _ = services::stop_mysql_service();
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    services::start_all_services_fast(&settings);
                });
            }
            "toggle_web" => {
                std::thread::spawn(|| {
                    let settings = config::load_app_settings();
                    let st = services::get_service_status();
                    if st.web_running {
                        let _ = services::stop_web_service();
                    } else {
                        let _ = services::start_web_service(&settings);
                    }
                });
            }
            "toggle_php" => {
                std::thread::spawn(|| {
                    let settings = config::load_app_settings();
                    let st = services::get_service_status();
                    if st.php_running {
                        let _ = services::stop_php_service();
                    } else {
                        let _ = services::start_php_service(&settings);
                    }
                });
            }
            "toggle_mysql" => {
                std::thread::spawn(|| {
                    let settings = config::load_app_settings();
                    let st = services::get_service_status();
                    if st.mysql_running {
                        let _ = services::stop_mysql_service();
                    } else {
                        let _ = services::start_mysql_service(&settings);
                    }
                });
            }
            "open_localhost" => {
                let settings = config::load_app_settings();
                let port = settings.web_port;
                let port_suffix = if port == 80 { String::new() } else { format!(":{}", port) };
                let _ = sites::open_url_in_browser(&format!("http://localhost{}", port_suffix));
            }
            "open_pma" => {
                let settings = config::load_app_settings();
                let port = settings.web_port;
                let port_suffix = if port == 80 { String::new() } else { format!(":{}", port) };
                let _ = sites::open_url_in_browser(&format!("http://localhost{}/phpmyadmin/", port_suffix));
            }
            "open_www" => {
                let root = config::get_sites_root_dir();
                let _ = sites::open_in_file_manager(&root.to_string_lossy());
            }
            "cfg_php" => {
                if let Ok(path) = services::get_config_file_path("php") {
                    let _ = sites::open_in_file_manager(&path.to_string_lossy());
                }
            }
            "cfg_web" => {
                if let Ok(path) = services::get_config_file_path("web") {
                    let _ = sites::open_in_file_manager(&path.to_string_lossy());
                }
            }
            "cfg_my" => {
                if let Ok(path) = services::get_config_file_path("mysql") {
                    let _ = sites::open_in_file_manager(&path.to_string_lossy());
                }
            }
            "quit" => {
                let app_clone = app.clone();
                std::thread::spawn(move || {
                    let _ = services::stop_web_service();
                    let _ = services::stop_php_service();
                    let _ = services::stop_mysql_service();
                    app_clone.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Up,
                    position,
                    ..
                } => {
                    let app = tray.app_handle();
                    if let Some(tray_win) = app.get_webview_window("tray") {
                        if tray_win.is_visible().unwrap_or(false) {
                            let _ = tray_win.hide();
                        } else {
                            let factor = tray_win.scale_factor().unwrap_or(1.0);
                            let size = tray_win.outer_size().unwrap_or(tauri::PhysicalSize { width: (270.0 * factor) as u32, height: (420.0 * factor) as u32 });
                            let phys_w = size.width as f64;
                            let phys_h = size.height as f64;
                            #[cfg(target_os = "macos")]
                            let y = (position.y + 10.0).max(10.0);
                            #[cfg(not(target_os = "macos"))]
                            let y = (position.y - phys_h - 10.0).max(10.0);
                            let x = (position.x - (phys_w / 2.0)).max(10.0);
                            let _ = tray_win.set_position(tauri::Position::Physical(tauri::PhysicalPosition {
                                x: x as i32,
                                y: y as i32,
                            }));
                            let _ = tray_win.show();
                            let _ = tray_win.set_focus();
                        }
                    }
                }
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => {
                    let app = tray.app_handle();
                    #[cfg(not(target_os = "macos"))]
                    {
                        if let Some(tray_win) = app.get_webview_window("tray") {
                            let _ = tray_win.hide();
                        }
                        bring_main_window_to_front(app);
                    }
                }
                _ => {}
            }
        });

    let icon = app.default_window_icon()
        .cloned()
        .or_else(|| {
            tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png")).ok()
        });
    if let Some(ic) = icon {
        builder = builder.icon(ic);
    }

    let _ = builder.build(app)?;
    Ok(())
}

#[tauri::command]
fn install_macos_homebrew_services() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        let script = r#"tell application "Terminal"
            do script "echo '=== Cài đặt PHP, MariaDB, Nginx cho RBWStudio qua Homebrew ===' && brew install php mariadb nginx && echo 'Hoàn tất cài đặt! Bạn có thể đóng Terminal và bấm làm mới ứng dụng.'"
            activate
        end tell"#;
        std::process::Command::new("osascript")
            .args(["-e", script])
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok("Đã mở Terminal để cài đặt PHP, MariaDB, Nginx qua Homebrew.".to_string());
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("Lệnh này chỉ hỗ trợ trên hệ điều hành macOS.".to_string())
    }
}

fn main() {
    // Dọn dẹp file thực thi tạm .old từ các lần tự động cập nhật trước
    if let Ok(exe_path) = std::env::current_exe() {
        let old_exe = exe_path.with_extension("exe.old");
        if old_exe.exists() {
            let _ = std::fs::remove_file(old_exe);
        }
    }
    let temp_update_dir = std::env::temp_dir().join("rbwstudio_update");
    if temp_update_dir.exists() {
        let _ = std::fs::remove_dir_all(temp_update_dir);
    }

    config::ensure_directories();
    let _ = db::init_database();
    services::create_default_index_if_empty();
    mail::start_smtp_server();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            bring_main_window_to_front(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(|app| {
            let _ = setup_tray(app.handle());
            color_picker::start_hotkey_listener(app.handle().clone());
            start_studio_bridge_server(app.handle().clone());

            let args: Vec<String> = std::env::args().collect();
            let is_autostart = args.iter().any(|a| {
                let l = a.to_lowercase();
                l == "--autostart" || l == "-a" || l == "/autostart" || l == "--hidden" || l.contains("autostart")
            });

            let settings = config::load_app_settings();

            // Nếu khởi động cùng Windows (hoặc cấu hình auto_start bật)
            if is_autostart || settings.auto_start {
                let settings_clone = settings.clone();
                std::thread::spawn(move || {
                    services::start_all_services_fast(&settings_clone);
                });
            }

            // Quản lý hiển thị cửa sổ chính:
            // Nếu là autostart, giữ cửa sổ ẩn hoàn toàn dưới khay hệ thống (Tray Icon).
            // Nếu người dùng mở app bình thường, hiển thị cửa sổ, unminimize và kích hoạt focus.
            if let Some(w) = app.get_webview_window("main") {
                if !is_autostart {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                    #[cfg(target_os = "macos")]
                    {
                        let _ = app.handle().set_activation_policy(tauri::ActivationPolicy::Regular);
                    }
                } else {
                    hide_main_window_to_tray(app.handle());
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "tray" {
                if let WindowEvent::Focused(false) = event {
                    let _ = window.hide();
                }
            } else if window.label() == "main" {
                match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        let settings = config::load_app_settings();
                        if settings.minimize_to_tray {
                            api.prevent_close();
                            hide_main_window_to_tray(window.app_handle());
                        } else {
                            api.prevent_close();
                            hide_main_window_to_tray(window.app_handle());
                            let app_handle = window.app_handle().clone();
                            std::thread::spawn(move || {
                                let _ = services::stop_web_service();
                                let _ = services::stop_php_service();
                                let _ = services::stop_mysql_service();
                                app_handle.exit(0);
                            });
                        }
                    }
                    WindowEvent::Resized(_) => {
                        let is_vis = window.is_visible().unwrap_or(false)
                            && !window.is_minimized().unwrap_or(false);
                        let _ = window
                            .app_handle()
                            .emit("window-visibility", serde_json::json!({ "visible": is_vis }));
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_initial_state,
            get_service_status,
            save_general_settings,
            toggle_service,
            switch_service_version,
            start_all_services,
            stop_all_services,
            read_service_config,
            save_service_config,
            get_sites,
            set_sites_root,
            set_site_engine,
            toggle_site_ssl,
            set_root_project,
            save_site_vhost,
            toggle_node_site,
            save_node_site_config,
            toggle_site_tunnel,
            open_folder,
            open_vscode,
            open_terminal,
            open_browser,
            get_emails,
            mark_email_read,
            delete_email,
            clear_emails,
            open_email_in_browser,
            scan_local_fonts,
            get_google_fonts,
            get_project_fonts,
            install_local_font,
            install_google_font,
            uninstall_project_font,
            get_deploy_data,
            start_deploy_demo,
            toggle_lock_demo,
            delete_demo_project,
            get_store_items,
            sync_online_store_versions,
            download_and_install_item,
            check_github_update,
            download_and_apply_update,
            restart_app,
            window_close_or_hide,
            window_toggle_maximize,
            show_main_window,
            exit_app,
            resize_tray_window,
            resize_main_window,
            pro_get_manager_url,
            pro_get_hosts,
            pro_save_hosts_raw,
            pro_add_host,
            pro_toggle_host,
            pro_delete_host,
            pro_scan_images,
            pro_convert_webp,
            pro_trim_images,
            pro_undo_images,
            pro_scan_media_ratios,
            pro_seed_sample_data,
            pro_list_schemas,
            pro_read_schema,
            pro_save_schema,
            pro_scan_cache,
            pro_clean_cache,
            pro_check_ai_key,
            pro_scan_sync,
            pro_sync_push,
            pro_restore_snapshot,
            pro_delete_snapshot,
            rbw_pro_dispatch,
            rbw_pro_load_image,
            start_color_picker,
            get_color_picker_status,
            install_macos_homebrew_services,
            ftp_explorer::fz_get_presets,
            ftp_explorer::fz_get_site_manager_data,
            ftp_explorer::fz_save_custom_sites,
            ftp_explorer::fz_download_full_project_zip,
            ftp_explorer::fz_resolve_project_context,
            ftp_explorer::fz_local_roots,
            ftp_explorer::fz_list_local,
            ftp_explorer::fz_local_mkdir,
            ftp_explorer::fz_local_rename,
            ftp_explorer::fz_local_move,
            ftp_explorer::fz_local_delete,
            ftp_explorer::fz_open_local_in_explorer,
            ftp_explorer::fz_connect,
            ftp_explorer::fz_disconnect,
            ftp_explorer::fz_diagnose_connection,
            ftp_explorer::fz_list_remote,
            ftp_explorer::fz_remote_mkdir,
            ftp_explorer::fz_remote_rename,
            ftp_explorer::fz_remote_move,
            ftp_explorer::fz_remote_delete,
            ftp_explorer::fz_remote_chmod,
            ftp_explorer::fz_remote_read_text,
            ftp_explorer::fz_remote_save_text,
            ftp_explorer::fz_open_file_in_editor,
            ftp_explorer::fz_confirm_upload_edited,
            ftp_explorer::fz_stop_edit_watch,
            ftp_explorer::fz_remote_extract_zip,
            ftp_explorer::fz_enqueue_transfer,
            ftp_explorer::fz_get_queue_status,
            ftp_explorer::fz_cancel_transfer,
            ftp_explorer::fz_retry_failed,
            ftp_explorer::fz_clear_finished
        ])
        .run(tauri::generate_context!())
        .expect("Lỗi khởi chạy ứng dụng RBWStudio");
}

#[cfg(test)]
mod update_tests {
    use super::*;

    #[test]
    fn test_version_comparisons() {
        assert!(is_version_newer("v1.0.1", "1.0.0"));
        assert!(is_version_newer("1.1.0", "1.0.0"));
        assert!(is_version_newer("2.0.0", "1.9.9"));
        assert!(is_version_newer("1.0.0.1", "1.0.0"));
        assert!(!is_version_newer("1.0.0", "1.0.0"));
        assert!(!is_version_newer("v1.0.0", "1.0.0"));
        assert!(!is_version_newer("0.9.9", "1.0.0"));
    }
}
