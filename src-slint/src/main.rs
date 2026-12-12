#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_state;
mod bridge_security;
mod color_picker;
mod config;
mod db;
mod deploy;
mod downloads;
mod events;
mod ftp_explorer;
mod mail;
mod pro_tools;
mod rbw_pro_backend;
mod schema_builder;
mod services;
mod sites;
mod tray_and_bridge;
mod ui_core_tabs;
mod ui_filezilla;
mod ui_pro;
mod updater;

slint::include_modules!();

use slint::{CloseRequestResponse, ComponentHandle, SharedString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn main() -> Result<(), slint::PlatformError> {
    if std::env::var_os("SLINT_BACKEND").is_none() {
        std::env::set_var("SLINT_BACKEND", "winit-skia");
    }
    // 1. Clean up stale update artifacts from previous auto-updates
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
    std::thread::spawn(|| {
        fn prune_old_files(dir: &std::path::Path, max_age: std::time::Duration) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            let now = std::time::SystemTime::now();
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    prune_old_files(&p, max_age);
                    if std::fs::read_dir(&p).map(|mut d| d.next().is_none()).unwrap_or(false) {
                        let _ = std::fs::remove_dir(&p);
                    }
                } else if let Ok(meta) = entry.metadata() {
                    let age_ok = meta
                        .modified()
                        .or_else(|_| meta.created())
                        .ok()
                        .and_then(|t| now.duration_since(t).ok())
                        .map(|d| d >= max_age)
                        .unwrap_or(false);
                    if age_ok {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }
        let max_age = std::time::Duration::from_secs(48 * 3600);
        let tmp = std::env::temp_dir();
        for folder in ["rbw_fz_edit", "rbw_pro_fm_edit"] {
            let dir = tmp.join(folder);
            if dir.exists() {
                prune_old_files(&dir, max_age);
            }
        }
    });

    // 2. Single instance guard
    let _single_instance = tray_and_bridge::ensure_single_instance_or_activate();

    // 3. Startup directories & SMTP sandbox
    config::ensure_directories();
    let _ = db::init_database();
    mail::start_smtp_server();

    let args: Vec<String> = std::env::args().collect();
    let is_autostart = args.iter().any(|a| {
        let l = a.to_lowercase();
        l == "--autostart" || l == "-a" || l == "/autostart" || l == "--hidden" || l.contains("autostart")
    });

    let settings = config::load_app_settings();
    if is_autostart || settings.auto_start {
        let settings_clone = settings.clone();
        std::thread::spawn(move || {
            services::start_all_services_fast(&settings_clone);
        });
    }

    // 4. Create Slint MainWindow & shared runtime state
    let win = MainWindow::new()?;
    let weak = win.as_weak();
    let visible_flag = Arc::new(AtomicBool::new(!is_autostart));
    let state = app_state::new_shared_state();
    let fz_initialized = Arc::new(AtomicBool::new(false));
    let pro_initialized = Arc::new(AtomicBool::new(false));

    win.set_os_platform(SharedString::from(std::env::consts::OS));
    win.set_os_badge(SharedString::from(format!(
        "v{} · {} · Slint Native",
        env!("CARGO_PKG_VERSION"),
        if cfg!(target_os = "macos") { "macOS" } else if cfg!(target_os = "windows") { "Windows" } else { "Linux" }
    )));
    win.set_current_version(SharedString::from(env!("CARGO_PKG_VERSION")));

    // 5. Event dispatcher replacing Tauri AppHandle::emit
    let app_handle = {
        let w_ev = weak.clone();
        let st_ev = Arc::clone(&state);
        events::AppHandle::new(move |event, payload| match event {
            "store-synced" => {
                if let Some(items) = payload.get("items").and_then(|v| serde_json::from_value::<Vec<downloads::DownloadItem>>(v.clone()).ok()) {
                    let online = payload.get("online").and_then(|v| v.as_bool()).unwrap_or(false);
                    {
                        st_ev.lock().unwrap().store_items = items;
                    }
                    let w_ui = w_ev.clone();
                    let st_ui = Arc::clone(&st_ev);
                    let _ = w_ev.upgrade_in_event_loop(move |win| {
                        win.set_store_sync_subtitle(SharedString::from(if online {
                            "Đã đồng bộ phiên bản mới nhất từ máy chủ chính chủ".to_string()
                        } else {
                            "Tải bản chính chủ, tự động giải nén và cấu hình sẵn sàng sử dụng".to_string()
                        }));
                        ui_core_tabs::push_store_to_ui(&win, &st_ui);
                        let _ = w_ui;
                    });
                }
            }
            "store-download-progress" => {
                let id = payload.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let pct = payload.get("progress").and_then(|v| v.as_u64()).unwrap_or(0) as f32;
                let st_txt = payload.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let done = payload.get("done").and_then(|v| v.as_bool()).unwrap_or(false);
                let err = payload.get("error").and_then(|v| v.as_str()).unwrap_or("").to_string();
                {
                    let mut guard = st_ev.lock().unwrap();
                    if done {
                        guard.store_progress.remove(&id);
                        if err.is_empty() {
                            guard.store_items = downloads::get_store_items();
                        }
                    } else {
                        guard.store_progress.insert(
                            id,
                            app_state::StoreDlProgress {
                                downloading: true,
                                progress: pct,
                                status: st_txt.clone(),
                            },
                        );
                    }
                }
                let st_ui = Arc::clone(&st_ev);
                let w_ui = w_ev.clone();
                let _ = w_ev.upgrade_in_event_loop(move |win| {
                    ui_core_tabs::push_store_to_ui(&win, &st_ui);
                    if done {
                        if err.is_empty() {
                            let s = services::get_service_status();
                            let cfg = config::load_app_settings();
                            ui_core_tabs::push_service_status(&win, &s, &cfg);
                            app_state::show_toast(&w_ui, &st_txt, "success");
                        } else {
                            app_state::show_toast(&w_ui, &err, "error");
                        }
                    }
                });
            }
            "fz-queue-update" => {
                let p_clone = payload.clone();
                let _ = w_ev.upgrade_in_event_loop(move |win| {
                    ui_filezilla::push_fz_queue_to_ui(&win, &p_clone);
                });
            }
            "fz-delete-finished" => {
                let status = payload.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let label = payload.get("label").and_then(|v| v.as_str()).unwrap_or("mục").to_string();
                let pane = payload.get("pane").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let parent_dir = payload.get("parentDir").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let err_msg = payload.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let w_ui = w_ev.clone();
                let st_del = Arc::clone(&st_ev);
                let _ = w_ev.upgrade_in_event_loop(move |win| {
                    if pane == "local" {
                        win.invoke_fz_local_refresh();
                    } else if pane == "remote" {
                        win.invoke_fz_remote_refresh();
                    }
                    if status == "success" {
                        ui_filezilla::record_fz_history(
                            &w_ui,
                            &st_del,
                            &pane,
                            if pane == "remote" { "Xóa (Host)" } else { "Xóa (Local)" },
                            &label,
                            &parent_dir,
                            "Đã xóa khỏi hệ thống",
                            vec![],
                            false,
                        );
                        app_state::show_toast(&w_ui, &format!("Đã xóa {} thành công!", label), "success");
                    } else if status == "cancelled" {
                        app_state::show_toast(&w_ui, &format!("Đã hủy xóa {}", label), "info");
                    } else if !err_msg.is_empty() {
                        app_state::show_toast(&w_ui, &format!("Lỗi khi xóa: {}", err_msg), "error");
                    }
                });
            }
            "fz-fullzip-finished" => {
                let ok = payload.get("status").and_then(|v| v.as_str()) == Some("success");
                let is_clean = payload.get("clean").and_then(|v| v.as_bool()).unwrap_or(false);
                let db_exported = payload.get("dbExported").and_then(|v| v.as_bool()).unwrap_or(false);
                let db_name = payload.get("dbName").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let local_path = payload.get("localPath").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let err_msg = payload.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let w_ui = w_ev.clone();
                let _ = w_ev.upgrade_in_event_loop(move |win| {
                    win.invoke_fz_local_refresh();
                    if ok {
                        let sql_note = if db_exported {
                            if is_clean { format!(" + SQL rỗng ({})", db_name) } else { format!(" + SQL ({})", db_name) }
                        } else {
                            " (không có DB)".to_string()
                        };
                        let prefix = if is_clean { "Source sạch" } else { "Full Source" };
                        app_state::show_toast(&w_ui, &format!("Đã lưu {}{}: {}", prefix, sql_note, local_path), "success");
                    } else if !err_msg.is_empty() {
                        app_state::show_toast(&w_ui, &format!("Lỗi tải gói ZIP: {}", err_msg), "error");
                    }
                });
            }
            "fz-external-file-changed" => {
                let wid = payload.get("watchId").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let fname = payload.get("fileName").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let rpath = payload.get("remotePath").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let w_ui = w_ev.clone();
                let st_ext = Arc::clone(&st_ev);
                let _ = w_ev.upgrade_in_event_loop(move |win| {
                    if win.get_fz_auto_save_ext() && !wid.is_empty() {
                        let w_bg = w_ui.clone();
                        let st_bg = Arc::clone(&st_ext);
                        let wid_bg = wid.clone();
                        let fname_bg = fname.clone();
                        let rpath_bg = rpath.clone();
                        std::thread::spawn(move || {
                            match ftp_explorer::fz_confirm_upload_edited(wid_bg, false) {
                                Ok(_) => {
                                    ui_filezilla::record_fz_history(
                                        &w_bg,
                                        &st_bg,
                                        "remote",
                                        "Tự động lưu (Editor)",
                                        &fname_bg,
                                        "",
                                        &rpath_bg,
                                        vec![],
                                        false,
                                    );
                                    let _ = w_bg.upgrade_in_event_loop(|win| {
                                        win.invoke_fz_remote_refresh();
                                    });
                                    app_state::show_toast(&w_bg, &format!("Đã tự động lưu \"{}\" lên Host!", fname_bg), "success");
                                }
                                Err(e) => app_state::show_toast(&w_bg, &format!("Lỗi tự động lưu lên Host: {}", e), "error"),
                            }
                        });
                    } else {
                        win.set_fz_active_watch_id(SharedString::from(wid));
                        win.set_fz_active_watch_file(SharedString::from(fname.clone()));
                        win.set_modal_fz_ext_save_filename(SharedString::from(fname));
                        win.set_modal_fz_ext_save_remote_path(SharedString::from(rpath));
                        win.set_modal_fz_ext_save_stop_watch(false);
                        win.set_modal_fz_ext_save_auto_future(false);
                        win.set_active_modal(SharedString::from("fz-ext-save"));
                    }
                });
            }
            "color-picker-status" => {
                let reg = payload.get("registered").and_then(|v| v.as_bool()).unwrap_or(false);
                let hk = payload.get("hotkey").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let err = payload.get("error").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let txt = if reg { format!("Đã bật: {}", hk) } else if !err.is_empty() { err } else { "Chưa đăng ký".to_string() };
                let _ = w_ev.upgrade_in_event_loop(move |win| {
                    win.set_cfg_color_hotkey_status(SharedString::from(txt));
                });
            }
            "color-picker-picked" => {
                let hex = payload.get("hex").and_then(|v| v.as_str()).unwrap_or("").to_string();
                if !hex.is_empty() {
                    app_state::show_toast(&w_ev, &format!("Đã copy màu {} vào Clipboard!", hex), "success");
                }
            }
            "color-picker-error" => {
                if let Some(err) = payload.as_str() {
                    app_state::show_toast(&w_ev, err, "error");
                }
            }
            _ => {}
        })
    };

    // 6. Wire UI callbacks
    ui_core_tabs::wire_core_callbacks(&win, Arc::clone(&state), app_handle.clone(), Arc::clone(&visible_flag));
    ui_filezilla::wire_filezilla_callbacks(&win, Arc::clone(&state), app_handle.clone());
    ui_pro::wire_pro_callbacks(&win, Arc::clone(&state));

    {
        let w_tab = weak.clone();
        let st_tab = Arc::clone(&state);
        let fz_init = Arc::clone(&fz_initialized);
        let pro_init = Arc::clone(&pro_initialized);
        let last_pro_mode = Arc::new(AtomicBool::new(false));
        win.on_tab_changed(move |tab| {
            let t = tab.to_string();
            let is_pro = t == "pro" || t == "filezilla";
            let prev_pro = last_pro_mode.swap(is_pro, Ordering::SeqCst);
            if is_pro != prev_pro {
                if let Some(m) = w_tab.upgrade() {
                    if !m.window().is_maximized() {
                        let (tw, th) = if is_pro { (1440.0_f32, 920.0_f32) } else { (1080.0_f32, 680.0_f32) };
                        m.window().set_size(slint::LogicalSize::new(tw, th));
                        center_window_on_screen(&m, tw, th);
                    }
                }
            }
            if t == "filezilla" && !fz_init.swap(true, Ordering::SeqCst) {
                ui_filezilla::init_filezilla_tab(&w_tab, &st_tab);
            } else if t == "pro" && !pro_init.swap(true, Ordering::SeqCst) {
                ui_pro::init_pro_dashboard(&w_tab, &st_tab);
            }
        });
    }

    // 7. System tray, Color Picker hotkey & Extension HTTP bridge
    color_picker::start_hotkey_listener(app_handle.clone());
    let _tray_guard = tray_and_bridge::setup_tray(weak.clone(), Arc::clone(&visible_flag));
    tray_and_bridge::start_studio_bridge_server(weak.clone(), Arc::clone(&visible_flag));

    // 8. Window close handler (minimize to tray OR exit cleanly)
    {
        let w_close = weak.clone();
        let vf_close = Arc::clone(&visible_flag);
        win.window().on_close_requested(move || {
            let cfg = config::load_app_settings();
            if cfg.minimize_to_tray {
                vf_close.store(false, Ordering::SeqCst);
                CloseRequestResponse::HideWindow
            } else {
                let _ = w_close;
                vf_close.store(false, Ordering::SeqCst);
                std::thread::spawn(|| {
                    let _ = services::stop_web_service();
                    let _ = services::stop_php_service();
                    let _ = services::stop_mysql_service();
                    let _ = slint::invoke_from_event_loop(|| {
                        let _ = slint::quit_event_loop();
                    });
                });
                CloseRequestResponse::HideWindow
            }
        });
    }

    // 9. Async initial load (zero startup lag)
    {
        let w_init = weak.clone();
        let st_init = Arc::clone(&state);
        let ah_init = app_handle.clone();
        std::thread::spawn(move || {
            let cfg = config::load_app_settings();
            let status = services::get_service_status();
            let sites_vec = sites::get_sites_list();
            let emails_vec = mail::load_emails();
            let store_vec = downloads::get_store_items();

            {
                let mut g = st_init.lock().unwrap();
                g.sites = sites_vec.clone();
                g.emails = emails_vec.clone();
                g.store_items = store_vec;
            }

            let st_ui = Arc::clone(&st_init);
            let _ = w_init.upgrade_in_event_loop(move |win| {
                ui_core_tabs::push_service_status(&win, &status, &cfg);
                ui_core_tabs::push_sites_to_ui(&win, &sites_vec, "");
                ui_core_tabs::push_emails_to_ui(&win, &emails_vec);
                ui_core_tabs::push_store_to_ui(&win, &st_ui);
                ui_core_tabs::load_settings_into_ui(&win, &st_ui);
            });

            downloads::sync_online_versions_background(ah_init);
        });
    }

    // 10. Lightweight status poller (pauses completely when hidden in tray!)
    {
        let w_poll = weak.clone();
        let st_poll = Arc::clone(&state);
        let vf_poll = Arc::clone(&visible_flag);
        let ah_poll = app_handle.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(3));
            if !vf_poll.load(Ordering::Relaxed) {
                continue;
            }
            let cfg = config::load_app_settings();
            let status = services::get_service_status();
            let emails_vec = mail::load_emails();
            let unread = emails_vec.iter().filter(|e| !e.is_read).count() as i32;
            {
                st_poll.lock().unwrap().emails = emails_vec.clone();
            }
            let st_attach = Arc::clone(&st_poll);
            let ah_attach = ah_poll.clone();
            let _ = w_poll.upgrade_in_event_loop(move |win| {
                ui_core_tabs::push_service_status(&win, &status, &cfg);
                win.set_unread_mail_count(unread);
                #[cfg(target_os = "windows")]
                win_drop::try_attach_os_file_drop(win.as_weak(), Arc::clone(&st_attach), ah_attach.clone());
            });
        });
    }

    if !is_autostart {
        win.show()?;
        center_window_on_screen(&win, 1080.0, 680.0);
        #[cfg(target_os = "windows")]
        win_drop::try_attach_os_file_drop(weak.clone(), Arc::clone(&state), app_handle.clone());
    }

    slint::run_event_loop_until_quit()?;
    Ok(())
}

fn center_window_on_screen(win: &MainWindow, logical_w: f32, logical_h: f32) {
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct RECT {
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
        }
        extern "system" {
            fn SystemParametersInfoW(uiAction: u32, uiParam: u32, pvParam: *mut RECT, fWinIni: u32) -> i32;
        }
        const SPI_GETWORKAREA: u32 = 0x0030;
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut rc, 0) };
        if ok != 0 && rc.right > rc.left && rc.bottom > rc.top {
            let sf = win.window().scale_factor().max(1.0);
            let pw = (logical_w * sf).round() as i32;
            let ph = (logical_h * sf).round() as i32;
            let work_w = rc.right - rc.left;
            let work_h = rc.bottom - rc.top;
            let x = rc.left + ((work_w - pw) / 2).max(0);
            let y = rc.top + ((work_h - ph) / 2).max(0);
            win.window().set_position(slint::PhysicalPosition::new(x, y));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (win, logical_w, logical_h);
    }
}

#[cfg(target_os = "windows")]
mod win_drop {
    use super::*;
    use std::sync::atomic::AtomicIsize;

    const WM_DROPFILES: u32 = 0x0233;
    const WM_COPYGLOBALDATA: u32 = 0x0049;
    const MSGFLT_ALLOW: u32 = 1;

    #[repr(C)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    type SubclassProc = unsafe extern "system" fn(
        hwnd: isize,
        u_msg: u32,
        w_param: usize,
        l_param: isize,
        u_id_subclass: usize,
        dw_ref_data: usize,
    ) -> isize;
    type EnumWindowsProc = unsafe extern "system" fn(hwnd: isize, l_param: isize) -> i32;

    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(
            hwnd: isize,
            pfn_subclass: SubclassProc,
            u_id_subclass: usize,
            dw_ref_data: usize,
        ) -> i32;
        fn DefSubclassProc(hwnd: isize, u_msg: u32, w_param: usize, l_param: isize) -> isize;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn DragAcceptFiles(hwnd: isize, f_accept: i32);
        fn DragQueryFileW(h_drop: isize, i_file: u32, lpsz_file: *mut u16, cch: u32) -> u32;
        fn DragQueryPoint(h_drop: isize, ppt: *mut POINT) -> i32;
        fn DragFinish(h_drop: isize);
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(lp_enum_func: EnumWindowsProc, l_param: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
        fn GetWindowTextW(hwnd: isize, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn GetClientRect(hwnd: isize, lp_rect: *mut RECT) -> i32;
        fn ChangeWindowMessageFilterEx(
            hwnd: isize,
            message: u32,
            action: u32,
            p_change_filter_struct: *mut core::ffi::c_void,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    #[link(name = "ole32")]
    extern "system" {
        fn RevokeDragDrop(hwnd: isize) -> i32;
    }

    struct DropCtx {
        weak: slint::Weak<MainWindow>,
        state: app_state::SharedState,
        app_handle: events::AppHandle,
    }

    struct FindState {
        pid: u32,
        found: isize,
    }

    static HOOKED_HWND: AtomicIsize = AtomicIsize::new(0);

    unsafe extern "system" fn enum_cb(hwnd: isize, l_param: isize) -> i32 {
        let st = &mut *(l_param as *mut FindState);
        let mut wpid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut wpid);
        if wpid != st.pid || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title.contains("RBWStudio") {
                st.found = hwnd;
                return 0;
            }
        }
        1
    }

    unsafe extern "system" fn drop_subclass_proc(
        hwnd: isize,
        u_msg: u32,
        w_param: usize,
        l_param: isize,
        _u_id_subclass: usize,
        dw_ref_data: usize,
    ) -> isize {
        if u_msg == WM_DROPFILES && dw_ref_data != 0 {
            let ctx = &*(dw_ref_data as *const DropCtx);
            let hdrop = w_param as isize;
            let mut pt = POINT { x: 0, y: 0 };
            DragQueryPoint(hdrop, &mut pt);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, std::ptr::null_mut(), 0);
            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0);
                if len > 0 {
                    let mut buf = vec![0u16; len as usize + 1];
                    let copied = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), len + 1);
                    if copied > 0 {
                        paths.push(String::from_utf16_lossy(&buf[..copied as usize]));
                    }
                }
            }
            DragFinish(hdrop);

            if !paths.is_empty() {
                let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                GetClientRect(hwnd, &mut rect);
                let client_w = (rect.right - rect.left).max(1) as f32;
                let drop_x = pt.x as f32;
                let weak_ui = ctx.weak.clone();
                let st_ui = Arc::clone(&ctx.state);
                let ah_ui = ctx.app_handle.clone();
                let _ = ctx.weak.upgrade_in_event_loop(move |win| {
                    let sf = win.window().scale_factor().max(1.0);
                    let logical_w = client_w / sf;
                    let logical_x = drop_x / sf;
                    let sidebar_w = 200.0_f32;
                    let split_mid = sidebar_w + (logical_w - sidebar_w).max(0.0) * 0.5;
                    let target_pane = if logical_x >= split_mid { "remote" } else { "local" };
                    ui_filezilla::handle_external_os_drop(
                        weak_ui,
                        &st_ui,
                        &ah_ui,
                        target_pane,
                        paths,
                    );
                });
            }
            return 0;
        }
        DefSubclassProc(hwnd, u_msg, w_param, l_param)
    }

    pub fn try_attach_os_file_drop(
        weak: slint::Weak<MainWindow>,
        state: app_state::SharedState,
        app_handle: events::AppHandle,
    ) {
        unsafe {
            let mut fs = FindState {
                pid: GetCurrentProcessId(),
                found: 0,
            };
            EnumWindows(enum_cb, &mut fs as *mut FindState as isize);
            let hwnd = fs.found;
            if hwnd == 0 {
                return;
            }
            if HOOKED_HWND.load(Ordering::SeqCst) == hwnd {
                return;
            }
            if HOOKED_HWND
                .compare_exchange(0, hwnd, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return;
            }
            let _ = RevokeDragDrop(hwnd);
            DragAcceptFiles(hwnd, 1);
            ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES, MSGFLT_ALLOW, std::ptr::null_mut());
            ChangeWindowMessageFilterEx(hwnd, WM_COPYGLOBALDATA, MSGFLT_ALLOW, std::ptr::null_mut());
            let ctx = Box::into_raw(Box::new(DropCtx {
                weak,
                state,
                app_handle,
            })) as usize;
            SetWindowSubclass(hwnd, drop_subclass_proc, 9001, ctx);
        }
    }
}
