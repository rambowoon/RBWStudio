use crate::app_state::{format_bytes_human, show_toast, spawn_async_thumbs, vec_str_model, SharedState};
use crate::{
    pro_tools, rbw_pro_backend, schema_builder, services, sites, CacheItemRow, HostEntryRow,
    MainWindow, ProBackupItemRow, ProCategoryRow, ProFmTreeRow, ProFontItemRow,
    ProFontVariantChip, ProHistoryItemRow, ProHostFileRow, ProImageItemRow, ProMediaGroupRow,
    ProProjectRow, ProSchemaFieldRow, ProSchemaPresetChoiceRow, ProSchemaTypeTabRow,
    ProSeedSubTypeRow, ProStatusCheckRow, ProStepItemRow, ProSyncDiffLine, ProSyncItemRow, Theme,
};
use base64::Engine;
use serde_json::{json, Map, Value};
use slint::{ComponentHandle, Global, Image, Model, ModelRc, SharedString, VecModel, Weak};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn php_version_tone(ver: &str) -> &'static str {
    let v = ver.trim().to_lowercase();
    if v.contains("8.5") {
        "sky"
    } else if v.contains("8.4") {
        "indigo"
    } else if v.contains("8.3") {
        "green"
    } else if v.contains("8.2") {
        "violet"
    } else if v.contains("8.1") || v.contains("8.0") {
        "amber"
    } else if v.contains("7.") || v.contains("5.") {
        "rose"
    } else {
        "sky"
    }
}

fn call_api(action: &str, mut query: HashMap<String, String>, body: Option<Value>) -> Value {
    query.insert("action".to_string(), action.to_string());
    rbw_pro_backend::dispatch(rbw_pro_backend::ProDispatchRequest {
        endpoint: "api.php".to_string(),
        method: if body.is_some() { "POST".to_string() } else { "GET".to_string() },
        query,
        body_type: "json".to_string(),
        body,
    })
}

fn call_endpoint(endpoint: &str, query: HashMap<String, String>, body: Option<Value>) -> Value {
    rbw_pro_backend::dispatch(rbw_pro_backend::ProDispatchRequest {
        endpoint: endpoint.to_string(),
        method: if body.is_some() { "POST".to_string() } else { "GET".to_string() },
        query,
        body_type: "json".to_string(),
        body,
    })
}

fn push_projects_to_ui(win: &MainWindow, projects: &[Value], filter: &str) {
    let q = filter.trim().to_lowercase();
    let mut configured = 0usize;
    let mut demo_cnt = 0usize;
    let mut total_sz = 0.0f64;

    let mut rows = Vec::new();
    for p in projects {
        let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let cat = p.get("category").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let ni = p.get("nasani_info");
        let contract_code = ni.and_then(|n| n.get("contract_code")).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let contract_name = ni.and_then(|n| n.get("contract_name")).and_then(|v| v.as_str()).unwrap_or("").to_string();

        if !q.is_empty()
            && !name.to_lowercase().contains(&q)
            && !contract_code.to_lowercase().contains(&q)
            && !contract_name.to_lowercase().contains(&q)
        {
            continue;
        }

        let cfg_obj = p.get("config");
        let is_cfg = p.get("is_configured").and_then(|v| v.as_bool()).unwrap_or(false);
        let demo_url = p.get("demo_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let has_demo = p.get("has_demo").and_then(|v| v.as_bool()).unwrap_or(false)
            || cfg_obj.and_then(|c| c.get("has_demo")).and_then(|v| v.as_bool()).unwrap_or(false)
            || cfg_obj.and_then(|c| c.get("deployed")).and_then(|d| d.get("demo")).and_then(|dm| dm.as_object()).map(|m| !m.is_empty()).unwrap_or(false)
            || !demo_url.is_empty();
        let has_prod = p.get("has_prod").and_then(|v| v.as_bool()).unwrap_or(false)
            || cfg_obj.and_then(|c| c.get("has_prod")).and_then(|v| v.as_bool()).unwrap_or(false)
            || cfg_obj.and_then(|c| c.get("deployed")).and_then(|d| d.get("production")).and_then(|pr| pr.as_object()).map(|m| !m.is_empty()).unwrap_or(false)
            || !cfg_obj.and_then(|c| c.get("prod")).and_then(|pr| pr.get("ftp_host")).and_then(|v| v.as_str()).unwrap_or("").trim().is_empty();
        let lock_demo = p.get("lock_demo").and_then(|v| v.as_bool()).unwrap_or(false)
            || cfg_obj.and_then(|c| c.get("lock_demo")).and_then(|v| v.as_bool()).unwrap_or(false);
        let lock_prod = p.get("lock_production").and_then(|v| v.as_bool()).unwrap_or(false)
            || cfg_obj.and_then(|c| c.get("lock_production")).and_then(|v| v.as_bool()).unwrap_or(false);
        if is_cfg { configured += 1; }
        if has_demo { demo_cnt += 1; }
        if let Some(sz) = p.get("size").and_then(|v| v.as_f64()) {
            total_sz += sz;
        }

        let deadline = ni.and_then(|n| n.get("deadline").or_else(|| n.get("completed_at"))).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let is_done = ni.and_then(|n| n.get("is_done")).and_then(|v| v.as_bool()).unwrap_or(false);
        let days_left = if is_done {
            "Hoàn thành, chờ duyệt".to_string()
        } else {
            let rem = format_remaining_countdown(&deadline, chrono::Local::now().timestamp());
            if rem.is_empty() {
                ni.and_then(|n| n.get("days_left")).and_then(|v| v.as_i64()).map(|d| format!("Còn {} ngày", d)).unwrap_or_default()
            } else {
                rem
            }
        };
        let design_url = ni.and_then(|n| n.get("design_url")).and_then(|v| v.as_str()).unwrap_or("").to_string();

        let has_shot = p.get("screenshot").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false);
        let (has_thumb, thumb_img) = if has_shot {
            let shot_path = rbw_pro_backend::get_manager_data_root()
                .join("data")
                .join("screenshots")
                .join(rbw_pro_backend::get_screenshot_filename(&cat, &name));
            if let Ok(dyn_img) = image::open(&shot_path) {
                let thumb = dyn_img.thumbnail(400, 240).to_rgba8();
                let (w, h) = thumb.dimensions();
                let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    thumb.as_raw(),
                    w,
                    h,
                );
                (true, Image::from_rgba8(buf))
            } else {
                (false, Image::default())
            }
        } else {
            (false, Image::default())
        };

        let php_ver_str = {
            let raw = p
                .get("php_display")
                .or_else(|| p.get("php_short"))
                .or_else(|| p.get("php"))
                .or_else(|| p.get("php_version"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if raw.is_empty() {
                "PHP".to_string()
            } else if raw.to_uppercase().starts_with("PHP") {
                raw.to_string()
            } else {
                format!("PHP {}", raw)
            }
        };
        let php_tone_str = php_version_tone(&php_ver_str);
        rows.push(ProProjectRow {
            proj_name: SharedString::from(name),
            category: SharedString::from(cat),
            proj_path: SharedString::from(p.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            php_version: SharedString::from(php_ver_str),
            php_tone: SharedString::from(php_tone_str),
            has_demo,
            demo_url: SharedString::from(demo_url),
            has_prod,
            lock_demo,
            lock_prod,
            size_str: SharedString::from(p.get("size_formatted").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            db_name: SharedString::from(p.get("db_name").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            contract_code: SharedString::from(contract_code),
            contract_name: SharedString::from(contract_name),
            deadline: SharedString::from(deadline),
            days_left_str: SharedString::from(days_left),
            is_done,
            design_url: SharedString::from(design_url),
            has_thumb,
            thumb_img,
        });
    }

    win.set_pro_stat_total(SharedString::from(projects.len().to_string()));
    win.set_pro_stat_configured(SharedString::from(configured.to_string()));
    win.set_pro_stat_demo(SharedString::from(demo_cnt.to_string()));
    win.set_pro_stat_storage(SharedString::from(format_bytes_human(total_sz as u64)));
    win.set_pro_projects(ModelRc::new(VecModel::from(rows)));
}

fn extract_contract_code_for_project(proj_name: &str, proj_val: Option<&Value>) -> String {
    if let Some(code) = proj_val
        .and_then(|p| p.get("nasani_info"))
        .and_then(|n| n.get("contract_code"))
        .and_then(|v| v.as_str())
    {
        let c = code.trim();
        if !c.is_empty() {
            return c.to_string();
        }
    }
    if let Ok(re) = regex::Regex::new(r"(?i)_(\d+)w?$") {
        if let Some(caps) = re.captures(proj_name.trim()) {
            return caps[1].to_string();
        }
    }
    if let Ok(re) = regex::Regex::new(r"(\d{6,})") {
        if let Some(caps) = re.captures(proj_name.trim()) {
            return caps[1].to_string();
        }
    }
    proj_name
        .rsplit('_')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(proj_name)
        .to_string()
}

fn resolve_demo_url_for_report(
    proj_name: &str,
    cat: &str,
    proj_val: Option<&Value>,
    cfg_val: Option<&Value>,
    servers: &[Value],
) -> String {
    if let Some(u) = proj_val.and_then(|p| p.get("demo_url")).and_then(|v| v.as_str()) {
        let t = u.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Some(cfg) = cfg_val {
        for cand in [
            cfg.get("deployed").and_then(|d| d.get("demo")).and_then(|dm| dm.get("url")).and_then(|v| v.as_str()),
            cfg.get("demo_url").and_then(|v| v.as_str()),
            cfg.get("deployed").and_then(|d| d.get("demo")).and_then(|dm| dm.get("custom_domain")).and_then(|v| v.as_str()),
            cfg.get("custom_domain").and_then(|v| v.as_str()),
        ] {
            if let Some(u) = cand {
                let t = u.trim();
                if !t.is_empty() {
                    if t.starts_with("http://") || t.starts_with("https://") {
                        return t.to_string();
                    }
                    return format!("https://{}", t);
                }
            }
        }
        let srv_id = cfg
            .get("deployed")
            .and_then(|d| d.get("demo"))
            .and_then(|dm| dm.get("demo_server_id"))
            .and_then(|v| v.as_str())
            .or_else(|| cfg.get("demo_server_id").and_then(|v| v.as_str()))
            .unwrap_or("");
        let folder = cfg
            .get("deployed")
            .and_then(|d| d.get("demo"))
            .and_then(|dm| dm.get("demo_path"))
            .and_then(|v| v.as_str())
            .or_else(|| cfg.get("matched_folder").and_then(|v| v.as_str()))
            .unwrap_or("")
            .trim_matches('/');
        if !srv_id.is_empty() || !folder.is_empty() {
            if let Some(s) = servers.iter().find(|s| s.get("id").and_then(|v| v.as_str()) == Some(srv_id)).or_else(|| servers.first()) {
                let raw_dom = s.get("web_domain").or_else(|| s.get("domain")).and_then(|v| v.as_str()).unwrap_or("").trim().trim_end_matches('/');
                let clean_dom = raw_dom.trim_start_matches("https://").trim_start_matches("http://");
                if !clean_dom.is_empty() {
                    let scheme = if raw_dom.starts_with("http://") { "http" } else { "https" };
                    let f = if folder.is_empty() {
                        if cat.is_empty() || cat == "all" { proj_name.to_string() } else { format!("{}/{}", cat.trim_matches('/'), proj_name) }
                    } else {
                        folder.to_string()
                    };
                    return format!("{}://{}/{}/", scheme, clean_dom, f.trim_matches('/'));
                }
            }
        }
    }
    String::new()
}

fn open_nasani_report_in_browser(contract_code: &str, demo_url: &str) -> String {
    let admin_url = if demo_url.trim().is_empty() {
        String::new()
    } else if demo_url.trim().trim_end_matches('/').ends_with("/admin") {
        demo_url.trim().to_string()
    } else {
        format!("{}/admin", demo_url.trim().trim_end_matches('/'))
    };

    use rand::Rng;
    const CHARSET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    let admin_pass: String = (0..10)
        .map(|_| CHARSET[rng.gen_range(0..CHARSET.len())] as char)
        .collect();

    if !demo_url.trim().is_empty() {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(demo_url.trim().to_string());
        }
    }

    let pct_encode = |s: &str| -> String {
        let mut out = String::with_capacity(s.len() * 2);
        for b in s.as_bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
                _ => out.push_str(&format!("%{:02X}", b)),
            }
        }
        out
    };
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let report_url = format!(
        "https://projects.nasani.vn/ky-thuat/program/list/?auto_report_code={}&auto_admin_url={}&auto_admin_user=admin&auto_admin_pass={}&rbw_t={}",
        pct_encode(contract_code),
        pct_encode(&admin_url),
        pct_encode(&admin_pass),
        ts
    );
    let _ = sites::open_url_in_browser(&report_url);
    admin_pass
}

fn parse_deadline_local_ts(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%d/%m/%Y %H:%M:%S",
        "%d/%m/%Y %H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            if let Some(dt) = ndt.and_local_timezone(chrono::Local).earliest() {
                return Some(dt.timestamp());
            }
        }
    }
    None
}

fn format_remaining_countdown(dl_str: &str, now_ts: i64) -> String {
    let Some(dl_ts) = parse_deadline_local_ts(dl_str) else {
        return String::new();
    };
    let diff = dl_ts - now_ts;
    if diff <= 0 {
        return "Quá hạn".to_string();
    }
    let days = diff / 86400;
    let hrs = (diff % 86400) / 3600;
    let mins = (diff % 3600) / 60;
    let secs = diff % 60;
    if days > 0 {
        format!("Còn {}n {:02}g {:02}p {:02}s", days, hrs, mins, secs)
    } else if hrs > 0 {
        format!("Còn {}g {:02}p {:02}s", hrs, mins, secs)
    } else {
        format!("Còn {:02}p {:02}s", mins, secs)
    }
}

pub fn init_pro_dashboard(weak: &Weak<MainWindow>, state: &SharedState) {
    // 1-second live deadline countdown + 10-minute auto-report watcher (matches old app's startDeadlineTicker)
    static AUTO_REPORT_WATCHER_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !AUTO_REPORT_WATCHER_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        let w_dl = weak.clone();
        let st_dl = Arc::clone(state);
        std::thread::spawn(move || {
            let mut triggered: HashMap<String, std::time::Instant> = HashMap::new();
            let mut tick_count: u64 = 0;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                tick_count = tick_count.wrapping_add(1);
                let now_ts = chrono::Local::now().timestamp();

                // Update live countdown every 1s on visible project cards
                let _ = w_dl.upgrade_in_event_loop(move |win| {
                    if !win.get_pro_in_detail() && win.get_active_tab().as_str() == "pro" {
                        let model = win.get_pro_projects();
                        let len = model.row_count();
                        for idx in 0..len {
                            if let Some(mut row) = model.row_data(idx) {
                                if !row.is_done && !row.deadline.is_empty() {
                                    let txt = format_remaining_countdown(row.deadline.as_str(), now_ts);
                                    if !txt.is_empty() && row.days_left_str.as_str() != txt {
                                        row.days_left_str = SharedString::from(txt);
                                        model.set_row_data(idx, row);
                                    }
                                }
                            }
                        }
                    }
                });

                // Check 10-minute auto-report every 5s
                if tick_count % 5 != 1 {
                    continue;
                }
                let (projects, servers) = {
                    let g = st_dl.lock().unwrap();
                    (g.pro_projects.clone(), g.demo_servers.clone())
                };
                for p in &projects {
                    let Some(ni) = p.get("nasani_info") else { continue; };
                    let is_active = ni.get("is_active").and_then(|v| v.as_bool()).unwrap_or(false);
                    let is_done = ni.get("is_done").and_then(|v| v.as_bool()).unwrap_or(false);
                    if !is_active || is_done {
                        continue;
                    }
                    let dl_str = ni.get("deadline").and_then(|v| v.as_str()).unwrap_or("");
                    let Some(dl_ts) = parse_deadline_local_ts(dl_str) else { continue; };
                    let diff = dl_ts - now_ts;
                    if diff > 0 && diff <= 10 * 60 {
                        let p_name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let p_cat = p.get("category").and_then(|v| v.as_str()).unwrap_or("");
                        let code = extract_contract_code_for_project(p_name, Some(p));
                        if code.is_empty() {
                            continue;
                        }
                        if let Some(last) = triggered.get(&code) {
                            if last.elapsed() < std::time::Duration::from_secs(15 * 60) {
                                continue;
                            }
                        }
                        triggered.insert(code.clone(), std::time::Instant::now());
                        let cfg = rbw_pro_backend::get_project_config_entry(p_name, p_cat);
                        let demo_url = resolve_demo_url_for_report(p_name, p_cat, Some(p), Some(&cfg), &servers);
                        let pass = open_nasani_report_in_browser(&code, &demo_url);
                        show_toast(
                            &w_dl,
                            &format!("⏰ Còn {} phút tới deadline \"{}\" — Tự động mở báo cáo #{} (Admin: admin / {})!", (diff + 59) / 60, p_name, code, pass),
                            "warn",
                        );
                    }
                }
            }
        });
    }

    let w_bg = weak.clone();
    let st_bg = Arc::clone(state);
    std::thread::spawn(move || {
        let cat_res = call_api("getCategories", HashMap::new(), None);
        let active_cat = w_bg
            .upgrade()
            .map(|_| "all".to_string())
            .unwrap_or_else(|| "all".to_string());

        let cats_arr = cat_res.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let stats_obj = cat_res.get("stats").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        let cat_rows: Vec<ProCategoryRow> = cats_arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(|c| {
                let st = stats_obj.get(c);
                let cnt = st.and_then(|x| x.get("count")).and_then(|x| x.as_u64()).unwrap_or(0) as i32;
                let sz = st.and_then(|x| x.get("size_formatted")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let (m_num, lbl, yr) = if let Some((y, m)) = crate::config::parse_month_folder_with_config(c) {
                    let m_pad = format!("{:02}", m);
                    let yr_str = if y > 0 { y.to_string() } else { String::new() };
                    (m_pad, format!("Tháng {}", m), yr_str)
                } else if let Some((y, m)) = c.split_once('_') {
                    let m_trim = m.trim_start_matches('0');
                    let m_pad = if m.len() == 1 { format!("0{}", m) } else { m.to_string() };
                    (m_pad, format!("Tháng {}", if m_trim.is_empty() { m } else { m_trim }), y.to_string())
                } else {
                    (c.chars().take(2).collect::<String>(), c.to_string(), String::new())
                };
                let sub_meta = match (yr.is_empty(), sz.is_empty()) {
                    (false, false) => format!("{} · {}", yr, sz),
                    (false, true) => format!("{} · {} dự án", yr, cnt),
                    (true, false) => sz.clone(),
                    (true, true) => format!("{} dự án", cnt),
                };
                ProCategoryRow {
                    cat_key: SharedString::from(c),
                    cat_label: SharedString::from(lbl),
                    month_num: SharedString::from(m_num),
                    sub_meta: SharedString::from(sub_meta),
                    project_count: cnt,
                    size_str: SharedString::from(sz),
                }
            })
            .collect();

        let active_cat = if (active_cat == "all" || active_cat.is_empty()) && !cat_rows.is_empty() {
            let first = cat_rows[0].cat_key.to_string();
            st_bg.lock().unwrap().pro_active_category = first.clone();
            first
        } else {
            active_cat
        };

        let proj_res = call_api("getProjects", HashMap::from([("category".to_string(), active_cat.clone())]), None);
        let mut projs = proj_res.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        sort_pro_projects(&mut projs, "Mới nhất trước");
        {
            st_bg.lock().unwrap().pro_projects = projs.clone();
        }
        let sys_php = services::get_service_status().active_php;
        let cat_for_ui = active_cat.clone();

        let _ = w_bg.upgrade_in_event_loop(move |win| {
            win.set_pro_sys_php_label(SharedString::from(if sys_php.is_empty() { "PHP --".to_string() } else { sys_php }));
            win.set_pro_active_category(SharedString::from(cat_for_ui));
            win.set_pro_categories(ModelRc::new(VecModel::from(cat_rows)));
            let mode = win.get_pro_sort_mode().to_string();
            if mode != "Mới nhất trước" {
                sort_pro_projects(&mut projs, &mode);
            }
            let q = win.get_pro_search_query().to_string();
            push_projects_to_ui(&win, &projs, &q);
        });
    });
}

fn sort_pro_projects(projs: &mut [Value], mode: &str) {
    projs.sort_by(|a, b| {
        if mode == "Tên: A → Z" {
            let na = a.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            let nb = b.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            na.cmp(&nb)
        } else if mode == "Tên: Z → A" {
            let na = a.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            let nb = b.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            nb.cmp(&na)
        } else if mode == "Dung lượng: Lớn → Nhỏ" {
            let sa = a.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let sb = b.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0);
            sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
        } else if mode == "Dung lượng: Nhỏ → Lớn" {
            let sa = a.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let sb = b.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0);
            sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
        } else if mode == "Cũ nhất trước" {
            let ma = a.get("mtime").and_then(|v| v.as_u64()).unwrap_or(0);
            let mb = b.get("mtime").and_then(|v| v.as_u64()).unwrap_or(0);
            ma.cmp(&mb).then_with(|| {
                let na = a.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                let nb = b.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                na.cmp(&nb)
            })
        } else {
            let ma = a.get("mtime").and_then(|v| v.as_u64()).unwrap_or(0);
            let mb = b.get("mtime").and_then(|v| v.as_u64()).unwrap_or(0);
            mb.cmp(&ma).then_with(|| {
                let na = a.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                let nb = b.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                na.cmp(&nb)
            })
        }
    });
}

fn load_category_projects(weak: Weak<MainWindow>, state: SharedState, category: String) {
    {
        state.lock().unwrap().pro_active_category = category.clone();
    }
    let cat_ui = category.clone();
    let st_bg = Arc::clone(&state);
    std::thread::spawn(move || {
        let proj_res = call_api("getProjects", HashMap::from([("category".to_string(), category)]), None);
        let mut projs = proj_res.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        sort_pro_projects(&mut projs, "Mới nhất trước");
        {
            st_bg.lock().unwrap().pro_projects = projs.clone();
        }
        let _ = weak.upgrade_in_event_loop(move |win| {
            win.set_pro_active_category(SharedString::from(cat_ui));
            let mode = win.get_pro_sort_mode().to_string();
            if mode != "Mới nhất trước" {
                sort_pro_projects(&mut projs, &mode);
                st_bg.lock().unwrap().pro_projects = projs.clone();
            }
            let q = win.get_pro_search_query().to_string();
            push_projects_to_ui(&win, &projs, &q);
        });
    });
}

fn push_image_list_rows(list: &[Value], selected: &[bool]) -> (Vec<ProImageItemRow>, Vec<(usize, String)>) {
    push_image_list_rows_with_predecoded(list, selected, &[])
}

fn predecode_thumbs_batch(list: &[Value], limit: usize) -> Vec<Option<(u32, u32, Vec<u8>)>> {
    list.iter()
        .take(limit)
        .map(|item| {
            let abs = item
                .get("abs_path")
                .or_else(|| item.get("path"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if abs.is_empty() {
                None
            } else {
                crate::app_state::decode_thumbnail_rgba(std::path::Path::new(abs))
            }
        })
        .collect()
}

fn push_image_list_rows_with_predecoded(
    list: &[Value],
    selected: &[bool],
    predecoded: &[Option<(u32, u32, Vec<u8>)>],
) -> (Vec<ProImageItemRow>, Vec<(usize, String)>) {
    let mut rows = Vec::with_capacity(list.len());
    let mut paths = Vec::new();
    for (idx, item) in list.iter().enumerate() {
        let fname = item.get("name").or_else(|| item.get("file")).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let rel = item.get("rel_path").or_else(|| item.get("path")).and_then(|v| v.as_str()).unwrap_or(&fname).to_string();
        let abs = item.get("abs_path").or_else(|| item.get("path")).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let w = item.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
        let h = item.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
        let sz = item.get("size_formatted").and_then(|v| v.as_str()).map(|s| s.to_string()).unwrap_or_else(|| {
            format_bytes_human(item.get("size").and_then(|v| v.as_u64()).unwrap_or(0))
        });
        let badge = item.get("status_badge").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let ext = item
            .get("ext")
            .and_then(|v| v.as_str())
            .map(|s| s.to_uppercase())
            .unwrap_or_else(|| fname.rsplit('.').next().unwrap_or("").to_uppercase());
        let has_backup = item.get("hasBackup").and_then(|v| v.as_bool()).unwrap_or(false);
        let (thumb_img, has_thumb) = if let Some(Some((tw, th, rgba))) = predecoded.get(idx) {
            let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(rgba, *tw, *th);
            (Image::from_rgba8(buf), true)
        } else {
            if !abs.is_empty() {
                paths.push((idx, abs));
            }
            (Image::default(), false)
        };
        rows.push(ProImageItemRow {
            file_name: SharedString::from(fname),
            rel_path: SharedString::from(rel),
            ext_str: SharedString::from(ext),
            dimensions: SharedString::from(if w > 0 && h > 0 { format!("{}×{}", w, h) } else { "—".to_string() }),
            size_str: SharedString::from(sz),
            status_badge: SharedString::from(badge),
            has_backup,
            is_selected: *selected.get(idx).unwrap_or(&false),
            thumb_img,
            has_thumb,
        });
    }
    (rows, paths)
}

fn push_hosts_modal(win: &MainWindow, hd: &pro_tools::HostsData) {
    let rows: Vec<HostEntryRow> = hd
        .entries
        .iter()
        .map(|e| HostEntryRow {
            line_index: e.line_index as i32,
            ip: SharedString::from(e.ip.clone()),
            domain: SharedString::from(e.domain.clone()),
            comment: SharedString::from(e.comment.clone()),
            is_enabled: e.enabled,
        })
        .collect();
    win.set_modal_host_entries(ModelRc::new(VecModel::from(rows)));
    win.set_modal_host_raw_content(SharedString::from(hd.raw_content.clone()));
}

fn load_seed_types_internal(weak: Weak<MainWindow>, state: SharedState, main_key: String, force: bool) {
    let (proj, cat) = {
        let g = state.lock().unwrap();
        (g.pro_active_project.clone(), g.pro_active_category.clone())
    };
    if proj.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let cache_key = format!("{}::{}::{}", proj, cat, main_key);
        let cached = if force {
            None
        } else {
            state.lock().unwrap().pro_seed_types_cache.get(&cache_key).cloned()
        };

        let sub_val = if let Some(c) = cached {
            c
        } else {
            let res = call_endpoint(
                "seed_images.php",
                HashMap::from([
                    ("action".to_string(), "load_types".to_string()),
                    ("project_name".to_string(), proj.clone()),
                    ("category".to_string(), cat.clone()),
                    ("main_key".to_string(), main_key.clone()),
                ]),
                None,
            );
            let data = res
                .get("sub_types")
                .or_else(|| res.get("types"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            state.lock().unwrap().pro_seed_types_cache.insert(cache_key, data.clone());
            data
        };

        let sel_map = {
            let mut g = state.lock().unwrap();
            g.pro_seed_subtypes = sub_val.clone();
            g.pro_seed_selected.clone()
        };

        let obj = sub_val.as_object().cloned().unwrap_or_default();
        let mut first_key = String::new();
        let rows: Vec<ProSeedSubTypeRow> = obj
            .iter()
            .map(|(k, st)| {
                if first_key.is_empty() {
                    first_key = k.clone();
                }
                let title = st.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or(k).to_string();
                let w = st.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
                let h = st.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
                let ratio_str = if w > 0 && h > 0 { format!("{}×{}", w, h) } else { "—".to_string() };

                let count_str = if let Some(rc) = st.get("record_count").and_then(|v| v.as_u64()) {
                    rc.to_string()
                } else if let Some(n) = st.get("number").and_then(|v| v.as_u64()) {
                    n.to_string()
                } else if st.get("number").and_then(|v| v.as_bool()) == Some(true) {
                    "∞".to_string()
                } else {
                    "0".to_string()
                };

                ProSeedSubTypeRow {
                    sub_key: SharedString::from(k),
                    sub_title: SharedString::from(title),
                    ratio_str: SharedString::from(ratio_str),
                    count_str: SharedString::from(count_str),
                    kind_str: SharedString::from(st.get("kind").and_then(|v| v.as_str()).unwrap_or("album")),
                    table_name: SharedString::from(st.get("table").and_then(|v| v.as_str()).unwrap_or("")),
                    selected_count: sel_map.get(k).map(|v| v.len() as i32).unwrap_or(0),
                }
            })
            .collect();

        let _ = weak.upgrade_in_event_loop(move |win| {
            win.set_pro_seed_main_key(SharedString::from(main_key));
            win.set_pro_seed_subtypes(ModelRc::new(VecModel::from(rows)));
            let cur_sub = win.get_pro_seed_active_subtype().to_string();
            if cur_sub.is_empty() || !obj.contains_key(&cur_sub) {
                win.set_pro_seed_active_subtype(SharedString::from(first_key));
            }
        });
    });
}

fn load_seed_folder_internal(weak: Weak<MainWindow>, state: SharedState, folder: String) {
    let (proj, cat) = {
        let g = state.lock().unwrap();
        (g.pro_active_project.clone(), g.pro_active_category.clone())
    };
    if proj.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let res = call_endpoint(
            "seed_images.php",
            HashMap::from([
                ("action".to_string(), "scan_folder".to_string()),
                ("project_name".to_string(), proj.clone()),
                ("category".to_string(), cat.clone()),
                ("folder".to_string(), folder.clone()),
            ]),
            None,
        );
        let mut imgs = res.get("images").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if folder == "project_images" {
            if let Some(p_info) = rbw_pro_backend::find_project(&proj, Some(&cat)) {
                let p_root = std::path::Path::new(&p_info.path);
                let pub_dir = p_root.join("public/assets/images/images");
                let base = if pub_dir.is_dir() { pub_dir } else { p_root.join("assets/images/images") };
                for item in &mut imgs {
                    if let Some(obj) = item.as_object_mut() {
                        let has_any = !obj.get("abs_path").and_then(|v| v.as_str()).unwrap_or("").is_empty()
                            || !obj.get("path").and_then(|v| v.as_str()).unwrap_or("").is_empty();
                        if !has_any {
                            let fname = obj.get("name").or_else(|| obj.get("file")).and_then(|v| v.as_str()).unwrap_or("");
                            if !fname.is_empty() {
                                obj.insert("abs_path".to_string(), Value::String(base.join(fname).to_string_lossy().to_string()));
                            }
                        }
                    }
                }
            }
        }
        {
            state.lock().unwrap().pro_seed_images = imgs.clone();
        }
        let predecoded = predecode_thumbs_batch(&imgs, 80);
        let w_ui = weak.clone();
        let st_ui = Arc::clone(&state);
        let _ = weak.upgrade_in_event_loop(move |win| {
            let active_sub = win.get_pro_seed_active_subtype().to_string();
            let chosen = st_ui.lock().unwrap().pro_seed_selected.get(&active_sub).cloned().unwrap_or_default();
            let sel: Vec<bool> = imgs
                .iter()
                .map(|i| {
                    let fname = i.get("name").or_else(|| i.get("file")).and_then(|v| v.as_str()).unwrap_or("");
                    chosen.iter().any(|c| c == fname)
                })
                .collect();
            let (rows, paths) = push_image_list_rows_with_predecoded(&imgs, &sel, &predecoded);
            win.set_pro_seed_images(ModelRc::new(VecModel::from(rows)));
            if !paths.is_empty() {
                spawn_async_thumbs(w_ui, paths, "seed", Arc::new(AtomicBool::new(false)));
            }
        });
    });
}

pub fn wire_pro_callbacks(win: &MainWindow, state: SharedState) {
    let weak = win.as_weak();

    // Accent switcher
    {
        let w = weak.clone();
        win.on_pro_select_accent(move |a| {
            if let Some(win) = w.upgrade() {
                Theme::get(&win).set_accent_name(a);
            }
        });
    }

    // Dashboard actions
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_refresh_dashboard(move || init_pro_dashboard(&w, &st));
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_open_php_picker(move |name, cat, cur_ver| {
            let n = name.to_string();
            let c = cat.to_string();
            let cv = cur_ver.to_string();
            let w_bg = w.clone();
            if let Some(win) = w.upgrade() {
                win.set_modal_php_select_proj(SharedString::from(n.clone()));
                win.set_modal_php_select_cat(SharedString::from(c.clone()));
                win.set_modal_php_select_current(SharedString::from(cv));
                win.set_modal_php_select_options(vec_str_model(vec!["Đang tải...".to_string()]));
                win.set_active_modal(SharedString::from("pro-php-select"));
            }
            let _ = st;
            std::thread::spawn(move || {
                let php_res = call_api("getAvailablePhpVersions", HashMap::from([("name".to_string(), n), ("category".to_string(), c)]), None);
                let mut vers: Vec<String> = php_res
                    .get("data")
                    .and_then(|d| d.get("versions"))
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                if vers.is_empty() {
                    vers = vec!["php-8.5".into(), "php-8.4".into(), "php-8.3".into(), "php-8.2".into(), "php-8.1".into(), "php-7.4".into()];
                }
                let cur_php = php_res.get("data").and_then(|d| d.get("current")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    if !cur_php.is_empty() {
                        win.set_modal_php_select_current(SharedString::from(cur_php));
                    }
                    win.set_modal_php_select_options(vec_str_model(vers));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_php_select_apply(move |ver| {
            let v = ver.to_string();
            let Some(win) = w.upgrade() else { return; };
            let proj = win.get_modal_php_select_proj().to_string();
            let cat = win.get_modal_php_select_cat().to_string();
            win.set_active_modal(SharedString::from(""));
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            show_toast(&w_bg, &format!("Đang đổi PHP cho {} sang {}...", proj, v), "info");
            std::thread::spawn(move || {
                let res = call_api("changePhpVersion", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat.clone()), ("version".to_string(), v)]), None);
                let ok = res.get("status").and_then(|x| x.as_str()) == Some("success");
                let msg = res.get("message").and_then(|x| x.as_str()).unwrap_or("Đã đổi phiên bản PHP!");
                show_toast(&w_bg, msg, if ok { "success" } else { "error" });
                load_category_projects(w_bg, st_bg, cat);
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_open_add_category(move || {
            if let Some(win) = w.upgrade() {
                let def = chrono::Local::now().format("%Y_%m").to_string();
                win.set_modal_add_cat_name(SharedString::from(def));
                win.set_active_modal(SharedString::from("pro-add-category"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_add_category_create(move || {
            let Some(win) = w.upgrade() else { return; };
            let cat_name = win.get_modal_add_cat_name().trim().to_string();
            if cat_name.is_empty() || cat_name.contains("..") || cat_name.contains('/') || cat_name.contains('\\') {
                show_toast(&w, "Tên danh mục không hợp lệ (ví dụ: 2026_12)", "warn");
                return;
            }
            win.set_active_modal(SharedString::from(""));
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let res = rbw_pro_backend::handle_create_month_category(&cat_name);
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let created = res.get("folder").and_then(|v| v.as_str()).unwrap_or(&cat_name).to_string();
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã tạo danh mục mới");
                if ok {
                    st_bg.lock().unwrap().pro_active_category = created;
                    show_toast(&w_bg, msg, "success");
                    init_pro_dashboard(&w_bg, &st_bg);
                } else {
                    show_toast(&w_bg, msg, "error");
                }
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_select_category(move |cat| load_category_projects(w.clone(), Arc::clone(&st), cat.to_string()));
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_search_projects(move |q| {
            if let Some(win) = w.upgrade() {
                let projs = st.lock().unwrap().pro_projects.clone();
                push_projects_to_ui(&win, &projs, q.as_str());
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_sort_projects(move |mode| {
            if let Some(win) = w.upgrade() {
                let mut projs = st.lock().unwrap().pro_projects.clone();
                sort_pro_projects(&mut projs, mode.as_str());
                st.lock().unwrap().pro_projects = projs.clone();
                let q = win.get_pro_search_query().to_string();
                push_projects_to_ui(&win, &projs, q.as_str());
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_create_month(move |mf| {
            let m = mf.trim().to_string();
            if m.is_empty() { return; }
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let res = call_api("createMonthCategory", HashMap::from([("monthFolder".to_string(), m)]), None);
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã tạo thư mục tháng");
                show_toast(&w_bg, msg, "info");
                init_pro_dashboard(&w_bg, &st_bg);
            });
        });
    }

    // Hosts modal
    {
        let w = weak.clone();
        win.on_pro_open_hosts(move || {
            let hd = pro_tools::load_hosts_data();
            if let Some(win) = w.upgrade() {
                push_hosts_modal(&win, &hd);
                win.set_active_modal(SharedString::from("pro-hosts"));
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_hosts_add(move || {
            if let Some(win) = w.upgrade() {
                let ip = win.get_modal_host_add_ip().to_string();
                let dom = win.get_modal_host_add_domain().to_string();
                let cmt = win.get_modal_host_add_comment().to_string();
                match pro_tools::add_host_line(&ip, &dom, &cmt) {
                    Ok(hd) => {
                        push_hosts_modal(&win, &hd);
                        win.set_modal_host_add_domain(SharedString::from(""));
                        show_toast(&w, "Đã thêm dòng Hosts!", "success");
                    }
                    Err(e) => show_toast(&w, &e, "error"),
                }
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_hosts_toggle(move |idx| {
            if let Some(win) = w.upgrade() {
                match pro_tools::toggle_host_line(idx as usize) {
                    Ok(hd) => push_hosts_modal(&win, &hd),
                    Err(e) => show_toast(&w, &e, "error"),
                }
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_hosts_delete(move |idx| {
            if let Some(win) = w.upgrade() {
                match pro_tools::delete_host_line(idx as usize) {
                    Ok(hd) => push_hosts_modal(&win, &hd),
                    Err(e) => show_toast(&w, &e, "error"),
                }
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_hosts_save_raw(move || {
            if let Some(win) = w.upgrade() {
                let raw = win.get_modal_host_raw_content().to_string();
                match pro_tools::write_hosts_content(&raw) {
                    Ok(hd) => {
                        push_hosts_modal(&win, &hd);
                        show_toast(&w, "Đã lưu file hosts!", "success");
                    }
                    Err(e) => show_toast(&w, &e, "error"),
                }
            }
        });
    }

    // Cache modal
    {
        let w = weak.clone();
        win.on_pro_open_cache(move || {
            if let Some(win) = w.upgrade() {
                win.set_active_modal(SharedString::from("pro-cache"));
            }
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let items = pro_tools::scan_projects_cache();
                let rows: Vec<CacheItemRow> = items
                    .into_iter()
                    .map(|c| CacheItemRow {
                        site_name: SharedString::from(c.site_name),
                        cache_size_str: SharedString::from(format!("{:.1} KB", c.total_kb)),
                        files_count: (c.compiled_files + c.log_files) as i32,
                    })
                    .collect();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_modal_cache_items(ModelRc::new(VecModel::from(rows)));
                });
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_cache_scan(move || {
            if let Some(win) = w.upgrade() { win.invoke_pro_open_cache(); }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_cache_clean(move |site_name| {
            let s = site_name.to_string();
            let w_bg = w.clone();
            std::thread::spawn(move || {
                match pro_tools::clean_project_cache(&s) {
                    Ok(msg) => {
                        show_toast(&w_bg, &msg, "success");
                        let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_open_cache());
                    }
                    Err(e) => show_toast(&w_bg, &e, "error"),
                }
            });
        });
    }

    // Check Demo / Prod status & Create new project & Batch screenshots
    {
        let w = weak.clone();
        win.on_pro_check_deploy_status(move || {
            let cat = w.upgrade().map(|win| win.get_pro_active_category().to_string()).unwrap_or_else(|| "all".to_string());
            let w_bg = w.clone();
            show_toast(&w_bg, "Đang kiểm tra trạng thái Demo / Production...", "info");
            std::thread::spawn(move || {
                let res = call_api("checkCategoryDeployStatus", HashMap::from([("category".to_string(), cat)]), None);
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let err_msg = if ok {
                    String::new()
                } else {
                    res.get("message").and_then(|v| v.as_str()).unwrap_or("Kiểm tra thất bại").to_string()
                };
                let counts = res.get("counts").cloned().unwrap_or(Value::Null);
                let cnt_prod = counts.get("production").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let cnt_demo = counts.get("demo").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let cnt_local = counts.get("local").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let total = res.get("total").and_then(|v| v.as_i64()).unwrap_or(0) as i32;

                let raw_rows: Vec<(String, String, String, String)> = res
                    .get("results")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|r| {
                                (
                                    r.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    r.get("status").and_then(|v| v.as_str()).unwrap_or("local").to_string(),
                                    r.get("server_name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    r.get("matched_folder").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    let rows: Vec<ProStatusCheckRow> = raw_rows
                        .into_iter()
                        .map(|(name, status, server_name, matched_folder)| ProStatusCheckRow {
                            name: SharedString::from(name),
                            status: SharedString::from(status),
                            server_name: SharedString::from(server_name),
                            matched_folder: SharedString::from(matched_folder),
                        })
                        .collect();
                    win.set_modal_check_status_total(total);
                    win.set_modal_check_status_prod(cnt_prod);
                    win.set_modal_check_status_demo(cnt_demo);
                    win.set_modal_check_status_local(cnt_local);
                    win.set_modal_check_status_error(SharedString::from(err_msg));
                    win.set_modal_check_status_rows(ModelRc::new(VecModel::from(rows)));
                    win.set_active_modal(SharedString::from("pro-check-status"));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_create_new_project(move || {
            if let Some(win) = w.upgrade() {
                let name = win.get_modal_new_proj_name().trim().to_string();
                let mut cat = win.get_modal_new_proj_cat().trim().to_string();
                if cat.is_empty() || cat == "all" {
                    let active_cat = win.get_pro_active_category().trim().to_string();
                    cat = if !active_cat.is_empty() && active_cat != "all" {
                        active_cat
                    } else {
                        chrono::Local::now().format("%Y_%m").to_string()
                    };
                }
                let db = win.get_modal_new_proj_db().trim().to_string();
                let open_vs = win.get_modal_new_proj_vscode();
                if name.is_empty() {
                    show_toast(&w, "Nhập tên dự án mới!", "warn");
                    return;
                }
                {
                    let mut g = st.lock().unwrap();
                    g.pro_active_project = name.clone();
                    g.pro_active_category = cat.clone();
                }
                win.set_active_modal(SharedString::from(""));

                let mut extra = Map::new();
                extra.insert("projectName".to_string(), json!(name.clone()));
                extra.insert("category".to_string(), json!(cat.clone()));
                extra.insert("open_vscode".to_string(), json!(open_vs));
                if !db.is_empty() {
                    extra.insert("db_name".to_string(), json!(db));
                }

                run_step_job_flow(
                    w.clone(),
                    Arc::clone(&st),
                    name.clone(),
                    cat.clone(),
                    "deployNewProject".to_string(),
                    format!("Triển khai dự án mới — {}", name),
                    format!("Đang khởi tạo dự án {} trong {}...", name, cat),
                    vec![
                        (1, "1. Kiểm tra & sao chép mã nguồn mẫu".to_string(), "Copy source & khởi tạo thư mục dự án".to_string()),
                        (2, "2. Tạo Database & nạp dữ liệu mẫu".to_string(), "Khởi tạo MySQL DB và import SQL".to_string()),
                        (3, "3. Cấu hình .env & thông số Local".to_string(), "Cập nhật DB_DATABASE, APP_URL & cấu hình".to_string()),
                        (4, "4. Hoàn tất triển khai".to_string(), "Làm mới danh sách dự án".to_string()),
                    ],
                    extra,
                );
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_batch_screenshots(move || {
            let cat = w.upgrade().map(|win| win.get_pro_active_category().to_string()).unwrap_or_else(|| "all".to_string());
            let w_bg = w.clone();
            let cat_bg = cat.clone();
            if let Some(win) = w.upgrade() {
                win.set_modal_step_title(SharedString::from("Tiến trình chụp ảnh hàng loạt"));
                win.set_modal_step_status_text(SharedString::from("Đang nạp danh sách dự án..."));
                win.set_modal_step_is_done(false);
                win.set_modal_step_url(SharedString::from(""));
                win.set_modal_step_progress(0.0);
                win.set_modal_step_log_text(SharedString::from(""));
                win.set_modal_step_items(ModelRc::new(VecModel::from(Vec::<ProStepItemRow>::new())));
                win.set_active_modal(SharedString::from("pro-step-modal"));
            }
            std::thread::spawn(move || {
                let projs = rbw_pro_backend::scan_projects(&cat_bg);
                let total = projs.len();
                if total == 0 {
                    let _ = w_bg.upgrade_in_event_loop(|win| {
                        win.set_modal_step_status_text(SharedString::from("Không có dự án nào trong danh mục này."));
                        win.set_modal_step_progress(1.0);
                    });
                    return;
                }
                let mut rows: Vec<ProStepItemRow> = projs
                    .iter()
                    .enumerate()
                    .map(|(idx, p)| ProStepItemRow {
                        step_num: (idx + 1) as i32,
                        step_title: SharedString::from(p.name.clone()),
                        step_sub: SharedString::from("Đang chờ..."),
                        step_state: SharedString::from("pending"),
                    })
                    .collect();
                let mut log_lines: Vec<String> = Vec::new();
                let mut ok_count = 0usize;

                for (idx, p) in projs.iter().enumerate() {
                    rows[idx].step_state = SharedString::from("running");
                    rows[idx].step_sub = SharedString::from("Đang chụp ảnh...");
                    let rows_snap = rows.clone();
                    let status_msg = format!("Đang chụp {}/{}: {}...", idx + 1, total, p.name);
                    let prog = idx as f32 / total as f32;
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        win.set_modal_step_items(ModelRc::new(VecModel::from(rows_snap)));
                        win.set_modal_step_status_text(SharedString::from(status_msg));
                        win.set_modal_step_progress(prog);
                    });

                    let res = rbw_pro_backend::handle_capture_screenshot(&p.name, &cat_bg);
                    let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or(if ok { "Thành công" } else { "Lỗi chụp ảnh" }).to_string();
                    if ok {
                        ok_count += 1;
                        rows[idx].step_state = SharedString::from("done");
                        rows[idx].step_sub = SharedString::from("Chụp thành công");
                        log_lines.push(format!("[OK] {} — {}", p.name, msg));
                    } else {
                        rows[idx].step_state = SharedString::from("error");
                        rows[idx].step_sub = SharedString::from(msg.clone());
                        log_lines.push(format!("[ERR] {} — {}", p.name, msg));
                    }
                    let rows_after = rows.clone();
                    let log_str = log_lines.join("\n");
                    let prog_after = (idx + 1) as f32 / total as f32;
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        win.set_modal_step_items(ModelRc::new(VecModel::from(rows_after)));
                        win.set_modal_step_log_text(SharedString::from(log_str));
                        win.set_modal_step_progress(prog_after);
                    });
                }

                let final_msg = format!("Hoàn tất: đã chụp thành công {}/{} dự án!", ok_count, total);
                show_toast(&w_bg, &final_msg, if ok_count > 0 { "success" } else { "warn" });
                let cat_refresh = cat_bg.clone();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_modal_step_status_text(SharedString::from(final_msg));
                    win.set_modal_step_progress(1.0);
                    win.set_modal_step_is_done(true);
                    win.invoke_pro_select_category(SharedString::from(cat_refresh));
                });
            });
        });
    }

    // Row quick actions
    {
        let w = weak.clone();
        win.on_pro_auto_login(move |name, cat, env| {
            let n = name.to_string();
            let c = cat.to_string();
            let e = env.to_string();
            let env_label = match e.as_str() {
                "demo" => "Demo",
                "prod" | "production" => "Production",
                _ => "Local",
            };
            let w_bg = w.clone();
            show_toast(&w_bg, &format!("Đang chuẩn bị phiên đăng nhập Admin ({}) cho \"{}\"...", env_label, n), "info");
            std::thread::spawn(move || {
                let res = call_api(
                    "autoLoginAdmin",
                    HashMap::from([("name".to_string(), n), ("category".to_string(), c), ("env".to_string(), e)]),
                    None,
                );
                let url_opt = res
                    .get("login_url")
                    .or_else(|| res.get("url"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty());
                if res.get("status").and_then(|v| v.as_str()) == Some("success") {
                    if let Some(url) = url_opt {
                        let _ = sites::open_url_in_browser(url);
                        show_toast(&w_bg, &format!("Đã mở phiên đăng nhập Admin {} thành công!", env_label), "success");
                        return;
                    }
                }
                show_toast(
                    &w_bg,
                    res.get("message").and_then(|v| v.as_str()).unwrap_or("Không tạo được link Auto-Login"),
                    "error",
                );
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_capture_screenshot(move |name, cat| {
            let n = name.to_string();
            let c = cat.to_string();
            let w_bg = w.clone();
            if let Some(win) = w.upgrade() {
                win.set_modal_step_title(SharedString::from(format!("Chụp ảnh xem trước — {}", n)));
                win.set_modal_step_status_text(SharedString::from("Đang kiểm tra kết nối Website..."));
                win.set_modal_step_is_done(false);
                win.set_modal_step_url(SharedString::from(""));
                win.set_modal_step_progress(0.2);
                win.set_modal_step_log_text(SharedString::from(format!("Bắt đầu chụp ảnh cho dự án {}...", n)));
                let init_steps = vec![
                    ProStepItemRow {
                        step_num: 1,
                        step_title: SharedString::from("1. Kiểm tra kết nối Website & HTTP Status"),
                        step_sub: SharedString::from("Đang kiểm tra..."),
                        step_state: SharedString::from("running"),
                    },
                    ProStepItemRow {
                        step_num: 2,
                        step_title: SharedString::from("2. Khởi động Headless Browser & chụp ảnh"),
                        step_sub: SharedString::from("Đang chờ..."),
                        step_state: SharedString::from("pending"),
                    },
                    ProStepItemRow {
                        step_num: 3,
                        step_title: SharedString::from("3. Lưu ảnh WebP & cập nhật giao diện"),
                        step_sub: SharedString::from("Đang chờ..."),
                        step_state: SharedString::from("pending"),
                    },
                ];
                win.set_modal_step_items(ModelRc::new(VecModel::from(init_steps)));
                win.set_active_modal(SharedString::from("pro-step-modal"));
            }
            std::thread::spawn(move || {
                let mid_steps = vec![
                    ProStepItemRow {
                        step_num: 1,
                        step_title: SharedString::from("1. Kiểm tra kết nối Website & HTTP Status"),
                        step_sub: SharedString::from("Đang xử lý..."),
                        step_state: SharedString::from("done"),
                    },
                    ProStepItemRow {
                        step_num: 2,
                        step_title: SharedString::from("2. Khởi động Headless Browser & chụp ảnh"),
                        step_sub: SharedString::from("Đang render trang web..."),
                        step_state: SharedString::from("running"),
                    },
                    ProStepItemRow {
                        step_num: 3,
                        step_title: SharedString::from("3. Lưu ảnh WebP & cập nhật giao diện"),
                        step_sub: SharedString::from("Đang chờ..."),
                        step_state: SharedString::from("pending"),
                    },
                ];
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_modal_step_items(ModelRc::new(VecModel::from(mid_steps)));
                    win.set_modal_step_status_text(SharedString::from("Đang mở Headless Browser chụp ảnh..."));
                    win.set_modal_step_progress(0.55);
                });

                let res = rbw_pro_backend::handle_capture_screenshot(&n, &c);
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã chụp screenshot").to_string();
                let target_url = res.get("targetUrl").and_then(|v| v.as_str()).unwrap_or("").to_string();

                let final_steps = if ok {
                    vec![
                        ProStepItemRow {
                            step_num: 1,
                            step_title: SharedString::from("1. Kiểm tra kết nối Website & HTTP Status"),
                            step_sub: SharedString::from(target_url.clone()),
                            step_state: SharedString::from("done"),
                        },
                        ProStepItemRow {
                            step_num: 2,
                            step_title: SharedString::from("2. Khởi động Headless Browser & chụp ảnh"),
                            step_sub: SharedString::from("Đã chụp màn hình 1280×800"),
                            step_state: SharedString::from("done"),
                        },
                        ProStepItemRow {
                            step_num: 3,
                            step_title: SharedString::from("3. Lưu ảnh WebP & cập nhật giao diện"),
                            step_sub: SharedString::from("Hoàn tất"),
                            step_state: SharedString::from("done"),
                        },
                    ]
                } else {
                    vec![
                        ProStepItemRow {
                            step_num: 1,
                            step_title: SharedString::from("1. Kiểm tra kết nối Website & HTTP Status"),
                            step_sub: SharedString::from(target_url.clone()),
                            step_state: SharedString::from("error"),
                        },
                        ProStepItemRow {
                            step_num: 2,
                            step_title: SharedString::from("2. Khởi động Headless Browser & chụp ảnh"),
                            step_sub: SharedString::from(msg.clone()),
                            step_state: SharedString::from("error"),
                        },
                        ProStepItemRow {
                            step_num: 3,
                            step_title: SharedString::from("3. Lưu ảnh WebP & cập nhật giao diện"),
                            step_sub: SharedString::from("Đã hủy"),
                            step_state: SharedString::from("error"),
                        },
                    ]
                };

                show_toast(&w_bg, &msg, if ok { "success" } else { "error" });
                let log_line = if target_url.is_empty() { msg.clone() } else { format!("URL: {}\n{}", target_url, msg) };
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_modal_step_items(ModelRc::new(VecModel::from(final_steps)));
                    win.set_modal_step_status_text(SharedString::from(msg));
                    win.set_modal_step_log_text(SharedString::from(log_line));
                    win.set_modal_step_progress(1.0);
                    win.set_modal_step_is_done(true);
                    if ok && !target_url.is_empty() {
                        win.set_modal_step_url(SharedString::from(target_url));
                    }
                    if ok {
                        let active_cat = win.get_pro_active_category().to_string();
                        win.invoke_pro_select_category(SharedString::from(if active_cat.is_empty() { c } else { active_cat }));
                    }
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_toggle_lock_demo(move |name, cat| {
            let n = name.to_string();
            let c = cat.to_string();
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let res = call_api("toggleLock", HashMap::from([("name".to_string(), n.clone()), ("category".to_string(), c.clone())]), None);
                let locked = res.get("locked").and_then(|v| v.as_bool()).unwrap_or(false);
                {
                    let mut g = st_bg.lock().unwrap();
                    if g.pro_active_project == n && g.pro_active_category == c {
                        if let Some(obj) = g.pro_active_config.as_object_mut() {
                            obj.insert("lock_demo".to_string(), Value::Bool(locked));
                        } else {
                            g.pro_active_config = json!({ "lock_demo": locked });
                        }
                    }
                }
                let n_ui = n.clone();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    if win.get_pro_in_detail() && win.get_pro_detail_name().as_str() == n_ui {
                        win.set_pro_detail_lock_demo(locked);
                    }
                });
                show_toast(&w_bg, if locked { "Đã khóa Demo!" } else { "Đã mở khóa Demo!" }, "success");
                init_pro_dashboard(&w_bg, &st_bg);
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_toggle_lock_prod(move |name, cat| {
            let n = name.to_string();
            let c = cat.to_string();
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let res = call_api(
                    "toggleLock",
                    HashMap::from([
                        ("name".to_string(), n.clone()),
                        ("category".to_string(), c.clone()),
                        ("type".to_string(), "production".to_string()),
                    ]),
                    None,
                );
                let locked = res.get("locked").and_then(|v| v.as_bool()).unwrap_or(false);
                {
                    let mut g = st_bg.lock().unwrap();
                    if g.pro_active_project == n && g.pro_active_category == c {
                        if let Some(obj) = g.pro_active_config.as_object_mut() {
                            obj.insert("lock_production".to_string(), Value::Bool(locked));
                        } else {
                            g.pro_active_config = json!({ "lock_production": locked });
                        }
                    }
                }
                let n_ui = n.clone();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    if win.get_pro_in_detail() && win.get_pro_detail_name().as_str() == n_ui {
                        win.set_pro_detail_lock_prod(locked);
                    }
                });
                show_toast(&w_bg, if locked { "Đã khóa Production!" } else { "Đã mở khóa Production!" }, "success");
                init_pro_dashboard(&w_bg, &st_bg);
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_open_prod_php_modal(move || {
            if let Some(win) = w.upgrade() {
                win.set_modal_prod_php_slot(1);
                win.set_active_modal(SharedString::from("pro-prod-php"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_save_prod_php(move |slot| {
            let (proj, cat) = {
                let g = st.lock().unwrap();
                (g.pro_active_project.clone(), g.pro_active_category.clone())
            };
            if proj.is_empty() { return; }
            if let Some(win) = w.upgrade() {
                win.set_active_modal(SharedString::from(""));
            }
            let w_bg = w.clone();
            std::thread::spawn(move || {
                show_toast(&w_bg, "Đang gửi yêu cầu đổi PHP tới DirectAdmin...", "info");
                let res = call_api(
                    "changePhpVersion",
                    HashMap::from([
                        ("name".to_string(), proj),
                        ("category".to_string(), cat),
                        ("php_version_index".to_string(), slot.to_string()),
                    ]),
                    None,
                );
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Không thể đổi phiên bản PHP Production");
                show_toast(&w_bg, msg, if ok { "success" } else { "error" });
            });
        });
    }

    // Open Project Detail
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_open_detail(move |name, cat| {
            let n = name.to_string();
            let c = cat.to_string();
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let cfg_res = call_api("getConfig", HashMap::from([("name".to_string(), n.clone()), ("category".to_string(), c.clone())]), None);
                let php_res = call_api("getAvailablePhpVersions", HashMap::from([("name".to_string(), n.clone()), ("category".to_string(), c.clone())]), None);
                let cfg = cfg_res.get("data").cloned().unwrap_or_else(|| json!({}));

                let matched_proj = {
                    let mut g = st_bg.lock().unwrap();
                    g.pro_active_project = n.clone();
                    g.pro_active_category = c.clone();
                    g.pro_active_config = cfg.clone();
                    g.pro_seed_types_cache.clear();
                    g.pro_seed_selected.clear();
                    g.pro_projects.iter().find(|p| p.get("name").and_then(|v| v.as_str()) == Some(&n)).cloned()
                };

                let vers: Vec<String> = php_res
                    .get("data")
                    .and_then(|d| d.get("versions"))
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                    .unwrap_or_default();
                let cur_php = php_res.get("data").and_then(|d| d.get("current")).and_then(|v| v.as_str()).unwrap_or("").to_string();

                let servers_snapshot = { st_bg.lock().unwrap().demo_servers.clone() };
                let mut demo_url = matched_proj
                    .as_ref()
                    .and_then(|p| p.get("demo_url"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if demo_url.is_empty() {
                    demo_url = cfg
                        .get("deployed")
                        .and_then(|d| d.get("demo"))
                        .and_then(|dm| dm.get("url"))
                        .and_then(|v| v.as_str())
                        .or_else(|| cfg.get("demo_url").and_then(|v| v.as_str()))
                        .unwrap_or("")
                        .trim()
                        .to_string();
                }
                let has_prod = cfg.get("deployed").and_then(|d| d.get("production")).and_then(|pr| pr.as_object()).map(|m| !m.is_empty()).unwrap_or(false)
                    || cfg.get("has_prod").and_then(|v| v.as_bool()).unwrap_or(false);
                let prod_configured = has_prod
                    || !cfg
                        .get("prod")
                        .and_then(|p| p.get("ftp_host"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .is_empty();
                let has_demo = !demo_url.is_empty()
                    || cfg.get("deployed").and_then(|d| d.get("demo")).and_then(|dm| dm.as_object()).map(|m| !m.is_empty()).unwrap_or(false)
                    || cfg.get("has_demo").and_then(|v| v.as_bool()).unwrap_or(false);
                if has_demo && demo_url.is_empty() {
                    let srv_id = cfg
                        .get("deployed")
                        .and_then(|d| d.get("demo"))
                        .and_then(|dm| dm.get("demo_server_id"))
                        .and_then(|v| v.as_str())
                        .or_else(|| cfg.get("demo_server_id").and_then(|v| v.as_str()))
                        .unwrap_or("");
                    let folder = cfg
                        .get("deployed")
                        .and_then(|d| d.get("demo"))
                        .and_then(|dm| dm.get("demo_path"))
                        .and_then(|v| v.as_str())
                        .or_else(|| cfg.get("matched_folder").and_then(|v| v.as_str()))
                        .unwrap_or("")
                        .trim_matches('/');
                    let srv_opt = servers_snapshot
                        .iter()
                        .find(|s| s.get("id").and_then(|v| v.as_str()) == Some(srv_id))
                        .or_else(|| servers_snapshot.first());
                    if let Some(s) = srv_opt {
                        let raw_dom = s
                            .get("web_domain")
                            .or_else(|| s.get("domain"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .trim_end_matches('/');
                        let clean_dom = raw_dom.trim_start_matches("https://").trim_start_matches("http://");
                        if !clean_dom.is_empty() {
                            let scheme = if raw_dom.starts_with("http://") { "http" } else { "https" };
                            let f = if folder.is_empty() {
                                if c.is_empty() || c == "all" { n.clone() } else { format!("{}/{}", c.trim_matches('/'), n) }
                            } else {
                                folder.to_string()
                            };
                            demo_url = format!("{}://{}/{}/", scheme, clean_dom, f.trim_matches('/'));
                        }
                    }
                }
                let lock_demo = cfg.get("lock_demo").and_then(|v| v.as_bool()).unwrap_or(false);
                let lock_prod = cfg.get("lock_production").and_then(|v| v.as_bool()).unwrap_or(false);
                let sz = matched_proj.as_ref().and_then(|p| p.get("size_formatted")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                let ni = matched_proj.as_ref().and_then(|p| p.get("nasani_info")).cloned();

                let php_tone = php_version_tone(&cur_php);
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_in_detail(true);
                    win.set_pro_active_sub_tab(SharedString::from("config"));
                    win.set_pro_detail_name(SharedString::from(n.clone()));
                    win.set_pro_detail_category(SharedString::from(c.clone()));
                    win.set_pro_available_phps(vec_str_model(vers));
                    win.set_pro_detail_php(SharedString::from(cur_php));
                    win.set_pro_detail_php_tone(SharedString::from(php_tone));
                    win.set_pro_detail_has_demo(has_demo);
                    win.set_pro_detail_has_prod(prod_configured);
                    win.set_pro_detail_lock_demo(lock_demo);
                    win.set_pro_detail_lock_prod(lock_prod);
                    win.set_pro_fm_env(SharedString::from(if prod_configured { "prod" } else { "demo" }));
                    win.set_pro_fm_current_path(SharedString::from("/"));
                    win.set_pro_fm_crumbs(vec_str_model(Vec::new()));
                    win.set_pro_fm_editor_path(SharedString::from(""));
                    win.set_pro_fm_editor_content(SharedString::from(""));
                    win.set_pro_fm_entries(ModelRc::new(VecModel::from(Vec::<ProHostFileRow>::new())));
                    win.set_pro_fm_selected_count(0);
                    win.set_pro_sync_env(SharedString::from(if prod_configured { "prod" } else { "demo" }));
                    win.set_pro_sync_scanned(false);
                    win.set_pro_sync_diff_entries(ModelRc::new(VecModel::from(Vec::<ProSyncItemRow>::new())));
                    win.set_pro_sync_selected_count(0);
                    win.set_pro_detail_demo_url(SharedString::from(demo_url));
                    win.set_pro_detail_local_url(SharedString::from(format!("http://localhost/{}/{}", c.trim_matches('/'), n)));
                    win.set_pro_detail_size(SharedString::from(sz));

                    if let Some(ninfo) = ni {
                        let gs = |k: &str| ninfo.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                        win.set_pro_detail_contract_code(SharedString::from(gs("contract_code")));
                        win.set_pro_detail_contract_name(SharedString::from(gs("contract_name")));
                        win.set_pro_detail_deadline(SharedString::from(gs("deadline")));
                        win.set_pro_detail_hours(SharedString::from(gs("lt_hours")));
                        win.set_pro_detail_design_url(SharedString::from(gs("design_url")));
                        let dl = ninfo.get("days_left").and_then(|v| v.as_i64()).map(|d| format!("({} ngày)", d)).unwrap_or_default();
                        win.set_pro_detail_days_left(SharedString::from(dl));
                    } else {
                        win.set_pro_detail_contract_code(SharedString::from(""));
                        win.set_pro_detail_contract_name(SharedString::from(""));
                        win.set_pro_detail_deadline(SharedString::from(""));
                        win.set_pro_detail_hours(SharedString::from(""));
                        win.set_pro_detail_design_url(SharedString::from(""));
                        win.set_pro_detail_days_left(SharedString::from(""));
                    }

                    let gs_cfg = |k: &str| cfg.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                    win.set_pro_cfg_domain(SharedString::from(gs_cfg("domain")));
                    win.set_pro_cfg_subfolder(SharedString::from(gs_cfg("subfolder")));
                    win.set_pro_cfg_db_name(SharedString::from(gs_cfg("demo_db_name")));
                    win.set_pro_cfg_db_user(SharedString::from(gs_cfg("demo_db_user")));
                    win.set_pro_cfg_db_pass(SharedString::from(gs_cfg("demo_db_pass")));
                    if let Some(prod) = cfg.get("prod") {
                        let gp = |k: &str| prod.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                        win.set_pro_cfg_prod_ftp_host(SharedString::from(gp("ftp_host")));
                        win.set_pro_cfg_prod_ftp_user(SharedString::from(gp("ftp_user")));
                        win.set_pro_cfg_prod_ftp_pass(SharedString::from(gp("ftp_pass")));
                        win.set_pro_cfg_prod_ftp_root(SharedString::from(gp("ftp_root")));
                        win.set_pro_cfg_prod_web_domain(SharedString::from(gp("web_domain")));
                        win.set_pro_cfg_prod_da_user(SharedString::from(gp("da_user")));
                        win.set_pro_cfg_prod_da_port(SharedString::from(gp("da_port")));
                    } else {
                        win.set_pro_cfg_prod_ftp_host(SharedString::from(""));
                        win.set_pro_cfg_prod_ftp_user(SharedString::from(""));
                        win.set_pro_cfg_prod_ftp_pass(SharedString::from(""));
                        win.set_pro_cfg_prod_ftp_root(SharedString::from(""));
                        win.set_pro_cfg_prod_web_domain(SharedString::from(""));
                        win.set_pro_cfg_prod_da_user(SharedString::from(""));
                        win.set_pro_cfg_prod_da_port(SharedString::from(""));
                    }
                    let hist_rows: Vec<ProHistoryItemRow> = cfg
                        .get("history")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .rev()
                                .take(20)
                                .map(|h| ProHistoryItemRow {
                                    action_str: SharedString::from(
                                        h.get("action").and_then(|v| v.as_str()).unwrap_or(""),
                                    ),
                                    message_str: SharedString::from(
                                        h.get("message").and_then(|v| v.as_str()).unwrap_or(""),
                                    ),
                                    time_str: SharedString::from(
                                        h.get("time").and_then(|v| v.as_str()).unwrap_or(""),
                                    ),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    win.set_pro_detail_history(ModelRc::new(VecModel::from(hist_rows)));
                });
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_back_dashboard(move || {
            if let Some(win) = w.upgrade() {
                win.set_pro_in_detail(false);
            }
        });
    }

    // Sub-tab switcher with auto-loading & Seed cache invalidation!
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_switch_sub_tab(move |tab| {
            let t = tab.to_string();
            if let Some(win) = w.upgrade() {
                win.set_pro_active_sub_tab(SharedString::from(t.clone()));
                match t.as_str() {
                    "schema" => win.invoke_pro_schema_init(),
                    "fonts" => win.invoke_pro_font_search(win.get_pro_font_search_query()),
                    "webp" => win.invoke_pro_webp_scan(),
                    "trim" => win.invoke_pro_trim_scan(),
                    "auto-media" => win.invoke_pro_am_scan(win.get_pro_am_main_key()),
                    "seed" => {
                        st.lock().unwrap().pro_seed_types_cache.clear();
                        load_seed_types_internal(w.clone(), Arc::clone(&st), win.get_pro_seed_main_key().to_string(), true);
                        load_seed_folder_internal(w.clone(), Arc::clone(&st), win.get_pro_seed_folder().to_string());
                    }
                    "filemanager" => {
                        win.invoke_pro_fm_list(win.get_pro_fm_current_path());
                        win.invoke_pro_fm_load_tree();
                    }
                    "sync" => win.invoke_pro_backup_load(),
                    _ => {}
                }
            }
        });
    }

    // Detail Header actions
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_change_php(move |ver| {
            let v = ver.to_string();
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("changePhpVersion", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("version".to_string(), v)]), None);
                show_toast(&w_bg, res.get("message").and_then(|x| x.as_str()).unwrap_or("Đã đổi PHP"), "success");
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_open_editor(move || {
            let Some(m) = w.upgrade() else { return; };
            let name = m.get_pro_detail_name().to_string();
            let cat = m.get_pro_detail_category().to_string();
            let proj_path = {
                let g = st.lock().unwrap();
                g.pro_projects.iter()
                    .find(|p| p.get("name").and_then(|v| v.as_str()) == Some(name.as_str()) && p.get("category").and_then(|v| v.as_str()) == Some(cat.as_str()))
                    .and_then(|p| p.get("path").and_then(|v| v.as_str()))
                    .map(|s| s.to_string())
            };
            if let Some(p) = proj_path {
                if let Err(e) = sites::open_in_vscode(&p) {
                    crate::app_state::show_toast(&w, &e, "error");
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_clear_project_cache(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("clearProjectCache", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), None);
                show_toast(&w_bg, res.get("message").and_then(|x| x.as_str()).unwrap_or("Đã xóa Cache!"), "success");
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_sync_nasani(move || {
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let _ = call_api("getNasaniData", HashMap::new(), None);
                show_toast(&w_bg, "Đã tải dữ liệu đồng bộ Nasani!", "success");
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_trigger_report(move || {
            if let Some(win) = w.upgrade() {
                let ui_demo_url = win.get_pro_detail_demo_url().trim().to_string();
                let ui_contract_code = win.get_pro_detail_contract_code().trim().to_string();
                let (proj_name, cat, cfg, servers, proj_val) = {
                    let g = st.lock().unwrap();
                    let pv = g.pro_projects.iter().find(|p| p.get("name").and_then(|v| v.as_str()) == Some(&g.pro_active_project)).cloned();
                    (g.pro_active_project.clone(), g.pro_active_category.clone(), g.pro_active_config.clone(), g.demo_servers.clone(), pv)
                };
                let contract_code = if !ui_contract_code.is_empty() {
                    ui_contract_code
                } else {
                    extract_contract_code_for_project(&proj_name, proj_val.as_ref())
                };
                let demo_url = if !ui_demo_url.is_empty() {
                    ui_demo_url
                } else {
                    resolve_demo_url_for_report(&proj_name, &cat, proj_val.as_ref(), Some(&cfg), &servers)
                };
                let admin_pass = open_nasani_report_in_browser(&contract_code, &demo_url);
                show_toast(
                    &w,
                    &format!("Đã mở báo cáo #{} (Admin: admin / {})!", contract_code, admin_pass),
                    "success",
                );
            }
        });
    }

    // Sub-tab 1: Config & Deploy
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_save_config(move || {
            if let Some(win) = w.upgrade() {
                let (proj, cat, mut cfg) = {
                    let g = st.lock().unwrap();
                    (g.pro_active_project.clone(), g.pro_active_category.clone(), g.pro_active_config.as_object().cloned().unwrap_or_default())
                };
                cfg.insert("domain".to_string(), Value::String(win.get_pro_cfg_domain().to_string()));
                cfg.insert("subfolder".to_string(), Value::String(win.get_pro_cfg_subfolder().to_string()));
                cfg.insert("demo_db_name".to_string(), Value::String(win.get_pro_cfg_db_name().to_string()));
                cfg.insert("demo_db_user".to_string(), Value::String(win.get_pro_cfg_db_user().to_string()));
                cfg.insert("demo_db_pass".to_string(), Value::String(win.get_pro_cfg_db_pass().to_string()));
                cfg.insert("prod".to_string(), json!({
                    "ftp_host": win.get_pro_cfg_prod_ftp_host().to_string(),
                    "ftp_user": win.get_pro_cfg_prod_ftp_user().to_string(),
                    "ftp_pass": win.get_pro_cfg_prod_ftp_pass().to_string(),
                    "ftp_root": win.get_pro_cfg_prod_ftp_root().to_string(),
                    "web_domain": win.get_pro_cfg_prod_web_domain().to_string(),
                    "da_user": win.get_pro_cfg_prod_da_user().to_string(),
                    "da_port": win.get_pro_cfg_prod_da_port().to_string(),
                }));
                let payload = Value::Object(cfg.clone());
                st.lock().unwrap().pro_active_config = payload.clone();
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    let res = call_api("saveConfig", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), Some(json!({ "config": payload })));
                    show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã lưu cấu hình!"), "success");
                });
            }
        });
    }
fn build_custom_step_rows(defs: &[(i64, &str, &str)], active_step: i64, final_ok: Option<bool>) -> Vec<ProStepItemRow> {
    defs.iter()
        .map(|&(num, title, sub)| {
            let state = match final_ok {
                Some(true) => "done",
                Some(false) => {
                    if num < active_step {
                        "done"
                    } else if num == active_step {
                        "error"
                    } else {
                        "waiting"
                    }
                }
                None => {
                    if num < active_step {
                        "done"
                    } else if num == active_step {
                        "running"
                    } else {
                        "waiting"
                    }
                }
            };
            ProStepItemRow {
                step_num: num as i32,
                step_title: SharedString::from(title),
                step_sub: SharedString::from(sub),
                step_state: SharedString::from(state),
            }
        })
        .collect()
}

fn build_deploy_demo_step_rows(active_step: i64, final_ok: Option<bool>) -> Vec<ProStepItemRow> {
    build_custom_step_rows(
        &[
            (1, "1. Đóng gói mã nguồn & xuất SQL", "Chuẩn bị dữ liệu dự án Local"),
            (2, "2. Kết nối DirectAdmin & FTP", "Tạo Database và tải gói mã nguồn lên Server Demo"),
            (3, "3. Giải nén, import DB & hoàn tất", "Cấu hình môi trường trên Demo Server"),
        ],
        active_step,
        final_ok,
    )
}

fn extract_url_from_step_res(res: &Value, msg: &str) -> String {
    if let Some(u) = res.get("url").or_else(|| res.get("demo_url")).and_then(|v| v.as_str()) {
        let t = u.trim();
        if t.starts_with("http://") || t.starts_with("https://") {
            return t.to_string();
        }
    }
    for tok in msg.split_whitespace() {
        let clean = tok.trim_end_matches(|c: char| matches!(c, ',' | '.' | ')' | ']' | '"' | '\''));
        if clean.starts_with("https://") || clean.starts_with("http://") {
            return clean.to_string();
        }
    }
    String::new()
}

fn run_step_job_flow(
    w: Weak<MainWindow>,
    st: SharedState,
    proj: String,
    cat: String,
    action: String,
    modal_title: String,
    initial_status: String,
    step_defs: Vec<(i64, String, String)>,
    mut extra_body: Map<String, Value>,
) {
    let job_id = format!("job_{}", chrono::Local::now().timestamp_millis());
    extra_body.insert("jobId".to_string(), json!(job_id.clone()));

    let defs_ref = step_defs.clone();
    let to_rows = move |active_s: i64, final_ok: Option<bool>| -> Vec<ProStepItemRow> {
        let pairs: Vec<(i64, &str, &str)> = defs_ref
            .iter()
            .map(|(n, t, s)| (*n, t.as_str(), s.as_str()))
            .collect();
        build_custom_step_rows(&pairs, active_s, final_ok)
    };

    let init_rows = to_rows(1, None);
    let init_log = format!("> {}\n", initial_status);
    let init_status_clone = initial_status.clone();
    let _ = w.upgrade_in_event_loop(move |win| {
        win.set_modal_step_title(SharedString::from(modal_title));
        win.set_modal_step_progress(15.0);
        win.set_modal_step_status_text(SharedString::from(init_status_clone));
        win.set_modal_step_is_done(false);
        win.set_modal_step_url(SharedString::from(""));
        win.set_modal_step_log_text(SharedString::from(init_log));
        win.set_modal_step_items(ModelRc::new(VecModel::from(init_rows)));
        win.set_active_modal(SharedString::from("pro-step-modal"));
    });

    std::thread::spawn(move || {
        use std::sync::atomic::Ordering;
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_poll = Arc::clone(&stop_flag);
        let job_poll = job_id.clone();
        let w_poll = w.clone();
        let defs_poll = step_defs.clone();
        let max_step = defs_poll.len().max(1) as i64;
        let init_status_poll = initial_status.clone();

        let poller = std::thread::spawn(move || {
            let mut processed = 0usize;
            let mut cur_progress = 15.0f32;
            let mut cur_step = 1i64;
            let mut log_buf = format!("> {}\n", init_status_poll);
            while !stop_poll.load(Ordering::SeqCst) {
                let logs_res = call_api("getLogs", HashMap::from([("jobId".to_string(), job_poll.clone())]), None);
                if let Some(arr) = logs_res.get("logs").and_then(|v| v.as_array()) {
                    if arr.len() > processed {
                        let slice = &arr[processed..];
                        processed = arr.len();
                        let mut last_status = "Đang xử lý...".to_string();
                        for item in slice {
                            let st_str = item.get("status").and_then(|v| v.as_str()).unwrap_or("info");
                            if let Some(s) = item.get("step").and_then(|v| v.as_i64()) {
                                cur_step = s.clamp(1, max_step);
                            }
                            if let Some(p) = item.get("progress").and_then(|v| v.as_f64()) {
                                cur_progress = cur_progress.max(p as f32);
                            } else if st_str == "info" {
                                cur_progress = (cur_progress + 10.0).min(95.0);
                            }
                            let msg = item.get("log").or_else(|| item.get("message")).and_then(|v| v.as_str()).unwrap_or("");
                            if !msg.is_empty() {
                                log_buf.push_str(&format!("> {}\n", msg));
                                last_status = msg.to_string();
                            }
                        }
                        let pairs: Vec<(i64, &str, &str)> = defs_poll.iter().map(|(n, t, s)| (*n, t.as_str(), s.as_str())).collect();
                        let rows_ui = build_custom_step_rows(&pairs, cur_step, None);
                        let p_ui = cur_progress;
                        let l_ui = log_buf.clone();
                        let s_ui = last_status;
                        let _ = w_poll.upgrade_in_event_loop(move |win| {
                            win.set_modal_step_progress(p_ui);
                            win.set_modal_step_status_text(SharedString::from(s_ui));
                            win.set_modal_step_log_text(SharedString::from(l_ui));
                            win.set_modal_step_items(ModelRc::new(VecModel::from(rows_ui)));
                        });
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(350));
            }
        });

        let res = call_api(
            &action,
            HashMap::from([("name".to_string(), proj.clone()), ("category".to_string(), cat.clone())]),
            Some(Value::Object(extra_body)),
        );

        stop_flag.store(true, Ordering::SeqCst);
        let _ = poller.join();

        let logs_res = call_api("getLogs", HashMap::from([("jobId".to_string(), job_id.clone())]), None);
        let mut final_log = String::new();
        let mut final_step = max_step;
        if let Some(arr) = logs_res.get("logs").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(s) = item.get("step").and_then(|v| v.as_i64()) {
                    final_step = s.clamp(1, max_step);
                }
                if let Some(m) = item.get("log").or_else(|| item.get("message")).and_then(|v| v.as_str()) {
                    if !m.is_empty() {
                        final_log.push_str(&format!("> {}\n", m));
                    }
                }
            }
        }
        let _ = call_api("deleteLog", HashMap::from([("jobId".to_string(), job_id)]), None);

        let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
        let msg = res
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or(if ok { "Hoàn tất thành công!" } else { "Thao tác thất bại" })
            .to_string();
        if final_log.trim().is_empty() {
            final_log = format!("> {}\n\n{}", initial_status, msg);
        } else {
            final_log.push_str(&format!("\n{}\n", msg));
        }

        let pairs: Vec<(i64, &str, &str)> = step_defs.iter().map(|(n, t, s)| (*n, t.as_str(), s.as_str())).collect();
        let final_rows = build_custom_step_rows(&pairs, final_step, Some(ok));
        let w_done = w.clone();
        let st_done = Arc::clone(&st);
        let cat_done = cat.clone();
        let proj_done = proj.clone();
        let step_url = if ok { extract_url_from_step_res(&res, &msg) } else { String::new() };
        let _ = w_done.upgrade_in_event_loop(move |win| {
            win.set_modal_step_progress(if ok { 100.0 } else { 90.0 });
            win.set_modal_step_status_text(SharedString::from(msg));
            win.set_modal_step_log_text(SharedString::from(final_log));
            win.set_modal_step_items(ModelRc::new(VecModel::from(final_rows)));
            win.set_modal_step_is_done(true);
            win.set_modal_step_url(SharedString::from(step_url));
            if !proj_done.is_empty() && win.get_pro_in_detail() && win.get_pro_detail_name().as_str() == proj_done {
                win.invoke_pro_open_detail(SharedString::from(proj_done), SharedString::from(cat_done));
            }
        });
        load_category_projects(w.clone(), st_done, cat);
    });
}

fn run_deploy_demo_flow(
    w: Weak<MainWindow>,
    st: SharedState,
    proj: String,
    cat: String,
    base_options: Value,
    db_pass: String,
    password_updated: bool,
    overwrite_existing_db: bool,
    skip_db_import: bool,
) {
    let job_id = format!("job_{}", chrono::Local::now().timestamp_millis());
    let mut payload = base_options.as_object().cloned().unwrap_or_default();
    payload.insert("jobId".to_string(), json!(job_id.clone()));
    payload.insert("db_pass".to_string(), json!(db_pass));
    payload.insert("password_updated".to_string(), json!(password_updated));
    if overwrite_existing_db {
        payload.insert("create_db".to_string(), json!(false));
        payload.insert("clear_db".to_string(), json!(1));
    } else if skip_db_import {
        payload.insert("export_upload".to_string(), json!(false));
        payload.insert("create_db".to_string(), json!(false));
        payload.insert("clear_db".to_string(), json!(0));
    } else {
        payload.insert("clear_db".to_string(), json!(0));
    }

    let proj_title = format!("Deploy lên Server Demo — {}", proj);
    let _ = w.upgrade_in_event_loop(move |win| {
        win.set_modal_step_title(SharedString::from(proj_title));
        win.set_modal_step_progress(10.0);
        win.set_modal_step_status_text(SharedString::from("Đang chuẩn bị..."));
        win.set_modal_step_is_done(false);
        win.set_modal_step_url(SharedString::from(""));
        win.set_modal_step_log_text(SharedString::from("Bắt đầu tiến trình Deploy Demo...\n"));
        win.set_modal_step_items(ModelRc::new(VecModel::from(build_deploy_demo_step_rows(1, None))));
        win.set_active_modal(SharedString::from("pro-step-modal"));
    });

    std::thread::spawn(move || {
        use std::sync::atomic::Ordering;
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_poll = Arc::clone(&stop_flag);
        let job_poll = job_id.clone();
        let w_poll = w.clone();

        let poller = std::thread::spawn(move || {
            let mut processed = 0usize;
            let mut cur_progress = 15.0f32;
            let mut cur_step = 1i64;
            let mut log_buf = String::from("Bắt đầu tiến trình Deploy Demo...\n");
            while !stop_poll.load(Ordering::SeqCst) {
                let logs_res = call_api("getLogs", HashMap::from([("jobId".to_string(), job_poll.clone())]), None);
                if let Some(arr) = logs_res.get("logs").and_then(|v| v.as_array()) {
                    if arr.len() > processed {
                        let slice = &arr[processed..];
                        processed = arr.len();
                        let mut last_status = "Đang xử lý...".to_string();
                        for item in slice {
                            let st_str = item.get("status").and_then(|v| v.as_str()).unwrap_or("info");
                            if let Some(s) = item.get("step").and_then(|v| v.as_i64()) {
                                cur_step = s.clamp(1, 3);
                            }
                            if let Some(p) = item.get("progress").and_then(|v| v.as_f64()) {
                                cur_progress = cur_progress.max(p as f32);
                            } else if st_str == "info" {
                                cur_progress = (cur_progress + 8.0).min(95.0);
                            }
                            let msg = item
                                .get("log")
                                .or_else(|| item.get("message"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            if !msg.is_empty() {
                                log_buf.push_str(&format!("> {}\n", msg));
                                last_status = msg.to_string();
                            }
                            if let Some(extra_logs) = item.get("logs").and_then(|v| v.as_array()) {
                                for l in extra_logs {
                                    if let Some(ls) = l.as_str() {
                                        log_buf.push_str(&format!("> {}\n", ls));
                                    }
                                }
                            }
                        }
                        let p_ui = cur_progress;
                        let step_ui = cur_step;
                        let l_ui = log_buf.clone();
                        let s_ui = last_status;
                        let _ = w_poll.upgrade_in_event_loop(move |win| {
                            win.set_modal_step_progress(p_ui);
                            win.set_modal_step_status_text(SharedString::from(s_ui));
                            win.set_modal_step_log_text(SharedString::from(l_ui));
                            win.set_modal_step_items(ModelRc::new(VecModel::from(build_deploy_demo_step_rows(step_ui, None))));
                        });
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(350));
            }
        });

        let res = call_api(
            "deployDemo",
            HashMap::from([("name".to_string(), proj.clone()), ("category".to_string(), cat.clone())]),
            Some(Value::Object(payload)),
        );

        stop_flag.store(true, Ordering::SeqCst);
        let _ = poller.join();

        let logs_res = call_api("getLogs", HashMap::from([("jobId".to_string(), job_id.clone())]), None);
        let mut final_log = String::new();
        let mut final_step = 1i64;
        if let Some(arr) = logs_res.get("logs").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(s) = item.get("step").and_then(|v| v.as_i64()) {
                    final_step = s.clamp(1, 3);
                }
                if let Some(m) = item.get("log").or_else(|| item.get("message")).and_then(|v| v.as_str()) {
                    if !m.is_empty() {
                        final_log.push_str(&format!("> {}\n", m));
                    }
                }
                if let Some(extra) = item.get("logs").and_then(|v| v.as_array()) {
                    for l in extra {
                        if let Some(ls) = l.as_str() {
                            final_log.push_str(&format!("> {}\n", ls));
                        }
                    }
                }
            }
        }
        let _ = call_api("deleteLog", HashMap::from([("jobId".to_string(), job_id)]), None);

        let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
        let msg = res
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or(if ok { "Triển khai Deploy Demo thành công!" } else { "Deploy Demo thất bại" })
            .to_string();
        if final_log.trim().is_empty() {
            final_log = msg.clone();
        } else {
            final_log.push_str(&format!("\n{}\n", msg));
        }

        let w_done = w.clone();
        let st_done = Arc::clone(&st);
        let cat_done = cat.clone();
        let proj_done = proj.clone();
        let step_url = if ok { extract_url_from_step_res(&res, &msg) } else { String::new() };
        let _ = w_done.upgrade_in_event_loop(move |win| {
            win.set_modal_step_progress(if ok { 100.0 } else { 90.0 });
            win.set_modal_step_status_text(SharedString::from(msg.clone()));
            win.set_modal_step_log_text(SharedString::from(final_log));
            win.set_modal_step_items(ModelRc::new(VecModel::from(build_deploy_demo_step_rows(
                final_step,
                Some(ok),
            ))));
            win.set_modal_step_is_done(true);
            win.set_modal_step_url(SharedString::from(step_url));
            if !proj_done.is_empty() && win.get_pro_in_detail() && win.get_pro_detail_name().as_str() == proj_done {
                win.invoke_pro_open_detail(SharedString::from(proj_done), SharedString::from(cat_done.clone()));
            }
        });
        load_category_projects(w.clone(), st_done, cat);
    });
}

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_deploy_demo(move |db_only| {
            let (proj, cat) = {
                let g = st.lock().unwrap();
                (g.pro_active_project.clone(), g.pro_active_category.clone())
            };
            if proj.is_empty() {
                return;
            }
            let live_cfg = rbw_pro_backend::get_project_config_entry(&proj, &cat);
            let locked = live_cfg.get("lock_demo").and_then(|v| v.as_bool()).unwrap_or(false);
            if locked {
                show_toast(&w, "Dự án đang bị KHÓA Deploy Demo!", "error");
                return;
            }
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let g_res = call_api("getGlobalConfig", HashMap::new(), None);
                let g_data = g_res.get("data").cloned().unwrap_or_else(|| json!({}));
                let demo_list = g_data.get("demo_list").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let default_id = g_data.get("default_demo_id").and_then(|v| v.as_str()).unwrap_or("").to_string();

                let p_res = call_api(
                    "getProjectConfig",
                    HashMap::from([("name".to_string(), proj.clone()), ("category".to_string(), cat.clone())]),
                    None,
                );
                let proj_demo = p_res
                    .get("data")
                    .and_then(|d| d.get("deployed"))
                    .and_then(|dp| dp.get("demo"))
                    .cloned();

                let mut options_pairs: Vec<(String, String)> = Vec::new();
                let mut labels: Vec<String> = Vec::new();
                let mut preferred_label = String::new();
                let preferred_id = if db_only {
                    proj_demo
                        .as_ref()
                        .and_then(|d| d.get("demo_server_id"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| default_id.clone())
                } else {
                    default_id.clone()
                };

                for demo in &demo_list {
                    let did = demo.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let dname = demo
                        .get("name")
                        .or_else(|| demo.get("web_domain"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Server Demo");
                    let ddom = demo.get("web_domain").and_then(|v| v.as_str()).unwrap_or("");
                    let star = if did == default_id && !did.is_empty() { " ⭐" } else { "" };
                    let lbl = if ddom.is_empty() {
                        format!("{}{}", dname, star)
                    } else {
                        format!("{} ({}){}", dname, ddom, star)
                    };
                    if did == preferred_id || (preferred_label.is_empty() && !did.is_empty()) {
                        if did == preferred_id {
                            preferred_label = lbl.clone();
                        }
                    }
                    labels.push(lbl.clone());
                    options_pairs.push((lbl, did));
                }
                if preferred_label.is_empty() && !labels.is_empty() {
                    preferred_label = labels[0].clone();
                }

                {
                    let mut g = st_bg.lock().unwrap();
                    g.pro_demo_server_options = options_pairs;
                }

                let use_ssl = db_only
                    && proj_demo
                        .as_ref()
                        .and_then(|d| d.get("url"))
                        .and_then(|v| v.as_str())
                        .map(|u| u.to_lowercase().starts_with("https://"))
                        .unwrap_or(false);
                let desc = if db_only {
                    format!("Dự án: {} ({}) - Chỉ Deploy Database", proj, cat)
                } else {
                    format!("Dự án: {} ({})", proj, cat)
                };

                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_modal_pre_deploy_desc(SharedString::from(desc));
                    win.set_modal_pre_deploy_db_suffix(SharedString::default());
                    win.set_modal_pre_deploy_server_names(vec_str_model(labels));
                    win.set_modal_pre_deploy_server(SharedString::from(preferred_label));
                    win.set_modal_pre_deploy_ssl(use_ssl);
                    win.set_modal_pre_deploy_pack_upload(!db_only);
                    win.set_modal_pre_deploy_use_7zip(!db_only);
                    win.set_modal_pre_deploy_export_upload(true);
                    win.set_modal_pre_deploy_create_db(true);
                    win.set_modal_pre_deploy_extract_setup(true);
                    win.set_active_modal(SharedString::from("pro-pre-deploy"));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_confirm_deploy_demo(move || {
            let Some(win) = w.upgrade() else { return };
            let (proj, cat, server_pairs) = {
                let g = st.lock().unwrap();
                (g.pro_active_project.clone(), g.pro_active_category.clone(), g.pro_demo_server_options.clone())
            };
            let manual_suffix = win.get_modal_pre_deploy_db_suffix().trim().to_string();
            let selected_lbl = win.get_modal_pre_deploy_server().to_string();
            let demo_server_id = server_pairs
                .into_iter()
                .find(|(lbl, _)| lbl == &selected_lbl)
                .map(|(_, id)| id)
                .unwrap_or_default();
            let options = json!({
                "manual_db_suffix": manual_suffix,
                "demo_server_id": demo_server_id,
                "custom_domain": "",
                "use_ssl": win.get_modal_pre_deploy_ssl(),
                "use_7zip": win.get_modal_pre_deploy_use_7zip(),
                "pack_upload": win.get_modal_pre_deploy_pack_upload(),
                "export_upload": win.get_modal_pre_deploy_export_upload(),
                "create_db": win.get_modal_pre_deploy_create_db(),
                "extract_setup": win.get_modal_pre_deploy_extract_setup(),
            });

            win.set_modal_step_title(SharedString::from(format!("Kiểm tra & Deploy Demo — {}", proj)));
            win.set_modal_step_progress(35.0);
            win.set_modal_step_status_text(SharedString::from("Đang xác minh Database trên DirectAdmin..."));
            win.set_modal_step_log_text(SharedString::from("> Đang xác minh Database & thông số kết nối Server Demo...\n"));
            win.set_modal_step_items(ModelRc::new(VecModel::from(vec![
                ProStepItemRow {
                    step_num: 1,
                    step_title: SharedString::from("1. Kiểm tra Database DirectAdmin"),
                    step_sub: SharedString::from("Xác minh Database & thông số kết nối Server Demo"),
                    step_state: SharedString::from("running"),
                },
                ProStepItemRow {
                    step_num: 2,
                    step_title: SharedString::from("2. Chuẩn bị đóng gói & tải lên"),
                    step_sub: SharedString::from("Kiểm tra dữ liệu hiện có trên Server Demo"),
                    step_state: SharedString::from("waiting"),
                },
            ])));
            win.set_active_modal(SharedString::from("pro-step-modal"));

            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let check_res = call_api(
                    "preCheckDeployDemo",
                    HashMap::new(),
                    Some(json!({
                        "name": proj,
                        "category": cat,
                        "manual_db_suffix": manual_suffix,
                        "demo_server_id": demo_server_id,
                    })),
                );
                if check_res.get("status").and_then(|v| v.as_str()) == Some("error") {
                    let msg = check_res
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Lỗi kiểm tra DirectAdmin")
                        .to_string();
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        win.set_modal_step_progress(10.0);
                        win.set_modal_step_status_text(SharedString::from(format!("❌ {}", msg)));
                        win.set_modal_step_log_text(SharedString::from(format!("> ❌ {}\n", msg)));
                        win.set_modal_step_items(ModelRc::new(VecModel::from(vec![
                            ProStepItemRow {
                                step_num: 1,
                                step_title: SharedString::from("1. Kiểm tra Database DirectAdmin"),
                                step_sub: SharedString::from("Xác minh Database & thông số kết nối Server Demo"),
                                step_state: SharedString::from("error"),
                            },
                            ProStepItemRow {
                                step_num: 2,
                                step_title: SharedString::from("2. Chuẩn bị đóng gói & tải lên"),
                                step_sub: SharedString::from("Kiểm tra dữ liệu hiện có trên Server Demo"),
                                step_state: SharedString::from("waiting"),
                            },
                        ])));
                    });
                    return;
                }

                let db_pass = check_res.get("db_pass").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let pw_updated = check_res.get("password_updated").and_then(|v| v.as_bool()).unwrap_or(false);
                if check_res.get("action").and_then(|v| v.as_str()) == Some("prompt_confirm") {
                    {
                        let mut g = st_bg.lock().unwrap();
                        g.pro_pending_deploy_options = options;
                        g.pro_pending_deploy_db_pass = db_pass;
                        g.pro_pending_deploy_pw_updated = pw_updated;
                    }
                    let prompt_msg = format!("Database '{}' đã tồn tại trên demo và đang chứa dữ liệu.", proj);
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        win.set_modal_deploy_db_confirm_msg(SharedString::from(prompt_msg));
                        win.set_active_modal(SharedString::from("pro-deploy-db-confirm"));
                    });
                } else {
                    run_deploy_demo_flow(w_bg, st_bg, proj, cat, options, db_pass, pw_updated, false, false);
                }
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_deploy_db_confirm_choice(move |choice| {
            let (proj, cat, options, db_pass, pw_updated) = {
                let g = st.lock().unwrap();
                (
                    g.pro_active_project.clone(),
                    g.pro_active_category.clone(),
                    g.pro_pending_deploy_options.clone(),
                    g.pro_pending_deploy_db_pass.clone(),
                    g.pro_pending_deploy_pw_updated,
                )
            };
            let overwrite = choice.as_str() == "overwrite";
            let skip = choice.as_str() == "skip";
            run_deploy_demo_flow(w.clone(), Arc::clone(&st), proj, cat, options, db_pass, pw_updated, overwrite, skip);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_publish_prod(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            if proj.is_empty() { return; }
            run_step_job_flow(
                w.clone(),
                Arc::clone(&st),
                proj.clone(),
                cat,
                "publishToProduction".to_string(),
                format!("Xuất bản lên Production — {}", proj),
                "Cloud Transfer: Demo -> Production...".to_string(),
                vec![
                    (1, "1. Cấu hình bảo mật & Cloudflare".to_string(), "Khởi tạo key bảo mật và DNS/Turnstile".to_string()),
                    (2, "2. Khởi tạo DB & chuyển mã nguồn".to_string(), "Cloud Transfer từ Demo sang Production".to_string()),
                    (3, "3. Hoàn tất xuất bản".to_string(), "Đồng bộ cấu hình và lưu lịch sử".to_string()),
                ],
                Map::new(),
            );
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_install_ssl(move || {
            let proj = { st.lock().unwrap().pro_active_project.clone() };
            if proj.is_empty() { return; }
            if let Some(win) = w.upgrade() {
                win.set_modal_pro_confirm_title(SharedString::from("Cài đặt chứng chỉ SSL"));
                win.set_modal_pro_confirm_msg(SharedString::from(format!(
                    "Cài đặt chứng chỉ SSL Let's Encrypt cho tên miền Production của dự án \"{}\" qua DirectAdmin?",
                    proj
                )));
                win.set_modal_pro_confirm_danger(false);
                win.set_modal_pro_confirm_action(SharedString::from("install_ssl"));
                win.set_active_modal(SharedString::from("pro-confirm"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_integrate_amp(move || {
            let proj = { st.lock().unwrap().pro_active_project.clone() };
            if proj.is_empty() { return; }
            if let Some(win) = w.upgrade() {
                win.set_modal_pro_confirm_title(SharedString::from("Tích hợp AMP NASANI"));
                win.set_modal_pro_confirm_msg(SharedString::from(format!(
                    "⚡ Tích hợp AMP NASANI vào dự án \"{}\"\n\nThao tác này sẽ:\n• Copy views, assets, helpers AMP vào dự án\n• Cập nhật config/app.php, config/view.php\n• Inject AMP routes vào src/Routes/web.php\n• Merge AMP methods vào Func.php\n• Cập nhật ApiController.php\n• Thêm <link rel=\"amphtml\"> vào head.blade.php\n\nBạn có chắc chắn muốn tiếp tục?",
                    proj
                )));
                win.set_modal_pro_confirm_danger(false);
                win.set_modal_pro_confirm_action(SharedString::from("integrate_amp"));
                win.set_active_modal(SharedString::from("pro-confirm"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_confirm_proceed(move || {
            let Some(win) = w.upgrade() else { return };
            let action_kind = win.get_modal_pro_confirm_action().to_string();
            win.set_active_modal(SharedString::from(""));
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            if proj.is_empty() { return; }
            match action_kind.as_str() {
                "sync_upload_bridge" => {
                    win.invoke_pro_sync_compare(true);
                }
                "cleanup_demo" => {
                    let mut body = Map::new();
                    body.insert("type".to_string(), json!("demo"));
                    run_step_job_flow(
                        w.clone(),
                        Arc::clone(&st),
                        proj.clone(),
                        cat,
                        "cleanupTools".to_string(),
                        format!("Dọn dẹp Demo — {}", proj),
                        "Gửi lệnh tự hủy tới Bridge (demo)...".to_string(),
                        vec![
                            (1, "1. Kết nối tới Server Demo".to_string(), "Xác thực Bridge Tool hiện có".to_string()),
                            (2, "2. Xóa tệp Bridge & dọn dẹp".to_string(), "Xóa file tạm trên Hosting Demo".to_string()),
                        ],
                        body,
                    );
                }
                "cleanup_prod" => {
                    let mut body = Map::new();
                    body.insert("type".to_string(), json!("prod"));
                    run_step_job_flow(
                        w.clone(),
                        Arc::clone(&st),
                        proj.clone(),
                        cat,
                        "cleanupTools".to_string(),
                        format!("Dọn dẹp Production — {}", proj),
                        "Gửi lệnh tự hủy tới Bridge (production)...".to_string(),
                        vec![
                            (1, "1. Kết nối tới Server Production".to_string(), "Xác thực Bridge Tool hiện có".to_string()),
                            (2, "2. Xóa tệp Bridge & dọn dẹp".to_string(), "Xóa file tạm trên Hosting Production".to_string()),
                        ],
                        body,
                    );
                }
                "integrate_amp" => {
                    run_step_job_flow(
                        w.clone(),
                        Arc::clone(&st),
                        proj.clone(),
                        cat,
                        "integrateAMP".to_string(),
                        format!("Tích hợp AMP NASANI — {}", proj),
                        "Đang chạy tích hợp AMP...".to_string(),
                        vec![
                            (1, "1. Copy giao diện & tài nguyên AMP".to_string(), "Sao chép views, assets, helpers AMP".to_string()),
                            (2, "2. Cập nhật cấu hình & Routes".to_string(), "Cập nhật config/app.php, web.php, Func.php".to_string()),
                            (3, "3. Hoàn tất tích hợp AMP".to_string(), "Thêm thẻ amphtml & kiểm tra".to_string()),
                        ],
                        Map::new(),
                    );
                }
                "install_ssl" => {
                    run_step_job_flow(
                        w.clone(),
                        Arc::clone(&st),
                        proj.clone(),
                        cat,
                        "installSSL".to_string(),
                        format!("Cài đặt SSL — {}", proj),
                        "Đang kết nối DirectAdmin cài đặt SSL...".to_string(),
                        vec![
                            (1, "1. Kết nối DirectAdmin Production".to_string(), "Xác thực tên miền & tài khoản".to_string()),
                            (2, "2. Yêu cầu chứng chỉ Let's Encrypt".to_string(), "Cấp phát & kích hoạt HTTPS".to_string()),
                        ],
                        Map::new(),
                    );
                }
                _ => {}
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_change_db_type(move || {
            if let Some(win) = w.upgrade() {
                win.set_modal_change_type_module(SharedString::from("Sản phẩm"));
                win.set_modal_change_type_old(SharedString::from(""));
                win.set_modal_change_type_new(SharedString::from(""));
                win.set_active_modal(SharedString::from("pro-change-db-type"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_execute_change_db_type(move || {
            if let Some(win) = w.upgrade() {
                let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
                let mod_label = win.get_modal_change_type_module().to_string();
                let module = if mod_label == "Tin tức" { "news" } else { "product" };
                let old_type = win.get_modal_change_type_old().to_string().trim().to_string();
                let new_type = win.get_modal_change_type_new().to_string().trim().to_string();
                if old_type.is_empty() || new_type.is_empty() {
                    show_toast(&w, "Vui lòng nhập đầy đủ Type cũ và Type mới!", "error");
                    return;
                }
                win.set_active_modal(SharedString::from(""));
                let w_bg = w.clone();
                show_toast(&w_bg, "Đang thực thi đổi Type Database...", "info");
                std::thread::spawn(move || {
                    let res = call_api(
                        "changeDatabaseType",
                        HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]),
                        Some(json!({ "module": module, "old_type": old_type, "new_type": new_type })),
                    );
                    let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã xử lý đổi DB Type");
                    show_toast(&w_bg, msg, if ok { "success" } else { "error" });
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_save_set_demo(move || {
            if let Some(win) = w.upgrade() {
                let (proj, cat, servers) = {
                    let g = st.lock().unwrap();
                    (g.pro_active_project.clone(), g.pro_active_category.clone(), g.demo_servers.clone())
                };
                let chosen_label = win.get_modal_set_demo_server().to_string();
                let srv_id = servers
                    .iter()
                    .find(|s| {
                        s.get("name").and_then(|v| v.as_str()) == Some(chosen_label.as_str())
                            || s.get("id").and_then(|v| v.as_str()) == Some(chosen_label.as_str())
                    })
                    .and_then(|s| s.get("id").and_then(|v| v.as_str()))
                    .map(|s| s.to_string())
                    .unwrap_or(chosen_label);
                let demo_url = win.get_modal_set_demo_url().to_string();
                let q = HashMap::from([
                    ("name".to_string(), proj.clone()),
                    ("category".to_string(), cat.clone()),
                    ("demo_server_id".to_string(), srv_id),
                    ("custom_domain".to_string(), win.get_modal_set_demo_domain().to_string()),
                    ("matched_folder".to_string(), win.get_modal_set_demo_subfolder().to_string()),
                    ("demo_url".to_string(), demo_url.clone()),
                    ("db_name".to_string(), win.get_modal_set_demo_db().to_string()),
                    ("db_user".to_string(), win.get_modal_set_demo_db_user().to_string()),
                    ("db_pass".to_string(), win.get_modal_set_demo_db_pass().to_string()),
                ]);
                win.set_active_modal(SharedString::from(""));
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    let res = call_api("setProjectDemoConfig", q, None);
                    let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã lưu Demo config").to_string();
                    show_toast(&w_bg, &msg, if ok { "success" } else { "error" });
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        if ok {
                            win.invoke_pro_open_detail(SharedString::from(proj), SharedString::from(cat));
                        }
                    });
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_open_set_demo(move || {
            if let Some(win) = w.upgrade() {
                let (proj, cat, cfg, servers) = {
                    let g = st.lock().unwrap();
                    (g.pro_active_project.clone(), g.pro_active_category.clone(), g.pro_active_config.clone(), g.demo_servers.clone())
                };
                let srv_names: Vec<String> = servers
                    .iter()
                    .map(|s| {
                        let name = s.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let dom = s.get("domain").and_then(|v| v.as_str()).unwrap_or("");
                        if !name.is_empty() { name.to_string() } else { dom.to_string() }
                    })
                    .filter(|s| !s.is_empty())
                    .collect();
                win.set_pro_cfg_demo_server_names(vec_str_model(srv_names.clone()));
                let saved_srv_id = cfg.get("demo_server_id").and_then(|v| v.as_str()).unwrap_or("");
                let matched_srv = servers.iter().find(|s| s.get("id").and_then(|v| v.as_str()) == Some(saved_srv_id)).or_else(|| servers.first());
                let chosen_name = matched_srv
                    .and_then(|s| s.get("name").and_then(|v| v.as_str()).or_else(|| s.get("domain").and_then(|v| v.as_str())))
                    .unwrap_or("")
                    .to_string();
                win.set_modal_set_demo_server(SharedString::from(chosen_name));
                let folder = cfg
                    .get("matched_folder").and_then(|v| v.as_str())
                    .or_else(|| cfg.get("subfolder").and_then(|v| v.as_str()))
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| if cat.is_empty() || cat == "all" { proj.clone() } else { format!("{}/{}", cat, proj) });
                win.set_modal_set_demo_subfolder(SharedString::from(folder.clone()));
                let saved_url = cfg
                    .get("demo_url")
                    .and_then(|v| v.as_str())
                    .or_else(|| cfg.get("deployed").and_then(|d| d.get("demo")).and_then(|dm| dm.get("url")).and_then(|v| v.as_str()))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let url = if !saved_url.is_empty() {
                    saved_url
                } else if let Some(s) = matched_srv {
                    let raw_dom = s
                        .get("web_domain")
                        .or_else(|| s.get("domain"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .trim_end_matches('/');
                    let clean_dom = raw_dom.trim_start_matches("https://").trim_start_matches("http://");
                    if clean_dom.is_empty() {
                        String::new()
                    } else {
                        let scheme = if raw_dom.starts_with("http://") { "http" } else { "https" };
                        format!("{}://{}/{}", scheme, clean_dom, folder.trim_start_matches('/'))
                    }
                } else {
                    String::new()
                };
                win.set_modal_set_demo_url(SharedString::from(url));
                win.set_modal_set_demo_domain(SharedString::from(
                    cfg.get("custom_domain")
                        .or_else(|| cfg.get("domain"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                ));
                win.set_modal_set_demo_db(SharedString::from(cfg.get("demo_db_name").and_then(|v| v.as_str()).unwrap_or("")));
                win.set_modal_set_demo_db_user(SharedString::from(cfg.get("demo_db_user").and_then(|v| v.as_str()).unwrap_or("")));
                win.set_modal_set_demo_db_pass(SharedString::from(cfg.get("demo_db_pass").and_then(|v| v.as_str()).unwrap_or("")));
                win.set_modal_set_demo_test_result(SharedString::from(""));
                win.set_active_modal(SharedString::from("pro-set-demo"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_set_demo_server_changed(move |chosen| {
            if let Some(win) = w.upgrade() {
                let servers = st.lock().unwrap().demo_servers.clone();
                let folder = win.get_modal_set_demo_subfolder().to_string();
                if let Some(s) = servers.iter().find(|s| {
                    s.get("name").and_then(|v| v.as_str()) == Some(chosen.as_str())
                        || s.get("web_domain").and_then(|v| v.as_str()) == Some(chosen.as_str())
                        || s.get("domain").and_then(|v| v.as_str()) == Some(chosen.as_str())
                }) {
                    let raw_dom = s
                        .get("web_domain")
                        .or_else(|| s.get("domain"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .trim_end_matches('/');
                    let clean_dom = raw_dom.trim_start_matches("https://").trim_start_matches("http://");
                    if !clean_dom.is_empty() {
                        let scheme = if raw_dom.starts_with("http://") { "http" } else { "https" };
                        win.set_modal_set_demo_url(SharedString::from(format!("{}://{}/{}", scheme, clean_dom, folder.trim_start_matches('/'))));
                    }
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_test_demo_conn(move || {
            if let Some(win) = w.upgrade() {
                let (proj, cat, servers) = {
                    let g = st.lock().unwrap();
                    (g.pro_active_project.clone(), g.pro_active_category.clone(), g.demo_servers.clone())
                };
                let chosen = win.get_modal_set_demo_server().to_string();
                let srv_id = servers
                    .iter()
                    .find(|s| s.get("name").and_then(|v| v.as_str()) == Some(chosen.as_str()) || s.get("domain").and_then(|v| v.as_str()) == Some(chosen.as_str()))
                    .and_then(|s| s.get("id").and_then(|v| v.as_str()))
                    .unwrap_or("")
                    .to_string();
                let url = win.get_modal_set_demo_url().to_string();
                win.set_modal_set_demo_test_result(SharedString::from("Đang kiểm tra kết nối..."));
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    let res = call_api("testDemoConnection", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("demo_server_id".to_string(), srv_id), ("demo_url".to_string(), url)]), None);
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã kiểm tra xong").to_string();
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        win.set_modal_set_demo_test_result(SharedString::from(msg));
                    });
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_unlink_demo(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            if let Some(win) = w.upgrade() {
                win.set_active_modal(SharedString::from(""));
            }
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("unlinkDemoAccount", HashMap::from([("name".to_string(), proj.clone()), ("category".to_string(), cat.clone())]), None);
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã gỡ liên kết Demo");
                show_toast(&w_bg, msg, "info");
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.invoke_pro_open_detail(SharedString::from(proj), SharedString::from(cat));
                });
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_open_hosting_config(move || {
            if let Some(win) = w.upgrade() {
                win.set_modal_pro_quick_paste(SharedString::from(""));
                win.set_active_modal(SharedString::from("pro-hosting-config"));
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_parse_quick_config(move || {
            if let Some(win) = w.upgrade() {
                let raw = win.get_modal_pro_quick_paste().to_string();
                if raw.trim().is_empty() {
                    show_toast(&w, "Vui lòng dán văn bản cấu hình vào ô trước khi phân tích!", "warning");
                    return;
                }
                let parsed = crate::ui_core_tabs::parse_quick_server_text(&raw);
                let gs = |k: &str| parsed.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                if !gs("ftp_host").is_empty() { win.set_pro_cfg_prod_ftp_host(SharedString::from(gs("ftp_host"))); }
                if !gs("web_domain").is_empty() { win.set_pro_cfg_prod_web_domain(SharedString::from(gs("web_domain"))); }
                if !gs("ftp_user").is_empty() {
                    win.set_pro_cfg_prod_ftp_user(SharedString::from(gs("ftp_user")));
                    if win.get_pro_cfg_prod_da_user().is_empty() {
                        win.set_pro_cfg_prod_da_user(SharedString::from(gs("ftp_user")));
                    }
                }
                if !gs("ftp_pass").is_empty() { win.set_pro_cfg_prod_ftp_pass(SharedString::from(gs("ftp_pass"))); }
                if !gs("ftp_root").is_empty() { win.set_pro_cfg_prod_ftp_root(SharedString::from(gs("ftp_root"))); }
                if !gs("da_port").is_empty() { win.set_pro_cfg_prod_da_port(SharedString::from(gs("da_port"))); }
                show_toast(&w, "Đã phân tích và đổ dữ liệu cấu hình Hosting!", "success");
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_step_done(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            if let Some(win) = w.upgrade() {
                let title_lower = win.get_modal_step_title().to_string().to_lowercase();
                win.set_active_modal(SharedString::from(""));
                if !title_lower.contains("chụp ảnh") && !proj.is_empty() {
                    win.invoke_pro_open_detail(SharedString::from(proj), SharedString::from(cat));
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_push_tools(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            if proj.is_empty() { return; }
            run_step_job_flow(
                w.clone(),
                Arc::clone(&st),
                proj.clone(),
                cat,
                "pushTools".to_string(),
                format!("Sync Tools — {}", proj),
                "Đang cập nhật Bridge (Tools)...".to_string(),
                vec![
                    (1, "1. Chuẩn bị tệp Bridge bảo mật".to_string(), "Sinh khóa & đóng gói Bridge".to_string()),
                    (2, "2. Tải lên Hosting Demo".to_string(), "Đồng bộ công cụ qua FTP".to_string()),
                ],
                Map::new(),
            );
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_cleanup_tools(move || {
            let proj = { st.lock().unwrap().pro_active_project.clone() };
            if proj.is_empty() { return; }
            if let Some(win) = w.upgrade() {
                win.set_modal_pro_confirm_title(SharedString::from("Xác nhận Dọn dẹp Demo"));
                win.set_modal_pro_confirm_msg(SharedString::from(format!(
                    "Bạn có chắc muốn xóa file Bridge (Tool) trên Demo của dự án \"{}\"?",
                    proj
                )));
                win.set_modal_pro_confirm_danger(true);
                win.set_modal_pro_confirm_action(SharedString::from("cleanup_demo"));
                win.set_active_modal(SharedString::from("pro-confirm"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_cleanup_prod_tools(move || {
            let proj = { st.lock().unwrap().pro_active_project.clone() };
            if proj.is_empty() { return; }
            if let Some(win) = w.upgrade() {
                win.set_modal_pro_confirm_title(SharedString::from("Xác nhận Dọn dẹp Production"));
                win.set_modal_pro_confirm_msg(SharedString::from(format!(
                    "Bạn có chắc muốn xóa file Bridge (Tool) trên Production của dự án \"{}\"?",
                    proj
                )));
                win.set_modal_pro_confirm_danger(true);
                win.set_modal_pro_confirm_action(SharedString::from("cleanup_prod"));
                win.set_active_modal(SharedString::from("pro-confirm"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_download_package(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            if proj.is_empty() { return; }
            run_step_job_flow(
                w.clone(),
                Arc::clone(&st),
                proj.clone(),
                cat,
                "downloadPackage".to_string(),
                format!("Download Package — {}", proj),
                "Đang chuẩn bị đóng gói và tải mã nguồn từ Demo...".to_string(),
                vec![
                    (1, "1. Yêu cầu Host nén mã nguồn & DB".to_string(), "Đóng gói trên Server Demo".to_string()),
                    (2, "2. Tải gói ZIP về máy".to_string(), "Lưu vào thư mục download của dự án".to_string()),
                ],
                Map::new(),
            );
        });
    }

    // Sub-tab 2: Visual Schema Builder (100% parity with old Tauri app)
    fn push_schema_to_ui(win: &MainWindow, state: &SharedState, rebuild_rows: bool, update_row_results: bool) {
        let (
            live_json,
            type_tabs,
            active_mod,
            skel_lbl,
            skel_confirm,
            global_lang,
            file_labels,
            cur_file_lbl,
            create_labels,
            create_keys,
            apply_choices,
            form_rows_opt,
        ) = {
            let guard = state.lock().unwrap();
            let sb = &guard.pro_schema_state;
            let (cl, ck) = sb.preset_choices_for_create();
            let rows = if rebuild_rows || update_row_results {
                Some(sb.build_form_rows())
            } else {
                None
            };
            (
                sb.live_preview_json(),
                sb.type_tab_rows(),
                sb.active_module.clone(),
                sb.skeleton_button_label(),
                sb.skeleton_confirm_message(),
                sb.admin_lang,
                sb.file_labels(),
                sb.current_file_label(),
                cl,
                ck,
                sb.preset_choices_for_apply(),
                rows,
            )
        };

        win.set_pro_schema_editor_json(SharedString::from(live_json));
        win.set_pro_schema_type_tabs(ModelRc::new(VecModel::from(type_tabs)));
        win.set_pro_schema_active_module(SharedString::from(active_mod));
        win.set_pro_schema_skeleton_label(SharedString::from(skel_lbl));
        win.set_pro_schema_skeleton_confirm_msg(SharedString::from(skel_confirm));
        win.set_pro_schema_global_lang(global_lang);
        win.set_pro_schema_file_labels(vec_str_model(file_labels));
        win.set_pro_schema_current_file_label(SharedString::from(cur_file_lbl));
        win.set_pro_schema_create_preset_labels(vec_str_model(create_labels));
        win.set_pro_schema_create_preset_keys(vec_str_model(create_keys));
        win.set_pro_schema_apply_preset_choices(ModelRc::new(VecModel::from(apply_choices)));

        if let Some(new_rows) = form_rows_opt {
            if !rebuild_rows && update_row_results {
                let existing = win.get_pro_schema_form_rows();
                if let Some(vm) = existing.as_any().downcast_ref::<VecModel<ProSchemaFieldRow>>() {
                    if vm.row_count() == new_rows.len() {
                        for (i, nr) in new_rows.into_iter().enumerate() {
                            if nr.row_kind.as_str() == "image-editor" {
                                if let Some(mut old_r) = vm.row_data(i) {
                                    if old_r.path == nr.path {
                                        old_r.img_w = nr.img_w;
                                        old_r.img_h = nr.img_h;
                                        old_r.img_thumb = nr.img_thumb;
                                        vm.set_row_data(i, old_r);
                                    }
                                }
                            }
                        }
                        return;
                    }
                }
            } else {
                win.set_pro_schema_form_rows(ModelRc::new(VecModel::from(new_rows)));
            }
        }
    }

    fn load_schema_file_bg(weak: Weak<MainWindow>, state: SharedState, proj: String, cat: String, file: String) {
        std::thread::spawn(move || {
            let res = call_api(
                "loadModuleSchema",
                HashMap::from([
                    ("name".to_string(), proj),
                    ("category".to_string(), cat),
                    ("file".to_string(), file.clone()),
                ]),
                None,
            );
            let data = res.get("data").cloned().unwrap_or_else(|| json!({}));
            {
                let mut guard = state.lock().unwrap();
                guard.pro_schema_raw = data.clone();
                guard.pro_schema_state.current_file = file.clone();
                guard.pro_schema_state.set_loaded_data(data);
            }
            let st_ui = Arc::clone(&state);
            let _ = weak.upgrade_in_event_loop(move |win| {
                push_schema_to_ui(&win, &st_ui, true, false);
                win.set_pro_schema_status_text(SharedString::from(format!("Đã tải {}", file)));
            });
        });
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_init(move || {
            let (proj, cat) = {
                let g = st.lock().unwrap();
                (g.pro_active_project.clone(), g.pro_active_category.clone())
            };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let list_res = call_api(
                    "getProjectSchemaList",
                    HashMap::from([
                        ("name".to_string(), proj.clone()),
                        ("category".to_string(), cat.clone()),
                    ]),
                    None,
                );
                let presets_res = call_api("getSchemaPresets", HashMap::new(), None);
                let api_files: Vec<String> = list_res
                    .get("data")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();

                let cur_file = {
                    let mut g = st_bg.lock().unwrap();
                    if let Some(pdata) = presets_res.get("data") {
                        g.pro_schema_state.merge_server_presets(pdata);
                    }
                    g.pro_schema_state.set_files_from_api(api_files);
                    g.pro_schema_state.current_file.clone()
                };

                load_schema_file_bg(w_bg, st_bg, proj, cat, cur_file);
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_select_file(move |label| {
            let (proj, cat, file) = {
                let g = st.lock().unwrap();
                let f = g.pro_schema_state.file_from_label(label.as_str());
                (g.pro_active_project.clone(), g.pro_active_category.clone(), f)
            };
            load_schema_file_bg(w.clone(), Arc::clone(&st), proj, cat, file);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_toggle_global_lang(move |active| {
            {
                st.lock().unwrap().pro_schema_state.toggle_global_lang(active);
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, true, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_select_type(move |mod_key| {
            {
                st.lock().unwrap().pro_schema_state.active_module = mod_key.to_string();
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, true, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_create_type(move |preset_key, raw_key, raw_title| {
            let res = {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .create_type(preset_key.as_str(), raw_key.as_str(), raw_title.as_str())
            };
            match res {
                Ok(new_k) => {
                    if let Some(win) = w.upgrade() {
                        win.set_pro_schema_create_type_key(SharedString::default());
                        win.set_pro_schema_create_type_title(SharedString::default());
                        win.set_pro_schema_create_preset_index(0);
                        win.set_pro_schema_create_preset_label(SharedString::from("-- Trống (Mặc định) --"));
                        push_schema_to_ui(&win, &st, true, false);
                        show_toast(&w, &format!("Đã thêm Type '{}'", new_k), "success");
                    }
                }
                Err(e) => show_toast(&w, &e, "warn"),
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_delete_type(move |mod_key| {
            {
                st.lock().unwrap().pro_schema_state.delete_type(mod_key.as_str());
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, true, false);
                show_toast(&w, &format!("Đã xóa Type '{}'", mod_key), "info");
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_apply_preset_to_type(move |mod_key, preset_val| {
            let res = {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .apply_preset_to_type(mod_key.as_str(), preset_val.as_str())
            };
            match res {
                Ok(pname) => {
                    if let Some(win) = w.upgrade() {
                        push_schema_to_ui(&win, &st, true, false);
                        show_toast(&w, &format!("Đã áp dụng cấu hình mẫu '{}'!", pname), "success");
                    }
                }
                Err(e) => show_toast(&w, &e, "error"),
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_init_skeleton(move || {
            let res = { st.lock().unwrap().pro_schema_state.init_skeleton() };
            match res {
                Ok(msg) => {
                    if let Some(win) = w.upgrade() {
                        push_schema_to_ui(&win, &st, true, false);
                        show_toast(&w, &msg, "success");
                    }
                }
                Err(e) => show_toast(&w, &e, "warn"),
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_update_bool(move |path, val| {
            let rebuild = {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .update_bool(path.as_str(), val)
            };
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, rebuild, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_update_text(move |path, val| {
            let rebuild = {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .update_text(path.as_str(), val.as_str())
            };
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, rebuild, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_delete_option(move |path| {
            {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .delete_option(path.as_str());
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, true, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_add_custom_option(move |mod_key, opt_key| {
            let res = {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .add_custom_option(mod_key.as_str(), opt_key.as_str())
            };
            match res {
                Ok(open_album) => {
                    if let Some(win) = w.upgrade() {
                        push_schema_to_ui(&win, &st, true, false);
                        if open_album {
                            win.set_pro_schema_modal_target(SharedString::from(format!(
                                "{}.{}",
                                mod_key,
                                opt_key.trim()
                            )));
                            win.set_pro_schema_modal_input_1(SharedString::default());
                            win.set_pro_schema_modal_input_2(SharedString::default());
                            win.set_pro_schema_modal(SharedString::from("add-album"));
                        }
                    }
                }
                Err(e) => show_toast(&w, &e, "warn"),
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_add_website_amp(move |path| {
            {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .add_website_amp(path.as_str());
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, true, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_add_website_route(move |path| {
            {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .add_website_route(path.as_str());
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, true, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_update_status_entry(move |path, old_k, new_k, new_v| {
            let key_changed = old_k.trim() != new_k.trim() && !new_k.trim().is_empty();
            {
                st.lock().unwrap().pro_schema_state.update_status_entry(
                    path.as_str(),
                    old_k.as_str(),
                    new_k.as_str(),
                    new_v.as_str(),
                );
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, key_changed, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_add_status_entry(move |path, k, v| {
            let res = {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .add_status_entry(path.as_str(), k.as_str(), v.as_str())
            };
            match res {
                Ok(()) => {
                    if let Some(win) = w.upgrade() {
                        push_schema_to_ui(&win, &st, true, false);
                    }
                }
                Err(e) => show_toast(&w, &e, "warn"),
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_update_image_dims(move |path, w_s, rw_s, rh_s, sc_s| {
            {
                st.lock().unwrap().pro_schema_state.update_image_dims(
                    path.as_str(),
                    w_s.as_str(),
                    rw_s.as_str(),
                    rh_s.as_str(),
                    sc_s.as_str(),
                );
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, false, true);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_override_thumb(move |path, thumb| {
            {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .override_image_thumb(path.as_str(), thumb.as_str());
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, true, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_auto_size_image(move |path| {
            let p_str = path.to_string();
            let (proj, cat) = {
                let g = st.lock().unwrap();
                (g.pro_active_project.clone(), g.pro_active_category.clone())
            };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let type_key = schema_builder::SchemaBuilderState::compute_auto_size_type_key(&p_str);
                let norm = |s: &str| -> String {
                    s.chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .map(|c| c.to_ascii_lowercase())
                        .collect()
                };
                let target_norm = norm(&type_key);

                let mut found: Option<(u32, u32, String)> = None;
                let list_res = call_api(
                    "listProjectImages",
                    HashMap::from([
                        ("name".to_string(), proj.clone()),
                        ("category".to_string(), cat.clone()),
                    ]),
                    None,
                );
                if let Some(arr) = list_res.get("data").and_then(|v| v.as_array()) {
                    for img in arr {
                        let fname = img.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let stem = fname.rsplit_once('.').map(|(a, _)| a).unwrap_or(fname);
                        let iw = img.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                        let ih = img.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                        if norm(stem) == target_norm && iw > 0 && ih > 0 {
                            found = Some((iw, ih, fname.to_string()));
                            break;
                        }
                    }
                }
                if found.is_none() {
                    let res = call_api(
                        "getTypeImageSize",
                        HashMap::from([
                            ("name".to_string(), proj),
                            ("category".to_string(), cat),
                            ("type".to_string(), type_key.clone()),
                        ]),
                        None,
                    );
                    if res.get("status").and_then(|v| v.as_str()) == Some("success") {
                        if let Some(d) = res.get("data") {
                            let iw = d.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                            let ih = d.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                            let fnm = d.get("file").and_then(|v| v.as_str()).unwrap_or(&type_key).to_string();
                            if iw > 0 && ih > 0 {
                                found = Some((iw, ih, fnm));
                            }
                        }
                    }
                }

                if let Some((iw, ih, fname)) = found {
                    {
                        st_bg
                            .lock()
                            .unwrap()
                            .pro_schema_state
                            .apply_auto_image_size(&p_str, iw, ih);
                    }
                    let st_ui = Arc::clone(&st_bg);
                    let w_toast = w_bg.clone();
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        push_schema_to_ui(&win, &st_ui, true, false);
                        show_toast(&w_toast, &format!("Đã lấy size {}x{} từ {}", iw, ih, fname), "success");
                    });
                } else {
                    show_toast(&w_bg, &format!("Không tìm thấy ảnh khớp với type '{}' trong dự án!", type_key), "warn");
                }
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_add_image(move |path, name, key| {
            let res = {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .add_image_entry(path.as_str(), name.as_str(), key.as_str())
            };
            match res {
                Ok(()) => {
                    if let Some(win) = w.upgrade() {
                        push_schema_to_ui(&win, &st, true, false);
                    }
                }
                Err(e) => show_toast(&w, &e, "warn"),
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_add_album(move |path, name, key| {
            let res = {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .add_album_entry(path.as_str(), name.as_str(), key.as_str())
            };
            match res {
                Ok(()) => {
                    if let Some(win) = w.upgrade() {
                        push_schema_to_ui(&win, &st, true, false);
                    }
                }
                Err(e) => show_toast(&w, &e, "warn"),
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_add_category_level(move |mod_key, level| {
            {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .add_category_level(mod_key.as_str(), level.as_str());
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, true, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_add_options2(move |path, key, title, typ, lang| {
            let res = {
                st.lock().unwrap().pro_schema_state.add_options2_entry(
                    path.as_str(),
                    key.as_str(),
                    title.as_str(),
                    typ.as_str(),
                    lang,
                )
            };
            match res {
                Ok(()) => {
                    if let Some(win) = w.upgrade() {
                        push_schema_to_ui(&win, &st, true, false);
                    }
                }
                Err(e) => show_toast(&w, &e, "warn"),
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_toggle_options2_lang(move |path, key, lang| {
            {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .toggle_options2_lang(path.as_str(), key.as_str(), lang);
            }
            if let Some(win) = w.upgrade() {
                push_schema_to_ui(&win, &st, false, false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_move_module(move |mod_key, dir| {
            let res = {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .move_module(mod_key.as_str(), dir.as_str())
            };
            match res {
                Ok(msg) => {
                    if let Some(win) = w.upgrade() {
                        push_schema_to_ui(&win, &st, true, false);
                        if !msg.is_empty() {
                            show_toast(&w, &msg, "info");
                        }
                    }
                }
                Err(e) => show_toast(&w, &e, "error"),
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_reorder_module(move |mod_key, target_idx| {
            let res = if target_idx < 0 {
                Ok(String::new())
            } else {
                st.lock()
                    .unwrap()
                    .pro_schema_state
                    .reorder_module(mod_key.as_str(), target_idx as usize)
            };
            match res {
                Ok(msg) => {
                    if let Some(win) = w.upgrade() {
                        push_schema_to_ui(&win, &st, true, false);
                        if !msg.is_empty() {
                            show_toast(&w, &msg, "info");
                        }
                    }
                }
                Err(e) => show_toast(&w, &e, "error"),
            }
        });
    }
    win.on_pro_schema_slugify_name(|s| SharedString::from(schema_builder::slugify_vi(s.as_str())));
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_save(move || {
            if let Some(win) = w.upgrade() {
                win.set_pro_schema_is_saving(true);
                let (proj, cat, file, clean_val) = {
                    let g = st.lock().unwrap();
                    (
                        g.pro_active_project.clone(),
                        g.pro_active_category.clone(),
                        g.pro_schema_state.current_file.clone(),
                        g.pro_schema_state.clean_for_save(),
                    )
                };
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    let res = call_api(
                        "saveModuleSchema",
                        HashMap::new(),
                        Some(json!({ "name": proj, "category": cat, "file": file, "config": clean_val })),
                    );
                    let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                    if ok {
                        let mut g = st_bg.lock().unwrap();
                        g.pro_seed_types_cache.clear();
                        g.pro_am_groups.clear();
                        g.pro_schema_state.existing_files.insert(file.clone());
                    }
                    let msg = res
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or(if ok {
                            "Đã lưu cấu hình Schema thành công!"
                        } else {
                            "Lỗi lưu Schema"
                        })
                        .to_string();
                    let st_ui = Arc::clone(&st_bg);
                    let w_toast = w_bg.clone();
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        win.set_pro_schema_is_saving(false);
                        if ok {
                            push_schema_to_ui(&win, &st_ui, false, false);
                            win.set_pro_schema_status_text(SharedString::from("Đã lưu cấu hình thành công!"));
                        }
                        show_toast(&w_toast, &msg, if ok { "success" } else { "error" });
                    });
                });
            }
        });
    }

    // Sub-tab 3: Fonts
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_font_mode_changed(move |m| {
            if let Some(win) = w.upgrade() {
                win.set_pro_font_source_mode(m);
                let q = win.get_pro_font_search_query().to_string();
                drop(win);
                let w2 = w.clone();
                let st2 = Arc::clone(&st);
                if let Some(win2) = w2.upgrade() { win2.invoke_pro_font_search(SharedString::from(q)); }
                let _ = st2;
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_font_search(move |q| {
            let query = q.to_string();
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let res = call_api("searchFonts", HashMap::from([("query".to_string(), query)]), None);
                let css_res = call_api("getFontsCss", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), None);
                let arr = res.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                { st_bg.lock().unwrap().pro_font_results = arr.clone(); }

                let format_variant = |v: &str| -> String {
                    let s = v.trim();
                    if s.eq_ignore_ascii_case("regular") {
                        "400".to_string()
                    } else if s.eq_ignore_ascii_case("italic") {
                        "400I".to_string()
                    } else {
                        s.replace("italic", "I")
                            .replace("Italic", "I")
                            .replace(' ', "")
                    }
                };

                struct FontCardData {
                    family_name: String,
                    variants_str: String,
                    source_kind: String,
                    is_installed: bool,
                    font_path: String,
                    font_id: String,
                    card_kind: String,
                    variants_count: i32,
                    result_index: i32,
                    chips: Vec<(String, String, bool)>,
                }
                let to_ui_rows = |items: Vec<FontCardData>| -> Vec<ProFontItemRow> {
                    items
                        .into_iter()
                        .map(|d| {
                            let chips: Vec<ProFontVariantChip> = d
                                .chips
                                .into_iter()
                                .map(|(lbl, raw, checked)| ProFontVariantChip {
                                    label: SharedString::from(lbl),
                                    raw_value: SharedString::from(raw),
                                    checked,
                                })
                                .collect();
                            ProFontItemRow {
                                family_name: SharedString::from(d.family_name),
                                variants_str: SharedString::from(d.variants_str),
                                source_kind: SharedString::from(d.source_kind),
                                is_installed: d.is_installed,
                                font_path: SharedString::from(d.font_path),
                                font_id: SharedString::from(d.font_id),
                                is_section: false,
                                section_tone: SharedString::default(),
                                card_kind: SharedString::from(d.card_kind),
                                variants_count: d.variants_count,
                                result_index: d.result_index,
                                variants: ModelRc::new(VecModel::from(chips)),
                            }
                        })
                        .collect()
                };

                let mut woff_data: Vec<FontCardData> = Vec::new();
                let mut convert_data: Vec<FontCardData> = Vec::new();

                for (orig_idx, f) in arr.iter().take(180).enumerate() {
                    let fam_raw = f.get("family").or_else(|| f.get("name")).and_then(|v| v.as_str()).unwrap_or("");
                    let display_fam = fam_raw.split(" > ").last().unwrap_or(fam_raw);
                    let src = f.get("source").and_then(|v| v.as_str()).unwrap_or("local");
                    let full_path = f.get("path").or_else(|| f.get("family")).and_then(|v| v.as_str()).unwrap_or("");
                    let fid = f.get("id").and_then(|v| v.as_str()).unwrap_or("");

                    let woff_chips: Vec<(String, String, bool)> = f
                        .get("variants")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str())
                                .map(|raw| {
                                    let lbl = format_variant(raw);
                                    let is_def = src == "google"
                                        && matches!(raw.to_ascii_lowercase().as_str(), "400" | "700" | "regular");
                                    (lbl, raw.to_string(), is_def)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if src == "google" || !woff_chips.is_empty() {
                        let cnt = woff_chips.len() as i32;
                        let v_str = woff_chips.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(" · ");
                        woff_data.push(FontCardData {
                            family_name: display_fam.to_string(),
                            variants_str: v_str,
                            source_kind: src.to_string(),
                            is_installed: false,
                            font_path: full_path.to_string(),
                            font_id: fid.to_string(),
                            card_kind: if src == "google" { "google" } else { "local" }.to_string(),
                            variants_count: cnt,
                            result_index: orig_idx as i32,
                            chips: woff_chips,
                        });
                    }

                    let conv_chips: Vec<(String, String, bool)> = f
                        .get("convert_variants")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|cv| {
                                    if let Some(s) = cv.as_str() {
                                        Some((format_variant(s), s.to_string(), false))
                                    } else {
                                        let vr = cv.get("variant").and_then(|v| v.as_str()).unwrap_or("");
                                        let ext = cv.get("ext").and_then(|v| v.as_str()).unwrap_or("");
                                        if vr.is_empty() {
                                            None
                                        } else {
                                            let lbl = if ext.is_empty() {
                                                format_variant(vr)
                                            } else {
                                                format!("{} ({})", format_variant(vr), ext.to_ascii_uppercase())
                                            };
                                            Some((lbl, vr.to_string(), false))
                                        }
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if src == "local" && !conv_chips.is_empty() {
                        let cnt = conv_chips.len() as i32;
                        let v_str = conv_chips.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(" · ");
                        convert_data.push(FontCardData {
                            family_name: display_fam.to_string(),
                            variants_str: v_str,
                            source_kind: src.to_string(),
                            is_installed: false,
                            font_path: full_path.to_string(),
                            font_id: fid.to_string(),
                            card_kind: "convert".to_string(),
                            variants_count: cnt,
                            result_index: orig_idx as i32,
                            chips: conv_chips,
                        });
                    }
                }

                let css_data = css_res.get("data").unwrap_or(&css_res);
                let css_txt = css_data
                    .get("css")
                    .and_then(|v| v.as_str())
                    .or_else(|| css_res.get("css").and_then(|v| v.as_str()))
                    .unwrap_or("")
                    .to_string();
                let inst_arr = css_data
                    .get("fonts")
                    .and_then(|v| v.as_array())
                    .or_else(|| css_res.get("installed").and_then(|v| v.as_array()))
                    .cloned()
                    .unwrap_or_default();
                let mut seen_fams = std::collections::HashSet::new();
                let mut inst_data: Vec<FontCardData> = Vec::new();
                for i in &inst_arr {
                    let fam = i.get("family").or_else(|| i.get("name")).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                    let tp = i.get("type").and_then(|v| v.as_str()).unwrap_or("local").to_string();
                    if fam.is_empty() || !seen_fams.insert((fam.clone(), tp.clone())) {
                        continue;
                    }
                    inst_data.push(FontCardData {
                        family_name: fam,
                        variants_str: String::new(),
                        source_kind: tp,
                        is_installed: true,
                        font_path: i.get("file").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        font_id: String::new(),
                        card_kind: String::new(),
                        variants_count: 0,
                        result_index: -1,
                        chips: Vec::new(),
                    });
                }

                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_font_woff_cards(ModelRc::new(VecModel::from(to_ui_rows(woff_data))));
                    win.set_pro_font_convert_cards(ModelRc::new(VecModel::from(to_ui_rows(convert_data))));
                    win.set_pro_installed_fonts(ModelRc::new(VecModel::from(to_ui_rows(inst_data))));
                    win.set_pro_fonts_css_preview(SharedString::from(if css_txt.is_empty() { "/* Chưa có nội dung fonts.css */".to_string() } else { css_txt }));
                });
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_font_reindex(move || {
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("reindexFonts", HashMap::new(), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã quét lại kho Font"), "success");
                let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_font_search(win.get_pro_font_search_query()));
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_font_toggle_variant(move |res_idx, var_idx| {
            let Some(win) = w.upgrade() else { return };
            for model in [win.get_pro_font_woff_cards(), win.get_pro_font_convert_cards()] {
                if let Some(vm) = model.as_any().downcast_ref::<VecModel<ProFontItemRow>>() {
                    for ci in 0..vm.row_count() {
                        if let Some(card) = vm.row_data(ci) {
                            if card.result_index == res_idx {
                                if let Some(vvm) = card.variants.as_any().downcast_ref::<VecModel<ProFontVariantChip>>() {
                                    if let Some(mut ch) = vvm.row_data(var_idx as usize) {
                                        ch.checked = !ch.checked;
                                        vvm.set_row_data(var_idx as usize, ch);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_font_toggle_all(move |res_idx| {
            let Some(win) = w.upgrade() else { return };
            for model in [win.get_pro_font_woff_cards(), win.get_pro_font_convert_cards()] {
                if let Some(vm) = model.as_any().downcast_ref::<VecModel<ProFontItemRow>>() {
                    for ci in 0..vm.row_count() {
                        if let Some(card) = vm.row_data(ci) {
                            if card.result_index == res_idx {
                                if let Some(vvm) = card.variants.as_any().downcast_ref::<VecModel<ProFontVariantChip>>() {
                                    let n = vvm.row_count();
                                    let all_checked = (0..n).all(|i| vvm.row_data(i).map(|c| c.checked).unwrap_or(false));
                                    for i in 0..n {
                                        if let Some(mut ch) = vvm.row_data(i) {
                                            ch.checked = !all_checked;
                                            vvm.set_row_data(i, ch);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_font_install(move |idx| {
            let (proj, cat, f) = {
                let g = st.lock().unwrap();
                (g.pro_active_project.clone(), g.pro_active_category.clone(), g.pro_font_results.get(idx as usize).cloned())
            };
            let selected_variants: Vec<String> = w
                .upgrade()
                .map(|win| {
                    let mut out = Vec::new();
                    for model in [win.get_pro_font_woff_cards(), win.get_pro_font_convert_cards()] {
                        if let Some(vm) = model.as_any().downcast_ref::<VecModel<ProFontItemRow>>() {
                            for ci in 0..vm.row_count() {
                                if let Some(card) = vm.row_data(ci) {
                                    if card.result_index == idx {
                                        for vi in 0..card.variants.row_count() {
                                            if let Some(ch) = card.variants.row_data(vi) {
                                                if ch.checked {
                                                    out.push(ch.raw_value.to_string());
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    out
                })
                .unwrap_or_default();

            if let Some(font) = f {
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    let fam_raw = font.get("family").or_else(|| font.get("name")).and_then(|v| v.as_str()).unwrap_or("");
                    let fam = fam_raw.split(" > ").last().unwrap_or(fam_raw);
                    let src = font.get("source").and_then(|v| v.as_str()).unwrap_or("local");
                    let res = if src == "google" {
                        let tokens: Vec<String> = if selected_variants.is_empty() {
                            vec!["400".to_string(), "400i".to_string(), "700".to_string(), "700i".to_string()]
                        } else {
                            selected_variants
                                .iter()
                                .map(|s| {
                                    let sl = s.trim().to_ascii_lowercase();
                                    if sl == "regular" || sl == "normal" { "400".to_string() }
                                    else if sl == "italic" { "400i".to_string() }
                                    else { sl }
                                })
                                .collect()
                        };
                        let url = format!("@import url('https://fonts.googleapis.com/css?family={}:{}&display=swap');", fam.replace(' ', "+"), tokens.join(","));
                        call_api(
                            "addGoogleFont",
                            HashMap::new(),
                            Some(json!({ "name": proj, "category": cat, "family": fam, "importUrl": url })),
                        )
                    } else {
                        let fp = font.get("path").and_then(|v| v.as_str()).unwrap_or("");
                        let fid = font.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let variants: Vec<String> = if !selected_variants.is_empty() {
                            selected_variants
                        } else {
                            font.get("variants")
                                .and_then(|v| v.as_array())
                                .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                                .unwrap_or_default()
                        };
                        call_api(
                            "installFont",
                            HashMap::new(),
                            Some(json!({ "name": proj, "category": cat, "font_family": fam, "font_path": fp, "fontId": fid, "variants": variants })),
                        )
                    };
                    let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                    show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã cài đặt Font!"), if ok { "success" } else { "error" });
                    let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_font_search(win.get_pro_font_search_query()));
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_font_download_google(move |idx| {
            let (proj, cat, f) = {
                let g = st.lock().unwrap();
                (g.pro_active_project.clone(), g.pro_active_category.clone(), g.pro_font_results.get(idx as usize).cloned())
            };
            let selected_variants: Vec<String> = w
                .upgrade()
                .map(|win| {
                    let mut out = Vec::new();
                    if let Some(vm) = win.get_pro_font_woff_cards().as_any().downcast_ref::<VecModel<ProFontItemRow>>() {
                        for ci in 0..vm.row_count() {
                            if let Some(card) = vm.row_data(ci) {
                                if card.result_index == idx {
                                    for vi in 0..card.variants.row_count() {
                                        if let Some(ch) = card.variants.row_data(vi) {
                                            if ch.checked {
                                                out.push(ch.raw_value.to_string());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    out
                })
                .unwrap_or_default();
            if selected_variants.is_empty() {
                show_toast(&w, "Vui lòng chọn ít nhất một biến thể để tải về!", "warn");
                return;
            }
            let Some(font) = f else { return };
            let fam = font.get("family").or_else(|| font.get("name")).and_then(|v| v.as_str()).unwrap_or("").to_string();
            if fam.is_empty() { return; }
            let w_bg = w.clone();
            show_toast(&w_bg, &format!("Đang tải {} biến thể \"{}\" về Website...", selected_variants.len(), fam), "info");
            std::thread::spawn(move || {
                let slug = fam.trim().to_lowercase().replace(' ', "-");
                let slug_clean: String = slug.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                let client = reqwest::blocking::Client::builder()
                    .timeout(std::time::Duration::from_secs(20))
                    .build()
                    .unwrap_or_else(|_| reqwest::blocking::Client::new());
                let meta_url = format!("https://gwfh.mranftl.com/api/fonts/{}?subsets=latin,vietnamese", slug);
                let mut saved_groups = 0usize;
                if let Ok(resp) = client.get(&meta_url).send() {
                    if let Ok(meta) = resp.json::<Value>() {
                        let variants_arr = meta.get("variants").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                        for tok in &selected_variants {
                            let sl = tok.trim().to_ascii_lowercase();
                            let norm_tok = if sl == "regular" || sl == "normal" { "400".to_string() } else if sl == "italic" { "400i".to_string() } else { sl };
                            let is_ital = norm_tok.ends_with('i');
                            let weight: String = norm_tok.chars().filter(|c| c.is_ascii_digit()).collect();
                            let weight = if weight.is_empty() { "400".to_string() } else { weight };
                            let style = if is_ital { "italic" } else { "normal" };
                            let matched = variants_arr.iter().find(|v| {
                                let vid = v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_lowercase();
                                let vw = v.get("fontWeight").and_then(|x| x.as_str()).unwrap_or("");
                                let vs = v.get("fontStyle").and_then(|x| x.as_str()).unwrap_or("normal").to_lowercase();
                                (vw == weight && vs == style) || vid == norm_tok || (norm_tok == "400" && vid == "regular") || (norm_tok == "400i" && vid == "italic")
                            });
                            if let Some(m) = matched {
                                if let Some(w2_url) = m.get("woff2").and_then(|v| v.as_str()) {
                                    if let Ok(f_resp) = client.get(w2_url).send() {
                                        if let Ok(bytes) = f_resp.bytes() {
                                            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                                            let suffix = if is_ital { format!("{}italic", weight) } else { weight.clone() };
                                            let fname = format!("{}-{}.woff2", slug_clean, suffix);
                                            let res = call_api(
                                                "installConvertedFonts",
                                                HashMap::from([("name".to_string(), proj.clone()), ("category".to_string(), cat.clone())]),
                                                Some(json!({
                                                    "fontFamily": fam,
                                                    "fontWeight": weight,
                                                    "fontStyle": style,
                                                    "files": [{ "fileName": fname, "data": b64, "ext": "woff2" }]
                                                })),
                                            );
                                            if res.get("status").and_then(|v| v.as_str()) == Some("success") {
                                                saved_groups += 1;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if saved_groups > 0 {
                    show_toast(&w_bg, &format!("Đã tải {} biến thể \"{}\" vào assets/fonts/!", saved_groups, fam), "success");
                    let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_font_search(win.get_pro_font_search_query()));
                } else {
                    show_toast(&w_bg, &format!("Không tải được file woff2 cho \"{}\", hãy thử Nhúng @import Online!", fam), "error");
                }
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_font_remove(move |fam| {
            let fam_s = fam.to_string();
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("removeFont", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("font_family".to_string(), fam_s)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã gỡ Font"), "info");
                let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_font_search(win.get_pro_font_search_query()));
            });
        });
    }

    // Sub-tab 4: WebP
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_webp_scan(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let res = call_api("listProjectImages", HashMap::from([("name".to_string(), proj.clone()), ("category".to_string(), cat.clone())]), None);
                let mut imgs = res.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                if let Some(p_info) = rbw_pro_backend::find_project(&proj, Some(&cat)) {
                    let p_root = std::path::Path::new(&p_info.path);
                    let pub_dir = p_root.join("public/assets/images/images");
                    let base = if pub_dir.is_dir() { pub_dir } else { p_root.join("assets/images/images") };
                    for item in &mut imgs {
                        if let Some(obj) = item.as_object_mut() {
                            if obj.get("abs_path").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                                let fname = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
                                if !fname.is_empty() {
                                    obj.insert("abs_path".to_string(), Value::String(base.join(fname).to_string_lossy().to_string()));
                                }
                            }
                        }
                    }
                }
                let sel = vec![false; imgs.len()];
                {
                    let mut g = st_bg.lock().unwrap();
                    g.pro_webp_images = imgs.clone();
                    g.pro_webp_selected = sel.clone();
                }
                let w_ui = w_bg.clone();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    let (rows, paths) = push_image_list_rows(&imgs, &sel);
                    win.set_pro_webp_images(ModelRc::new(VecModel::from(rows)));
                    spawn_async_thumbs(w_ui, paths, "webp", Arc::new(AtomicBool::new(false)));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_webp_toggle_item(move |idx| {
            let mut g = st.lock().unwrap();
            if let Some(b) = g.pro_webp_selected.get_mut(idx as usize) { *b = !*b; }
            let (rows, _) = push_image_list_rows(&g.pro_webp_images, &g.pro_webp_selected);
            drop(g);
            if let Some(win) = w.upgrade() { win.set_pro_webp_images(ModelRc::new(VecModel::from(rows))); }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_webp_toggle_all(move || {
            let mut g = st.lock().unwrap();
            let any_unselected = g.pro_webp_selected.iter().any(|&b| !b);
            for b in &mut g.pro_webp_selected { *b = any_unselected; }
            let (rows, _) = push_image_list_rows(&g.pro_webp_images, &g.pro_webp_selected);
            drop(g);
            if let Some(win) = w.upgrade() { win.set_pro_webp_images(ModelRc::new(VecModel::from(rows))); }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_webp_convert(move || {
            if let Some(win) = w.upgrade() {
                let q = win.get_pro_webp_quality().round() as u8;
                let deep = win.get_pro_webp_replace_orig();
                let (proj, cat, selected_files) = {
                    let g = st.lock().unwrap();
                    let files: Vec<String> = g.pro_webp_selected.iter().enumerate().filter(|(_, &b)| b)
                        .filter_map(|(i, _)| g.pro_webp_images.get(i)?.get("rel_path")?.as_str().map(|s| s.to_string()))
                        .collect();
                    (g.pro_active_project.clone(), g.pro_active_category.clone(), files)
                };
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    if selected_files.is_empty() {
                        let res = call_api("convertProjectImages", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("quality".to_string(), q.to_string()), ("deep".to_string(), deep.to_string())]), None);
                        show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã chuyển WebP"), "success");
                    } else {
                        for f in &selected_files {
                            let _ = call_api("convertSingleImage", HashMap::from([("name".to_string(), proj.clone()), ("category".to_string(), cat.clone()), ("file".to_string(), f.clone()), ("quality".to_string(), q.to_string()), ("deep".to_string(), deep.to_string())]), None);
                        }
                        show_toast(&w_bg, &format!("Đã chuyển {} ảnh sang WebP!", selected_files.len()), "success");
                    }
                    let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_webp_scan());
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_webp_undo(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("undoAllImages", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã hoàn tác WebP"), "info");
                let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_webp_scan());
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_webp_convert_single(move |file| {
            let file_s = file.to_string();
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            if let Some(win) = w.upgrade() {
                let q = win.get_pro_webp_quality().round() as u8;
                let deep = win.get_pro_webp_replace_orig();
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    let res = call_api("convertSingleImage", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("file".to_string(), file_s), ("quality".to_string(), q.to_string()), ("deep".to_string(), deep.to_string())]), None);
                    let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                    show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã convert WebP"), if ok { "success" } else { "error" });
                    let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_webp_scan());
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_webp_undo_single(move |file| {
            let file_s = file.to_string();
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("undoSingleImage", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("file".to_string(), file_s)]), None);
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã hoàn tác ảnh"), if ok { "info" } else { "error" });
                let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_webp_scan());
            });
        });
    }

    // Sub-tab 5: Trim
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_trim_scan(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let res = call_api("listProjectTrimImages", HashMap::from([("name".to_string(), proj.clone()), ("category".to_string(), cat.clone())]), None);
                let mut imgs = res.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                if let Some(p_info) = rbw_pro_backend::find_project(&proj, Some(&cat)) {
                    let p_root = std::path::Path::new(&p_info.path);
                    let pub_dir = p_root.join("public/assets/images/images");
                    let base = if pub_dir.is_dir() { pub_dir } else { p_root.join("assets/images/images") };
                    for item in &mut imgs {
                        if let Some(obj) = item.as_object_mut() {
                            if obj.get("abs_path").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                                let fname = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
                                if !fname.is_empty() {
                                    obj.insert("abs_path".to_string(), Value::String(base.join(fname).to_string_lossy().to_string()));
                                }
                            }
                        }
                    }
                }
                let sel = vec![false; imgs.len()];
                {
                    let mut g = st_bg.lock().unwrap();
                    g.pro_trim_images = imgs.clone();
                    g.pro_trim_selected = sel.clone();
                }
                let predecoded = predecode_thumbs_batch(&imgs, 80);
                let w_ui = w_bg.clone();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    let (rows, paths) = push_image_list_rows_with_predecoded(&imgs, &sel, &predecoded);
                    win.set_pro_trim_images(ModelRc::new(VecModel::from(rows)));
                    win.set_pro_trim_selected_count(0);
                    if !paths.is_empty() {
                        spawn_async_thumbs(w_ui, paths, "trim", Arc::new(AtomicBool::new(false)));
                    }
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_trim_toggle_item(move |idx| {
            let mut g = st.lock().unwrap();
            let mut new_val = false;
            if let Some(b) = g.pro_trim_selected.get_mut(idx as usize) {
                *b = !*b;
                new_val = *b;
            }
            let cnt = g.pro_trim_selected.iter().filter(|&&b| b).count() as i32;
            drop(g);
            if let Some(win) = w.upgrade() {
                win.set_pro_trim_selected_count(cnt);
                let model = win.get_pro_trim_images();
                if let Some(mut row) = slint::Model::row_data(&model, idx as usize) {
                    row.is_selected = new_val;
                    slint::Model::set_row_data(&model, idx as usize, row);
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_trim_toggle_all(move || {
            let mut g = st.lock().unwrap();
            let any_unselected = g.pro_trim_selected.iter().any(|&b| !b);
            for b in &mut g.pro_trim_selected { *b = any_unselected; }
            let cnt = if any_unselected { g.pro_trim_selected.len() as i32 } else { 0 };
            drop(g);
            if let Some(win) = w.upgrade() {
                win.set_pro_trim_selected_count(cnt);
                let model = win.get_pro_trim_images();
                for i in 0..slint::Model::row_count(&model) {
                    if let Some(mut row) = slint::Model::row_data(&model, i) {
                        row.is_selected = any_unselected;
                        slint::Model::set_row_data(&model, i, row);
                    }
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_trim_run(move || {
            if let Some(win) = w.upgrade() {
                let tol = win.get_pro_trim_tolerance().round() as i32;
                let (proj, cat, files) = {
                    let g = st.lock().unwrap();
                    let fs: Vec<String> = g.pro_trim_selected.iter().enumerate().filter(|(_, &b)| b)
                        .filter_map(|(i, _)| {
                            let item = g.pro_trim_images.get(i)?;
                            item.get("rel_path")
                                .or_else(|| item.get("name"))
                                .or_else(|| item.get("file"))
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string())
                        })
                        .collect();
                    (g.pro_active_project.clone(), g.pro_active_category.clone(), fs)
                };
                if files.is_empty() {
                    show_toast(&w, "Chọn ít nhất 1 ảnh cần Trim", "warn");
                    return;
                }
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    let res = call_api("trimProjectImages", HashMap::new(), Some(json!({ "name": proj, "category": cat, "files": files, "tolerance": tol })));
                    show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã Trim ảnh!"), "success");
                    let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_trim_scan());
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_trim_undo(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("undoAllTrimImages", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("all".to_string(), "true".to_string())]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã hoàn tác Trim"), "info");
                let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_trim_scan());
            });
        });
    }

    // Sub-tab 6: Auto Media (Map ảnh)
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_am_scan(move |main_key| {
            let mk = main_key.to_string();
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                struct AmImgPrep {
                    file_name: String,
                    dimensions: String,
                    size_str: String,
                    status_badge: String,
                    thumb: Option<(u32, u32, Vec<u8>)>,
                }
                struct AmGroupPrep {
                    group_key: String,
                    group_title: String,
                    table_name: String,
                    ratio_str: String,
                    images: Vec<AmImgPrep>,
                }

                let res = call_endpoint(
                    "scan_images.php",
                    HashMap::from([("project".to_string(), proj), ("category".to_string(), cat), ("main_key".to_string(), mk.clone())]),
                    None,
                );
                let source_dir = res.get("source_dir").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let groups: Vec<Value> = if let Some(arr) = res.get("groups").and_then(|v| v.as_array()) {
                    arr.clone()
                } else if let Some(obj) = res.get("groups").and_then(|v| v.as_object()) {
                    let sub_info = res.get("sub_info").and_then(|v| v.as_object());
                    let sub_ratios = res.get("sub_ratios").and_then(|v| v.as_object());
                    obj.iter()
                        .map(|(k, imgs_val)| {
                            let info = sub_info.and_then(|m| m.get(k));
                            let title = info
                                .and_then(|i| i.get("title"))
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.is_empty())
                                .unwrap_or(k);
                            let kind = info
                                .and_then(|i| i.get("kind"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("photo");
                            let ratio_text = sub_ratios
                                .and_then(|m| m.get(k))
                                .and_then(|v| v.as_array())
                                .and_then(|a| {
                                    let w = a.first()?.as_u64()?;
                                    let h = a.get(1)?.as_u64()?;
                                    Some(format!("{}×{}", w, h))
                                })
                                .unwrap_or_default();
                            json!({
                                "sub_type": k,
                                "title": title,
                                "table": kind,
                                "ratio_text": ratio_text,
                                "images": imgs_val,
                            })
                        })
                        .collect()
                } else {
                    Vec::new()
                };

                {
                    let mut g = st_bg.lock().unwrap();
                    g.pro_am_groups = groups.clone();
                    g.pro_am_selected = vec![false; groups.len()];
                }

                let mut total_cnt: i32 = 0;
                let preps: Vec<AmGroupPrep> = groups
                    .iter()
                    .map(|gr| {
                        let imgs = gr.get("images").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                        total_cnt += imgs.len() as i32;
                        let img_preps: Vec<AmImgPrep> = imgs
                            .iter()
                            .map(|im| {
                                let file = im.get("file").and_then(|v| v.as_str()).unwrap_or("");
                                let iw = im.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
                                let ih = im.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
                                let sz = im.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                                let match_src = im.get("match_source").and_then(|v| v.as_str()).unwrap_or("");
                                let thumb = if !source_dir.is_empty() && !file.is_empty() {
                                    let p = std::path::Path::new(&source_dir).join(file);
                                    crate::app_state::decode_thumbnail_rgba(&p)
                                } else {
                                    None
                                };
                                AmImgPrep {
                                    file_name: file.to_string(),
                                    dimensions: format!("{}×{}", iw, ih),
                                    size_str: format_bytes_human(sz),
                                    status_badge: match_src.to_string(),
                                    thumb,
                                }
                            })
                            .collect();
                        AmGroupPrep {
                            group_key: gr.get("sub_type").or_else(|| gr.get("key")).and_then(|v| v.as_str()).unwrap_or("").to_string(),
                            group_title: gr.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                            table_name: gr.get("table").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                            ratio_str: gr.get("ratio_text").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                            images: img_preps,
                        }
                    })
                    .collect();

                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    let rows: Vec<ProMediaGroupRow> = preps
                        .into_iter()
                        .map(|gp| {
                            let cnt = gp.images.len() as i32;
                            let img_rows: Vec<ProImageItemRow> = gp
                                .images
                                .into_iter()
                                .map(|im| {
                                    let (thumb_img, has_thumb) = match im.thumb {
                                        Some((tw, th, rgba)) => (
                                            Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(&rgba, tw, th)),
                                            true,
                                        ),
                                        None => (Image::default(), false),
                                    };
                                    let ext = im.file_name.rsplit('.').next().unwrap_or("").to_uppercase();
                                    ProImageItemRow {
                                        file_name: SharedString::from(im.file_name),
                                        rel_path: SharedString::default(),
                                        ext_str: SharedString::from(ext),
                                        dimensions: SharedString::from(im.dimensions),
                                        size_str: SharedString::from(im.size_str),
                                        status_badge: SharedString::from(im.status_badge),
                                        has_backup: false,
                                        is_selected: false,
                                        thumb_img,
                                        has_thumb,
                                    }
                                })
                                .collect();
                            ProMediaGroupRow {
                                group_key: SharedString::from(gp.group_key),
                                group_title: SharedString::from(gp.group_title),
                                table_name: SharedString::from(gp.table_name),
                                ratio_str: SharedString::from(gp.ratio_str),
                                matched_count: cnt,
                                files_preview: SharedString::default(),
                                is_selected: false,
                                images: ModelRc::new(VecModel::from(img_rows)),
                            }
                        })
                        .collect();
                    win.set_pro_am_main_key(SharedString::from(mk));
                    win.set_pro_am_groups(ModelRc::new(VecModel::from(rows)));
                    win.set_pro_am_total_count(total_cnt);
                    win.set_pro_am_selected_count(0);
                });
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_am_toggle_image(move |gidx, img_idx| {
            let Some(win) = w.upgrade() else { return; };
            let groups = win.get_pro_am_groups();
            let gi = gidx as usize;
            let ii = img_idx as usize;
            let Some(mut grp) = groups.row_data(gi) else { return; };
            if let Some(mut img) = grp.images.row_data(ii) {
                img.is_selected = !img.is_selected;
                grp.images.set_row_data(ii, img);
            }
            let total_in_grp = grp.images.row_count();
            let all_checked = total_in_grp > 0 && (0..total_in_grp).all(|k| grp.images.row_data(k).map(|x| x.is_selected).unwrap_or(false));
            grp.is_selected = all_checked;
            groups.set_row_data(gi, grp);

            let mut sel_cnt: i32 = 0;
            for g in 0..groups.row_count() {
                if let Some(gr) = groups.row_data(g) {
                    for k in 0..gr.images.row_count() {
                        if gr.images.row_data(k).map(|x| x.is_selected).unwrap_or(false) {
                            sel_cnt += 1;
                        }
                    }
                }
            }
            win.set_pro_am_selected_count(sel_cnt);
        });
    }
    {
        let w = weak.clone();
        win.on_pro_am_toggle_group(move |idx| {
            let Some(win) = w.upgrade() else { return; };
            let groups = win.get_pro_am_groups();
            let gi = idx as usize;
            let Some(mut grp) = groups.row_data(gi) else { return; };
            let target = !grp.is_selected;
            for k in 0..grp.images.row_count() {
                if let Some(mut img) = grp.images.row_data(k) {
                    img.is_selected = target;
                    grp.images.set_row_data(k, img);
                }
            }
            grp.is_selected = target && grp.images.row_count() > 0;
            groups.set_row_data(gi, grp);

            let mut sel_cnt: i32 = 0;
            for g in 0..groups.row_count() {
                if let Some(gr) = groups.row_data(g) {
                    for k in 0..gr.images.row_count() {
                        if gr.images.row_data(k).map(|x| x.is_selected).unwrap_or(false) {
                            sel_cnt += 1;
                        }
                    }
                }
            }
            win.set_pro_am_selected_count(sel_cnt);
        });
    }
    {
        let w = weak.clone();
        win.on_pro_am_toggle_all(move || {
            let Some(win) = w.upgrade() else { return; };
            let groups = win.get_pro_am_groups();
            let mut any_unselected = false;
            for g in 0..groups.row_count() {
                if let Some(gr) = groups.row_data(g) {
                    for k in 0..gr.images.row_count() {
                        if !gr.images.row_data(k).map(|x| x.is_selected).unwrap_or(false) {
                            any_unselected = true;
                            break;
                        }
                    }
                }
                if any_unselected { break; }
            }
            let mut sel_cnt: i32 = 0;
            for g in 0..groups.row_count() {
                if let Some(mut gr) = groups.row_data(g) {
                    let cnt = gr.images.row_count();
                    for k in 0..cnt {
                        if let Some(mut img) = gr.images.row_data(k) {
                            img.is_selected = any_unselected;
                            if any_unselected { sel_cnt += 1; }
                            gr.images.set_row_data(k, img);
                        }
                    }
                    gr.is_selected = any_unselected && cnt > 0;
                    groups.set_row_data(g, gr);
                }
            }
            win.set_pro_am_selected_count(sel_cnt);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_am_execute(move || {
            let Some(win) = w.upgrade() else { return; };
            let mk = win.get_pro_am_main_key().to_string();
            let mk = if mk.is_empty() { "type-photo".to_string() } else { mk };
            let mut flat_imgs = Vec::new();
            let groups = win.get_pro_am_groups();
            for g in 0..groups.row_count() {
                if let Some(gr) = groups.row_data(g) {
                    let sub = gr.group_key.to_string();
                    for k in 0..gr.images.row_count() {
                        if let Some(im) = gr.images.row_data(k) {
                            if im.is_selected {
                                flat_imgs.push(json!({ "file": im.file_name.as_str(), "sub_type": sub }));
                            }
                        }
                    }
                }
            }
            let (proj, cat) = {
                let g = st.lock().unwrap();
                (g.pro_active_project.clone(), g.pro_active_category.clone())
            };
            if flat_imgs.is_empty() {
                show_toast(&w, "Không có ảnh nào được chọn để Map", "warn");
                return;
            }
            let w_bg = w.clone();
            let mk_after = mk.clone();
            std::thread::spawn(move || {
                let res = call_endpoint(
                    "auto_update.php",
                    HashMap::new(),
                    Some(json!({ "project_name": proj, "category": cat, "main_key": mk, "images": flat_imgs })),
                );
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã Map ảnh vào DB!");
                show_toast(&w_bg, msg, if ok { "success" } else { "error" });
                if ok {
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        win.invoke_pro_am_scan(SharedString::from(mk_after));
                    });
                }
            });
        });
    }

    // Sub-tab 7: Seed Data
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_seed_load_types(move |mk, force| load_seed_types_internal(w.clone(), Arc::clone(&st), mk.to_string(), force));
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_seed_select_subtype(move |sub| {
            let sub_s = sub.to_string();
            let (imgs, chosen) = {
                let g = st.lock().unwrap();
                (g.pro_seed_images.clone(), g.pro_seed_selected.get(&sub_s).cloned().unwrap_or_default())
            };
            if let Some(win) = w.upgrade() {
                win.set_pro_seed_active_subtype(SharedString::from(sub_s));
                let model = win.get_pro_seed_images();
                if slint::Model::row_count(&model) == imgs.len() {
                    for (idx, i) in imgs.iter().enumerate() {
                        let fname = i.get("name").or_else(|| i.get("file")).and_then(|v| v.as_str()).unwrap_or("");
                        let is_sel = chosen.iter().any(|c| c == fname);
                        if let Some(mut row) = slint::Model::row_data(&model, idx) {
                            if row.is_selected != is_sel {
                                row.is_selected = is_sel;
                                slint::Model::set_row_data(&model, idx, row);
                            }
                        }
                    }
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_seed_scan_folder(move |folder, _| load_seed_folder_internal(w.clone(), Arc::clone(&st), folder.to_string()));
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_seed_toggle_image(move |idx| {
            if let Some(win) = w.upgrade() {
                let active_sub = win.get_pro_seed_active_subtype().to_string();
                if active_sub.is_empty() {
                    show_toast(&w, "Chọn một sub-type ở cột trái trước", "warn");
                    return;
                }
                let mut g = st.lock().unwrap();
                if let Some(img) = g.pro_seed_images.get(idx as usize).cloned() {
                    let fname = img.get("name").or_else(|| img.get("file")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let list = g.pro_seed_selected.entry(active_sub.clone()).or_default();
                    let now_selected;
                    if let Some(pos) = list.iter().position(|x| x == &fname) {
                        list.remove(pos);
                        now_selected = false;
                    } else {
                        list.push(fname);
                        now_selected = true;
                    }
                    let sel_len = list.len() as i32;
                    drop(g);
                    let model = win.get_pro_seed_images();
                    if let Some(mut row) = slint::Model::row_data(&model, idx as usize) {
                        row.is_selected = now_selected;
                        slint::Model::set_row_data(&model, idx as usize, row);
                    }
                    let sub_model = win.get_pro_seed_subtypes();
                    for i in 0..slint::Model::row_count(&sub_model) {
                        if let Some(mut srow) = slint::Model::row_data(&sub_model, i) {
                            if srow.sub_key == active_sub {
                                srow.selected_count = sel_len;
                                slint::Model::set_row_data(&sub_model, i, srow);
                                break;
                            }
                        }
                    }
                }
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_seed_ai_browse(move || {
            if let Some(f) = rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg", "webp"]).pick_file() {
                let path_str = f.to_string_lossy().to_string();
                let fname = f.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                let thumb = crate::app_state::decode_thumbnail_rgba(&f);
                if let Some(win) = w.upgrade() {
                    win.set_modal_seed_ai_image_path(SharedString::from(path_str));
                    win.set_modal_seed_ai_filename(SharedString::from(fname));
                    if let Some((tw, th, rgba)) = thumb {
                        win.set_modal_seed_ai_preview_img(Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(&rgba, tw, th)));
                        win.set_modal_seed_ai_has_preview(true);
                    } else {
                        win.set_modal_seed_ai_has_preview(false);
                    }
                }
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_seed_ai_paste(move || {
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let ps = r#"Add-Type -AssemblyName System.Windows.Forms; if ([System.Windows.Forms.Clipboard]::ContainsImage()) { $img = [System.Windows.Forms.Clipboard]::GetImage(); $p = [System.IO.Path]::Combine([System.IO.Path]::GetTempPath(), 'rbw_seed_paste.png'); $img.Save($p, [System.Drawing.Imaging.ImageFormat]::Png); Write-Output $p }"#;
                let out = std::process::Command::new("powershell")
                    .args(["-NoProfile", "-STA", "-Command", ps])
                    .output();
                if let Ok(o) = out {
                    let pasted = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    if !pasted.is_empty() && std::path::Path::new(&pasted).exists() {
                        let thumb = crate::app_state::decode_thumbnail_rgba(std::path::Path::new(&pasted));
                        let _ = w_bg.upgrade_in_event_loop(move |win| {
                            win.set_modal_seed_ai_image_path(SharedString::from(pasted));
                            win.set_modal_seed_ai_filename(SharedString::from("pasted_figma_design.png"));
                            if let Some((tw, th, rgba)) = thumb {
                                win.set_modal_seed_ai_preview_img(Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(&rgba, tw, th)));
                                win.set_modal_seed_ai_has_preview(true);
                            } else {
                                win.set_modal_seed_ai_has_preview(false);
                            }
                        });
                        show_toast(&w_bg, "Đã dán ảnh design từ clipboard!", "info");
                        return;
                    }
                }
                show_toast(&w_bg, "Không tìm thấy ảnh trong Clipboard", "warn");
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_seed_ai_clear(move || {
            if let Some(win) = w.upgrade() {
                win.set_modal_seed_ai_image_path(SharedString::default());
                win.set_modal_seed_ai_filename(SharedString::default());
                win.set_modal_seed_ai_has_preview(false);
                win.set_modal_seed_ai_preview_img(Image::default());
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_seed_run(move |use_ai| {
            if let Some(win) = w.upgrade() {
                let mk = win.get_pro_seed_main_key().to_string();
                let seed_count = win.get_pro_seed_record_count().trim().parse::<u64>().unwrap_or(5);
                let cat_count = win.get_pro_seed_cat_count().trim().parse::<u64>().unwrap_or(3);
                let folder = win.get_pro_seed_folder().to_string();
                let design_img_path = win.get_modal_seed_ai_image_path().to_string();
                let ai_prompt = win.get_modal_seed_ai_prompt().to_string();
                let model_label = win.get_modal_seed_ai_model().to_string();
                let ai_model = if model_label.contains("3.5") {
                    "gemini-3.5-flash-lite"
                } else if model_label.contains("3.0") || model_label.contains("3-flash") {
                    "gemini-3-flash-preview"
                } else if model_label.contains("2.5 Flash Lite") {
                    "gemini-2.5-flash-lite"
                } else if model_label.contains("2.5 Flash") {
                    "gemini-2.5-flash"
                } else {
                    "gemini-3.6-flash"
                };
                if use_ai {
                    win.set_active_modal(SharedString::from(""));
                }
                let (proj, cat, mut sub_map) = {
                    let g = st.lock().unwrap();
                    (g.pro_active_project.clone(), g.pro_active_category.clone(), g.pro_seed_selected.clone())
                };
                if sub_map.is_empty() {
                    let active_sub = win.get_pro_seed_active_subtype().to_string();
                    if !active_sub.is_empty() {
                        sub_map.insert(active_sub, Vec::new());
                    }
                }
                let sub_json: Map<String, Value> = sub_map.into_iter().map(|(k, v)| (k, json!(v))).collect();
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                show_toast(&w_bg, if use_ai { "AI đang phân tích Design & tạo dữ liệu mẫu..." } else { "Đang tạo dữ liệu mẫu..." }, "info");
                std::thread::spawn(move || {
                    let res = call_endpoint(
                        "seed_images.php",
                        HashMap::from([("action".to_string(), "seed".to_string())]),
                        Some(json!({
                            "project_name": proj,
                            "category": cat,
                            "main_key": mk.clone(),
                            "seed_count": seed_count,
                            "seed_cat_count": cat_count,
                            "folder": folder,
                            "use_ai": use_ai,
                            "ai_model": ai_model,
                            "ai_prompt": ai_prompt,
                            "design_image": design_img_path,
                            "sub_types": Value::Object(sub_json),
                        })),
                    );
                    let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Hoàn tất Seed Data!");
                    show_toast(&w_bg, msg, if ok { "success" } else { "error" });
                    load_seed_types_internal(w_bg, st_bg, mk, true);
                });
            }
        });
    }

    // Sub-tab 8: File Manager
    let fm_tree_children: Arc<std::sync::Mutex<HashMap<String, Vec<(String, String)>>>> =
        Arc::new(std::sync::Mutex::new(HashMap::new()));
    let fm_tree_expanded: Arc<std::sync::Mutex<std::collections::HashSet<String>>> =
        Arc::new(std::sync::Mutex::new(std::collections::HashSet::from(["/".to_string()])));

    fn build_fm_tree_rows(
        children_map: &HashMap<String, Vec<(String, String)>>,
        expanded_set: &std::collections::HashSet<String>,
        active_path: &str,
    ) -> Vec<ProFmTreeRow> {
        fn walk(
            path: &str,
            name: &str,
            depth: i32,
            children_map: &HashMap<String, Vec<(String, String)>>,
            expanded_set: &std::collections::HashSet<String>,
            active_path: &str,
            out: &mut Vec<ProFmTreeRow>,
        ) {
            let expanded = expanded_set.contains(path);
            let kids = children_map.get(path);
            out.push(ProFmTreeRow {
                node_name: SharedString::from(name),
                node_path: SharedString::from(path),
                depth,
                expanded,
                has_children: kids.map(|v| !v.is_empty()).unwrap_or(true),
                is_active: path == active_path,
            });
            if expanded {
                if let Some(list) = kids {
                    for (cname, cpath) in list {
                        walk(cpath, cname, depth + 1, children_map, expanded_set, active_path, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk("/", "/", 0, children_map, expanded_set, active_path, &mut out);
        out
    }

    {
        let w = weak.clone();
        let ch = Arc::clone(&fm_tree_children);
        let ex = Arc::clone(&fm_tree_expanded);
        win.on_pro_fm_set_env(move |env| {
            ch.lock().unwrap().clear();
            {
                let mut ex_g = ex.lock().unwrap();
                ex_g.clear();
                ex_g.insert("/".to_string());
            }
            if let Some(win) = w.upgrade() {
                win.set_pro_fm_env(env);
                win.set_pro_fm_current_path(SharedString::from("/"));
                win.set_pro_fm_crumbs(vec_str_model(Vec::new()));
                win.set_pro_fm_editor_path(SharedString::from(""));
                win.set_pro_fm_editor_content(SharedString::from(""));
                win.invoke_pro_fm_list(SharedString::from("/"));
                win.invoke_pro_fm_load_tree();
            }
        });
    }
    fn format_fm_entry_row(e: &Value) -> ProHostFileRow {
        let is_dir = e.get("is_dir").or_else(|| e.get("isDir")).and_then(|v| v.as_bool()).unwrap_or(false)
            || e.get("type").and_then(|v| v.as_str()) == Some("dir");
        let size_str = e
            .get("size_formatted")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                if is_dir {
                    "—".to_string()
                } else {
                    let sz = e.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                    if sz < 1024 {
                        format!("{} B", sz)
                    } else if sz < 1024 * 1024 {
                        format!("{:.1} KB", sz as f64 / 1024.0)
                    } else if sz < 1024 * 1024 * 1024 {
                        format!("{:.1} MB", sz as f64 / (1024.0 * 1024.0))
                    } else {
                        format!("{:.2} GB", sz as f64 / (1024.0 * 1024.0 * 1024.0))
                    }
                }
            });
        let modified = e
            .get("modified")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                let mt = e.get("mtime").and_then(|v| v.as_i64()).unwrap_or(0);
                if mt > 0 {
                    chrono::DateTime::from_timestamp(mt, 0)
                        .map(|dt| dt.with_timezone(&chrono::Local).format("%d/%m/%Y %H:%M").to_string())
                        .unwrap_or_default()
                } else {
                    String::new()
                }
            });
        ProHostFileRow {
            entry_name: SharedString::from(e.get("name").and_then(|v| v.as_str()).unwrap_or("")),
            entry_path: SharedString::from(e.get("path").and_then(|v| v.as_str()).unwrap_or("")),
            is_dir,
            size_str: SharedString::from(size_str),
            modified: SharedString::from(modified),
            sync_badge: SharedString::from(""),
            is_selected: false,
        }
    }

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_fm_search(move |q| {
            let ql = q.to_string().trim().to_lowercase();
            let arr = st.lock().unwrap().pro_fm_entries.clone();
            let rows: Vec<ProHostFileRow> = arr.iter().filter(|e| {
                if ql.is_empty() { return true; }
                e.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase().contains(&ql)
            }).map(format_fm_entry_row).collect();
            if let Some(win) = w.upgrade() {
                win.set_pro_fm_entries(ModelRc::new(VecModel::from(rows)));
                win.set_pro_fm_selected_count(0);
                win.set_pro_fm_select_all(false);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ch = Arc::clone(&fm_tree_children);
        let ex = Arc::clone(&fm_tree_expanded);
        win.on_pro_fm_list(move |path| {
            let p = path.to_string();
            let env = w.upgrade().map(|win| win.get_pro_fm_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            let ch_bg = Arc::clone(&ch);
            let ex_bg = Arc::clone(&ex);
            std::thread::spawn(move || {
                let res = call_api("fmList", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("path".to_string(), p.clone()), ("env".to_string(), env)]), None);
                if res.get("status").and_then(|v| v.as_str()) != Some("success") {
                    if let Some(err_msg) = res.get("message").and_then(|v| v.as_str()) {
                        if !err_msg.is_empty() {
                            show_toast(&w_bg, err_msg, "error");
                        }
                    }
                }
                let arr = res.get("data").or_else(|| res.get("files")).and_then(|v| v.as_array()).cloned().unwrap_or_default();
                { st_bg.lock().unwrap().pro_fm_entries = arr.clone(); }
                let mut dir_kids = Vec::new();
                let rows: Vec<ProHostFileRow> = arr.iter().map(|e| {
                    let is_dir = e.get("is_dir").or_else(|| e.get("isDir")).and_then(|v| v.as_bool()).unwrap_or(false) || e.get("type").and_then(|v| v.as_str()) == Some("dir");
                    let name = e.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let ep = e.get("path").and_then(|v| v.as_str()).unwrap_or("");
                    if is_dir && !name.is_empty() && !ep.is_empty() {
                        dir_kids.push((name.to_string(), ep.to_string()));
                    }
                    format_fm_entry_row(e)
                }).collect();
                {
                    ch_bg.lock().unwrap().insert(p.clone(), dir_kids);
                }
                let tree_rows = {
                    let ch_g = ch_bg.lock().unwrap();
                    let ex_g = ex_bg.lock().unwrap();
                    build_fm_tree_rows(&ch_g, &ex_g, &p)
                };
                let crumbs: Vec<String> = p
                    .replace('\\', "/")
                    .split('/')
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.to_string())
                    .collect();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_fm_current_path(SharedString::from(p));
                    win.set_pro_fm_crumbs(vec_str_model(crumbs));
                    win.set_pro_fm_entries(ModelRc::new(VecModel::from(rows)));
                    win.set_pro_fm_tree(ModelRc::new(VecModel::from(tree_rows)));
                    win.set_pro_fm_selected_count(0);
                    win.set_pro_fm_select_all(false);
                });
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_fm_list_crumb(move |idx| {
            if let Some(win) = w.upgrade() {
                let cur = win.get_pro_fm_current_path().to_string();
                let parts: Vec<&str> = cur.split('/').filter(|s| !s.trim().is_empty()).collect();
                let target = if idx < 0 || parts.is_empty() {
                    "/".to_string()
                } else {
                    let end = ((idx as usize) + 1).min(parts.len());
                    format!("/{}", parts[..end].join("/"))
                };
                win.invoke_pro_fm_list(SharedString::from(target));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ch = Arc::clone(&fm_tree_children);
        let ex = Arc::clone(&fm_tree_expanded);
        win.on_pro_fm_load_tree(move || {
            let env = w.upgrade().map(|win| win.get_pro_fm_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let cur = w.upgrade().map(|win| win.get_pro_fm_current_path().to_string()).unwrap_or_else(|| "/".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let ch_bg = Arc::clone(&ch);
            let ex_bg = Arc::clone(&ex);
            std::thread::spawn(move || {
                let res = call_api("fmList", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("path".to_string(), "/".to_string()), ("env".to_string(), env)]), None);
                let arr = res.get("data").or_else(|| res.get("files")).and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let mut kids = Vec::new();
                for e in &arr {
                    let is_dir = e.get("is_dir").or_else(|| e.get("isDir")).and_then(|v| v.as_bool()).unwrap_or(false) || e.get("type").and_then(|v| v.as_str()) == Some("dir");
                    if is_dir {
                        let name = e.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let ep = e.get("path").and_then(|v| v.as_str()).unwrap_or("");
                        if !name.is_empty() && !ep.is_empty() {
                            kids.push((name.to_string(), ep.to_string()));
                        }
                    }
                }
                {
                    ch_bg.lock().unwrap().insert("/".to_string(), kids);
                    ex_bg.lock().unwrap().insert("/".to_string());
                }
                let tree_rows = {
                    let ch_g = ch_bg.lock().unwrap();
                    let ex_g = ex_bg.lock().unwrap();
                    build_fm_tree_rows(&ch_g, &ex_g, &cur)
                };
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_fm_tree(ModelRc::new(VecModel::from(tree_rows)));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let ch = Arc::clone(&fm_tree_children);
        let ex = Arc::clone(&fm_tree_expanded);
        win.on_pro_fm_tree_click(move |idx| {
            let Some(win) = w.upgrade() else { return; };
            let tree = win.get_pro_fm_tree();
            let Some(node) = tree.row_data(idx as usize) else { return; };
            let path = node.node_path.to_string();
            {
                let mut ex_g = ex.lock().unwrap();
                if path != "/" {
                    if ex_g.contains(&path) && node.is_active {
                        ex_g.remove(&path);
                    } else {
                        ex_g.insert(path.clone());
                    }
                } else {
                    ex_g.insert("/".to_string());
                }
            }
            let tree_rows = {
                let ch_g = ch.lock().unwrap();
                let ex_g = ex.lock().unwrap();
                build_fm_tree_rows(&ch_g, &ex_g, &path)
            };
            win.set_pro_fm_tree(ModelRc::new(VecModel::from(tree_rows)));
            win.invoke_pro_fm_list(SharedString::from(path));
        });
    }
    {
        let w = weak.clone();
        win.on_pro_fm_toggle_select(move |idx| {
            let Some(win) = w.upgrade() else { return; };
            let entries = win.get_pro_fm_entries();
            let i = idx as usize;
            if let Some(mut row) = entries.row_data(i) {
                row.is_selected = !row.is_selected;
                entries.set_row_data(i, row);
            }
            let total = entries.row_count();
            let mut sel = 0i32;
            for k in 0..total {
                if entries.row_data(k).map(|r| r.is_selected).unwrap_or(false) {
                    sel += 1;
                }
            }
            win.set_pro_fm_selected_count(sel);
            win.set_pro_fm_select_all(total > 0 && sel as usize == total);
        });
    }
    {
        let w = weak.clone();
        win.on_pro_fm_toggle_select_all(move || {
            let Some(win) = w.upgrade() else { return; };
            let entries = win.get_pro_fm_entries();
            let target = !win.get_pro_fm_select_all();
            let total = entries.row_count();
            for k in 0..total {
                if let Some(mut row) = entries.row_data(k) {
                    row.is_selected = target;
                    entries.set_row_data(k, row);
                }
            }
            win.set_pro_fm_select_all(target && total > 0);
            win.set_pro_fm_selected_count(if target { total as i32 } else { 0 });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_fm_clear_selection(move || {
            let Some(win) = w.upgrade() else { return; };
            let entries = win.get_pro_fm_entries();
            for k in 0..entries.row_count() {
                if let Some(mut row) = entries.row_data(k) {
                    row.is_selected = false;
                    entries.set_row_data(k, row);
                }
            }
            win.set_pro_fm_selected_count(0);
            win.set_pro_fm_select_all(false);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_fm_delete_selected(move || {
            let Some(win) = w.upgrade() else { return; };
            let env = win.get_pro_fm_env().to_string();
            let entries = win.get_pro_fm_entries();
            let mut paths = Vec::new();
            for k in 0..entries.row_count() {
                if let Some(row) = entries.row_data(k) {
                    if row.is_selected {
                        paths.push(row.entry_path.to_string());
                    }
                }
            }
            if paths.is_empty() { return; }
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let cnt = paths.len();
            show_toast(&w_bg, &format!("Đang xóa {} mục...", cnt), "info");
            std::thread::spawn(move || {
                for p in paths {
                    let _ = call_api("fmDelete", HashMap::from([("name".to_string(), proj.clone()), ("category".to_string(), cat.clone()), ("path".to_string(), p), ("env".to_string(), env.clone())]), None);
                }
                show_toast(&w_bg, &format!("Đã xóa {} mục trên Host", cnt), "success");
                let _ = w_bg.upgrade_in_event_loop(|win| {
                    win.invoke_pro_fm_list(win.get_pro_fm_current_path());
                });
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_fm_up(move || {
            if let Some(win) = w.upgrade() {
                let cur = win.get_pro_fm_current_path().to_string();
                let parent = cur.trim_end_matches('/').rsplit_once('/').map(|(p, _)| if p.is_empty() { "/" } else { p }).unwrap_or("/");
                win.invoke_pro_fm_list(SharedString::from(parent));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_fm_open_file(move |path| {
            let p = path.to_string();
            let env = w.upgrade().map(|win| win.get_pro_fm_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("fmGet", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("path".to_string(), p.clone()), ("env".to_string(), env)]), None);
                if res.get("status").and_then(|v| v.as_str()) != Some("success") {
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Không thể đọc nội dung tệp");
                    show_toast(&w_bg, msg, "error");
                    return;
                }
                let content = res.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_fm_editor_path(SharedString::from(p));
                    win.set_pro_fm_editor_content(SharedString::from(content));
                    win.set_editor_search_open(false);
                    win.set_editor_replace_open(false);
                    win.set_editor_match_status(SharedString::from(""));
                    win.set_editor_match_index(-1);
                    win.set_active_modal(SharedString::from("pro-fm-editor"));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_fm_save_file(move || {
            if let Some(win) = w.upgrade() {
                let p = win.get_pro_fm_editor_path().to_string();
                let content = win.get_pro_fm_editor_content().to_string();
                let env = win.get_pro_fm_env().to_string();
                let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    let res = call_api("fmSave", HashMap::new(), Some(json!({ "name": proj, "category": cat, "path": p, "content": content, "env": env })));
                    let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                    show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã lưu lên Host!"), if ok { "success" } else { "error" });
                    if ok {
                        let _ = w_bg.upgrade_in_event_loop(|win| {
                            win.set_active_modal(SharedString::from(""));
                        });
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_fm_delete_file(move |path| {
            let p = path.to_string();
            let env = w.upgrade().map(|win| win.get_pro_fm_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("fmDelete", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("path".to_string(), p), ("env".to_string(), env)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã xóa trên Host"), "info");
                let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_fm_list(win.get_pro_fm_current_path()));
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_fm_create_dir(move |dir_name| {
            let dn = dir_name.trim().to_string();
            if dn.is_empty() { return; }
            if let Some(win) = w.upgrade() {
                let cur = win.get_pro_fm_current_path().to_string();
                let env = win.get_pro_fm_env().to_string();
                let target = format!("{}/{}", cur.trim_end_matches('/'), dn);
                let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    let res = call_api("fmCreateDir", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("path".to_string(), target), ("env".to_string(), env)]), None);
                    show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã tạo thư mục"), "success");
                    let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_fm_list(win.get_pro_fm_current_path()));
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_fm_upload_file(move || {
            if let Some(f) = rfd::FileDialog::new().pick_file() {
                if let (Ok(bytes), Some(win)) = (std::fs::read(&f), w.upgrade()) {
                    let fname = f.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "upload.bin".to_string());
                    let cur = win.get_pro_fm_current_path().to_string();
                    let env = win.get_pro_fm_env().to_string();
                    let rel = format!("{}/{}", cur.trim_end_matches('/'), fname);
                    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                    let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
                    let w_bg = w.clone();
                    std::thread::spawn(move || {
                        let res = call_api(
                            "fmUpload",
                            HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("path".to_string(), rel), ("env".to_string(), env)]),
                            Some(json!({ "files": [{ "name": fname, "data": b64 }] })),
                        );
                        show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã tải lên Host!"), "success");
                        let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_fm_list(win.get_pro_fm_current_path()));
                    });
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_fm_clear_compiled(move || {
            let env = w.upgrade().map(|win| win.get_pro_fm_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("fmClearCompiledCache", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("env".to_string(), env)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã xóa cache view"), "success");
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_fm_open_vscode(move |path| {
            let p = path.to_string();
            let env = w.upgrade().map(|win| win.get_pro_fm_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            if proj.is_empty() || p.is_empty() {
                return;
            }
            let w_bg = w.clone();
            show_toast(&w_bg, "Đang tải tệp từ Host để mở Code Editor...", "info");
            std::thread::spawn(move || {
                let res = call_api(
                    "fmGet",
                    HashMap::from([
                        ("name".to_string(), proj.clone()),
                        ("category".to_string(), cat.clone()),
                        ("path".to_string(), p.clone()),
                        ("env".to_string(), env.clone()),
                    ]),
                    None,
                );
                if res.get("status").and_then(|v| v.as_str()) != Some("success") {
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Không tải được tệp từ Host");
                    show_toast(&w_bg, msg, "error");
                    return;
                }
                let content = res.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let rel_clean = p.trim_start_matches('/').replace('/', std::path::MAIN_SEPARATOR_STR);
                let tmp_path = std::env::temp_dir()
                    .join("rbw_pro_fm_edit")
                    .join(format!("{}_{}", proj, env))
                    .join(&rel_clean);
                if let Some(parent) = tmp_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if let Err(e) = std::fs::write(&tmp_path, content.as_bytes()) {
                    show_toast(&w_bg, &format!("Không ghi được tệp tạm: {}", e), "error");
                    return;
                }

                // Launch configured Code Editor (fallback to VS Code)
                let ed_path = rbw_pro_backend::get_settings_data()
                    .get("editor_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .trim_matches('"')
                    .to_string();
                if !ed_path.is_empty() && std::path::Path::new(&ed_path).exists() {
                    let mut cmd = std::process::Command::new(&ed_path);
                    cmd.arg(&tmp_path);
                    #[cfg(target_os = "windows")]
                    {
                        use std::os::windows::process::CommandExt;
                        let _ = cmd.creation_flags(0x08000000);
                    }
                    let _ = cmd.spawn();
                } else {
                    let _ = sites::open_in_vscode(&tmp_path.to_string_lossy());
                }

                let fname = std::path::Path::new(&p)
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| p.clone());
                show_toast(&w_bg, &format!("Đã mở \"{}\" — Ctrl+S để tự động lưu lên Host!", fname), "success");

                let mut last_bytes = std::fs::read(&tmp_path).unwrap_or_default();
                let mut last_mtime = std::fs::metadata(&tmp_path).and_then(|m| m.modified()).ok();
                let started = std::time::Instant::now();
                while started.elapsed() < std::time::Duration::from_secs(4 * 3600) {
                    std::thread::sleep(std::time::Duration::from_millis(600));
                    let Ok(meta) = std::fs::metadata(&tmp_path) else { break };
                    let cur_mtime = meta.modified().ok();
                    if cur_mtime != last_mtime {
                        std::thread::sleep(std::time::Duration::from_millis(150));
                        let Ok(new_bytes) = std::fs::read(&tmp_path) else { continue };
                        last_mtime = std::fs::metadata(&tmp_path).and_then(|m| m.modified()).ok();
                        if new_bytes != last_bytes {
                            last_bytes = new_bytes.clone();
                            let new_str = String::from_utf8_lossy(&new_bytes).to_string();
                            let save_res = call_api(
                                "fmSave",
                                HashMap::new(),
                                Some(json!({
                                    "name": proj,
                                    "category": cat,
                                    "path": p,
                                    "content": new_str,
                                    "env": env,
                                })),
                            );
                            if save_res.get("status").and_then(|v| v.as_str()) == Some("success") {
                                show_toast(&w_bg, &format!("Đã tự động lưu \"{}\" lên Host ({})!", fname, env), "success");
                            } else {
                                let err = save_res.get("message").and_then(|v| v.as_str()).unwrap_or("Lỗi lưu lên Host");
                                show_toast(&w_bg, err, "error");
                            }
                        }
                    }
                }
            });
        });
    }

    // Sub-tab 9: Sync Center & Backups
    #[derive(Clone, Default)]
    struct SyncItemData {
        path: String,
        file_name: String,
        status_key: String,
        status_label: String,
        direction: String,
        scope_key: String,
        scope_label: String,
        is_duplicate: bool,
        local_info: String,
        remote_info: String,
        selected: bool,
    }
    #[derive(Default)]
    struct SyncCenterState {
        items: Vec<SyncItemData>,
        db_upload_stmts: Vec<String>,
        db_download_stmts: Vec<String>,
        db_info: String,
        db_upload_summary: String,
        db_download_summary: String,
        filter: String,
        scope: String,
        search: String,
        scanned: bool,
    }

    fn classify_sync_scope(path: &str) -> (&'static str, &'static str) {
        let p = path.replace('\\', "/").to_lowercase();
        if p.starts_with("admin/") || p.contains("/admin/") || p.contains("templates/admin") {
            ("admin", "Admin")
        } else if p.starts_with("src/views") || p.starts_with("src/controllers") || p.starts_with("assets/") || p.starts_with("templates/") {
            ("web", "Web/Client")
        } else {
            ("model_other", "Model/Khác")
        }
    }

    fn matches_sync_filters(item: &SyncItemData, filter: &str, scope: &str, search: &str) -> bool {
        let f_ok = match filter {
            "upload" => item.direction == "upload",
            "download" => item.direction == "download",
            "conflict" => item.status_key == "conflict",
            _ => true,
        };
        if !f_ok { return false; }
        let s_ok = match scope {
            "admin" => item.scope_key == "admin",
            "web" => item.scope_key == "web",
            "model_other" => item.scope_key == "model_other",
            "duplicates" => item.is_duplicate,
            _ => true,
        };
        if !s_ok { return false; }
        if !search.trim().is_empty() {
            let q = search.trim().to_lowercase();
            if !item.path.to_lowercase().contains(&q) {
                return false;
            }
        }
        true
    }

    fn refresh_sync_ui(win: &MainWindow, sc: &SyncCenterState) {
        let total = sc.items.len() as i32;
        let up_cnt = sc.items.iter().filter(|i| i.direction == "upload").count() as i32;
        let dn_cnt = sc.items.iter().filter(|i| i.direction == "download").count() as i32;
        let cf_cnt = sc.items.iter().filter(|i| i.status_key == "conflict").count() as i32;
        let ad_cnt = sc.items.iter().filter(|i| i.scope_key == "admin").count() as i32;
        let wb_cnt = sc.items.iter().filter(|i| i.scope_key == "web").count() as i32;
        let ot_cnt = sc.items.iter().filter(|i| i.scope_key == "model_other").count() as i32;
        let dp_cnt = sc.items.iter().filter(|i| i.is_duplicate).count() as i32;
        let sel_cnt = sc.items.iter().filter(|i| i.selected && i.direction != "skip").count() as i32;

        let filter = if sc.filter.is_empty() { "all" } else { sc.filter.as_str() };
        let scope = if sc.scope.is_empty() { "all" } else { sc.scope.as_str() };

        let filtered: Vec<&SyncItemData> = sc
            .items
            .iter()
            .filter(|i| matches_sync_filters(i, filter, scope, &sc.search))
            .collect();
        let all_filtered_sel = !filtered.is_empty() && filtered.iter().all(|i| i.selected);
        let rows: Vec<ProSyncItemRow> = filtered
            .into_iter()
            .map(|i| ProSyncItemRow {
                path: SharedString::from(i.path.as_str()),
                file_name: SharedString::from(i.file_name.as_str()),
                status_key: SharedString::from(i.status_key.as_str()),
                status_label: SharedString::from(i.status_label.as_str()),
                direction: SharedString::from(i.direction.as_str()),
                scope_key: SharedString::from(i.scope_key.as_str()),
                scope_label: SharedString::from(i.scope_label.as_str()),
                is_duplicate: i.is_duplicate,
                local_info: SharedString::from(i.local_info.as_str()),
                remote_info: SharedString::from(i.remote_info.as_str()),
                is_selected: i.selected,
            })
            .collect();

        win.set_pro_sync_scanned(sc.scanned);
        win.set_pro_sync_filter(SharedString::from(filter));
        win.set_pro_sync_scope(SharedString::from(scope));
        win.set_pro_sync_total_count(total);
        win.set_pro_sync_upload_count(up_cnt);
        win.set_pro_sync_download_count(dn_cnt);
        win.set_pro_sync_conflict_count(cf_cnt);
        win.set_pro_sync_admin_count(ad_cnt);
        win.set_pro_sync_web_count(wb_cnt);
        win.set_pro_sync_other_count(ot_cnt);
        win.set_pro_sync_dup_count(dp_cnt);
        win.set_pro_sync_selected_count(sel_cnt);
        win.set_pro_sync_select_all(all_filtered_sel);

        let db_up = sc.db_upload_stmts.len() as i32;
        let db_dn = sc.db_download_stmts.len() as i32;
        win.set_pro_sync_db_has_diff(db_up > 0 || db_dn > 0);
        win.set_pro_sync_db_info(SharedString::from(sc.db_info.as_str()));
        win.set_pro_sync_db_upload_count(db_up);
        win.set_pro_sync_db_download_count(db_dn);
        win.set_pro_sync_db_upload_summary(SharedString::from(sc.db_upload_summary.as_str()));
        win.set_pro_sync_db_download_summary(SharedString::from(sc.db_download_summary.as_str()));

        win.set_pro_sync_diff_entries(ModelRc::new(VecModel::from(rows)));
    }

    let sync_state: Arc<std::sync::Mutex<SyncCenterState>> = Arc::new(std::sync::Mutex::new(SyncCenterState {
        filter: "all".to_string(),
        scope: "all".to_string(),
        ..Default::default()
    }));

    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_set_env(move |env| {
            st.lock().unwrap().pro_sync_diff.clear();
            {
                let mut sc = sc_arc.lock().unwrap();
                sc.items.clear();
                sc.db_upload_stmts.clear();
                sc.db_download_stmts.clear();
                sc.scanned = false;
                sc.filter = "all".to_string();
                sc.scope = "all".to_string();
            }
            if let Some(win) = w.upgrade() {
                win.set_pro_sync_env(env);
                let sc = sc_arc.lock().unwrap();
                refresh_sync_ui(&win, &sc);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_compare(move |allow_upload_bridge| {
            let (env, inc_clear) = if let Some(win) = w.upgrade() {
                win.set_pro_sync_is_scanning(true);
                (win.get_pro_sync_env().to_string(), win.get_pro_sync_clear_data())
            } else {
                ("demo".to_string(), false)
            };
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let sc_bg = Arc::clone(&sc_arc);
            std::thread::spawn(move || {
                let res = call_api(
                    "fmSyncCenterCompare",
                    HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("env".to_string(), env.clone())]),
                    Some(json!({ "include_cleardata": inc_clear, "allow_upload_bridge": allow_upload_bridge })),
                );
                let status = res.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if status == "bridge_missing" || res.get("code").and_then(|v| v.as_str()) == Some("BRIDGE_MISSING") {
                    let env_label = res.get("env_label").and_then(|v| v.as_str()).unwrap_or("Hosting").to_string();
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        win.set_pro_sync_is_scanning(false);
                        win.set_modal_pro_confirm_title(SharedString::from("Cần tải bridge.php lên Hosting"));
                        win.set_modal_pro_confirm_msg(SharedString::from(format!(
                            "Chưa tìm thấy bridge.php trên {}. Hệ thống cần upload bridge.php để quét nhanh toàn bộ file và so sánh SQL Schema.\n\nBạn có muốn tự động upload bridge.php và quét ngay không?",
                            env_label
                        )));
                        win.set_modal_pro_confirm_danger(false);
                        win.set_modal_pro_confirm_action(SharedString::from("sync_upload_bridge"));
                        win.set_active_modal(SharedString::from("pro-confirm"));
                    });
                    return;
                }
                if status != "success" {
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Quét đồng bộ thất bại");
                    let _ = w_bg.upgrade_in_event_loop(|win| win.set_pro_sync_is_scanning(false));
                    show_toast(&w_bg, msg, "error");
                    return;
                }

                fn fmt_ts(ts: i64) -> String {
                    use chrono::TimeZone;
                    if ts <= 0 {
                        return "—".to_string();
                    }
                    chrono::Local
                        .timestamp_opt(ts, 0)
                        .single()
                        .map(|dt| dt.format("%d/%m/%Y %H:%M:%S").to_string())
                        .unwrap_or_else(|| "—".to_string())
                }

                let comp = res.get("comparison").cloned().unwrap_or(Value::Null);
                let mut items = Vec::new();
                let buckets = [
                    ("local_newer", "↑ Local mới hơn", "upload"),
                    ("local_only", "Chỉ có ở Local", "upload"),
                    ("remote_newer", "↓ Host mới hơn", "download"),
                    ("remote_only", "Chỉ có trên Host", "download"),
                    ("conflict", "⚠ Xung đột", "upload"),
                ];
                for (key, label, def_dir) in buckets {
                    if let Some(arr) = comp.get(key).and_then(|v| v.as_array()) {
                        for it in arr {
                            let path = it.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            if path.is_empty() { continue; }
                            let fname = path.rsplit('/').next().unwrap_or(&path).to_string();
                            let (sk, sl) = classify_sync_scope(&path);
                            let lmt = it.get("local_mtime").and_then(|v| v.as_i64()).unwrap_or(0);
                            let rmt = it.get("remote_mtime").and_then(|v| v.as_i64()).unwrap_or(0);
                            items.push(SyncItemData {
                                path,
                                file_name: fname,
                                status_key: key.to_string(),
                                status_label: label.to_string(),
                                direction: def_dir.to_string(),
                                scope_key: sk.to_string(),
                                scope_label: sl.to_string(),
                                is_duplicate: false,
                                local_info: fmt_ts(lmt),
                                remote_info: fmt_ts(rmt),
                                selected: true,
                            });
                        }
                    }
                }
                let mut name_counts: HashMap<String, usize> = HashMap::new();
                for it in &items {
                    *name_counts.entry(it.file_name.to_lowercase()).or_insert(0) += 1;
                }
                for it in &mut items {
                    if name_counts.get(&it.file_name.to_lowercase()).copied().unwrap_or(0) > 1 {
                        it.is_duplicate = true;
                    }
                }

                let db_diff = comp.get("db_diff").cloned().unwrap_or(Value::Null);
                let db_up: Vec<String> = db_diff
                    .get("upload_statements")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                let db_dn: Vec<String> = db_diff
                    .get("download_statements")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                let l_db = db_diff.get("local_db").and_then(|v| v.as_str()).unwrap_or("");
                let r_db = db_diff.get("remote_db").and_then(|v| v.as_str()).unwrap_or("");
                let db_info = if !l_db.is_empty() || !r_db.is_empty() {
                    format!("(Local: {} ↔ {})", l_db, r_db)
                } else {
                    String::new()
                };
                let up_sum = format!("{} câu lệnh SQL đẩy lên Hosting", db_up.len());
                let dn_sum = format!("{} câu lệnh SQL kéo về Local", db_dn.len());

                let total = items.len();
                {
                    let mut sc = sc_bg.lock().unwrap();
                    sc.items = items;
                    sc.db_upload_stmts = db_up;
                    sc.db_download_stmts = db_dn;
                    sc.db_info = db_info;
                    sc.db_upload_summary = up_sum;
                    sc.db_download_summary = dn_sum;
                    sc.filter = "all".to_string();
                    sc.scope = "all".to_string();
                    sc.search.clear();
                    sc.scanned = true;
                }
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_sync_is_scanning(false);
                    win.set_pro_sync_search(SharedString::default());
                    let sc = sc_bg.lock().unwrap();
                    refresh_sync_ui(&win, &sc);
                });
                show_toast(&w_bg, &format!("Đã quét xong: phát hiện {} file khác biệt", total), "success");
            });
        });
    }
    {
        let w = weak.clone();
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_set_filter(move |f| {
            let mut sc = sc_arc.lock().unwrap();
            sc.filter = f.to_string();
            if let Some(win) = w.upgrade() { refresh_sync_ui(&win, &sc); }
        });
    }
    {
        let w = weak.clone();
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_set_scope(move |s| {
            let mut sc = sc_arc.lock().unwrap();
            sc.scope = s.to_string();
            if let Some(win) = w.upgrade() { refresh_sync_ui(&win, &sc); }
        });
    }
    {
        let w = weak.clone();
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_set_search(move |q| {
            let mut sc = sc_arc.lock().unwrap();
            sc.search = q.to_string();
            if let Some(win) = w.upgrade() { refresh_sync_ui(&win, &sc); }
        });
    }
    {
        let w = weak.clone();
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_quick_select(move |mode| {
            let m = mode.to_string();
            let mut sc = sc_arc.lock().unwrap();
            for it in &mut sc.items {
                it.selected = match m.as_str() {
                    "admin" => it.scope_key == "admin",
                    "web" => it.scope_key == "web",
                    "all" => true,
                    _ => false,
                };
            }
            if let Some(win) = w.upgrade() { refresh_sync_ui(&win, &sc); }
        });
    }
    {
        let w = weak.clone();
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_toggle_select(move |filtered_idx| {
            let Some(win) = w.upgrade() else { return; };
            let rows = win.get_pro_sync_diff_entries();
            let Some(row) = rows.row_data(filtered_idx as usize) else { return; };
            let path = row.path.to_string();
            let mut sc = sc_arc.lock().unwrap();
            if let Some(it) = sc.items.iter_mut().find(|i| i.path == path) {
                it.selected = !it.selected;
            }
            refresh_sync_ui(&win, &sc);
        });
    }
    {
        let w = weak.clone();
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_toggle_select_all(move || {
            let Some(win) = w.upgrade() else { return; };
            let mut sc = sc_arc.lock().unwrap();
            let filter = sc.filter.clone();
            let scope = sc.scope.clone();
            let search = sc.search.clone();
            let target = !win.get_pro_sync_select_all();
            for it in &mut sc.items {
                if matches_sync_filters(it, &filter, &scope, &search) {
                    it.selected = target;
                }
            }
            refresh_sync_ui(&win, &sc);
        });
    }
    {
        let w = weak.clone();
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_cycle_action(move |filtered_idx| {
            let Some(win) = w.upgrade() else { return; };
            let rows = win.get_pro_sync_diff_entries();
            let Some(row) = rows.row_data(filtered_idx as usize) else { return; };
            let path = row.path.to_string();
            let mut sc = sc_arc.lock().unwrap();
            if let Some(it) = sc.items.iter_mut().find(|i| i.path == path) {
                it.direction = match it.direction.as_str() {
                    "upload" => "download".to_string(),
                    "download" => "skip".to_string(),
                    _ => "upload".to_string(),
                };
            }
            refresh_sync_ui(&win, &sc);
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_execute_files(move || {
            let env = w.upgrade().map(|win| win.get_pro_sync_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let mut up_list = Vec::new();
            let mut dn_list = Vec::new();
            {
                let sc = sc_arc.lock().unwrap();
                for it in &sc.items {
                    if it.selected {
                        if it.direction == "upload" {
                            up_list.push(Value::String(it.path.clone()));
                        } else if it.direction == "download" {
                            dn_list.push(Value::String(it.path.clone()));
                        }
                    }
                }
            }
            let cnt = up_list.len() + dn_list.len();
            if cnt == 0 {
                show_toast(&w, "Chưa chọn file nào để đồng bộ", "warn");
                return;
            }
            let up_cnt = up_list.len();
            let dn_cnt = dn_list.len();
            let env_label = if env == "prod" { "Production" } else { "Demo" };
            let init_log = format!(
                "> Bắt đầu đồng bộ {} file với {}...\n> Upload: {} file · Download: {} file\n> Đang tự động sao lưu và truyền tệp...",
                cnt, env_label, up_cnt, dn_cnt
            );
            if let Some(win) = w.upgrade() {
                let rows = vec![
                    ProStepItemRow {
                        step_num: 1,
                        step_title: SharedString::from("Sao lưu & Đồng bộ file"),
                        step_sub: SharedString::from(format!("Upload {} · Download {} file...", up_cnt, dn_cnt)),
                        step_state: SharedString::from("running"),
                    },
                    ProStepItemRow {
                        step_num: 2,
                        step_title: SharedString::from("Xoá cache & Cập nhật trạng thái"),
                        step_sub: SharedString::from("Đang chờ hoàn tất truyền tệp"),
                        step_state: SharedString::from("pending"),
                    },
                ];
                win.set_modal_step_title(SharedString::from(format!("Đang đồng bộ {} file ({})", cnt, env_label)));
                win.set_modal_step_status_text(SharedString::from(format!(
                    "Đang sao lưu & đồng bộ {} file (Upload: {}, Download: {})...",
                    cnt, up_cnt, dn_cnt
                )));
                win.set_modal_step_is_done(false);
                win.set_modal_step_url(SharedString::from(""));
                win.set_modal_step_progress(0.3);
                win.set_modal_step_log_text(SharedString::from(init_log.clone()));
                win.set_modal_step_items(ModelRc::new(VecModel::from(rows)));
                win.set_active_modal(SharedString::from("pro-step-modal"));
            }
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api(
                    "fmSyncCenterExecute",
                    HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("env".to_string(), env)]),
                    Some(json!({ "actions": { "upload": up_list, "download": dn_list } })),
                );
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or(if ok { "Đã đồng bộ file!" } else { "Đồng bộ thất bại!" }).to_string();
                let msg_toast = msg.clone();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    let rows = vec![
                        ProStepItemRow {
                            step_num: 1,
                            step_title: SharedString::from("Sao lưu & Đồng bộ file"),
                            step_sub: SharedString::from(if ok {
                                format!("Hoàn tất {} file (Upload: {}, Download: {})", cnt, up_cnt, dn_cnt)
                            } else {
                                msg.clone()
                            }),
                            step_state: SharedString::from(if ok { "done" } else { "error" }),
                        },
                        ProStepItemRow {
                            step_num: 2,
                            step_title: SharedString::from("Xoá cache & Cập nhật trạng thái"),
                            step_sub: SharedString::from(if ok { "Đã xoá cache & làm mới danh sách" } else { "Bỏ qua do bước trước lỗi" }),
                            step_state: SharedString::from(if ok { "done" } else { "pending" }),
                        },
                    ];
                    win.set_modal_step_items(ModelRc::new(VecModel::from(rows)));
                    win.set_modal_step_progress(1.0);
                    win.set_modal_step_is_done(true);
                    win.set_modal_step_status_text(SharedString::from(format!("{} {}", if ok { "✅" } else { "❌" }, msg)));
                    win.set_modal_step_log_text(SharedString::from(format!("{}\n> {} {}", init_log, if ok { "✅" } else { "❌" }, msg)));
                    if ok {
                        win.invoke_pro_sync_compare(false);
                    }
                });
                show_toast(&w_bg, &msg_toast, if ok { "success" } else { "error" });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_execute_single(move |filtered_idx| {
            let Some(win) = w.upgrade() else { return; };
            let rows = win.get_pro_sync_diff_entries();
            let Some(row) = rows.row_data(filtered_idx as usize) else { return; };
            let path = row.path.to_string();
            let dir = {
                let sc = sc_arc.lock().unwrap();
                sc.items.iter().find(|i| i.path == path).map(|i| i.direction.clone()).unwrap_or_else(|| "upload".to_string())
            };
            if dir == "skip" {
                show_toast(&w, "File này đang đặt chế độ Bỏ qua", "warn");
                return;
            }
            let env = win.get_pro_sync_env().to_string();
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let mut up_list = Vec::new();
            let mut dn_list = Vec::new();
            if dir == "upload" {
                up_list.push(Value::String(path.clone()));
            } else {
                dn_list.push(Value::String(path.clone()));
            }
            let step_title = if dir == "upload" { "Tải file lên Hosting" } else { "Tải file về Local" };
            let init_log = format!("> {}: {}\n> Đang tự động sao lưu và truyền tệp...", step_title, path);
            {
                let rows = vec![ProStepItemRow {
                    step_num: 1,
                    step_title: SharedString::from(step_title),
                    step_sub: SharedString::from(path.clone()),
                    step_state: SharedString::from("running"),
                }];
                win.set_modal_step_title(SharedString::from("Đang đồng bộ file"));
                win.set_modal_step_status_text(SharedString::from(format!("Đang đồng bộ {}...", path)));
                win.set_modal_step_is_done(false);
                win.set_modal_step_url(SharedString::from(""));
                win.set_modal_step_progress(0.35);
                win.set_modal_step_log_text(SharedString::from(init_log.clone()));
                win.set_modal_step_items(ModelRc::new(VecModel::from(rows)));
                win.set_active_modal(SharedString::from("pro-step-modal"));
            }
            let w_bg = w.clone();
            let sc_bg = Arc::clone(&sc_arc);
            std::thread::spawn(move || {
                let res = call_api(
                    "fmSyncCenterExecute",
                    HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("env".to_string(), env)]),
                    Some(json!({ "actions": { "upload": up_list, "download": dn_list } })),
                );
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or(if ok { "Đã đồng bộ file (tự động Backup)!" } else { "Đồng bộ file thất bại!" }).to_string();
                let msg_toast = msg.clone();
                let sc_ui = Arc::clone(&sc_bg);
                let p_done = path.clone();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    let rows = vec![ProStepItemRow {
                        step_num: 1,
                        step_title: SharedString::from(step_title),
                        step_sub: SharedString::from(p_done.clone()),
                        step_state: SharedString::from(if ok { "done" } else { "error" }),
                    }];
                    win.set_modal_step_items(ModelRc::new(VecModel::from(rows)));
                    win.set_modal_step_progress(1.0);
                    win.set_modal_step_is_done(true);
                    win.set_modal_step_status_text(SharedString::from(format!("{} {}", if ok { "✅" } else { "❌" }, msg)));
                    win.set_modal_step_log_text(SharedString::from(format!("{}\n> {} {}", init_log, if ok { "✅" } else { "❌" }, msg)));
                    if ok {
                        let mut sc = sc_ui.lock().unwrap();
                        sc.items.retain(|i| i.path != p_done);
                        refresh_sync_ui(&win, &sc);
                    }
                });
                show_toast(&w_bg, &msg_toast, if ok { "success" } else { "error" });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_sync_open_diff(move |path| {
            let p = path.to_string();
            let env = w.upgrade().map(|win| win.get_pro_sync_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            show_toast(&w_bg, "Đang tải nội dung so sánh (Diff)...", "info");
            std::thread::spawn(move || {
                struct DiffPrep {
                    ln: String,
                    lt: String,
                    lk: &'static str,
                    rn: String,
                    rt: String,
                    rk: &'static str,
                }
                let res = call_api(
                    "fmGetDiff",
                    HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("path".to_string(), p.clone()), ("env".to_string(), env)]),
                    None,
                );
                let local_c = res
                    .get("local")
                    .and_then(|v| v.get("content"))
                    .or_else(|| res.get("local_content"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let remote_c = res
                    .get("remote")
                    .and_then(|v| v.get("content"))
                    .or_else(|| res.get("remote_content"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();

                let a: Vec<&str> = local_c.lines().collect();
                let b: Vec<&str> = remote_c.lines().collect();
                let mut prep_lines: Vec<DiffPrep> = Vec::new();
                let mut added_cnt = 0usize;
                let mut del_cnt = 0usize;

                if a.len() * b.len() <= 2_500_000 {
                    let n = a.len();
                    let m = b.len();
                    let mut dp = vec![vec![0u32; m + 1]; n + 1];
                    for i in 0..n {
                        for j in 0..m {
                            if a[i] == b[j] {
                                dp[i + 1][j + 1] = dp[i][j] + 1;
                            } else {
                                dp[i + 1][j + 1] = dp[i + 1][j].max(dp[i][j + 1]);
                            }
                        }
                    }
                    let mut i = n;
                    let mut j = m;
                    while i > 0 || j > 0 {
                        if i > 0 && j > 0 && a[i - 1] == b[j - 1] {
                            prep_lines.push(DiffPrep {
                                ln: i.to_string(), lt: a[i - 1].to_string(), lk: "equal",
                                rn: j.to_string(), rt: b[j - 1].to_string(), rk: "equal",
                            });
                            i -= 1; j -= 1;
                        } else if j > 0 && (i == 0 || dp[i][j - 1] >= dp[i - 1][j]) {
                            added_cnt += 1;
                            prep_lines.push(DiffPrep {
                                ln: String::new(), lt: String::new(), lk: "empty",
                                rn: j.to_string(), rt: b[j - 1].to_string(), rk: "add",
                            });
                            j -= 1;
                        } else {
                            del_cnt += 1;
                            prep_lines.push(DiffPrep {
                                ln: i.to_string(), lt: a[i - 1].to_string(), lk: "del",
                                rn: String::new(), rt: String::new(), rk: "empty",
                            });
                            i -= 1;
                        }
                    }
                    prep_lines.reverse();
                } else {
                    let max_len = a.len().max(b.len()).min(1500);
                    for idx in 0..max_len {
                        let la = a.get(idx).copied();
                        let rb = b.get(idx).copied();
                        let diff = la != rb;
                        if diff {
                            if la.is_some() { del_cnt += 1; }
                            if rb.is_some() { added_cnt += 1; }
                        }
                        prep_lines.push(DiffPrep {
                            ln: la.map(|_| (idx + 1).to_string()).unwrap_or_default(),
                            lt: la.unwrap_or("").to_string(),
                            lk: if la.is_none() { "empty" } else if diff { "del" } else { "equal" },
                            rn: rb.map(|_| (idx + 1).to_string()).unwrap_or_default(),
                            rt: rb.unwrap_or("").to_string(),
                            rk: if rb.is_none() { "empty" } else if diff { "add" } else { "equal" },
                        });
                    }
                }

                let stats = format!("+{} thêm  /  -{} xóa", added_cnt, del_cnt);
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    let rows: Vec<ProSyncDiffLine> = prep_lines
                        .into_iter()
                        .map(|d| ProSyncDiffLine {
                            left_num: SharedString::from(d.ln),
                            left_text: SharedString::from(d.lt),
                            left_kind: SharedString::from(d.lk),
                            right_num: SharedString::from(d.rn),
                            right_text: SharedString::from(d.rt),
                            right_kind: SharedString::from(d.rk),
                        })
                        .collect();
                    win.set_modal_sync_diff_path(SharedString::from(p));
                    win.set_modal_sync_diff_stats(SharedString::from(stats));
                    win.set_modal_sync_diff_lines(ModelRc::new(VecModel::from(rows)));
                    win.set_modal_sync_diff_local(SharedString::from(local_c));
                    win.set_modal_sync_diff_remote(SharedString::from(remote_c));
                    win.set_active_modal(SharedString::from("pro-sync-diff"));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let sc_arc = Arc::clone(&sync_state);
        win.on_pro_sync_execute_db(move |direction| {
            let dir = direction.to_string();
            let env = w.upgrade().map(|win| win.get_pro_sync_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let queries = {
                let sc = sc_arc.lock().unwrap();
                if dir == "download" { sc.db_download_stmts.clone() } else { sc.db_upload_stmts.clone() }
            };
            if queries.is_empty() {
                show_toast(&w, "Không có câu lệnh SQL DDL nào cần đồng bộ", "info");
                return;
            }
            let q_cnt = queries.len();
            let dir_label = if dir == "download" { "Hosting → Local" } else { "Local → Hosting" };
            let init_log = format!(
                "> Bắt đầu đồng bộ Database ({}, {} câu lệnh SQL DDL)...\n> Đang tự động sao lưu và thực thi câu lệnh...",
                dir_label, q_cnt
            );
            if let Some(win) = w.upgrade() {
                let rows = vec![
                    ProStepItemRow {
                        step_num: 1,
                        step_title: SharedString::from("Sao lưu & Thực thi SQL DDL"),
                        step_sub: SharedString::from(format!("{} ({} câu lệnh)", dir_label, q_cnt)),
                        step_state: SharedString::from("running"),
                    },
                    ProStepItemRow {
                        step_num: 2,
                        step_title: SharedString::from("Cập nhật lại chênh lệch Schema"),
                        step_sub: SharedString::from("Đang chờ hoàn tất thực thi SQL"),
                        step_state: SharedString::from("pending"),
                    },
                ];
                win.set_modal_step_title(SharedString::from(format!("Đang đồng bộ Database ({} câu lệnh)", q_cnt)));
                win.set_modal_step_status_text(SharedString::from(format!("Đang sao lưu & thực thi {} câu lệnh SQL DDL...", q_cnt)));
                win.set_modal_step_is_done(false);
                win.set_modal_step_url(SharedString::from(""));
                win.set_modal_step_progress(0.3);
                win.set_modal_step_log_text(SharedString::from(init_log.clone()));
                win.set_modal_step_items(ModelRc::new(VecModel::from(rows)));
                win.set_active_modal(SharedString::from("pro-step-modal"));
            }
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api(
                    "fmSyncCenterExecuteDb",
                    HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("env".to_string(), env), ("direction".to_string(), dir)]),
                    Some(json!({ "queries": queries })),
                );
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or(if ok { "Đã đồng bộ Database!" } else { "Đồng bộ Database thất bại!" }).to_string();
                let msg_toast = msg.clone();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    let rows = vec![
                        ProStepItemRow {
                            step_num: 1,
                            step_title: SharedString::from("Sao lưu & Thực thi SQL DDL"),
                            step_sub: SharedString::from(if ok {
                                format!("Hoàn tất {} câu lệnh ({})", q_cnt, dir_label)
                            } else {
                                msg.clone()
                            }),
                            step_state: SharedString::from(if ok { "done" } else { "error" }),
                        },
                        ProStepItemRow {
                            step_num: 2,
                            step_title: SharedString::from("Cập nhật lại chênh lệch Schema"),
                            step_sub: SharedString::from(if ok { "Đang quét lại đồng bộ" } else { "Bỏ qua do bước trước lỗi" }),
                            step_state: SharedString::from(if ok { "done" } else { "pending" }),
                        },
                    ];
                    win.set_modal_step_items(ModelRc::new(VecModel::from(rows)));
                    win.set_modal_step_progress(1.0);
                    win.set_modal_step_is_done(true);
                    win.set_modal_step_status_text(SharedString::from(format!("{} {}", if ok { "✅" } else { "❌" }, msg)));
                    win.set_modal_step_log_text(SharedString::from(format!("{}\n> {} {}", init_log, if ok { "✅" } else { "❌" }, msg)));
                    if ok {
                        win.invoke_pro_sync_compare(false);
                    }
                });
                show_toast(&w_bg, &msg_toast, if ok { "success" } else { "error" });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_backup_load(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let res = call_api("fmListBackups", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), None);
                let arr = res.get("backups").or_else(|| res.get("data")).and_then(|v| v.as_array()).cloned().unwrap_or_default();
                { st_bg.lock().unwrap().pro_backups = arr.clone(); }
                let rows: Vec<ProBackupItemRow> = arr.iter().filter_map(|b| {
                    let backup_id = b.get("backup_file")
                        .or_else(|| b.get("file"))
                        .or_else(|| b.get("id"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if backup_id.is_empty() {
                        return None;
                    }
                    let created_at = b.get("time_formatted")
                        .or_else(|| b.get("created_at"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            let ts = b.get("timestamp").or_else(|| b.get("mtime")).and_then(|v| v.as_u64()).unwrap_or(0);
                            if ts > 0 {
                                chrono::DateTime::from_timestamp(ts as i64, 0)
                                    .map(|dt| dt.with_timezone(&chrono::Local).format("%d/%m/%Y %H:%M:%S").to_string())
                                    .unwrap_or_default()
                            } else {
                                String::new()
                            }
                        });
                    let size_str = b.get("size_formatted")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            let sz = b.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                            if sz >= 1024 * 1024 {
                                format!("{:.2} MB", sz as f64 / (1024.0 * 1024.0))
                            } else if sz >= 1024 {
                                format!("{:.1} KB", sz as f64 / 1024.0)
                            } else {
                                format!("{} B", sz)
                            }
                        });
                    let note = b.get("original_rel_path")
                        .or_else(|| b.get("path"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    Some(ProBackupItemRow {
                        backup_id: SharedString::from(backup_id),
                        created_at: SharedString::from(created_at),
                        source_kind: SharedString::from(b.get("type").or_else(|| b.get("source")).and_then(|v| v.as_str()).unwrap_or("backup")),
                        files_count_str: SharedString::from(size_str),
                        note: SharedString::from(note),
                    })
                }).collect();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_backup_items(ModelRc::new(VecModel::from(rows)));
                    win.set_pro_backup_preview_content(SharedString::from(""));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_backup_view(move |id| {
            let id_s = id.to_string();
            if id_s.trim().is_empty() {
                show_toast(&w, "Không tìm thấy tên file backup", "error");
                return;
            }
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("fmGetBackupContent", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("backup_file".to_string(), id_s)]), None);
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let content = res.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
                if !ok {
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Không đọc được nội dung bản sao lưu");
                    show_toast(&w_bg, msg, "error");
                    return;
                }
                let display = if content.is_empty() { "(File sao lưu rỗng)".to_string() } else { content };
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_backup_preview_content(SharedString::from(display));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_backup_restore(move |id| {
            let id_s = id.to_string();
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("fmRestoreBackup", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("backup_file".to_string(), id_s)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã khôi phục Backup!"), "success");
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_backup_delete(move |id| {
            let id_s = id.to_string();
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("fmDeleteBackups", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("backup_file".to_string(), id_s)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã xóa Backup"), "info");
                let _ = w_bg.upgrade_in_event_loop(|win| win.invoke_pro_backup_load());
            });
        });
    }
}
