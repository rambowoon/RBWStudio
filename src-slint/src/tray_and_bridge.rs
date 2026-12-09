use crate::{config, rbw_pro_backend, services, sites, MainWindow, TrayPopup};
use single_instance::SingleInstance;
use slint::{ComponentHandle, SharedString, Weak};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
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
    let icon = load_tray_icon_image().ok()?;
    let tray = TrayIconBuilder::new()
        .with_tooltip("RBWStudio — Portable Web Server Manager")
        .with_icon(icon)
        .build()
        .ok()?;

    // Create custom Slint TrayPopup window (matches old app's tray.html)
    let tray_popup = TrayPopup::new().ok()?;
    let tray_weak = tray_popup.as_weak();
    let tray_visible = Arc::new(AtomicBool::new(false));

    let refresh_tray_status = |tw: &Weak<TrayPopup>| {
        let tw_bg = tw.clone();
        std::thread::spawn(move || {
            let settings = config::load_app_settings();
            let st = services::get_service_status();
            let web_lbl = if settings.default_web_server.eq_ignore_ascii_case("nginx") {
                "Nginx".to_string()
            } else {
                "Apache".to_string()
            };
            let php_lbl = if settings.active_php_version.trim().is_empty() {
                "PHP FastCGI".to_string()
            } else {
                format!("PHP {}", settings.active_php_version)
            };
            let _ = tw_bg.upgrade_in_event_loop(move |tp| {
                tp.set_web_label(SharedString::from(web_lbl));
                tp.set_php_label(SharedString::from(php_lbl));
                tp.set_web_running(st.web_running);
                tp.set_php_running(st.php_running);
                tp.set_mysql_running(st.mysql_running);
            });
        });
    };

    {
        let tw = tray_weak.clone();
        tray_popup.on_toggle_service(move |svc| {
            let svc_s = svc.to_string();
            let tw_bg = tw.clone();
            std::thread::spawn(move || {
                let settings = config::load_app_settings();
                let st = services::get_service_status();
                match svc_s.as_str() {
                    "web" => {
                        if st.web_running { let _ = services::stop_web_service(); } else { let _ = services::start_web_service(&settings); }
                    }
                    "php" => {
                        if st.php_running { let _ = services::stop_php_service(); } else { let _ = services::start_php_service(&settings); }
                    }
                    "mysql" => {
                        if st.mysql_running { let _ = services::stop_mysql_service(); } else { let _ = services::start_mysql_service(&settings); }
                    }
                    _ => {}
                }
                let st2 = services::get_service_status();
                let _ = tw_bg.upgrade_in_event_loop(move |tp| {
                    tp.set_web_running(st2.web_running);
                    tp.set_php_running(st2.php_running);
                    tp.set_mysql_running(st2.mysql_running);
                });
            });
        });
    }
    {
        let tw = tray_weak.clone();
        tray_popup.on_start_all(move || {
            let tw_bg = tw.clone();
            std::thread::spawn(move || {
                let settings = config::load_app_settings();
                services::start_all_services_fast(&settings);
                let st = services::get_service_status();
                let _ = tw_bg.upgrade_in_event_loop(move |tp| {
                    tp.set_web_running(st.web_running);
                    tp.set_php_running(st.php_running);
                    tp.set_mysql_running(st.mysql_running);
                });
            });
        });
    }
    {
        let tw = tray_weak.clone();
        tray_popup.on_stop_all(move || {
            let tw_bg = tw.clone();
            std::thread::spawn(move || {
                let _ = services::stop_web_service();
                let _ = services::stop_php_service();
                let _ = services::stop_mysql_service();
                let st = services::get_service_status();
                let _ = tw_bg.upgrade_in_event_loop(move |tp| {
                    tp.set_web_running(st.web_running);
                    tp.set_php_running(st.php_running);
                    tp.set_mysql_running(st.mysql_running);
                });
            });
        });
    }
    {
        let w_dash = weak.clone();
        let vis_dash = Arc::clone(&visible_flag);
        let tw = tray_weak.clone();
        let tv = Arc::clone(&tray_visible);
        tray_popup.on_open_dashboard(move || {
            tv.store(false, Ordering::SeqCst);
            if let Some(tp) = tw.upgrade() { let _ = tp.hide(); }
            bring_window_to_front(&w_dash, &vis_dash);
        });
    }
    {
        let tw = tray_weak.clone();
        let tv = Arc::clone(&tray_visible);
        tray_popup.on_open_pma(move || {
            tv.store(false, Ordering::SeqCst);
            if let Some(tp) = tw.upgrade() { let _ = tp.hide(); }
            let settings = config::load_app_settings();
            let p = if settings.web_port == 80 { String::new() } else { format!(":{}", settings.web_port) };
            let _ = sites::open_url_in_browser(&format!("http://localhost{}/phpmyadmin/", p));
        });
    }
    {
        let tw = tray_weak.clone();
        let tv = Arc::clone(&tray_visible);
        tray_popup.on_open_localhost(move || {
            tv.store(false, Ordering::SeqCst);
            if let Some(tp) = tw.upgrade() { let _ = tp.hide(); }
            let settings = config::load_app_settings();
            let p = if settings.web_port == 80 { String::new() } else { format!(":{}", settings.web_port) };
            let _ = sites::open_url_in_browser(&format!("http://localhost{}", p));
        });
    }
    {
        let tw = tray_weak.clone();
        let tv = Arc::clone(&tray_visible);
        tray_popup.on_hide_popup(move || {
            tv.store(false, Ordering::SeqCst);
            if let Some(tp) = tw.upgrade() { let _ = tp.hide(); }
        });
    }
    {
        let tw = tray_weak.clone();
        let tv = Arc::clone(&tray_visible);
        tray_popup.on_quit_app(move || {
            tv.store(false, Ordering::SeqCst);
            if let Some(tp) = tw.upgrade() { let _ = tp.hide(); }
            std::thread::spawn(|| {
                let _ = services::stop_web_service();
                let _ = services::stop_php_service();
                let _ = services::stop_mysql_service();
                let _ = slint::invoke_from_event_loop(|| {
                    let _ = slint::quit_event_loop();
                });
            });
        });
    }

    // Keep tray_popup alive by leaking a handle or moving into event listener? Keep Box::leak on TrayPopup?
    // No, Slint windows live on the event loop until dropped, so keep `tray_popup` alive inside the thread or leak a handle:
    std::mem::forget(tray_popup);

    // Tray icon click events: Right-click toggles TrayPopup above taskbar; Left-click restores main window
    let w_click = weak;
    let vis_click = visible_flag;
    let tw_click = tray_weak;
    let tv_click = tray_visible;
    std::thread::spawn(move || {
        let rx = TrayIconEvent::receiver();
        while let Ok(event) = rx.recv() {
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Up,
                    position,
                    ..
                } => {
                    let is_vis = tv_click.load(Ordering::SeqCst);
                    if is_vis {
                        tv_click.store(false, Ordering::SeqCst);
                        let _ = tw_click.upgrade_in_event_loop(|tp| {
                            let _ = tp.hide();
                        });
                    } else {
                        tv_click.store(true, Ordering::SeqCst);
                        refresh_tray_status(&tw_click);
                        let px = position.x;
                        let py = position.y;
                        let tv_watch = Arc::clone(&tv_click);
                        let _ = tw_click.upgrade_in_event_loop(move |tp| {
                            let sf = tp.window().scale_factor().max(1.0) as f64;
                            let phys_w = 270.0 * sf;
                            let phys_h = 416.0 * sf;
                            let x = (px - phys_w / 2.0).max(10.0) as i32;
                            #[cfg(target_os = "macos")]
                            let y = (py + 10.0).max(10.0) as i32;
                            #[cfg(not(target_os = "macos"))]
                            let y = (py - phys_h - 10.0).max(10.0) as i32;
                            tp.window().set_position(slint::PhysicalPosition::new(x, y));
                            let _ = tp.show();
                            #[cfg(target_os = "windows")]
                            focus_tray_popup_and_watch(tp.as_weak(), Arc::clone(&tv_watch));
                        });
                    }
                }
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => {
                    tv_click.store(false, Ordering::SeqCst);
                    let _ = tw_click.upgrade_in_event_loop(|tp| {
                        let _ = tp.hide();
                    });
                    #[cfg(not(target_os = "macos"))]
                    bring_window_to_front(&w_click, &vis_click);
                }
                _ => {}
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

#[cfg(target_os = "windows")]
fn focus_tray_popup_and_watch(tw: Weak<TrayPopup>, tv: Arc<AtomicBool>) {
    extern "system" {
        fn FindWindowW(lpClassName: *const u16, lpWindowName: *const u16) -> isize;
        fn SetForegroundWindow(hWnd: isize) -> i32;
        fn GetForegroundWindow() -> isize;
    }
    let title_utf16: Vec<u16> = "RBWStudio Tray\0".encode_utf16().collect();
    let hwnd = unsafe { FindWindowW(std::ptr::null(), title_utf16.as_ptr()) };
    if hwnd == 0 {
        return;
    }
    unsafe {
        SetForegroundWindow(hwnd);
    }
    std::thread::spawn(move || {
        // Give Windows a brief moment to settle focus, then auto-hide if user clicks outside
        std::thread::sleep(Duration::from_millis(180));
        loop {
            if !tv.load(Ordering::SeqCst) {
                break;
            }
            let fg = unsafe { GetForegroundWindow() };
            if fg != hwnd {
                tv.store(false, Ordering::SeqCst);
                let _ = tw.upgrade_in_event_loop(|tp| {
                    let _ = tp.hide();
                });
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
}
