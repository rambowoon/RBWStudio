use crate::app_state::{format_bytes_human, show_toast, vec_str_model, SharedState};
use crate::events::AppHandle;
use crate::{ftp_explorer, FzFileRow, FzQueueItemRow, MainWindow};
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};
use std::path::PathBuf;
use std::sync::Arc;

fn build_server_input(win: &MainWindow) -> ftp_explorer::FzServerInput {
    ftp_explorer::FzServerInput {
        id: String::new(),
        name: String::new(),
        ftp_host: win.get_fz_host().to_string(),
        ftp_port: win.get_fz_port().trim().parse::<u16>().unwrap_or(21),
        ftp_user: win.get_fz_username().to_string(),
        ftp_pass: win.get_fz_password().to_string(),
        ftp_root: win.get_fz_remote_path().to_string(),
        web_domain: String::new(),
        da_user: String::new(),
        da_port: "2222".to_string(),
        tls_mode: win.get_fz_tls_mode().to_string(),
    }
}

fn matches_filter(entry: &Value, filter_lower: &str) -> bool {
    if filter_lower.is_empty() {
        return true;
    }
    entry
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_lowercase()
        .contains(filter_lower)
}

fn json_entries_to_rows_filtered(entries: &[Value], selected: &[bool], filter: &str) -> (Vec<FzFileRow>, usize) {
    let fl = filter.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut sel_cnt = 0usize;
    for (idx, e) in entries.iter().enumerate() {
        let is_sel = *selected.get(idx).unwrap_or(&false);
        if is_sel {
            sel_cnt += 1;
        }
        if !matches_filter(e, &fl) {
            continue;
        }
        let is_dir = e.get("isDir").or_else(|| e.get("is_dir")).and_then(|v| v.as_bool()).unwrap_or(false);
        let sz = e.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        rows.push(FzFileRow {
            entry_name: SharedString::from(e.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            entry_path: SharedString::from(e.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            is_dir,
            size_str: SharedString::from(if is_dir { "<DIR>".to_string() } else { format_bytes_human(sz) }),
            modified: SharedString::from(e.get("modified").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            permissions: SharedString::from(e.get("permissions").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            is_selected: is_sel,
        });
    }
    (rows, sel_cnt)
}

fn resolve_visible_index(entries: &[Value], filter: &str, vis_idx: usize) -> Option<usize> {
    let fl = filter.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| matches_filter(e, &fl))
        .nth(vis_idx)
        .map(|(real_i, _)| real_i)
}

pub fn push_fz_queue_to_ui(win: &MainWindow, payload: &Value) {
    let jobs = payload.get("jobs").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut running_cnt = 0usize;
    let mut queued_cnt = 0usize;
    let mut done_cnt = 0usize;
    let mut failed_cnt = 0usize;

    for j in &jobs {
        match j.get("status").and_then(|v| v.as_str()).unwrap_or("") {
            "running" | "zipping" | "extracting" => running_cnt += 1,
            "queued" => queued_cnt += 1,
            "completed" => done_cnt += 1,
            "failed" | "error" | "cancelled" => failed_cnt += 1,
            _ => {}
        }
    }
    let active_cnt = running_cnt + queued_cnt;
    win.set_fz_queue_count(active_cnt as i32);
    win.set_fz_queue_count_active(active_cnt as i32);
    win.set_fz_queue_count_done(done_cnt as i32);
    win.set_fz_queue_count_failed(failed_cnt as i32);
    win.set_fz_queue_count_history(jobs.len() as i32);

    let speed = payload.get("speedFormatted").and_then(|v| v.as_str()).unwrap_or("");
    let summary = if !speed.is_empty() && active_cnt > 0 {
        format!("Đang chạy: {} · Chờ: {} · Xong: {} · {}", running_cnt, queued_cnt, done_cnt, speed)
    } else {
        format!("Đang chạy: {} · Chờ: {} · Xong: {}", running_cnt, queued_cnt, done_cnt)
    };
    win.set_fz_queue_summary(SharedString::from(summary));

    let rows: Vec<FzQueueItemRow> = jobs
        .iter()
        .map(|j| {
            let total = j.get("totalBytes").and_then(|v| v.as_u64()).unwrap_or(0);
            let done = j.get("transferredBytes").and_then(|v| v.as_u64()).unwrap_or(0);
            let status = j.get("status").and_then(|v| v.as_str()).unwrap_or("");
            let pct = if status == "completed" {
                100.0
            } else if total > 0 {
                ((done as f64 / total as f64) * 100.0).min(100.0) as f32
            } else {
                0.0
            };
            FzQueueItemRow {
                job_id: j.get("id").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                direction: SharedString::from(j.get("direction").and_then(|v| v.as_str()).unwrap_or("").to_string()),
                file_name: SharedString::from(j.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string()),
                local_path: SharedString::from(j.get("localPath").and_then(|v| v.as_str()).unwrap_or("").to_string()),
                remote_path: SharedString::from(j.get("remotePath").and_then(|v| v.as_str()).unwrap_or("").to_string()),
                size_str: SharedString::from(if total > 0 { format_bytes_human(total) } else { "—".to_string() }),
                progress: pct,
                status_str: SharedString::from(
                    j.get("batchNote")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(status)
                        .to_string(),
                ),
                status_key: SharedString::from(status.to_string()),
                error_msg: SharedString::from(j.get("error").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            }
        })
        .collect();
    win.set_fz_queue_items(ModelRc::new(VecModel::from(rows)));
}

pub fn init_filezilla_tab(weak: &Weak<MainWindow>, state: &SharedState) {
    let w_bg = weak.clone();
    let st_bg = Arc::clone(state);
    std::thread::spawn(move || {
        let sm = ftp_explorer::fz_get_site_manager_data().unwrap_or_else(|_| json!({}));
        let roots_val = ftp_explorer::fz_local_roots().unwrap_or_else(|_| json!({}));
        let mut flat_presets: Vec<Value> = Vec::new();
        let mut labels: Vec<String> = Vec::new();

        for key in ["demoServers", "projects"] {
            if let Some(arr) = sm.get(key).and_then(|v| v.as_array()) {
                for item in arr {
                    let lbl = item
                        .get("label")
                        .or_else(|| item.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Server");
                    let host = item.get("ftpHost").and_then(|v| v.as_str()).unwrap_or("");
                    if !host.is_empty() {
                        labels.push(format!("{} ({})", lbl, host));
                        flat_presets.push(item.clone());
                    }
                }
            }
        }

        let roots: Vec<String> = roots_val
            .get("roots")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        let default_local = crate::config::get_www_base_dir().to_string_lossy().to_string();
        let local_res = ftp_explorer::fz_list_local(default_local.clone()).unwrap_or_else(|_| json!({}));
        let entries = local_res.get("entries").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let sel = vec![false; entries.len()];
        {
            let mut guard = st_bg.lock().unwrap();
            guard.fz_presets = flat_presets;
            guard.fz_custom_tree = sm.get("customTree").cloned().unwrap_or_else(|| json!([]));
            guard.fz_local_entries = entries.clone();
            guard.fz_local_selected = sel.clone();
        }
        let _ = w_bg.upgrade_in_event_loop(move |win| {
            win.set_fz_preset_labels(vec_str_model(labels));
            win.set_fz_local_roots(vec_str_model(roots));
            if win.get_fz_local_path().is_empty() {
                win.set_fz_local_path(SharedString::from(default_local));
            }
            let flt = win.get_fz_local_filter().to_string();
            let (rows, cnt) = json_entries_to_rows_filtered(&entries, &sel, &flt);
            win.set_fz_local_entries(ModelRc::new(VecModel::from(rows)));
            win.set_fz_local_selected_count(cnt as i32);
        });
    });
}

fn load_local_dir(weak: Weak<MainWindow>, state: SharedState, path: String) {
    std::thread::spawn(move || {
        match ftp_explorer::fz_list_local(path.clone()) {
            Ok(res) => {
                let actual = res.get("path").and_then(|v| v.as_str()).unwrap_or(&path).to_string();
                let entries = res.get("entries").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let sel = vec![false; entries.len()];
                {
                    let mut guard = state.lock().unwrap();
                    guard.fz_local_entries = entries.clone();
                    guard.fz_local_selected = sel.clone();
                }
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_fz_local_path(SharedString::from(actual));
                    let flt = win.get_fz_local_filter().to_string();
                    let (rows, cnt) = json_entries_to_rows_filtered(&entries, &sel, &flt);
                    win.set_fz_local_entries(ModelRc::new(VecModel::from(rows)));
                    win.set_fz_local_selected_count(cnt as i32);
                });
            }
            Err(e) => show_toast(&weak, &e, "error"),
        }
    });
}

fn load_remote_dir(weak: Weak<MainWindow>, state: SharedState, srv: ftp_explorer::FzServerInput, path: String, force: bool) {
    std::thread::spawn(move || {
        match ftp_explorer::fz_list_remote(srv, path.clone(), force) {
            Ok(res) => {
                let actual = res.get("path").and_then(|v| v.as_str()).unwrap_or(&path).to_string();
                let entries = res.get("entries").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let sel = vec![false; entries.len()];
                {
                    let mut guard = state.lock().unwrap();
                    guard.fz_remote_entries = entries.clone();
                    guard.fz_remote_selected = sel.clone();
                }
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_fz_remote_path(SharedString::from(actual));
                    let flt = win.get_fz_remote_filter().to_string();
                    let (rows, cnt) = json_entries_to_rows_filtered(&entries, &sel, &flt);
                    win.set_fz_remote_entries(ModelRc::new(VecModel::from(rows)));
                    win.set_fz_remote_selected_count(cnt as i32);
                });
            }
            Err(e) => show_toast(&weak, &e, "error"),
        }
    });
}

pub fn wire_filezilla_callbacks(win: &MainWindow, state: SharedState, app_handle: AppHandle) {
    let weak = win.as_weak();

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_preset_selected(move |idx| {
            let guard = st.lock().unwrap();
            let item = guard.fz_presets.get(idx as usize).cloned();
            drop(guard);
            if let Some(p) = item {
                if let Some(win) = w.upgrade() {
                    let g = |k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                    win.set_fz_host(SharedString::from(g("ftpHost")));
                    win.set_fz_port(SharedString::from(
                        p.get("ftpPort").and_then(|v| v.as_u64()).unwrap_or(21).to_string(),
                    ));
                    win.set_fz_username(SharedString::from(g("ftpUser")));
                    win.set_fz_password(SharedString::from(g("ftpPass")));
                    let root = g("ftpRoot");
                    if !root.is_empty() {
                        win.set_fz_remote_path(SharedString::from(root));
                    }
                    let tls = g("tlsMode");
                    if !tls.is_empty() {
                        win.set_fz_tls_mode(SharedString::from(tls));
                    }
                }
            }
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_open_site_manager(move || {
            let json_txt = serde_json::to_string_pretty(&st.lock().unwrap().fz_custom_tree).unwrap_or_else(|_| "[]".to_string());
            if let Some(win) = w.upgrade() {
                win.set_modal_fz_sites_json(SharedString::from(json_txt));
                win.set_active_modal(SharedString::from("fz-site-manager"));
            }
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_save_sites(move || {
            if let Some(win) = w.upgrade() {
                let raw = win.get_modal_fz_sites_json().to_string();
                let parsed: Value = match serde_json::from_str(&raw) {
                    Ok(v) => v,
                    Err(e) => {
                        show_toast(&w, &format!("JSON không hợp lệ: {}", e), "error");
                        return;
                    }
                };
                win.set_active_modal(SharedString::from(""));
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_save_custom_sites(parsed.clone()) {
                        Ok(_) => {
                            st_bg.lock().unwrap().fz_custom_tree = parsed;
                            init_filezilla_tab(&w_bg, &st_bg);
                            show_toast(&w_bg, "Đã lưu danh sách Site!", "success");
                        }
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_connect(move || {
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                show_toast(&w_bg, "Đang kết nối Host...", "info");
                std::thread::spawn(move || {
                    match ftp_explorer::fz_connect(srv) {
                        Ok(res) => {
                            let sk = res.get("serverKey").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let init_p = res.get("initialPath").and_then(|v| v.as_str()).unwrap_or("/").to_string();
                            let eng = res.get("engine").and_then(|v| v.as_str()).unwrap_or("FTP").to_string();
                            let entries = res.get("entries").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                            let sel = vec![false; entries.len()];
                            {
                                let mut guard = st_bg.lock().unwrap();
                                guard.fz_server_key = sk;
                                guard.fz_remote_entries = entries.clone();
                                guard.fz_remote_selected = sel.clone();
                            }
                            let _ = w_bg.upgrade_in_event_loop(move |win| {
                                win.set_fz_connected(true);
                                win.set_fz_conn_badge(SharedString::from(format!("Đã kết nối ({})", eng)));
                                win.set_fz_remote_path(SharedString::from(init_p));
                                let flt = win.get_fz_remote_filter().to_string();
                                let (rows, cnt) = json_entries_to_rows_filtered(&entries, &sel, &flt);
                                win.set_fz_remote_entries(ModelRc::new(VecModel::from(rows)));
                                win.set_fz_remote_selected_count(cnt as i32);
                            });
                            show_toast(&w_bg, "Đã kết nối Host thành công!", "success");
                        }
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_disconnect(move || {
            let sk = st.lock().unwrap().fz_server_key.clone();
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let _ = ftp_explorer::fz_disconnect(if sk.is_empty() { None } else { Some(sk) });
                {
                    let mut guard = st_bg.lock().unwrap();
                    guard.fz_server_key.clear();
                    guard.fz_remote_entries.clear();
                    guard.fz_remote_selected.clear();
                }
                let _ = w_bg.upgrade_in_event_loop(|win| {
                    win.set_fz_connected(false);
                    win.set_fz_conn_badge(SharedString::from("Chưa kết nối"));
                    win.set_fz_remote_entries(ModelRc::new(VecModel::from(Vec::<FzFileRow>::new())));
                    win.set_fz_remote_selected_count(0);
                });
            });
        });
    }

    {
        let w = weak.clone();
        win.on_fz_diagnose(move || {
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    match ftp_explorer::fz_diagnose_connection(srv) {
                        Ok(res) => {
                            let summary = res.get("summary").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let pretty = serde_json::to_string_pretty(&res).unwrap_or(summary.clone());
                            let _ = w_bg.upgrade_in_event_loop(move |win| {
                                win.set_modal_check_status_report(SharedString::from(pretty));
                                win.set_active_modal(SharedString::from("pro-check-status"));
                            });
                        }
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }

    {
        let w = weak.clone();
        let ah = app_handle.clone();
        win.on_fz_download_full_zip(move || {
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let rdir = win.get_fz_remote_path().to_string();
                let ldir = win.get_fz_local_path().to_string();
                let w_bg = w.clone();
                let ah_bg = ah.clone();
                std::thread::spawn(move || {
                    match ftp_explorer::fz_download_full_project_zip(ah_bg, srv, rdir, ldir, Some(false)) {
                        Ok(_) => show_toast(&w_bg, "Đã đưa tác vụ Tải Full Project ZIP vào hàng đợi!", "success"),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }

    // Local navigation & actions
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_root_selected(move |r| load_local_dir(w.clone(), Arc::clone(&st), r.to_string()));
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_navigate(move |p| load_local_dir(w.clone(), Arc::clone(&st), p.to_string()));
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_up(move || {
            if let Some(win) = w.upgrade() {
                let cur = PathBuf::from(win.get_fz_local_path().as_str());
                if let Some(parent) = cur.parent() {
                    load_local_dir(w.clone(), Arc::clone(&st), parent.to_string_lossy().to_string());
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_refresh(move || {
            if let Some(win) = w.upgrade() {
                load_local_dir(w.clone(), Arc::clone(&st), win.get_fz_local_path().to_string());
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_toggle_local_select(move |vis_idx| {
            let flt = w.upgrade().map(|win| win.get_fz_local_filter().to_string()).unwrap_or_default();
            let mut guard = st.lock().unwrap();
            if let Some(real_idx) = resolve_visible_index(&guard.fz_local_entries, &flt, vis_idx as usize) {
                if let Some(b) = guard.fz_local_selected.get_mut(real_idx) {
                    *b = !*b;
                }
            }
            let (rows, cnt) = json_entries_to_rows_filtered(&guard.fz_local_entries, &guard.fz_local_selected, &flt);
            drop(guard);
            if let Some(win) = w.upgrade() {
                win.set_fz_local_entries(ModelRc::new(VecModel::from(rows)));
                win.set_fz_local_selected_count(cnt as i32);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_filter_changed(move |flt| {
            let flt_str = flt.to_string();
            let guard = st.lock().unwrap();
            let (rows, cnt) = json_entries_to_rows_filtered(&guard.fz_local_entries, &guard.fz_local_selected, &flt_str);
            drop(guard);
            if let Some(win) = w.upgrade() {
                win.set_fz_local_entries(ModelRc::new(VecModel::from(rows)));
                win.set_fz_local_selected_count(cnt as i32);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_new_file(move |name| {
            let n = name.trim().to_string();
            if n.is_empty() {
                return;
            }
            if let Some(win) = w.upgrade() {
                let p = PathBuf::from(win.get_fz_local_path().as_str()).join(n);
                match std::fs::write(&p, "") {
                    Ok(_) => load_local_dir(w.clone(), Arc::clone(&st), win.get_fz_local_path().to_string()),
                    Err(e) => show_toast(&w, &format!("Không thể tạo tệp: {}", e), "error"),
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_mkdir(move |name| {
            let n = name.trim().to_string();
            if n.is_empty() {
                show_toast(&w, "Nhập tên thư mục vào ô phía trên trước", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let p = PathBuf::from(win.get_fz_local_path().as_str()).join(n);
                match ftp_explorer::fz_local_mkdir(p.to_string_lossy().to_string()) {
                    Ok(_) => load_local_dir(w.clone(), Arc::clone(&st), win.get_fz_local_path().to_string()),
                    Err(e) => show_toast(&w, &e, "error"),
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_rename(move |new_name| {
            let nn = new_name.trim().to_string();
            if nn.is_empty() {
                show_toast(&w, "Nhập tên mới vào ô phía trên trước", "warn");
                return;
            }
            let target = {
                let guard = st.lock().unwrap();
                guard.fz_local_selected.iter().enumerate().find(|(_, &b)| b).and_then(|(i, _)| guard.fz_local_entries.get(i).cloned())
            };
            if let (Some(win), Some(entry)) = (w.upgrade(), target) {
                let from = entry.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let to = PathBuf::from(&from).parent().unwrap_or_else(|| std::path::Path::new("")).join(nn);
                match ftp_explorer::fz_local_rename(from, to.to_string_lossy().to_string()) {
                    Ok(_) => load_local_dir(w.clone(), Arc::clone(&st), win.get_fz_local_path().to_string()),
                    Err(e) => show_toast(&w, &e, "error"),
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_local_delete(move || {
            let paths: Vec<String> = {
                let guard = st.lock().unwrap();
                guard
                    .fz_local_selected
                    .iter()
                    .enumerate()
                    .filter(|(_, &b)| b)
                    .filter_map(|(i, _)| guard.fz_local_entries.get(i)?.get("path")?.as_str().map(|s| s.to_string()))
                    .collect()
            };
            if paths.is_empty() {
                show_toast(&w, "Chọn file/thư mục Local cần xóa", "warn");
                return;
            }
            let w_bg = w.clone();
            let ah_bg = ah.clone();
            std::thread::spawn(move || {
                match ftp_explorer::fz_local_delete(ah_bg, paths) {
                    Ok(_) => show_toast(&w_bg, "Đang xóa trên Local...", "info"),
                    Err(e) => show_toast(&w_bg, &e, "error"),
                }
            });
        });
    }
    {
        let w = weak.clone();
        win.on_fz_local_open_explorer(move || {
            if let Some(win) = w.upgrade() {
                let _ = ftp_explorer::fz_open_local_in_explorer(win.get_fz_local_path().to_string());
            }
        });
    }

    // Remote navigation & actions
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_navigate(move |p| {
            if let Some(win) = w.upgrade() {
                load_remote_dir(w.clone(), Arc::clone(&st), build_server_input(&win), p.to_string(), false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_up(move || {
            if let Some(win) = w.upgrade() {
                let cur = win.get_fz_remote_path().to_string();
                let trimmed = cur.trim_end_matches('/');
                let parent = match trimmed.rsplit_once('/') {
                    Some(("", _)) | None => "/".to_string(),
                    Some((p, _)) => p.to_string(),
                };
                load_remote_dir(w.clone(), Arc::clone(&st), build_server_input(&win), parent, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_refresh(move || {
            if let Some(win) = w.upgrade() {
                load_remote_dir(w.clone(), Arc::clone(&st), build_server_input(&win), win.get_fz_remote_path().to_string(), true);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_home(move || {
            if let Some(win) = w.upgrade() {
                let idx = win.get_fz_selected_preset_index();
                let home = {
                    let guard = st.lock().unwrap();
                    if idx >= 0 {
                        guard
                            .fz_presets
                            .get(idx as usize)
                            .and_then(|p| p.get("ftpRoot"))
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("/")
                            .to_string()
                    } else {
                        "/".to_string()
                    }
                };
                load_remote_dir(w.clone(), Arc::clone(&st), build_server_input(&win), home, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_toggle_remote_select(move |vis_idx| {
            let flt = w.upgrade().map(|win| win.get_fz_remote_filter().to_string()).unwrap_or_default();
            let mut guard = st.lock().unwrap();
            if let Some(real_idx) = resolve_visible_index(&guard.fz_remote_entries, &flt, vis_idx as usize) {
                if let Some(b) = guard.fz_remote_selected.get_mut(real_idx) {
                    *b = !*b;
                }
            }
            let (rows, cnt) = json_entries_to_rows_filtered(&guard.fz_remote_entries, &guard.fz_remote_selected, &flt);
            drop(guard);
            if let Some(win) = w.upgrade() {
                win.set_fz_remote_entries(ModelRc::new(VecModel::from(rows)));
                win.set_fz_remote_selected_count(cnt as i32);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_filter_changed(move |flt| {
            let flt_str = flt.to_string();
            let guard = st.lock().unwrap();
            let (rows, cnt) = json_entries_to_rows_filtered(&guard.fz_remote_entries, &guard.fz_remote_selected, &flt_str);
            drop(guard);
            if let Some(win) = w.upgrade() {
                win.set_fz_remote_entries(ModelRc::new(VecModel::from(rows)));
                win.set_fz_remote_selected_count(cnt as i32);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_new_file(move |name| {
            let n = name.trim().to_string();
            if n.is_empty() {
                return;
            }
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let cur = win.get_fz_remote_path().to_string();
                let target = format!("{}/{}", cur.trim_end_matches('/'), n);
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_save_text(Some(srv.clone()), target, String::new(), false) {
                        Ok(_) => load_remote_dir(w_bg, st_bg, srv, cur, true),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_mkdir(move |name| {
            let n = name.trim().to_string();
            if n.is_empty() {
                show_toast(&w, "Nhập tên thư mục vào ô phía trên trước", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let cur = win.get_fz_remote_path().to_string();
                let target = format!("{}/{}", cur.trim_end_matches('/'), n);
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_mkdir(srv.clone(), target) {
                        Ok(_) => load_remote_dir(w_bg, st_bg, srv, cur, true),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_rename(move |new_name| {
            let nn = new_name.trim().to_string();
            if nn.is_empty() {
                show_toast(&w, "Nhập tên mới vào ô phía trên trước", "warn");
                return;
            }
            let target = {
                let guard = st.lock().unwrap();
                guard.fz_remote_selected.iter().enumerate().find(|(_, &b)| b).and_then(|(i, _)| guard.fz_remote_entries.get(i).cloned())
            };
            if let (Some(win), Some(entry)) = (w.upgrade(), target) {
                let srv = build_server_input(&win);
                let cur = win.get_fz_remote_path().to_string();
                let from = entry.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let parent = from.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
                let to = format!("{}/{}", parent, nn);
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_rename(srv.clone(), from, to) {
                        Ok(_) => load_remote_dir(w_bg, st_bg, srv, cur, true),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_remote_delete(move || {
            let items: Vec<ftp_explorer::FzDeleteTarget> = {
                let guard = st.lock().unwrap();
                guard
                    .fz_remote_selected
                    .iter()
                    .enumerate()
                    .filter(|(_, &b)| b)
                    .filter_map(|(i, _)| {
                        let e = guard.fz_remote_entries.get(i)?;
                        Some(ftp_explorer::FzDeleteTarget {
                            path: e.get("path")?.as_str()?.to_string(),
                            is_dir: e.get("isDir").or_else(|| e.get("is_dir")).and_then(|v| v.as_bool()).unwrap_or(false),
                        })
                    })
                    .collect()
            };
            if items.is_empty() {
                show_toast(&w, "Chọn mục trên Host cần xóa", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let w_bg = w.clone();
                let ah_bg = ah.clone();
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_delete(ah_bg, srv, items) {
                        Ok(_) => show_toast(&w_bg, "Đang xóa trên Host...", "info"),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_chmod(move |mode| {
            let m = if mode.trim().is_empty() { "755".to_string() } else { mode.trim().to_string() };
            let paths: Vec<String> = {
                let guard = st.lock().unwrap();
                guard
                    .fz_remote_selected
                    .iter()
                    .enumerate()
                    .filter(|(_, &b)| b)
                    .filter_map(|(i, _)| guard.fz_remote_entries.get(i)?.get("path")?.as_str().map(|s| s.to_string()))
                    .collect()
            };
            if paths.is_empty() {
                show_toast(&w, "Chọn file/thư mục cần Chmod", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let cur = win.get_fz_remote_path().to_string();
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_chmod(srv.clone(), paths, m) {
                        Ok(_) => {
                            show_toast(&w_bg, "Đã cập nhật Chmod!", "success");
                            load_remote_dir(w_bg, st_bg, srv, cur, true);
                        }
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_remote_open_editor(move |explicit_path| {
            let mut p = explicit_path.to_string();
            let mut is_local = false;
            if !p.is_empty() {
                is_local = std::path::Path::new(&p).exists();
            } else {
                let guard = st.lock().unwrap();
                if let Some((i, _)) = guard.fz_remote_selected.iter().enumerate().find(|(_, &b)| b) {
                    p = guard.fz_remote_entries.get(i).and_then(|e| e.get("path")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                }
            }
            if p.is_empty() {
                show_toast(&w, "Chọn tệp cần mở bằng Editor", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let srv = if is_local { None } else { Some(build_server_input(&win)) };
                let w_bg = w.clone();
                let ah_bg = ah.clone();
                std::thread::spawn(move || {
                    match ftp_explorer::fz_open_file_in_editor(ah_bg, srv, p, is_local) {
                        Ok(res) => {
                            if res.get("status").and_then(|v| v.as_str()) == Some("no_editor") {
                                show_toast(&w_bg, "Chưa cấu hình Code Editor trong Cài đặt chung!", "warn");
                            } else {
                                let wid = res.get("watchId").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                if !wid.is_empty() {
                                    let tp = res.get("tempPath").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                                        win.set_fz_active_watch_id(SharedString::from(wid));
                                        win.set_fz_active_watch_file(SharedString::from(tp));
                                    });
                                }
                                show_toast(&w_bg, "Đã mở tệp trong Code Editor!", "success");
                            }
                        }
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_read_text(move |explicit_path| {
            let mut p = explicit_path.to_string();
            if p.is_empty() {
                let guard = st.lock().unwrap();
                if let Some((i, _)) = guard.fz_remote_selected.iter().enumerate().find(|(_, &b)| b) {
                    p = guard.fz_remote_entries.get(i).and_then(|e| e.get("path")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                }
            }
            if p.is_empty() {
                show_toast(&w, "Chọn tệp để đọc/sửa", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_read_text(Some(srv), p.clone(), false) {
                        Ok(res) => {
                            let content = res.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            {
                                let mut guard = st_bg.lock().unwrap();
                                guard.fz_editing_is_local = false;
                                guard.fz_editing_path = p.clone();
                            }
                            let _ = w_bg.upgrade_in_event_loop(move |win| {
                                win.set_fz_text_editor_title(SharedString::from(p));
                                win.set_fz_text_editor_content(SharedString::from(content));
                                win.set_fz_text_editor_open(true);
                            });
                        }
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_save_inline_text(move || {
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let content = win.get_fz_text_editor_content().to_string();
                let (is_local, path) = {
                    let g = st.lock().unwrap();
                    (g.fz_editing_is_local, g.fz_editing_path.clone())
                };
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_save_text(Some(srv), path, content, is_local) {
                        Ok(_) => show_toast(&w_bg, "Đã lưu file lên Host!", "success"),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_extract_zip(move |explicit_path| {
            let mut zp = explicit_path.to_string();
            if zp.is_empty() {
                let guard = st.lock().unwrap();
                if let Some((i, _)) = guard.fz_remote_selected.iter().enumerate().find(|(_, &b)| b) {
                    zp = guard.fz_remote_entries.get(i).and_then(|e| e.get("path")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                }
            }
            if zp.is_empty() {
                show_toast(&w, "Chọn tệp .zip trên Host để giải nén", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let dest = win.get_fz_remote_path().to_string();
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_extract_zip(srv.clone(), zp, dest.clone()) {
                        Ok(_) => {
                            show_toast(&w_bg, "Đã giải nén ZIP trên Host!", "success");
                            load_remote_dir(w_bg, st_bg, srv, dest, true);
                        }
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        win.on_fz_confirm_upload_edited(move || {
            if let Some(win) = w.upgrade() {
                let wid = win.get_fz_active_watch_id().to_string();
                if wid.is_empty() {
                    return;
                }
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    match ftp_explorer::fz_confirm_upload_edited(wid, false) {
                        Ok(_) => show_toast(&w_bg, "Đã upload bản chỉnh sửa lên Host!", "success"),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        win.on_fz_stop_edit_watch(move || {
            if let Some(win) = w.upgrade() {
                let wid = win.get_fz_active_watch_id().to_string();
                win.set_fz_active_watch_id(SharedString::from(""));
                win.set_fz_active_watch_file(SharedString::from(""));
                if !wid.is_empty() {
                    let _ = ftp_explorer::fz_stop_edit_watch(wid);
                }
            }
        });
    }

    // Upload & Download queue transfers
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_upload_selected(move || {
            let sources: Vec<ftp_explorer::FzTransferSource> = {
                let guard = st.lock().unwrap();
                guard
                    .fz_local_selected
                    .iter()
                    .enumerate()
                    .filter(|(_, &b)| b)
                    .filter_map(|(i, _)| {
                        let e = guard.fz_local_entries.get(i)?;
                        Some(ftp_explorer::FzTransferSource {
                            path: e.get("path")?.as_str()?.to_string(),
                            is_dir: e.get("isDir").or_else(|| e.get("is_dir")).and_then(|v| v.as_bool()).unwrap_or(false),
                        })
                    })
                    .collect()
            };
            if sources.is_empty() {
                show_toast(&w, "Chọn tệp/thư mục Local để Upload", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let req = ftp_explorer::FzTransferRequest {
                    server: build_server_input(&win),
                    direction: "upload".to_string(),
                    sources,
                    dest_dir: win.get_fz_remote_path().to_string(),
                    conflict_policy: win.get_fz_conflict_policy().to_string(),
                    auto_zip: win.get_fz_auto_zip(),
                };
                let w_bg = w.clone();
                let ah_bg = ah.clone();
                std::thread::spawn(move || {
                    match ftp_explorer::fz_enqueue_transfer(ah_bg, req) {
                        Ok(_) => show_toast(&w_bg, "Đã thêm vào hàng đợi Upload!", "success"),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_download_selected(move || {
            let sources: Vec<ftp_explorer::FzTransferSource> = {
                let guard = st.lock().unwrap();
                guard
                    .fz_remote_selected
                    .iter()
                    .enumerate()
                    .filter(|(_, &b)| b)
                    .filter_map(|(i, _)| {
                        let e = guard.fz_remote_entries.get(i)?;
                        Some(ftp_explorer::FzTransferSource {
                            path: e.get("path")?.as_str()?.to_string(),
                            is_dir: e.get("isDir").or_else(|| e.get("is_dir")).and_then(|v| v.as_bool()).unwrap_or(false),
                        })
                    })
                    .collect()
            };
            if sources.is_empty() {
                show_toast(&w, "Chọn tệp/thư mục trên Host để Download", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let req = ftp_explorer::FzTransferRequest {
                    server: build_server_input(&win),
                    direction: "download".to_string(),
                    sources,
                    dest_dir: win.get_fz_local_path().to_string(),
                    conflict_policy: win.get_fz_conflict_policy().to_string(),
                    auto_zip: win.get_fz_auto_zip(),
                };
                let w_bg = w.clone();
                let ah_bg = ah.clone();
                std::thread::spawn(move || {
                    match ftp_explorer::fz_enqueue_transfer(ah_bg, req) {
                        Ok(_) => show_toast(&w_bg, "Đã thêm vào hàng đợi Download!", "success"),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }

    {
        let ah = app_handle.clone();
        win.on_fz_cancel_queue(move || { let _ = ftp_explorer::fz_cancel_transfer(ah.clone(), None); });
    }
    {
        let ah = app_handle.clone();
        win.on_fz_retry_failed(move || { let _ = ftp_explorer::fz_retry_failed(ah.clone(), None); });
    }
    {
        let ah = app_handle.clone();
        win.on_fz_clear_finished(move || { let _ = ftp_explorer::fz_clear_finished(ah.clone()); });
    }
}
