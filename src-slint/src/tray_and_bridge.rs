use crate::{config, rbw_pro_backend, services, sites, MainWindow};
use single_instance::SingleInstance;
use slint::{ComponentHandle, SharedString, Weak};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub fn ensure_single_instance_or_activate() -> Option<SingleInstance> {
    let instance = SingleInstance::new("rbwstudio_single_instance_lock").ok()?;
    if !instance.is_single() {
        // Ask running instance to bring main window to front
        if let Ok(mut stream) = std::net::TcpStream::connect_timeout(
            &"127.0.0.1:47821".parse().unwrap(),
            Duration::from_millis(500),
        ) {
            let _ = stream.write_all(b"GET /show HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
            let _ = stream.flush();
        }
        std::process::exit(0);
    }
    Some(instance)
}

pub fn bring_window_to_front(weak: &Weak<MainWindow>, visible_flag: &Arc<AtomicBool>) {
    visible_flag.store(true, Ordering::SeqCst);
    let _ = weak.upgrade_in_event_loop(|win| {
        let _ = win.show();
        win.window().set_minimized(false);
    });
}

pub fn hide_window_to_tray(weak: &Weak<MainWindow>, visible_flag: &Arc<AtomicBool>) {
    visible_flag.store(false, Ordering::SeqCst);
    let _ = weak.upgrade_in_event_loop(|win| {
        let _ = win.hide();
    });
}

fn load_tray_icon_image() -> Result<Icon, String> {
    let bytes = include_bytes!("../icons/icon.png");
    let img = image::load_from_memory(bytes)
        .map_err(|e| e.to_string())?
        .resize_exact(64, 64, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).map_err(|e| e.to_string())
}

pub fn setup_tray(weak: Weak<MainWindow>, visible_flag: Arc<AtomicBool>) -> Option<TrayIcon> {
    let header_title = format!("⚡ RBWStudio v{}", env!("CARGO_PKG_VERSION"));
    let header_i = MenuItem::with_id("title", &header_title, false, None);
    let show_i = MenuItem::with_id("show", "🖥️  Mở Bảng Điều Khiển (Dashboard)", true, None);
    let start_all_i = MenuItem::with_id("start_all", "▶  Start All Services", true, None);
    let stop_all_i = MenuItem::with_id("stop_all", "■  Stop All Services", true, None);
    let restart_all_i = MenuItem::with_id("restart_all", "🔄 Khởi động lại tất cả", true, None);

    let toggle_web_i = MenuItem::with_id("toggle_web", "🌐 Web Server (Apache/Nginx)", true, None);
    let toggle_php_i = MenuItem::with_id("toggle_php", "🐘 PHP FastCGI Engine", true, None);
    let toggle_mysql_i = MenuItem::with_id("toggle_mysql", "🗄️ MySQL / MariaDB", true, None);
    let svc_sub = Submenu::with_items(
        "⚙️ Dịch vụ riêng lẻ",
        true,
        &[&toggle_web_i, &toggle_php_i, &toggle_mysql_i],
    )
    .ok()?;

    let open_localhost_i = MenuItem::with_id("open_localhost", "🌍 Mở Localhost", true, None);
    let open_pma_i = MenuItem::with_id("open_pma", "📊 Quản trị phpMyAdmin", true, None);
    let open_www_i = MenuItem::with_id("open_www", "📂 Mở Thư mục Root (www)", true, None);

    let cfg_php_i = MenuItem::with_id("cfg_php", "Sửa php.ini", true, None);
    let cfg_web_i = MenuItem::with_id("cfg_web", "Sửa httpd.conf / nginx.conf", true, None);
    let cfg_my_i = MenuItem::with_id("cfg_my", "Sửa my.ini", true, None);
    let cfg_sub = Submenu::with_items(
        "📝 Chỉnh sửa Cấu hình nhanh",
        true,
        &[&cfg_php_i, &cfg_web_i, &cfg_my_i],
    )
    .ok()?;

    let sep1 = PredefinedMenuItem::separator();
    let sep2 = PredefinedMenuItem::separator();
    let sep3 = PredefinedMenuItem::separator();
    let quit_i = MenuItem::with_id("quit", "❌ Thoát hoàn toàn (Exit)", true, None);

    let menu = Menu::with_items(&[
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
    ])
    .ok()?;

    let icon = load_tray_icon_image().ok()?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("RBWStudio — Portable Web Server Manager")
        .with_icon(icon)
        .with_menu_on_left_click(cfg!(target_os = "macos"))
        .build()
        .ok()?;

    // Menu event listener
    let w_menu = weak.clone();
    let vis_menu = Arc::clone(&visible_flag);
    std::thread::spawn(move || {
        let rx = MenuEvent::receiver();
        while let Ok(event) = rx.recv() {
            match event.id.as_ref() {
                "show" => bring_window_to_front(&w_menu, &vis_menu),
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
                        std::thread::sleep(Duration::from_millis(300));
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
                    let p = if settings.web_port == 80 {
                        String::new()
                    } else {
                        format!(":{}", settings.web_port)
                    };
                    let _ = sites::open_url_in_browser(&format!("http://localhost{}", p));
                }
                "open_pma" => {
                    let settings = config::load_app_settings();
                    let p = if settings.web_port == 80 {
                        String::new()
                    } else {
                        format!(":{}", settings.web_port)
                    };
                    let _ = sites::open_url_in_browser(&format!("http://localhost{}/phpmyadmin/", p));
                }
                "open_www" => {
                    let root = config::get_www_base_dir();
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
                    std::thread::spawn(|| {
                        let _ = services::stop_web_service();
                        let _ = services::stop_php_service();
                        let _ = services::stop_mysql_service();
                        let _ = slint::invoke_from_event_loop(|| {
                            let _ = slint::quit_event_loop();
                        });
                    });
                }
                _ => {}
            }
        }
    });

    // Left-click tray icon restores main window on Windows/Linux
    let w_click = weak;
    let vis_click = visible_flag;
    std::thread::spawn(move || {
        let rx = TrayIconEvent::receiver();
        while let Ok(event) = rx.recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                #[cfg(not(target_os = "macos"))]
                bring_window_to_front(&w_click, &vis_click);
            }
        }
    });

    Some(tray)
}

pub fn start_studio_bridge_server(weak: Weak<MainWindow>, visible_flag: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let listener = match TcpListener::bind("127.0.0.1:47821") {
            Ok(l) => l,
            Err(_) => return,
        };

        for stream in listener.incoming().flatten() {
            let w_conn = weak.clone();
            let vis_conn = Arc::clone(&visible_flag);
            std::thread::spawn(move || {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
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

                if path == "/show" {
                    bring_window_to_front(&w_conn, &vis_conn);
                    send_http(&mut stream, "200 OK", r#"{"status":"ok"}"#);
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

                    bring_window_to_front(&w_conn, &vis_conn);
                    let pn_ui = project_name.clone();
                    let _ = w_conn.upgrade_in_event_loop(move |win| {
                        win.set_active_tab(SharedString::from("pro"));
                        win.invoke_tab_changed(SharedString::from("pro"));
                        if !pn_ui.is_empty() {
                            win.set_modal_new_proj_name(SharedString::from(pn_ui));
                            win.set_active_modal(SharedString::from("pro-new-project"));
                        }
                    });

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
