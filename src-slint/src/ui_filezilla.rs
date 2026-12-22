use crate::app_state::{format_bytes_human, show_toast, vec_str_model, FzHistoryRecord, SharedState, UiRuntimeState};
use crate::events::AppHandle;
use crate::{ftp_explorer, FzFileRow, FzHistoryRow, FzQueueItemRow, FzSmTreeRow, MainWindow};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

fn load_saved_dir(key: &str) -> Option<String> {
    let settings = crate::rbw_pro_backend::get_settings_data();
    let val = settings.get(key).and_then(|v| v.as_str()).unwrap_or("").trim();
    if !val.is_empty() && PathBuf::from(val).is_dir() {
        Some(val.to_string())
    } else {
        None
    }
}

fn save_dir_setting(key: &str, dir: &str) {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return;
    }
    let mut settings = crate::rbw_pro_backend::get_settings_data();
    if settings.get(key).and_then(|v| v.as_str()) == Some(trimmed) {
        return;
    }
    if let Some(obj) = settings.as_object_mut() {
        obj.insert(key.to_string(), Value::String(trimmed.to_string()));
        crate::rbw_pro_backend::save_settings_data(&settings);
    }
}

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

fn active_server_or_ui(win: &MainWindow, state: &SharedState) -> ftp_explorer::FzServerInput {
    if win.get_fz_connected() {
        if let Some(srv) = state.lock().unwrap().fz_active_server.clone() {
            return srv;
        }
    }
    build_server_input(win)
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
        let name = e.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let lower_name = name.to_ascii_lowercase();
        let is_zip = !is_dir
            && (lower_name.ends_with(".zip")
                || lower_name.ends_with(".tar.gz")
                || lower_name.ends_with(".tgz")
                || lower_name.ends_with(".tar")
                || lower_name.ends_with(".gz")
                || lower_name.ends_with(".bz2"));
        let sz = e.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        rows.push(FzFileRow {
            entry_name: SharedString::from(name),
            entry_path: SharedString::from(e.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            is_dir,
            is_zip,
            size_str: SharedString::from(if is_dir { "<DIR>".to_string() } else { format_bytes_human(sz) }),
            modified: SharedString::from(e.get("modified").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            permissions: SharedString::from(e.get("permissions").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            is_selected: is_sel,
        });
    }
    (rows, sel_cnt)
}

fn sync_selection_in_place(model: &ModelRc<FzFileRow>, entries: &[Value], selected: &[bool], filter: &str) -> usize {
    let fl = filter.trim().to_lowercase();
    let total_sel = selected.iter().filter(|&&b| b).count();
    if let Some(vm) = model.as_any().downcast_ref::<VecModel<FzFileRow>>() {
        let mut vis_i = 0usize;
        for (real_i, e) in entries.iter().enumerate() {
            if !matches_filter(e, &fl) {
                continue;
            }
            let is_sel = *selected.get(real_i).unwrap_or(&false);
            if let Some(mut row) = vm.row_data(vis_i) {
                if row.is_selected != is_sel {
                    row.is_selected = is_sel;
                    vm.set_row_data(vis_i, row);
                }
            }
            vis_i += 1;
        }
    }
    total_sel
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
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    static PREV_DONE_UPLOAD: AtomicUsize = AtomicUsize::new(0);
    static PREV_DONE_DOWNLOAD: AtomicUsize = AtomicUsize::new(0);
    static LAST_REFRESH_MS: AtomicU64 = AtomicU64::new(0);

    let jobs = payload.get("jobs").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut running_cnt = 0usize;
    let mut queued_cnt = 0usize;
    let mut done_cnt = 0usize;
    let mut failed_cnt = 0usize;
    let mut done_upload_cnt = 0usize;
    let mut done_download_cnt = 0usize;

    for j in &jobs {
        let st = j.get("status").and_then(|v| v.as_str()).unwrap_or("");
        match st {
            "running" | "zipping" | "extracting" => running_cnt += 1,
            "queued" => queued_cnt += 1,
            "completed" | "skipped" => {
                done_cnt += 1;
                if st == "completed" {
                    match j.get("direction").and_then(|v| v.as_str()).unwrap_or("") {
                        "upload" => done_upload_cnt += 1,
                        "download" => done_download_cnt += 1,
                        _ => {}
                    }
                }
            }
            "failed" | "error" | "cancelled" => failed_cnt += 1,
            _ => {}
        }
    }
    let active_cnt = running_cnt + queued_cnt;
    win.set_fz_queue_count(active_cnt as i32);
    win.set_fz_queue_count_active(active_cnt as i32);
    win.set_fz_queue_count_done(done_cnt as i32);
    win.set_fz_queue_count_failed(failed_cnt as i32);

    let prev_up = PREV_DONE_UPLOAD.load(Ordering::Relaxed);
    let prev_dl = PREV_DONE_DOWNLOAD.load(Ordering::Relaxed);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let last_ms = LAST_REFRESH_MS.load(Ordering::Relaxed);
    let throttle_ok = active_cnt == 0 || now_ms.saturating_sub(last_ms) >= 1200;

    if done_upload_cnt < prev_up {
        PREV_DONE_UPLOAD.store(done_upload_cnt, Ordering::Relaxed);
    } else if done_upload_cnt > prev_up && throttle_ok {
        PREV_DONE_UPLOAD.store(done_upload_cnt, Ordering::Relaxed);
        LAST_REFRESH_MS.store(now_ms, Ordering::Relaxed);
        win.invoke_fz_remote_refresh();
    }

    if done_download_cnt < prev_dl {
        PREV_DONE_DOWNLOAD.store(done_download_cnt, Ordering::Relaxed);
    } else if done_download_cnt > prev_dl && throttle_ok {
        PREV_DONE_DOWNLOAD.store(done_download_cnt, Ordering::Relaxed);
        LAST_REFRESH_MS.store(now_ms, Ordering::Relaxed);
        win.invoke_fz_local_refresh();
    }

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
            let default_label = match status {
                "queued" => "Đang chờ",
                "running" => "Đang truyền",
                "zipping" => "Đang nén",
                "extracting" => "Đang giải nén",
                "completed" => "Hoàn tất ✓",
                "skipped" => "Bỏ qua",
                "failed" | "error" => "Lỗi",
                "cancelled" => "Đã hủy",
                other => other,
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
                        .unwrap_or(default_label)
                        .to_string(),
                ),
                status_key: SharedString::from(status.to_string()),
                error_msg: SharedString::from(j.get("error").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            }
        })
        .collect();
    let existing_rc = win.get_fz_queue_items();
    if let Some(vec_model) = existing_rc.as_any().downcast_ref::<VecModel<FzQueueItemRow>>() {
        use slint::Model;
        let cur_len = vec_model.row_count();
        let same_ids = cur_len == rows.len()
            && rows
                .iter()
                .enumerate()
                .all(|(i, r)| vec_model.row_data(i).map(|old| old.job_id == r.job_id).unwrap_or(false));
        if same_ids && cur_len > 0 {
            for (i, row) in rows.into_iter().enumerate() {
                if vec_model.row_data(i).as_ref() != Some(&row) {
                    vec_model.set_row_data(i, row);
                }
            }
            return;
        }
    }
    win.set_fz_queue_items(ModelRc::new(VecModel::from(rows)));
}

pub fn push_fz_history_to_ui(win: &MainWindow, state: &SharedState) {
    let rows: Vec<FzHistoryRow> = {
        let guard = state.lock().unwrap();
        guard
            .fz_history
            .iter()
            .map(|h| {
                let detail = if !h.from_dir.is_empty() && !h.to_dir.is_empty() {
                    format!("{} → {}", h.from_dir, h.to_dir)
                } else if !h.to_dir.is_empty() {
                    h.to_dir.clone()
                } else if !h.from_dir.is_empty() {
                    h.from_dir.clone()
                } else {
                    "—".to_string()
                };
                FzHistoryRow {
                    hist_id: h.id,
                    label: SharedString::from(h.label.clone()),
                    item_name: SharedString::from(h.item_name.clone()),
                    detail: SharedString::from(detail),
                    time_str: SharedString::from(h.time_str.clone()),
                    status_str: SharedString::from(if h.undone {
                        "Đã hoàn tác".to_string()
                    } else {
                        "Hoàn tất".to_string()
                    }),
                    undoable: h.undoable,
                    undone: h.undone,
                }
            })
            .collect()
    };
    let cnt = rows.len() as i32;
    win.set_fz_history_items(ModelRc::new(VecModel::from(rows)));
    win.set_fz_queue_count_history(cnt);
}

pub fn record_fz_history(
    weak: &Weak<MainWindow>,
    state: &SharedState,
    pane: &str,
    label: &str,
    item_name: &str,
    from_dir: &str,
    to_dir: &str,
    moved_names: Vec<String>,
    undoable: bool,
) {
    {
        let mut guard = state.lock().unwrap();
        guard.fz_history_next_id += 1;
        let id = guard.fz_history_next_id;
        let time_str = chrono::Local::now().format("%H:%M:%S").to_string();
        guard.fz_history.insert(
            0,
            FzHistoryRecord {
                id,
                pane: pane.to_string(),
                label: label.to_string(),
                item_name: item_name.to_string(),
                from_dir: from_dir.to_string(),
                to_dir: to_dir.to_string(),
                moved_names,
                time_str,
                undoable,
                undone: false,
            },
        );
        if guard.fz_history.len() > 200 {
            guard.fz_history.truncate(200);
        }
    }
    let st_ui = Arc::clone(state);
    let _ = weak.upgrade_in_event_loop(move |win| {
        push_fz_history_to_ui(&win, &st_ui);
    });
}

fn join_path_for_pane(pane: &str, dir: &str, name: &str) -> String {
    if pane == "local" {
        PathBuf::from(dir).join(name).to_string_lossy().to_string()
    } else {
        let base = dir.trim_end_matches('/');
        if base.is_empty() || base == "/" {
            format!("/{}", name.trim_start_matches('/'))
        } else {
            format!("{}/{}", base, name.trim_start_matches('/'))
        }
    }
}

fn collect_custom_presets(nodes: &[Value], prefix: &str, flat: &mut Vec<Value>, labels: &mut Vec<String>) {
    for n in nodes {
        let ntype = n.get("nodeType").and_then(|v| v.as_str()).unwrap_or("");
        let nname = n.get("name").and_then(|v| v.as_str()).unwrap_or("Host");
        if ntype == "folder" {
            let next_p = if prefix.is_empty() { nname.to_string() } else { format!("{} / {}", prefix, nname) };
            if let Some(ch) = n.get("children").and_then(|v| v.as_array()) {
                collect_custom_presets(ch, &next_p, flat, labels);
            }
        } else if ntype == "site" {
            if let Some(site_obj) = n.get("site").and_then(|v| v.as_object()) {
                let host = site_obj.get("ftpHost").and_then(|v| v.as_str()).unwrap_or("");
                if !host.is_empty() {
                    let mut merged = serde_json::Map::new();
                    for (k, v) in site_obj {
                        merged.insert(k.clone(), v.clone());
                    }
                    merged.insert("name".to_string(), json!(nname));
                    let lbl = if prefix.is_empty() { nname.to_string() } else { format!("[{}] {}", prefix, nname) };
                    labels.push(format!("{} ({})", lbl, host));
                    flat.push(Value::Object(merged));
                }
            }
        }
    }
}

fn next_sm_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{}_{}_{}", prefix, ts, SEQ.fetch_add(1, Ordering::Relaxed))
}

fn flatten_sm_tree(demos: &[Value], custom: &[Value], selected_key: &str) -> Vec<FzSmTreeRow> {
    let mut rows = Vec::new();
    if !demos.is_empty() {
        rows.push(FzSmTreeRow {
            item_key: SharedString::from("sec:demo"),
            label: SharedString::from("☁ SERVER DEMO (CHỈ ĐỌC)"),
            sub_label: SharedString::default(),
            is_section: true,
            is_folder: false,
            is_readonly: true,
            depth: 0,
            is_selected: false,
        });
        for d in demos {
            let id = d.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let key = format!("demo:{}", id);
            let name = d.get("name").and_then(|v| v.as_str()).unwrap_or("Server Demo");
            let host = d.get("ftpHost").and_then(|v| v.as_str()).unwrap_or("");
            rows.push(FzSmTreeRow {
                item_key: SharedString::from(key.clone()),
                label: SharedString::from(name),
                sub_label: SharedString::from(host),
                is_section: false,
                is_folder: false,
                is_readonly: true,
                depth: 0,
                is_selected: key == selected_key,
            });
        }
    }

    rows.push(FzSmTreeRow {
        item_key: SharedString::from("sec:custom"),
        label: SharedString::from("MÁY CHỦ CỦA TÔI"),
        sub_label: SharedString::default(),
        is_section: true,
        is_folder: false,
        is_readonly: false,
        depth: 0,
        is_selected: selected_key.is_empty(),
    });

    fn walk_custom(nodes: &[Value], depth: i32, selected_key: &str, out: &mut Vec<FzSmTreeRow>) {
        for n in nodes {
            let id = n.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let ntype = n.get("nodeType").and_then(|v| v.as_str()).unwrap_or("site");
            let name = n.get("name").and_then(|v| v.as_str()).unwrap_or("Mục mới");
            let is_folder = ntype == "folder";
            let key = format!("custom:{}", id);
            let sub = if is_folder {
                ""
            } else {
                n.get("site")
                    .and_then(|s| s.get("ftpHost"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
            };
            out.push(FzSmTreeRow {
                item_key: SharedString::from(key.clone()),
                label: SharedString::from(name),
                sub_label: SharedString::from(sub),
                is_section: false,
                is_folder,
                is_readonly: false,
                depth,
                is_selected: key == selected_key,
            });
            if is_folder {
                if let Some(ch) = n.get("children").and_then(|v| v.as_array()) {
                    walk_custom(ch, depth + 1, selected_key, out);
                }
            }
        }
    }

    walk_custom(custom, 0, selected_key, &mut rows);
    rows
}

fn find_custom_node<'a>(nodes: &'a [Value], id: &str) -> Option<&'a Value> {
    for n in nodes {
        if n.get("id").and_then(|v| v.as_str()) == Some(id) {
            return Some(n);
        }
        if let Some(ch) = n.get("children").and_then(|v| v.as_array()) {
            if let Some(found) = find_custom_node(ch, id) {
                return Some(found);
            }
        }
    }
    None
}

fn find_custom_node_mut<'a>(nodes: &'a mut [Value], id: &str) -> Option<&'a mut Value> {
    for n in nodes {
        if n.get("id").and_then(|v| v.as_str()) == Some(id) {
            return Some(n);
        }
        if let Some(ch) = n.get_mut("children").and_then(|v| v.as_array_mut()) {
            if let Some(found) = find_custom_node_mut(ch, id) {
                return Some(found);
            }
        }
    }
    None
}

fn insert_into_folder(nodes: &mut Vec<Value>, parent_folder_id: Option<&str>, new_node: Value) -> bool {
    if let Some(pid) = parent_folder_id {
        for n in nodes.iter_mut() {
            if n.get("nodeType").and_then(|v| v.as_str()) == Some("folder")
                && n.get("id").and_then(|v| v.as_str()) == Some(pid)
            {
                if let Some(obj) = n.as_object_mut() {
                    let entry = obj.entry("children").or_insert_with(|| json!([]));
                    if let Some(arr) = entry.as_array_mut() {
                        arr.push(new_node);
                        return true;
                    }
                }
            }
            if let Some(ch) = n.get_mut("children").and_then(|v| v.as_array_mut()) {
                if insert_into_folder(ch, Some(pid), new_node.clone()) {
                    return true;
                }
            }
        }
        false
    } else {
        nodes.push(new_node);
        true
    }
}

fn find_parent_folder_of(nodes: &[Value], target_id: &str) -> Option<String> {
    for n in nodes {
        if n.get("nodeType").and_then(|v| v.as_str()) == Some("folder") {
            let fid = n.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if let Some(ch) = n.get("children").and_then(|v| v.as_array()) {
                if ch.iter().any(|c| c.get("id").and_then(|v| v.as_str()) == Some(target_id)) {
                    return Some(fid.to_string());
                }
                if let Some(deeper) = find_parent_folder_of(ch, target_id) {
                    return Some(deeper);
                }
            }
        }
    }
    None
}

fn remove_custom_node(nodes: &mut Vec<Value>, target_id: &str) -> bool {
    let prev_len = nodes.len();
    nodes.retain(|n| n.get("id").and_then(|v| v.as_str()) != Some(target_id));
    if nodes.len() != prev_len {
        return true;
    }
    for n in nodes.iter_mut() {
        if let Some(ch) = n.get_mut("children").and_then(|v| v.as_array_mut()) {
            if remove_custom_node(ch, target_id) {
                return true;
            }
        }
    }
    false
}

fn commit_sm_form_to_state(win: &MainWindow, guard: &mut UiRuntimeState) {
    let Some(id) = guard.fz_sm_selected_key.strip_prefix("custom:").map(|s| s.to_string()) else {
        return;
    };
    let Some(node) = find_custom_node_mut(&mut guard.fz_sm_working_tree, &id) else {
        return;
    };
    let ntype = node.get("nodeType").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let name_val = win.get_fz_sm_name().trim().to_string();
    if let Some(obj) = node.as_object_mut() {
        if !name_val.is_empty() {
            obj.insert("name".to_string(), json!(name_val));
        }
        if ntype == "site" {
            let port_num = win.get_fz_sm_port().trim().parse::<u16>().unwrap_or(21);
            let root_str = {
                let r = win.get_fz_sm_root().trim().to_string();
                if r.is_empty() { "/public_html".to_string() } else { r }
            };
            let tls_str = {
                let t = win.get_fz_sm_tls().trim().to_string();
                if t.is_empty() { "auto".to_string() } else { t }
            };
            let da_port_str = {
                let d = win.get_fz_sm_da_port().trim().to_string();
                if d.is_empty() { "2222".to_string() } else { d }
            };
            obj.insert(
                "site".to_string(),
                json!({
                    "ftpHost": win.get_fz_sm_host().trim(),
                    "ftpPort": port_num,
                    "ftpUser": win.get_fz_sm_user().trim(),
                    "ftpPass": win.get_fz_sm_pass().to_string(),
                    "ftpRoot": root_str,
                    "webDomain": win.get_fz_sm_domain().trim(),
                    "daPort": da_port_str,
                    "tlsMode": tls_str,
                }),
            );
        }
    }
}

fn load_sm_selection_to_ui(win: &MainWindow, guard: &UiRuntimeState) {
    let rows = flatten_sm_tree(
        &guard.fz_demo_servers,
        &guard.fz_sm_working_tree,
        &guard.fz_sm_selected_key,
    );
    win.set_fz_sm_rows(ModelRc::new(VecModel::from(rows)));
    win.set_fz_sm_quick_paste(SharedString::default());

    if let Some(demo_id) = guard.fz_sm_selected_key.strip_prefix("demo:") {
        if let Some(d) = guard
            .fz_demo_servers
            .iter()
            .find(|s| s.get("id").and_then(|v| v.as_str()) == Some(demo_id))
        {
            let gs = |k: &str| d.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            win.set_fz_sm_selected_kind(SharedString::from("demo"));
            win.set_fz_sm_name(SharedString::from(gs("name")));
            win.set_fz_sm_host(SharedString::from(gs("ftpHost")));
            win.set_fz_sm_port(SharedString::from(
                d.get("ftpPort").and_then(|v| v.as_u64()).unwrap_or(21).to_string(),
            ));
            win.set_fz_sm_tls(SharedString::from(
                d.get("tlsMode").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("auto"),
            ));
            win.set_fz_sm_user(SharedString::from(gs("ftpUser")));
            win.set_fz_sm_pass(SharedString::from(gs("ftpPass")));
            win.set_fz_sm_root(SharedString::from(gs("ftpRoot")));
            win.set_fz_sm_domain(SharedString::from(gs("webDomain")));
            win.set_fz_sm_da_port(SharedString::from(
                d.get("daPort").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("2222"),
            ));
            return;
        }
    } else if let Some(cid) = guard.fz_sm_selected_key.strip_prefix("custom:") {
        if let Some(node) = find_custom_node(&guard.fz_sm_working_tree, cid) {
            let ntype = node.get("nodeType").and_then(|v| v.as_str()).unwrap_or("site");
            let nname = node.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if ntype == "folder" {
                win.set_fz_sm_selected_kind(SharedString::from("folder"));
                win.set_fz_sm_name(SharedString::from(nname));
                return;
            }
            if let Some(site) = node.get("site") {
                let gs = |k: &str| site.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                win.set_fz_sm_selected_kind(SharedString::from("site"));
                win.set_fz_sm_name(SharedString::from(nname));
                win.set_fz_sm_host(SharedString::from(gs("ftpHost")));
                win.set_fz_sm_port(SharedString::from(
                    site.get("ftpPort").and_then(|v| v.as_u64()).unwrap_or(21).to_string(),
                ));
                win.set_fz_sm_tls(SharedString::from(
                    site.get("tlsMode").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("auto"),
                ));
                win.set_fz_sm_user(SharedString::from(gs("ftpUser")));
                win.set_fz_sm_pass(SharedString::from(gs("ftpPass")));
                win.set_fz_sm_root(SharedString::from(
                    site.get("ftpRoot").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("/public_html"),
                ));
                win.set_fz_sm_domain(SharedString::from(gs("webDomain")));
                win.set_fz_sm_da_port(SharedString::from(
                    site.get("daPort").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("2222"),
                ));
                return;
            }
        }
    }

    win.set_fz_sm_selected_kind(SharedString::default());
}

fn open_file_smart(w_bg: Weak<MainWindow>, st_bg: SharedState, ah_bg: AppHandle, srv: Option<ftp_explorer::FzServerInput>, path: String, is_local: bool) {
    match ftp_explorer::fz_open_file_in_editor(ah_bg, srv.clone(), path.clone(), is_local) {
        Ok(res) => {
            if res.get("status").and_then(|v| v.as_str()) == Some("no_editor") {
                // Fallback to built-in inline editor when external Code Editor is not configured
                match ftp_explorer::fz_remote_read_text(srv, path.clone(), is_local) {
                    Ok(txt_res) => {
                        let content = txt_res.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        {
                            let mut guard = st_bg.lock().unwrap();
                            guard.fz_editing_is_local = is_local;
                            guard.fz_editing_path = path.clone();
                        }
                        let _ = w_bg.upgrade_in_event_loop(move |win| {
                            win.set_fz_text_editor_title(SharedString::from(path));
                            win.set_fz_text_editor_content(SharedString::from(content));
                            win.set_editor_search_open(false);
                            win.set_editor_replace_open(false);
                            win.set_editor_match_status(SharedString::from(""));
                            win.set_editor_match_index(-1);
                            win.set_active_modal(SharedString::from("fz-inline-editor"));
                        });
                    }
                    Err(e) => show_toast(&w_bg, &e, "error"),
                }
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
}

pub fn init_filezilla_tab(weak: &Weak<MainWindow>, state: &SharedState) {
    let w_bg = weak.clone();
    let st_bg = Arc::clone(state);
    std::thread::spawn(move || {
        let sm = ftp_explorer::fz_get_site_manager_data().unwrap_or_else(|_| json!({}));
        let roots_val = ftp_explorer::fz_local_roots().unwrap_or_else(|_| json!({}));
        let mut flat_presets: Vec<Value> = Vec::new();
        let mut labels: Vec<String> = Vec::new();

        let demo_servers = sm.get("demoServers").and_then(|v| v.as_array()).cloned().unwrap_or_default();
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
        let custom_tree = sm.get("customTree").cloned().unwrap_or_else(|| json!([]));
        if let Some(arr) = custom_tree.as_array() {
            collect_custom_presets(arr, "", &mut flat_presets, &mut labels);
        }

        let mut roots: Vec<String> = roots_val
            .get("drives")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.get("label").and_then(|l| l.as_str()).map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        if !roots.iter().any(|r| r.eq_ignore_ascii_case("www")) {
            roots.push("www".to_string());
        }
        let default_local = load_saved_dir("fz_last_local_dir")
            .unwrap_or_else(|| crate::config::get_www_base_dir().to_string_lossy().to_string());
        let local_res = ftp_explorer::fz_list_local(default_local.clone()).unwrap_or_else(|_| json!({}));
        let entries = local_res.get("entries").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let sel = vec![false; entries.len()];
        {
            let mut guard = st_bg.lock().unwrap();
            guard.fz_presets = flat_presets;
            guard.fz_demo_servers = demo_servers;
            guard.fz_custom_tree = custom_tree;
            guard.fz_local_entries = entries.clone();
            guard.fz_local_selected = sel.clone();
        }
        let _ = w_bg.upgrade_in_event_loop(move |win| {
            win.set_fz_preset_labels(vec_str_model(labels));
            win.set_fz_local_roots(vec_str_model(roots));
            if win.get_fz_local_path().is_empty() {
                win.set_fz_local_path(SharedString::from(default_local.clone()));
            }
            let cur_lp = win.get_fz_local_path().to_string();
            let lcrumbs: Vec<String> = cur_lp
                .replace('\\', "/")
                .split('/')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect();
            win.set_fz_local_crumbs(vec_str_model(lcrumbs));
            win.set_fz_remote_crumbs(vec_str_model(vec!["/".to_string()]));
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
                let sel = {
                    let mut guard = state.lock().unwrap();
                    let same_dir = !guard.fz_last_local_path.is_empty()
                        && guard.fz_last_local_path.eq_ignore_ascii_case(&actual);
                    let prev_sel_paths: HashSet<String> = if same_dir {
                        guard
                            .fz_local_selected
                            .iter()
                            .enumerate()
                            .filter(|(_, &b)| b)
                            .filter_map(|(i, _)| {
                                guard
                                    .fz_local_entries
                                    .get(i)?
                                    .get("path")?
                                    .as_str()
                                    .map(|s| s.to_string())
                            })
                            .collect()
                    } else {
                        HashSet::new()
                    };
                    let next_sel: Vec<bool> = entries
                        .iter()
                        .map(|e| {
                            e.get("path")
                                .and_then(|v| v.as_str())
                                .map(|p| prev_sel_paths.contains(p))
                                .unwrap_or(false)
                        })
                        .collect();
                    guard.fz_last_local_path = actual.clone();
                    guard.fz_local_entries = entries.clone();
                    guard.fz_local_selected = next_sel.clone();
                    next_sel
                };
                if !actual.trim().is_empty() {
                    save_dir_setting("fz_last_local_dir", &actual);
                }
                let _ = weak.upgrade_in_event_loop(move |win| {
                    let lcrumbs: Vec<String> = actual
                        .replace('\\', "/")
                        .split('/')
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect();
                    win.set_fz_local_crumbs(vec_str_model(lcrumbs));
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
                let sel = {
                    let mut guard = state.lock().unwrap();
                    let norm_prev = guard.fz_last_remote_path.trim_end_matches('/');
                    let norm_next = actual.trim_end_matches('/');
                    let same_dir = !guard.fz_last_remote_path.is_empty() && norm_prev == norm_next;
                    let prev_sel_paths: HashSet<String> = if same_dir {
                        guard
                            .fz_remote_selected
                            .iter()
                            .enumerate()
                            .filter(|(_, &b)| b)
                            .filter_map(|(i, _)| {
                                guard
                                    .fz_remote_entries
                                    .get(i)?
                                    .get("path")?
                                    .as_str()
                                    .map(|s| s.to_string())
                            })
                            .collect()
                    } else {
                        HashSet::new()
                    };
                    let next_sel: Vec<bool> = entries
                        .iter()
                        .map(|e| {
                            e.get("path")
                                .and_then(|v| v.as_str())
                                .map(|p| prev_sel_paths.contains(p))
                                .unwrap_or(false)
                        })
                        .collect();
                    guard.fz_last_remote_path = actual.clone();
                    guard.fz_remote_entries = entries.clone();
                    guard.fz_remote_selected = next_sel.clone();
                    next_sel
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    let mut rcrumbs = vec!["/".to_string()];
                    for seg in actual.split('/').filter(|s| !s.is_empty()) {
                        rcrumbs.push(seg.to_string());
                    }
                    win.set_fz_remote_crumbs(vec_str_model(rcrumbs));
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
            let mut guard = st.lock().unwrap();
            let tree_vec = guard.fz_custom_tree.as_array().cloned().unwrap_or_default();
            guard.fz_sm_working_tree = tree_vec;
            // Default select first custom node, or first demo server
            let first_custom = guard.fz_sm_working_tree.first()
                .and_then(|n| n.get("id").and_then(|v| v.as_str()))
                .map(|id| format!("custom:{}", id));
            let first_demo = guard.fz_demo_servers.first()
                .and_then(|d| d.get("id").and_then(|v| v.as_str()))
                .map(|id| format!("demo:{}", id));
            guard.fz_sm_selected_key = first_custom.or(first_demo).unwrap_or_default();
            if let Some(win) = w.upgrade() {
                load_sm_selection_to_ui(&win, &guard);
                win.set_active_modal(SharedString::from("fz-site-manager"));
            }
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_sm_select(move |key| {
            if let Some(win) = w.upgrade() {
                let mut guard = st.lock().unwrap();
                commit_sm_form_to_state(&win, &mut guard);
                let k = key.to_string();
                if k == "sec:custom" || guard.fz_sm_selected_key == k {
                    guard.fz_sm_selected_key = String::new();
                } else {
                    guard.fz_sm_selected_key = k;
                }
                load_sm_selection_to_ui(&win, &guard);
            }
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_sm_add_folder(move || {
            if let Some(win) = w.upgrade() {
                let mut guard = st.lock().unwrap();
                commit_sm_form_to_state(&win, &mut guard);
                let new_id = next_sm_id("fld");
                let node = json!({
                    "id": new_id,
                    "nodeType": "folder",
                    "name": "Thư mục mới",
                    "children": []
                });
                let parent_id = guard.fz_sm_selected_key.strip_prefix("custom:").and_then(|cid| {
                    find_custom_node(&guard.fz_sm_working_tree, cid).and_then(|n| {
                        if n.get("nodeType").and_then(|v| v.as_str()) == Some("folder") {
                            Some(cid.to_string())
                        } else {
                            find_parent_folder_of(&guard.fz_sm_working_tree, cid)
                        }
                    })
                });
                insert_into_folder(&mut guard.fz_sm_working_tree, parent_id.as_deref(), node);
                guard.fz_sm_selected_key = format!("custom:{}", new_id);
                load_sm_selection_to_ui(&win, &guard);
            }
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_sm_add_site(move || {
            if let Some(win) = w.upgrade() {
                let mut guard = st.lock().unwrap();
                commit_sm_form_to_state(&win, &mut guard);
                let new_id = next_sm_id("site");
                let node = json!({
                    "id": new_id,
                    "nodeType": "site",
                    "name": "Host mới",
                    "site": {
                        "ftpHost": "",
                        "ftpPort": 21,
                        "ftpUser": "",
                        "ftpPass": "",
                        "ftpRoot": "/public_html",
                        "webDomain": "",
                        "daPort": "2222",
                        "tlsMode": "auto"
                    }
                });
                let parent_id = guard.fz_sm_selected_key.strip_prefix("custom:").and_then(|cid| {
                    find_custom_node(&guard.fz_sm_working_tree, cid).and_then(|n| {
                        if n.get("nodeType").and_then(|v| v.as_str()) == Some("folder") {
                            Some(cid.to_string())
                        } else {
                            find_parent_folder_of(&guard.fz_sm_working_tree, cid)
                        }
                    })
                });
                insert_into_folder(&mut guard.fz_sm_working_tree, parent_id.as_deref(), node);
                guard.fz_sm_selected_key = format!("custom:{}", new_id);
                load_sm_selection_to_ui(&win, &guard);
            }
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_sm_duplicate(move || {
            if let Some(win) = w.upgrade() {
                let mut guard = st.lock().unwrap();
                commit_sm_form_to_state(&win, &mut guard);
                let sel_key = guard.fz_sm_selected_key.clone();
                if let Some(demo_id) = sel_key.strip_prefix("demo:") {
                    if let Some(d) = guard.fz_demo_servers.iter().find(|s| s.get("id").and_then(|v| v.as_str()) == Some(demo_id)).cloned() {
                        let new_id = next_sm_id("site");
                        let base_name = d.get("name").and_then(|v| v.as_str()).unwrap_or("Demo");
                        let clone_node = json!({
                            "id": new_id,
                            "nodeType": "site",
                            "name": format!("{} (Bản sao)", base_name),
                            "site": {
                                "ftpHost": d.get("ftpHost").and_then(|v| v.as_str()).unwrap_or(""),
                                "ftpPort": d.get("ftpPort").and_then(|v| v.as_u64()).unwrap_or(21),
                                "ftpUser": d.get("ftpUser").and_then(|v| v.as_str()).unwrap_or(""),
                                "ftpPass": d.get("ftpPass").and_then(|v| v.as_str()).unwrap_or(""),
                                "ftpRoot": d.get("ftpRoot").and_then(|v| v.as_str()).unwrap_or("/public_html"),
                                "webDomain": d.get("webDomain").and_then(|v| v.as_str()).unwrap_or(""),
                                "daPort": d.get("daPort").and_then(|v| v.as_str()).unwrap_or("2222"),
                                "tlsMode": d.get("tlsMode").and_then(|v| v.as_str()).unwrap_or("auto"),
                            }
                        });
                        guard.fz_sm_working_tree.push(clone_node);
                        guard.fz_sm_selected_key = format!("custom:{}", new_id);
                        load_sm_selection_to_ui(&win, &guard);
                    }
                } else if let Some(cid) = sel_key.strip_prefix("custom:") {
                    if let Some(orig) = find_custom_node(&guard.fz_sm_working_tree, cid).cloned() {
                        fn reid_clone(n: &Value, is_root: bool) -> Value {
                            let mut copy = n.clone();
                            if let Some(obj) = copy.as_object_mut() {
                                let ntype = obj.get("nodeType").and_then(|v| v.as_str()).unwrap_or("site").to_string();
                                obj.insert("id".to_string(), json!(next_sm_id(if ntype == "folder" { "fld" } else { "site" })));
                                if is_root {
                                    let old_n = obj.get("name").and_then(|v| v.as_str()).unwrap_or("Mục");
                                    obj.insert("name".to_string(), json!(format!("{} (Bản sao)", old_n)));
                                }
                                if let Some(ch) = obj.get("children").and_then(|v| v.as_array()).cloned() {
                                    let new_ch: Vec<Value> = ch.iter().map(|c| reid_clone(c, false)).collect();
                                    obj.insert("children".to_string(), json!(new_ch));
                                }
                            }
                            copy
                        }
                        let cloned = reid_clone(&orig, true);
                        let new_id = cloned.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let parent_id = find_parent_folder_of(&guard.fz_sm_working_tree, cid);
                        insert_into_folder(&mut guard.fz_sm_working_tree, parent_id.as_deref(), cloned);
                        guard.fz_sm_selected_key = format!("custom:{}", new_id);
                        load_sm_selection_to_ui(&win, &guard);
                    }
                }
            }
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_sm_delete(move || {
            if let Some(win) = w.upgrade() {
                let mut guard = st.lock().unwrap();
                if let Some(cid) = guard.fz_sm_selected_key.strip_prefix("custom:").map(|s| s.to_string()) {
                    remove_custom_node(&mut guard.fz_sm_working_tree, &cid);
                    guard.fz_sm_selected_key.clear();
                    load_sm_selection_to_ui(&win, &guard);
                }
            }
        });
    }

    {
        let w = weak.clone();
        win.on_fz_sm_parse_paste(move || {
            if let Some(win) = w.upgrade() {
                let raw = win.get_fz_sm_quick_paste().to_string();
                if raw.trim().is_empty() {
                    show_toast(&w, "Hãy dán thông tin Hosting vào ô trước", "warn");
                    return;
                }
                let parsed = crate::ui_core_tabs::parse_quick_server_text(&raw);
                let g = |k: &str| parsed.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                let n = g("name");
                let da_url = g("da_url");
                let da_auth = da_url
                    .trim_start_matches("http://")
                    .trim_start_matches("https://")
                    .split('/')
                    .next()
                    .unwrap_or("")
                    .trim();
                let (url_host, url_port) = if let Some((uh, up)) = da_auth.rsplit_once(':') {
                    if !up.is_empty() && up.chars().all(|c| c.is_ascii_digit()) {
                        (uh.trim().to_string(), up.trim().to_string())
                    } else {
                        (da_auth.to_string(), String::new())
                    }
                } else {
                    (da_auth.to_string(), String::new())
                };
                let d = g("web_domain");
                let h = {
                    let fh = g("ftp_host");
                    if !fh.is_empty() { fh } else if !url_host.is_empty() { url_host } else { d.clone() }
                };
                let u = {
                    let fu = g("ftp_user");
                    if !fu.is_empty() { fu } else { g("da_user") }
                };
                let p = {
                    let fp = g("ftp_pass");
                    if !fp.is_empty() { fp } else { g("da_pass") }
                };
                let r = g("ftp_root");
                let dp = {
                    let raw_dp = g("da_port");
                    if !raw_dp.is_empty() { raw_dp } else { url_port }
                };
                if !n.is_empty() { win.set_fz_sm_name(SharedString::from(n)); }
                if !h.is_empty() { win.set_fz_sm_host(SharedString::from(h)); }
                if !u.is_empty() { win.set_fz_sm_user(SharedString::from(u)); }
                if !p.is_empty() { win.set_fz_sm_pass(SharedString::from(p)); }
                if !d.is_empty() { win.set_fz_sm_domain(SharedString::from(d.clone())); }
                if !r.is_empty() {
                    win.set_fz_sm_root(SharedString::from(r));
                } else if !d.is_empty() {
                    win.set_fz_sm_root(SharedString::from(format!("/domains/{}/public_html", d)));
                }
                if !dp.is_empty() { win.set_fz_sm_da_port(SharedString::from(dp)); }
                show_toast(&w, "Đã phân tích và điền thông tin Hosting!", "success");
            }
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_sm_save(move |connect_now| {
            if let Some(win) = w.upgrade() {
                let (tree_val, selected_kind) = {
                    let mut guard = st.lock().unwrap();
                    commit_sm_form_to_state(&win, &mut guard);
                    (Value::Array(guard.fz_sm_working_tree.clone()), win.get_fz_sm_selected_kind().to_string())
                };
                if connect_now && (selected_kind == "site" || selected_kind == "demo") {
                    win.set_fz_host(win.get_fz_sm_host());
                    win.set_fz_port(win.get_fz_sm_port());
                    win.set_fz_username(win.get_fz_sm_user());
                    win.set_fz_password(win.get_fz_sm_pass());
                    win.set_fz_tls_mode(win.get_fz_sm_tls());
                    let r = win.get_fz_sm_root().to_string();
                    if !r.trim().is_empty() {
                        win.set_fz_remote_path(SharedString::from(r));
                    }
                }
                win.set_active_modal(SharedString::from(""));
                let srv_opt = if connect_now && (selected_kind == "site" || selected_kind == "demo") {
                    Some(build_server_input(&win))
                } else {
                    None
                };
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_save_custom_sites(tree_val.clone()) {
                        Ok(_) => {
                            st_bg.lock().unwrap().fz_custom_tree = tree_val;
                            init_filezilla_tab(&w_bg, &st_bg);
                            show_toast(&w_bg, "Đã lưu danh sách Host!", "success");
                            if let Some(srv) = srv_opt {
                                show_toast(&w_bg, "Đang kết nối Host...", "info");
                                let srv_conn = srv.clone();
                                match ftp_explorer::fz_connect(srv) {
                                    Ok(res) => {
                                        let sk = res.get("serverKey").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                        let init_p = res.get("initialPath").and_then(|v| v.as_str()).unwrap_or("/").to_string();
                                        let _eng = res.get("engine").and_then(|v| v.as_str()).unwrap_or("FTP").to_string();
                                        let entries = res.get("entries").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                                        let sel = vec![false; entries.len()];
                                        {
                                            let mut guard = st_bg.lock().unwrap();
                                            guard.fz_server_key = sk;
                                            guard.fz_active_server = Some(srv_conn);
                                            guard.fz_last_remote_path = init_p.clone();
                                            guard.fz_remote_entries = entries.clone();
                                            guard.fz_remote_selected = sel.clone();
                                        }
                                        let _ = w_bg.upgrade_in_event_loop(move |win| {
                                            win.set_fz_connected(true);
                                            win.set_fz_conn_badge(SharedString::from("Đã kết nối"));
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
        win.on_fz_connect(move || {
            if let Some(win) = w.upgrade() {
                let srv = build_server_input(&win);
                let srv_conn = srv.clone();
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                show_toast(&w_bg, "Đang kết nối Host...", "info");
                std::thread::spawn(move || {
                    match ftp_explorer::fz_connect(srv) {
                        Ok(res) => {
                            let sk = res.get("serverKey").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let init_p = res.get("initialPath").and_then(|v| v.as_str()).unwrap_or("/").to_string();
                            let _eng = res.get("engine").and_then(|v| v.as_str()).unwrap_or("FTP").to_string();
                            let entries = res.get("entries").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                            let sel = vec![false; entries.len()];
                            {
                                let mut guard = st_bg.lock().unwrap();
                                guard.fz_server_key = sk;
                                guard.fz_active_server = Some(srv_conn);
                                guard.fz_remote_entries = entries.clone();
                                guard.fz_remote_selected = sel.clone();
                            }
                            let _ = w_bg.upgrade_in_event_loop(move |win| {
                                win.set_fz_connected(true);
                                win.set_fz_conn_badge(SharedString::from("Đã kết nối"));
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
                    guard.fz_active_server = None;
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
        let st = Arc::clone(&state);
        win.on_fz_diagnose(move || {
            if let Some(win) = w.upgrade() {
                let srv = active_server_or_ui(&win, &st);
                let w_bg = w.clone();
                show_toast(&w_bg, "Đang kiểm tra kết nối FTP...", "info");
                std::thread::spawn(move || {
                    match ftp_explorer::fz_diagnose_connection(srv) {
                        Ok(res) => {
                            let summary = res.get("summary").and_then(|v| v.as_str()).unwrap_or("Hoàn tất chẩn đoán").to_string();
                            let mut log_lines = Vec::new();
                            if let Some(steps) = res.get("steps").and_then(|v| v.as_array()) {
                                for s in steps {
                                    let name = s.get("name").and_then(|v| v.as_str()).unwrap_or("");
                                    let status = s.get("status").and_then(|v| v.as_str()).unwrap_or("info");
                                    let ms = s.get("ms").and_then(|v| v.as_u64()).unwrap_or(0);
                                    let detail = s.get("detail").and_then(|v| v.as_str()).unwrap_or("");
                                    let hint = s.get("hint").and_then(|v| v.as_str()).unwrap_or("");
                                    let tag = match status {
                                        "ok" => "[OK]",
                                        "warn" => "[CẢNH BÁO]",
                                        "error" => "[LỖI]",
                                        _ => "[INFO]",
                                    };
                                    log_lines.push(format!("{} {} ({} ms)", tag, name, ms));
                                    if !detail.is_empty() {
                                        log_lines.push(format!("   Chi tiết: {}", detail));
                                    }
                                    if !hint.is_empty() {
                                        log_lines.push(format!("   Gợi ý: {}", hint));
                                    }
                                    log_lines.push(String::new());
                                }
                            }
                            let log_text = if log_lines.is_empty() {
                                serde_json::to_string_pretty(&res).unwrap_or_default()
                            } else {
                                log_lines.join("\n")
                            };
                            let _ = w_bg.upgrade_in_event_loop(move |win| {
                                win.set_modal_fz_diagnose_summary(SharedString::from(summary));
                                win.set_modal_fz_diagnose_log(SharedString::from(log_text));
                                win.set_active_modal(SharedString::from("fz-diagnose"));
                            });
                        }
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }

    let trigger_package_zip = |w: Weak<MainWindow>, st: Arc<std::sync::Mutex<crate::app_state::UiRuntimeState>>, ah: AppHandle, clean_mode: bool| {
        if let Some(win) = w.upgrade() {
            if !win.get_fz_connected() {
                show_toast(&w, "Hãy kết nối máy chủ trước khi tải Source!", "error");
                return;
            }
            let srv = active_server_or_ui(&win, &st);
            let cur_rdir = win.get_fz_remote_path().to_string();
            let target_rdir = {
                let guard = st.lock().unwrap();
                let selected_dirs: Vec<String> = guard
                    .fz_remote_selected
                    .iter()
                    .enumerate()
                    .filter(|(_, &b)| b)
                    .filter_map(|(i, _)| {
                        let e = guard.fz_remote_entries.get(i)?;
                        let is_dir = e.get("isDir").or_else(|| e.get("is_dir")).and_then(|v| v.as_bool()).unwrap_or(false);
                        if is_dir {
                            e.get("path").and_then(|v| v.as_str()).map(|s| s.to_string())
                        } else {
                            None
                        }
                    })
                    .collect();
                if selected_dirs.len() == 1 {
                    selected_dirs[0].clone()
                } else {
                    cur_rdir
                }
            };
            let default_ldir = load_saved_dir("fz_last_zip_dir")
                .unwrap_or_else(|| win.get_fz_local_path().to_string());
            let title = if clean_mode {
                "Chọn thư mục lưu file ZIP Source + SQL rỗng"
            } else {
                "Chọn thư mục lưu file ZIP Full Source + SQL"
            };
            let mut dlg = rfd::FileDialog::new().set_title(title);
            if !default_ldir.is_empty() && PathBuf::from(&default_ldir).is_dir() {
                dlg = dlg.set_directory(&default_ldir);
            }
            let Some(chosen) = dlg.pick_folder() else {
                return;
            };
            let chosen_str = chosen.to_string_lossy().to_string();
            save_dir_setting("fz_last_zip_dir", &chosen_str);
            let w_bg = w.clone();
            let ah_bg = ah.clone();
            std::thread::spawn(move || {
                match ftp_explorer::fz_download_full_project_zip(ah_bg, srv, target_rdir, chosen_str, Some(clean_mode)) {
                    Ok(_) => show_toast(
                        &w_bg,
                        if clean_mode {
                            "Đang yêu cầu Host xuất SQL rỗng & đóng gói Source sạch (.zip)..."
                        } else {
                            "Đang yêu cầu Host xuất SQL & đóng gói Full Source (.zip)..."
                        },
                        "info",
                    ),
                    Err(e) => show_toast(&w_bg, &e, "error"),
                }
            });
        }
    };

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_download_full_zip(move || trigger_package_zip(w.clone(), Arc::clone(&st), ah.clone(), false));
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_download_clean_zip(move || trigger_package_zip(w.clone(), Arc::clone(&st), ah.clone(), true));
    }

    // Local navigation & actions
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_root_selected(move |r| {
            let rs = r.to_string();
            let path = if rs.eq_ignore_ascii_case("www") {
                crate::config::get_www_base_dir().to_string_lossy().to_string()
            } else if rs.len() == 2 && rs.as_bytes()[1] == b':' {
                format!("{}\\", rs)
            } else {
                rs
            };
            load_local_dir(w.clone(), Arc::clone(&st), path);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_crumb_clicked(move |idx| {
            let Some(win) = w.upgrade() else { return };
            let crumbs = win.get_fz_local_crumbs();
            let mut parts = Vec::new();
            for i in 0..=(idx as usize) {
                if let Some(s) = crumbs.row_data(i) {
                    parts.push(s.to_string());
                }
            }
            if parts.is_empty() { return; }
            let mut target = parts.join("\\");
            if parts.len() == 1 && target.ends_with(':') {
                target.push('\\');
            }
            load_local_dir(w.clone(), Arc::clone(&st), target);
        });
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
            let Some(win) = w.upgrade() else { return };
            let flt = win.get_fz_local_filter().to_string();
            let mut guard = st.lock().unwrap();
            if let Some(real_idx) = resolve_visible_index(&guard.fz_local_entries, &flt, vis_idx as usize) {
                if let Some(b) = guard.fz_local_selected.get_mut(real_idx) {
                    *b = !*b;
                }
            }
            let cnt = sync_selection_in_place(&win.get_fz_local_entries(), &guard.fz_local_entries, &guard.fz_local_selected, &flt);
            win.set_fz_local_selected_count(cnt as i32);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_select_local_range(move |from_vis, to_vis| {
            let Some(win) = w.upgrade() else { return };
            let flt = win.get_fz_local_filter().to_string();
            let mut guard = st.lock().unwrap();
            for b in guard.fz_local_selected.iter_mut() {
                *b = false;
            }
            let lo = from_vis.min(to_vis).max(0) as usize;
            let hi = from_vis.max(to_vis).max(0) as usize;
            for v_idx in lo..=hi {
                if let Some(real_idx) = resolve_visible_index(&guard.fz_local_entries, &flt, v_idx) {
                    if let Some(b) = guard.fz_local_selected.get_mut(real_idx) {
                        *b = true;
                    }
                }
            }
            let cnt = sync_selection_in_place(&win.get_fz_local_entries(), &guard.fz_local_entries, &guard.fz_local_selected, &flt);
            win.set_fz_local_selected_count(cnt as i32);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_select_local_single(move |vis_idx| {
            let Some(win) = w.upgrade() else { return };
            let flt = win.get_fz_local_filter().to_string();
            let mut guard = st.lock().unwrap();
            for b in guard.fz_local_selected.iter_mut() {
                *b = false;
            }
            if vis_idx >= 0 {
                if let Some(real_idx) = resolve_visible_index(&guard.fz_local_entries, &flt, vis_idx as usize) {
                    if let Some(b) = guard.fz_local_selected.get_mut(real_idx) {
                        *b = true;
                    }
                }
            }
            let cnt = sync_selection_in_place(&win.get_fz_local_entries(), &guard.fz_local_entries, &guard.fz_local_selected, &flt);
            win.set_fz_local_selected_count(cnt as i32);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_select_local_range(move |from_vis, to_vis| {
            let Some(win) = w.upgrade() else { return };
            let flt = win.get_fz_local_filter().to_string();
            let mut guard = st.lock().unwrap();
            for b in guard.fz_local_selected.iter_mut() {
                *b = false;
            }
            let lo = from_vis.min(to_vis).max(0) as usize;
            let hi = from_vis.max(to_vis).max(0) as usize;
            for v_idx in lo..=hi {
                if let Some(real_idx) = resolve_visible_index(&guard.fz_local_entries, &flt, v_idx) {
                    if let Some(b) = guard.fz_local_selected.get_mut(real_idx) {
                        *b = true;
                    }
                }
            }
            let cnt = sync_selection_in_place(&win.get_fz_local_entries(), &guard.fz_local_entries, &guard.fz_local_selected, &flt);
            win.set_fz_local_selected_count(cnt as i32);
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
        win.on_fz_local_move(move |dest_dir| {
            let dest = dest_dir.trim().to_string();
            if dest.is_empty() {
                return;
            }
            let (sources, names, cur_dir) = {
                let guard = st.lock().unwrap();
                let mut srcs = Vec::new();
                let mut nms = Vec::new();
                for (i, &b) in guard.fz_local_selected.iter().enumerate() {
                    if b {
                        if let Some(e) = guard.fz_local_entries.get(i) {
                            if let Some(p) = e.get("path").and_then(|v| v.as_str()) {
                                srcs.push(p.to_string());
                            }
                            if let Some(n) = e.get("name").and_then(|v| v.as_str()) {
                                nms.push(n.to_string());
                            }
                        }
                    }
                }
                let cdir = srcs
                    .first()
                    .and_then(|p| PathBuf::from(p).parent().map(|x| x.to_string_lossy().to_string()))
                    .unwrap_or_default();
                (srcs, nms, cdir)
            };
            if sources.is_empty() {
                show_toast(&w, "Chọn tệp/thư mục Local cần di chuyển", "warn");
                return;
            }
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                match ftp_explorer::fz_local_move(sources, dest.clone()) {
                    Ok(res) => {
                        let moved = res.get("moved").and_then(|v| v.as_u64()).unwrap_or(0);
                        if moved > 0 {
                            let label_name = if names.len() == 1 {
                                names[0].clone()
                            } else {
                                format!("{} mục", names.len())
                            };
                            record_fz_history(
                                &w_bg,
                                &st_bg,
                                "local",
                                "Di chuyển (Local)",
                                &label_name,
                                &cur_dir,
                                &dest,
                                names,
                                true,
                            );
                        }
                        show_toast(&w_bg, &format!("Đã di chuyển {} mục trên Local!", moved), "success");
                        load_local_dir(w_bg, st_bg, cur_dir);
                    }
                    Err(e) => show_toast(&w_bg, &e, "error"),
                }
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_delete(move || {
            let (paths, display_items): (Vec<String>, Vec<String>) = {
                let guard = st.lock().unwrap();
                let mut ps = Vec::new();
                let mut dis = Vec::new();
                for (i, &b) in guard.fz_local_selected.iter().enumerate() {
                    if b {
                        if let Some(e) = guard.fz_local_entries.get(i) {
                            if let Some(p) = e.get("path").and_then(|v| v.as_str()) {
                                ps.push(p.to_string());
                                let name = e.get("name").and_then(|v| v.as_str()).unwrap_or(p);
                                let is_dir = e.get("isDir").or_else(|| e.get("is_dir")).and_then(|v| v.as_bool()).unwrap_or(false);
                                dis.push(if is_dir { format!("[DIR] {}/", name) } else { name.to_string() });
                            }
                        }
                    }
                }
                (ps, dis)
            };
            if paths.is_empty() {
                show_toast(&w, "Chọn file/thư mục Local cần xóa", "warn");
                return;
            }
            let label = if display_items.len() == 1 {
                format!("\"{}\"", display_items[0])
            } else {
                format!("{} mục đã chọn", display_items.len())
            };
            {
                let mut guard = st.lock().unwrap();
                guard.fz_pending_delete_pane = "local".to_string();
                guard.fz_pending_delete_local_paths = paths;
                guard.fz_pending_delete_remote_items.clear();
            }
            if let Some(win) = w.upgrade() {
                win.set_modal_fz_confirm_delete_title(SharedString::from("Xác nhận xóa trên Local"));
                win.set_modal_fz_confirm_delete_msg(SharedString::from(format!(
                    "Bạn có chắc chắn muốn xóa {}? Hành động này không thể hoàn tác.",
                    label
                )));
                win.set_modal_fz_confirm_delete_items(vec_str_model(display_items));
                win.set_active_modal(SharedString::from("fz-confirm-delete"));
            }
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
    {
        win.on_fz_local_open_explorer_path(move |p| {
            let path = p.to_string();
            if !path.is_empty() {
                let _ = ftp_explorer::fz_open_local_in_explorer(path);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_local_open_editor(move |explicit_path| {
            let p = explicit_path.to_string();
            if p.is_empty() {
                show_toast(&w, "Chọn tệp Local cần mở", "warn");
                return;
            }
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            let ah_bg = ah.clone();
            std::thread::spawn(move || {
                open_file_smart(w_bg, st_bg, ah_bg, None, p, true);
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_local_open_selected(move || {
            let selected = {
                let guard = st.lock().unwrap();
                guard
                    .fz_local_selected
                    .iter()
                    .enumerate()
                    .find(|(_, &b)| b)
                    .and_then(|(i, _)| guard.fz_local_entries.get(i))
                    .and_then(|e| {
                        let p = e.get("path")?.as_str()?.to_string();
                        let is_dir = e
                            .get("isDir")
                            .or_else(|| e.get("is_dir"))
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        Some((p, is_dir))
                    })
            };
            let Some((p, is_dir)) = selected else {
                return;
            };
            if is_dir {
                load_local_dir(w.clone(), Arc::clone(&st), p);
            } else {
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                let ah_bg = ah.clone();
                std::thread::spawn(move || {
                    open_file_smart(w_bg, st_bg, ah_bg, None, p, true);
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_local_read_text(move |explicit_path| {
            let p = explicit_path.to_string();
            if p.is_empty() {
                return;
            }
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                match ftp_explorer::fz_remote_read_text(None, p.clone(), true) {
                    Ok(res) => {
                        let content = res.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        {
                            let mut guard = st_bg.lock().unwrap();
                            guard.fz_editing_is_local = true;
                            guard.fz_editing_path = p.clone();
                        }
                        let _ = w_bg.upgrade_in_event_loop(move |win| {
                            win.set_fz_text_editor_title(SharedString::from(p));
                            win.set_fz_text_editor_content(SharedString::from(content));
                            win.set_editor_search_open(false);
                            win.set_editor_replace_open(false);
                            win.set_editor_match_status(SharedString::from(""));
                            win.set_editor_match_index(-1);
                            win.set_active_modal(SharedString::from("fz-inline-editor"));
                        });
                    }
                    Err(e) => show_toast(&w_bg, &e, "error"),
                }
            });
        });
    }
    {
        let w = weak.clone();
        win.on_fz_copy_text(move |txt| {
            let s = txt.to_string();
            if s.is_empty() {
                return;
            }
            match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(s)) {
                Ok(_) => show_toast(&w, "Đã sao chép đường dẫn!", "success"),
                Err(e) => show_toast(&w, &format!("Không thể sao chép: {}", e), "error"),
            }
        });
    }

    // Remote navigation & actions
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_navigate(move |p| {
            if let Some(win) = w.upgrade() {
                load_remote_dir(w.clone(), Arc::clone(&st), active_server_or_ui(&win, &st), p.to_string(), false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_crumb_clicked(move |idx| {
            let Some(win) = w.upgrade() else { return };
            let crumbs = win.get_fz_remote_crumbs();
            let mut target = String::from("/");
            if idx > 0 {
                let mut segs = Vec::new();
                for i in 1..=(idx as usize) {
                    if let Some(s) = crumbs.row_data(i) {
                        segs.push(s.to_string());
                    }
                }
                if !segs.is_empty() {
                    target = format!("/{}", segs.join("/"));
                }
            }
            load_remote_dir(w.clone(), Arc::clone(&st), active_server_or_ui(&win, &st), target, false);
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
                load_remote_dir(w.clone(), Arc::clone(&st), active_server_or_ui(&win, &st), parent, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_remote_refresh(move || {
            if let Some(win) = w.upgrade() {
                load_remote_dir(w.clone(), Arc::clone(&st), active_server_or_ui(&win, &st), win.get_fz_remote_path().to_string(), true);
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
                load_remote_dir(w.clone(), Arc::clone(&st), active_server_or_ui(&win, &st), home, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_toggle_remote_select(move |vis_idx| {
            let Some(win) = w.upgrade() else { return };
            let flt = win.get_fz_remote_filter().to_string();
            let mut guard = st.lock().unwrap();
            if let Some(real_idx) = resolve_visible_index(&guard.fz_remote_entries, &flt, vis_idx as usize) {
                if let Some(b) = guard.fz_remote_selected.get_mut(real_idx) {
                    *b = !*b;
                }
            }
            let cnt = sync_selection_in_place(&win.get_fz_remote_entries(), &guard.fz_remote_entries, &guard.fz_remote_selected, &flt);
            win.set_fz_remote_selected_count(cnt as i32);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_select_remote_range(move |from_vis, to_vis| {
            let Some(win) = w.upgrade() else { return };
            let flt = win.get_fz_remote_filter().to_string();
            let mut guard = st.lock().unwrap();
            for b in guard.fz_remote_selected.iter_mut() {
                *b = false;
            }
            let lo = from_vis.min(to_vis).max(0) as usize;
            let hi = from_vis.max(to_vis).max(0) as usize;
            for v_idx in lo..=hi {
                if let Some(real_idx) = resolve_visible_index(&guard.fz_remote_entries, &flt, v_idx) {
                    if let Some(b) = guard.fz_remote_selected.get_mut(real_idx) {
                        *b = true;
                    }
                }
            }
            let cnt = sync_selection_in_place(&win.get_fz_remote_entries(), &guard.fz_remote_entries, &guard.fz_remote_selected, &flt);
            win.set_fz_remote_selected_count(cnt as i32);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_select_remote_single(move |vis_idx| {
            let Some(win) = w.upgrade() else { return };
            let flt = win.get_fz_remote_filter().to_string();
            let mut guard = st.lock().unwrap();
            for b in guard.fz_remote_selected.iter_mut() {
                *b = false;
            }
            if vis_idx >= 0 {
                if let Some(real_idx) = resolve_visible_index(&guard.fz_remote_entries, &flt, vis_idx as usize) {
                    if let Some(b) = guard.fz_remote_selected.get_mut(real_idx) {
                        *b = true;
                    }
                }
            }
            let cnt = sync_selection_in_place(&win.get_fz_remote_entries(), &guard.fz_remote_entries, &guard.fz_remote_selected, &flt);
            win.set_fz_remote_selected_count(cnt as i32);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_select_remote_range(move |from_vis, to_vis| {
            let Some(win) = w.upgrade() else { return };
            let flt = win.get_fz_remote_filter().to_string();
            let mut guard = st.lock().unwrap();
            for b in guard.fz_remote_selected.iter_mut() {
                *b = false;
            }
            let lo = from_vis.min(to_vis).max(0) as usize;
            let hi = from_vis.max(to_vis).max(0) as usize;
            for v_idx in lo..=hi {
                if let Some(real_idx) = resolve_visible_index(&guard.fz_remote_entries, &flt, v_idx) {
                    if let Some(b) = guard.fz_remote_selected.get_mut(real_idx) {
                        *b = true;
                    }
                }
            }
            let cnt = sync_selection_in_place(&win.get_fz_remote_entries(), &guard.fz_remote_entries, &guard.fz_remote_selected, &flt);
            win.set_fz_remote_selected_count(cnt as i32);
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
                let srv = active_server_or_ui(&win, &st);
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
                let srv = active_server_or_ui(&win, &st);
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
                let srv = active_server_or_ui(&win, &st);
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
        win.on_fz_remote_move(move |dest_dir| {
            let dest = dest_dir.trim().to_string();
            if dest.is_empty() {
                return;
            }
            let (sources, names) = {
                let guard = st.lock().unwrap();
                let mut srcs = Vec::new();
                let mut nms = Vec::new();
                for (i, &b) in guard.fz_remote_selected.iter().enumerate() {
                    if b {
                        if let Some(e) = guard.fz_remote_entries.get(i) {
                            if let Some(p) = e.get("path").and_then(|v| v.as_str()) {
                                srcs.push(p.to_string());
                            }
                            if let Some(n) = e.get("name").and_then(|v| v.as_str()) {
                                nms.push(n.to_string());
                            }
                        }
                    }
                }
                (srcs, nms)
            };
            if sources.is_empty() {
                show_toast(&w, "Chọn tệp/thư mục Host cần di chuyển", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let srv = active_server_or_ui(&win, &st);
                let cur = win.get_fz_remote_path().to_string();
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_move(srv.clone(), sources, dest.clone()) {
                        Ok(res) => {
                            let moved = res.get("moved").and_then(|v| v.as_u64()).unwrap_or(0);
                            if moved > 0 {
                                let label_name = if names.len() == 1 {
                                    names[0].clone()
                                } else {
                                    format!("{} mục", names.len())
                                };
                                record_fz_history(
                                    &w_bg,
                                    &st_bg,
                                    "remote",
                                    "Di chuyển (Host)",
                                    &label_name,
                                    &cur,
                                    &dest,
                                    names,
                                    true,
                                );
                            }
                            show_toast(&w_bg, &format!("Đã di chuyển {} mục trên Host!", moved), "success");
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
        win.on_fz_remote_delete(move || {
            let (items, display_items): (Vec<(String, bool)>, Vec<String>) = {
                let guard = st.lock().unwrap();
                let mut its = Vec::new();
                let mut dis = Vec::new();
                for (i, &b) in guard.fz_remote_selected.iter().enumerate() {
                    if b {
                        if let Some(e) = guard.fz_remote_entries.get(i) {
                            if let Some(p) = e.get("path").and_then(|v| v.as_str()) {
                                let is_dir = e.get("isDir").or_else(|| e.get("is_dir")).and_then(|v| v.as_bool()).unwrap_or(false);
                                its.push((p.to_string(), is_dir));
                                let name = e.get("name").and_then(|v| v.as_str()).unwrap_or(p);
                                dis.push(if is_dir { format!("[DIR] {}/", name) } else { name.to_string() });
                            }
                        }
                    }
                }
                (its, dis)
            };
            if items.is_empty() {
                show_toast(&w, "Chọn mục trên Host cần xóa", "warn");
                return;
            }
            let label = if display_items.len() == 1 {
                format!("\"{}\"", display_items[0])
            } else {
                format!("{} mục đã chọn", display_items.len())
            };
            {
                let mut guard = st.lock().unwrap();
                guard.fz_pending_delete_pane = "remote".to_string();
                guard.fz_pending_delete_remote_items = items;
                guard.fz_pending_delete_local_paths.clear();
            }
            if let Some(win) = w.upgrade() {
                win.set_modal_fz_confirm_delete_title(SharedString::from("Xác nhận xóa trên Host"));
                win.set_modal_fz_confirm_delete_msg(SharedString::from(format!(
                    "Bạn có chắc chắn muốn xóa {}? Hành động này không thể hoàn tác.",
                    label
                )));
                win.set_modal_fz_confirm_delete_items(vec_str_model(display_items));
                win.set_active_modal(SharedString::from("fz-confirm-delete"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_confirm_delete_proceed(move || {
            let Some(win) = w.upgrade() else { return };
            win.set_active_modal(SharedString::from(""));
            win.set_fz_queue_collapsed(false);
            win.set_fz_queue_active_tab(SharedString::from("active"));
            let (pane, local_paths, remote_items) = {
                let mut guard = st.lock().unwrap();
                let pane = std::mem::take(&mut guard.fz_pending_delete_pane);
                let lpaths = std::mem::take(&mut guard.fz_pending_delete_local_paths);
                let ritems = std::mem::take(&mut guard.fz_pending_delete_remote_items);
                if pane == "local" {
                    for b in guard.fz_local_selected.iter_mut() {
                        *b = false;
                    }
                    let flt = win.get_fz_local_filter().to_string();
                    sync_selection_in_place(&win.get_fz_local_entries(), &guard.fz_local_entries, &guard.fz_local_selected, &flt);
                    win.set_fz_local_selected_count(0);
                } else if pane == "remote" {
                    for b in guard.fz_remote_selected.iter_mut() {
                        *b = false;
                    }
                    let flt = win.get_fz_remote_filter().to_string();
                    sync_selection_in_place(&win.get_fz_remote_entries(), &guard.fz_remote_entries, &guard.fz_remote_selected, &flt);
                    win.set_fz_remote_selected_count(0);
                }
                (pane, lpaths, ritems)
            };
            if pane == "local" && !local_paths.is_empty() {
                let w_bg = w.clone();
                let ah_bg = ah.clone();
                std::thread::spawn(move || {
                    match ftp_explorer::fz_local_delete(ah_bg, local_paths) {
                        Ok(_) => show_toast(&w_bg, "Đang xóa trên Local...", "info"),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            } else if pane == "remote" && !remote_items.is_empty() {
                let srv = active_server_or_ui(&win, &st);
                let items: Vec<ftp_explorer::FzDeleteTarget> = remote_items
                    .into_iter()
                    .map(|(path, is_dir)| ftp_explorer::FzDeleteTarget { path, is_dir })
                    .collect();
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
                let srv = active_server_or_ui(&win, &st);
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
                let srv = if is_local { None } else { Some(active_server_or_ui(&win, &st)) };
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                let ah_bg = ah.clone();
                std::thread::spawn(move || {
                    open_file_smart(w_bg, st_bg, ah_bg, srv, p, is_local);
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_remote_open_selected(move || {
            let selected = {
                let guard = st.lock().unwrap();
                guard
                    .fz_remote_selected
                    .iter()
                    .enumerate()
                    .find(|(_, &b)| b)
                    .and_then(|(i, _)| guard.fz_remote_entries.get(i))
                    .and_then(|e| {
                        let p = e.get("path")?.as_str()?.to_string();
                        let is_dir = e
                            .get("isDir")
                            .or_else(|| e.get("is_dir"))
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        Some((p, is_dir))
                    })
            };
            let Some((p, is_dir)) = selected else {
                return;
            };
            if let Some(win) = w.upgrade() {
                let srv = active_server_or_ui(&win, &st);
                if is_dir {
                    load_remote_dir(w.clone(), Arc::clone(&st), srv, p, false);
                } else {
                    let w_bg = w.clone();
                    let st_bg = Arc::clone(&st);
                    let ah_bg = ah.clone();
                    std::thread::spawn(move || {
                        open_file_smart(w_bg, st_bg, ah_bg, Some(srv), p, false);
                    });
                }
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
                                win.set_editor_search_open(false);
                                win.set_editor_replace_open(false);
                                win.set_editor_match_status(SharedString::from(""));
                                win.set_editor_match_index(-1);
                                win.set_active_modal(SharedString::from("fz-inline-editor"));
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
                let (is_local, path) = {
                    let g = st.lock().unwrap();
                    (g.fz_editing_is_local, g.fz_editing_path.clone())
                };
                let srv = if is_local { None } else { Some(active_server_or_ui(&win, &st)) };
                let content = win.get_fz_text_editor_content().to_string();
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_save_text(srv, path, content, is_local) {
                        Ok(_) => show_toast(&w_bg, if is_local { "Đã lưu tệp Local!" } else { "Đã lưu file lên Host!" }, "success"),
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
                show_toast(&w, "Chọn tệp nén (.zip, .tar.gz, ...) trên Host để giải nén", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                let srv = active_server_or_ui(&win, &st);
                let dest = win.get_fz_remote_path().to_string();
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                show_toast(&w, "⏳ Đang giải nén trên Host...", "info");
                std::thread::spawn(move || {
                    match ftp_explorer::fz_extract_remote_archive(srv.clone(), zp, dest.clone()) {
                        Ok(msg) => {
                            show_toast(&w_bg, &msg, "success");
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
        let st = Arc::clone(&state);
        win.on_fz_confirm_upload_edited(move || {
            if let Some(win) = w.upgrade() {
                let wid = win.get_fz_active_watch_id().to_string();
                let fname = win.get_fz_active_watch_file().to_string();
                if wid.is_empty() {
                    return;
                }
                let srv = active_server_or_ui(&win, &st);
                let rdir = win.get_fz_remote_path().to_string();
                let connected = win.get_fz_connected();
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_confirm_upload_edited(wid, false) {
                        Ok(_) => {
                            record_fz_history(
                                &w_bg,
                                &st_bg,
                                "remote",
                                "Lưu từ Editor",
                                &fname,
                                "",
                                &rdir,
                                vec![],
                                false,
                            );
                            show_toast(&w_bg, "Đã upload bản chỉnh sửa lên Host!", "success");
                            if connected {
                                load_remote_dir(w_bg, st_bg, srv, rdir, true);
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
        win.on_fz_ext_save_confirm(move || {
            if let Some(win) = w.upgrade() {
                let wid = win.get_fz_active_watch_id().to_string();
                let fname = win.get_modal_fz_ext_save_filename().to_string();
                let rpath = win.get_modal_fz_ext_save_remote_path().to_string();
                let stop_watch = win.get_modal_fz_ext_save_stop_watch();
                let auto_future = win.get_modal_fz_ext_save_auto_future();
                if auto_future {
                    win.set_fz_auto_save_ext(true);
                }
                win.set_active_modal(SharedString::from(""));
                if wid.is_empty() {
                    return;
                }
                if stop_watch {
                    win.set_fz_active_watch_id(SharedString::from(""));
                    win.set_fz_active_watch_file(SharedString::from(""));
                }
                let srv = active_server_or_ui(&win, &st);
                let rdir = win.get_fz_remote_path().to_string();
                let connected = win.get_fz_connected();
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_confirm_upload_edited(wid, stop_watch) {
                        Ok(_) => {
                            record_fz_history(
                                &w_bg,
                                &st_bg,
                                "remote",
                                "Lưu từ Editor",
                                &fname,
                                "",
                                &rpath,
                                vec![],
                                false,
                            );
                            show_toast(&w_bg, &format!("Đã lưu \"{}\" lên Host!", fname), "success");
                            if connected {
                                load_remote_dir(w_bg, st_bg, srv, rdir, true);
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
                win.set_fz_queue_collapsed(false);
                win.set_fz_queue_active_tab(SharedString::from("active"));
                let req = ftp_explorer::FzTransferRequest {
                    server: active_server_or_ui(&win, &st),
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
                win.set_fz_queue_collapsed(false);
                win.set_fz_queue_active_tab(SharedString::from("active"));
                let req = ftp_explorer::FzTransferRequest {
                    server: active_server_or_ui(&win, &st),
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
        win.on_fz_cancel_queue_job(move |job_id| {
            let _ = ftp_explorer::fz_cancel_transfer(ah.clone(), Some(job_id as u64));
        });
    }
    {
        let ah = app_handle.clone();
        win.on_fz_retry_failed(move || { let _ = ftp_explorer::fz_retry_failed(ah.clone(), None); });
    }
    {
        let ah = app_handle.clone();
        win.on_fz_retry_queue_job(move |job_id| {
            let _ = ftp_explorer::fz_retry_failed(ah.clone(), Some(job_id as u64));
        });
    }
    {
        let w = weak.clone();
        win.on_fz_open_queue_local(move |path| {
            let p = path.to_string();
            if let Err(e) = ftp_explorer::fz_open_local_in_explorer(p) {
                show_toast(&w, &e, "error");
            }
        });
    }
    {
        let ah = app_handle.clone();
        win.on_fz_clear_finished(move || { let _ = ftp_explorer::fz_clear_finished(ah.clone()); });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_clear_history(move || {
            {
                let mut guard = st.lock().unwrap();
                guard.fz_history.clear();
            }
            if let Some(win) = w.upgrade() {
                let st_ui = Arc::clone(&st);
                let _ = st_ui;
                push_fz_history_to_ui(&win, &st);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_drag_started(move |pane, vis_idx| {
            let Some(win) = w.upgrade() else { return };
            let pane_s = pane.to_string();
            let flt = if pane_s == "local" {
                win.get_fz_local_filter().to_string()
            } else {
                win.get_fz_remote_filter().to_string()
            };
            let cur_dir = if pane_s == "local" {
                win.get_fz_local_path().to_string()
            } else {
                win.get_fz_remote_path().to_string()
            };
            let mut guard = st.lock().unwrap();
            let mut sources: Vec<(String, String, bool)> = Vec::new();
            if pane_s == "local" {
                if let Some(real_idx) = resolve_visible_index(&guard.fz_local_entries, &flt, vis_idx as usize) {
                    if !*guard.fz_local_selected.get(real_idx).unwrap_or(&false) {
                        for b in guard.fz_local_selected.iter_mut() {
                            *b = false;
                        }
                        if let Some(b) = guard.fz_local_selected.get_mut(real_idx) {
                            *b = true;
                        }
                        let cnt = sync_selection_in_place(&win.get_fz_local_entries(), &guard.fz_local_entries, &guard.fz_local_selected, &flt);
                        win.set_fz_local_selected_count(cnt as i32);
                    }
                }
                for (i, &b) in guard.fz_local_selected.iter().enumerate() {
                    if b {
                        if let Some(e) = guard.fz_local_entries.get(i) {
                            let p = e.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let n = e.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let d = e.get("isDir").or_else(|| e.get("is_dir")).and_then(|v| v.as_bool()).unwrap_or(false);
                            if !p.is_empty() {
                                sources.push((p, n, d));
                            }
                        }
                    }
                }
            } else {
                if let Some(real_idx) = resolve_visible_index(&guard.fz_remote_entries, &flt, vis_idx as usize) {
                    if !*guard.fz_remote_selected.get(real_idx).unwrap_or(&false) {
                        for b in guard.fz_remote_selected.iter_mut() {
                            *b = false;
                        }
                        if let Some(b) = guard.fz_remote_selected.get_mut(real_idx) {
                            *b = true;
                        }
                        let cnt = sync_selection_in_place(&win.get_fz_remote_entries(), &guard.fz_remote_entries, &guard.fz_remote_selected, &flt);
                        win.set_fz_remote_selected_count(cnt as i32);
                    }
                }
                for (i, &b) in guard.fz_remote_selected.iter().enumerate() {
                    if b {
                        if let Some(e) = guard.fz_remote_entries.get(i) {
                            let p = e.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let n = e.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let d = e.get("isDir").or_else(|| e.get("is_dir")).and_then(|v| v.as_bool()).unwrap_or(false);
                            if !p.is_empty() {
                                sources.push((p, n, d));
                            }
                        }
                    }
                }
            }
            guard.fz_drag_pane = pane_s;
            guard.fz_drag_origin_dir = cur_dir;
            guard.fz_drag_sources = sources;
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_fz_drag_drop_execute(move |target_pane, target_dir| {
            let Some(win) = w.upgrade() else { return };
            let tp = target_pane.to_string();
            let td = target_dir.trim().to_string();
            let (src_pane, origin_dir, items) = {
                let mut guard = st.lock().unwrap();
                (
                    std::mem::take(&mut guard.fz_drag_pane),
                    std::mem::take(&mut guard.fz_drag_origin_dir),
                    std::mem::take(&mut guard.fz_drag_sources),
                )
            };
            if tp.is_empty() || src_pane.is_empty() || items.is_empty() {
                return;
            }
            let cur_local = win.get_fz_local_path().to_string();
            let cur_remote = win.get_fz_remote_path().to_string();

            let resolve_parent_local = |p: &str| -> Option<String> {
                PathBuf::from(p).parent().map(|par| par.to_string_lossy().to_string())
            };
            let resolve_parent_remote = |p: &str| -> Option<String> {
                let trimmed = p.trim_end_matches('/');
                if trimmed.is_empty() {
                    return None;
                }
                match trimmed.rsplit_once('/') {
                    Some(("", _)) => Some("/".to_string()),
                    Some((par, _)) => Some(par.to_string()),
                    None => Some("/".to_string()),
                }
            };

            if tp == src_pane {
                // Same-pane move
                let dest_opt: Option<String> = if td == "__PARENT__" {
                    if tp == "local" {
                        resolve_parent_local(&cur_local)
                    } else {
                        resolve_parent_remote(&cur_remote)
                    }
                } else if td.is_empty() {
                    if tp == "local" {
                        if !cur_local.eq_ignore_ascii_case(&origin_dir) {
                            Some(cur_local.clone())
                        } else {
                            None
                        }
                    } else {
                        if cur_remote.trim_end_matches('/') != origin_dir.trim_end_matches('/') {
                            Some(cur_remote.clone())
                        } else {
                            None
                        }
                    }
                } else {
                    Some(td)
                };
                let Some(dest_dir) = dest_opt else { return };
                let src_paths: Vec<String> = items.iter().map(|(p, _, _)| p.clone()).collect();
                let names: Vec<String> = items.iter().map(|(_, n, _)| n.clone()).collect();
                let label_name = if names.len() == 1 {
                    names[0].clone()
                } else {
                    format!("{} mục", names.len())
                };
                let orig_parent = if !origin_dir.is_empty() {
                    origin_dir
                } else if tp == "local" {
                    cur_local.clone()
                } else {
                    cur_remote.clone()
                };

                if tp == "local" {
                    let w_bg = w.clone();
                    let st_bg = Arc::clone(&st);
                    std::thread::spawn(move || {
                        match ftp_explorer::fz_local_move(src_paths, dest_dir.clone()) {
                            Ok(res) => {
                                let moved = res.get("moved").and_then(|v| v.as_u64()).unwrap_or(0);
                                let skipped = res.get("skipped").and_then(|v| v.as_u64()).unwrap_or(0);
                                if moved > 0 {
                                    record_fz_history(
                                        &w_bg,
                                        &st_bg,
                                        "local",
                                        "Di chuyển (Local)",
                                        &label_name,
                                        &orig_parent,
                                        &dest_dir,
                                        names,
                                        true,
                                    );
                                    show_toast(&w_bg, &format!("Đã di chuyển {} mục vào {}", moved, dest_dir), "success");
                                    load_local_dir(w_bg, st_bg, cur_local);
                                } else if skipped > 0 {
                                    show_toast(&w_bg, "Mục đã nằm sẵn trong thư mục này", "info");
                                }
                            }
                            Err(e) => show_toast(&w_bg, &format!("Lỗi di chuyển: {}", e), "error"),
                        }
                    });
                } else {
                    if !win.get_fz_connected() {
                        show_toast(&w, "Host chưa kết nối!", "error");
                        return;
                    }
                    let srv = build_server_input(&win);
                    let w_bg = w.clone();
                    let st_bg = Arc::clone(&st);
                    std::thread::spawn(move || {
                        match ftp_explorer::fz_remote_move(srv.clone(), src_paths, dest_dir.clone()) {
                            Ok(res) => {
                                let moved = res.get("moved").and_then(|v| v.as_u64()).unwrap_or(0);
                                let skipped = res.get("skipped").and_then(|v| v.as_u64()).unwrap_or(0);
                                if moved > 0 {
                                    record_fz_history(
                                        &w_bg,
                                        &st_bg,
                                        "remote",
                                        "Di chuyển (Host)",
                                        &label_name,
                                        &orig_parent,
                                        &dest_dir,
                                        names,
                                        true,
                                    );
                                    show_toast(&w_bg, &format!("Đã di chuyển {} mục vào {}", moved, dest_dir), "success");
                                    load_remote_dir(w_bg, st_bg, srv, cur_remote, true);
                                } else if skipped > 0 {
                                    show_toast(&w_bg, "Mục đã nằm sẵn trong thư mục này", "info");
                                }
                            }
                            Err(e) => show_toast(&w_bg, &format!("Lỗi di chuyển: {}", e), "error"),
                        }
                    });
                }
            } else {
                // Cross-pane Upload or Download
                if tp == "remote" && !win.get_fz_connected() {
                    show_toast(&w, "Hãy kết nối Host trước khi Upload!", "error");
                    return;
                }
                let dest_dir = if td == "__PARENT__" {
                    if tp == "local" {
                        resolve_parent_local(&cur_local).unwrap_or(cur_local)
                    } else {
                        resolve_parent_remote(&cur_remote).unwrap_or(cur_remote)
                    }
                } else if td.is_empty() {
                    if tp == "local" { cur_local } else { cur_remote }
                } else {
                    td
                };
                win.set_fz_queue_collapsed(false);
                win.set_fz_queue_active_tab(SharedString::from("active"));
                let direction = if src_pane == "local" { "upload" } else { "download" };
                let sources: Vec<ftp_explorer::FzTransferSource> = items
                    .into_iter()
                    .map(|(path, _, is_dir)| ftp_explorer::FzTransferSource { path, is_dir })
                    .collect();
                let req = ftp_explorer::FzTransferRequest {
                    server: active_server_or_ui(&win, &st),
                    direction: direction.to_string(),
                    sources,
                    dest_dir,
                    conflict_policy: win.get_fz_conflict_policy().to_string(),
                    auto_zip: win.get_fz_auto_zip(),
                };
                let w_bg = w.clone();
                let ah_bg = ah.clone();
                let toast_ok = if direction == "upload" {
                    "Đã thêm vào hàng đợi Upload!"
                } else {
                    "Đã thêm vào hàng đợi Download!"
                };
                std::thread::spawn(move || {
                    match ftp_explorer::fz_enqueue_transfer(ah_bg, req) {
                        Ok(_) => show_toast(&w_bg, toast_ok, "success"),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_fz_undo_history(move |hist_id| {
            let rec = {
                let guard = st.lock().unwrap();
                guard.fz_history.iter().find(|h| h.id == hist_id).cloned()
            };
            let Some(rec) = rec else {
                return;
            };
            if !rec.undoable || rec.undone || rec.moved_names.is_empty() || rec.from_dir.is_empty() || rec.to_dir.is_empty() {
                return;
            }
            let sources: Vec<String> = rec
                .moved_names
                .iter()
                .map(|n| join_path_for_pane(&rec.pane, &rec.to_dir, n))
                .collect();
            if rec.pane == "local" {
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_local_move(sources, rec.from_dir.clone()) {
                        Ok(_) => {
                            {
                                let mut guard = st_bg.lock().unwrap();
                                if let Some(h) = guard.fz_history.iter_mut().find(|x| x.id == hist_id) {
                                    h.undone = true;
                                }
                            }
                            let st_ui = Arc::clone(&st_bg);
                            let _ = w_bg.upgrade_in_event_loop(move |win| {
                                push_fz_history_to_ui(&win, &st_ui);
                            });
                            show_toast(&w_bg, &format!("Đã hoàn tác về {}", rec.from_dir), "success");
                            load_local_dir(w_bg, st_bg, rec.from_dir);
                        }
                        Err(e) => show_toast(&w_bg, &format!("Hoàn tác thất bại: {}", e), "error"),
                    }
                });
            } else if let Some(win) = w.upgrade() {
                if !win.get_fz_connected() {
                    show_toast(&w, "Hãy kết nối Host để hoàn tác di chuyển!", "error");
                    return;
                }
                let srv = build_server_input(&win);
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match ftp_explorer::fz_remote_move(srv.clone(), sources, rec.from_dir.clone()) {
                        Ok(_) => {
                            {
                                let mut guard = st_bg.lock().unwrap();
                                if let Some(h) = guard.fz_history.iter_mut().find(|x| x.id == hist_id) {
                                    h.undone = true;
                                }
                            }
                            let st_ui = Arc::clone(&st_bg);
                            let _ = w_bg.upgrade_in_event_loop(move |win| {
                                push_fz_history_to_ui(&win, &st_ui);
                            });
                            show_toast(&w_bg, &format!("Đã hoàn tác về {}", rec.from_dir), "success");
                            load_remote_dir(w_bg, st_bg, srv, rec.from_dir, true);
                        }
                        Err(e) => show_toast(&w_bg, &format!("Hoàn tác thất bại: {}", e), "error"),
                    }
                });
            }
        });
    }
}

fn copy_local_path_recursive(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    if src.is_dir() {
        std::fs::create_dir_all(dst).map_err(|e| format!("Không tạo được {}: {}", dst.display(), e))?;
        let entries = std::fs::read_dir(src).map_err(|e| format!("Không đọc được {}: {}", src.display(), e))?;
        for entry in entries.flatten() {
            let p = entry.path();
            if let Some(name) = p.file_name() {
                copy_local_path_recursive(&p, &dst.join(name))?;
            }
        }
    } else {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Không tạo được {}: {}", parent.display(), e))?;
        }
        std::fs::copy(src, dst).map_err(|e| format!("Lỗi chép {}: {}", src.display(), e))?;
    }
    Ok(())
}

pub fn handle_external_os_drop(
    weak: Weak<MainWindow>,
    state: &SharedState,
    app_handle: &AppHandle,
    target_pane: &str,
    paths: Vec<String>,
) {
    let valid_paths: Vec<String> = paths
        .into_iter()
        .filter(|p| !p.is_empty() && std::path::Path::new(p).exists())
        .collect();
    if valid_paths.is_empty() {
        return;
    }
    let Some(win) = weak.upgrade() else { return };
    if win.get_active_tab().as_str() != "filezilla" {
        return;
    }

    if target_pane == "remote" {
        if !win.get_fz_connected() {
            show_toast(
                &weak,
                "Hãy kết nối Host trước khi kéo tệp/thư mục từ máy tính lên Upload!",
                "warn",
            );
            return;
        }
        let dest_dir = win.get_fz_remote_path().to_string();
        if dest_dir.trim().is_empty() {
            show_toast(&weak, "Thư mục đích trên Host chưa sẵn sàng!", "warn");
            return;
        }
        win.set_fz_queue_collapsed(false);
        win.set_fz_queue_active_tab(SharedString::from("active"));
        let count = valid_paths.len();
        let sources: Vec<ftp_explorer::FzTransferSource> = valid_paths
            .into_iter()
            .map(|p| {
                let is_dir = std::path::Path::new(&p).is_dir();
                ftp_explorer::FzTransferSource { path: p, is_dir }
            })
            .collect();
        let req = ftp_explorer::FzTransferRequest {
            server: active_server_or_ui(&win, state),
            direction: "upload".to_string(),
            sources,
            dest_dir,
            conflict_policy: win.get_fz_conflict_policy().to_string(),
            auto_zip: win.get_fz_auto_zip(),
        };
        let w_bg = weak.clone();
        let ah_bg = app_handle.clone();
        std::thread::spawn(move || {
            match ftp_explorer::fz_enqueue_transfer(ah_bg, req) {
                Ok(_) => show_toast(
                    &w_bg,
                    &format!("Đã thêm {} mục từ Windows vào hàng đợi Upload!", count),
                    "success",
                ),
                Err(e) => show_toast(&w_bg, &e, "error"),
            }
        });
    } else {
        if valid_paths.len() == 1 && std::path::Path::new(&valid_paths[0]).is_dir() {
            let folder = valid_paths[0].clone();
            load_local_dir(weak.clone(), Arc::clone(state), folder.clone());
            show_toast(&weak, &format!("Đã mở thư mục: {}", folder), "info");
            return;
        }
        let dest_dir = win.get_fz_local_path().to_string();
        if dest_dir.trim().is_empty() {
            return;
        }
        let w_bg = weak.clone();
        let st_bg = Arc::clone(state);
        std::thread::spawn(move || {
            let dest_root = std::path::Path::new(&dest_dir);
            let mut copied = 0usize;
            for src_str in &valid_paths {
                let src_path = std::path::Path::new(src_str);
                let Some(name) = src_path.file_name() else { continue };
                let dst_path = dest_root.join(name);
                if src_path == dst_path {
                    continue;
                }
                if let Err(e) = copy_local_path_recursive(src_path, &dst_path) {
                    show_toast(&w_bg, &e, "error");
                    return;
                }
                copied += 1;
            }
            if copied > 0 {
                show_toast(&w_bg, &format!("Đã chép {} mục vào thư mục Local!", copied), "success");
            }
            load_local_dir(w_bg, st_bg, dest_dir);
        });
    }
}
