use crate::app_state::{show_toast, vec_str_model, SharedState};
use crate::events::AppHandle;
use crate::{
    color_picker, config, downloads, mail, pro_tools, rbw_pro_backend, services, sites, updater,
    DemoServerRow, EmailRow, MainWindow, SiteRow, StoreItemRow,
};
use regex::Regex;
use serde_json::{json, Value};
use slint::{ComponentHandle, Global, ModelRc, SharedString, VecModel, Weak};
use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, Mutex};

pub fn push_service_status(win: &MainWindow, status: &services::ServiceStatus, settings: &config::AppSettings) {
    win.set_web_server_type(SharedString::from(status.web_server_type.clone()));
    win.set_web_running(status.web_running);
    win.set_php_running(status.php_running);
    win.set_mysql_running(status.mysql_running);
    win.set_web_port(settings.web_port as i32);
    win.set_php_port(settings.php_cgi_port as i32);
    win.set_mysql_port(settings.mysql_port as i32);
    let active_web = if status.web_server_type.eq_ignore_ascii_case("Nginx") {
        status.active_nginx.clone()
    } else {
        status.active_apache.clone()
    };
    win.set_active_web_version(SharedString::from(active_web));
    win.set_active_php_version(SharedString::from(status.active_php.clone()));
    win.set_active_mysql_version(SharedString::from(status.active_mysql.clone()));

    let web_vers = if status.web_server_type.eq_ignore_ascii_case("Nginx") {
        status.nginx_versions.clone()
    } else {
        status.apache_versions.clone()
    };
    win.set_web_versions(vec_str_model(web_vers));
    win.set_php_versions(vec_str_model(status.php_versions.clone()));
    win.set_mysql_versions(vec_str_model(status.mysql_versions.clone()));
    win.set_www_root(SharedString::from(status.www_root.clone()));

    let mut engs = vec!["PHP Default".to_string()];
    engs.extend(status.php_versions.iter().cloned());
    engs.push("Node.js".to_string());
    win.set_site_engine_options(vec_str_model(engs));

    let running_cnt = (status.web_running as i32) + (status.php_running as i32) + (status.mysql_running as i32);
    win.set_running_count_str(SharedString::from(format!("{}/3", running_cnt)));
    win.set_header_status_text(SharedString::from(format!("{}/3 dịch vụ đang chạy", running_cnt)));
}

pub fn push_sites_to_ui(win: &MainWindow, sites_vec: &[sites::SiteInfo], filter: &str) {
    let q = filter.trim().to_lowercase();
    let rows: Vec<SiteRow> = sites_vec
        .iter()
        .filter(|s| {
            q.is_empty()
                || s.name.to_lowercase().contains(&q)
                || s.vhost_domain.to_lowercase().contains(&q)
                || s.url.to_lowercase().contains(&q)
        })
        .map(|s| {
            let initials: String = s.name.chars().take(2).collect::<String>().to_uppercase();
            SiteRow {
                site_name: SharedString::from(s.name.clone()),
                initials: SharedString::from(if initials.is_empty() { "PR".to_string() } else { initials }),
                site_path: SharedString::from(s.path.clone()),
                site_url: SharedString::from(s.url.clone()),
                is_node: s.is_node,
                php_version: SharedString::from(s.php_version.clone()),
                ssl_enabled: s.ssl_enabled,
                vhost_domain: SharedString::from(s.vhost_domain.clone()),
                vhost_active: s.vhost_active,
                is_root_project: s.is_root_project,
                node_running: s.node_running,
                node_autostart: s.node_autostart,
                node_cmd: SharedString::from(s.node_cmd.clone()),
            }
        })
        .collect();
    win.set_sites_count(sites_vec.len() as i32);
    win.set_sites_list(ModelRc::new(VecModel::from(rows)));
}

pub fn push_emails_to_ui(win: &MainWindow, emails: &[mail::CaughtEmail]) {
    let unread = emails.iter().filter(|e| !e.is_read).count() as i32;
    win.set_unread_mail_count(unread);
    let rows: Vec<EmailRow> = emails
        .iter()
        .map(|e| EmailRow {
            mail_id: SharedString::from(e.id.clone()),
            subject: SharedString::from(if e.subject.is_empty() { "(Không tiêu đề)".to_string() } else { e.subject.clone() }),
            sender: SharedString::from(e.sender.clone()),
            recipient: SharedString::from(e.recipients.clone()),
            date_str: SharedString::from(e.received_at.clone()),
            is_unread: !e.is_read,
        })
        .collect();
    win.set_emails_list(ModelRc::new(VecModel::from(rows)));
}

pub fn push_store_to_ui(win: &MainWindow, state: &SharedState) {
    let cat = win.get_store_active_category().to_string();
    let guard = state.lock().unwrap();
    let rows: Vec<StoreItemRow> = guard
        .store_items
        .iter()
        .filter(|i| i.category == cat)
        .map(|i| {
            let prog = guard.store_progress.get(&i.id);
            StoreItemRow {
                item_id: SharedString::from(i.id.clone()),
                category: SharedString::from(i.category.clone()),
                item_name: SharedString::from(i.name.clone()),
                version: SharedString::from(i.version.clone()),
                description: SharedString::from(i.description.clone()),
                is_installed: i.installed,
                is_downloading: prog.map(|p| p.downloading).unwrap_or(false),
                progress: prog.map(|p| p.progress).unwrap_or(0.0),
                status_text: SharedString::from(prog.map(|p| p.status.clone()).unwrap_or_default()),
            }
        })
        .collect();
    win.set_store_items(ModelRc::new(VecModel::from(rows)));
}

pub fn load_settings_into_ui(win: &MainWindow, state: &SharedState) {
    let settings = config::load_app_settings();
    win.set_cfg_default_web_server(SharedString::from(settings.default_web_server.clone()));
    win.set_cfg_vhost_suffix(SharedString::from(settings.vhost_suffix.clone()));
    win.set_cfg_web_port(SharedString::from(settings.web_port.to_string()));
    win.set_cfg_mysql_port(SharedString::from(settings.mysql_port.to_string()));
    win.set_cfg_php_port(SharedString::from(settings.php_cgi_port.to_string()));
    win.set_cfg_color_hotkey(SharedString::from(settings.color_picker_hotkey.clone()));
    win.set_cfg_auto_start(settings.auto_start);
    win.set_cfg_minimize_to_tray(settings.minimize_to_tray);
    win.set_cfg_auto_optimize_php(settings.auto_optimize_php);
    win.set_cfg_admin_vhost_mode(settings.admin_vhost_mode);

    let cp_st = color_picker::get_status();
    let cp_text = if !cp_st.supported {
        "Không hỗ trợ trên OS này".to_string()
    } else if cp_st.registered {
        format!("Đã bật: {}", cp_st.hotkey)
    } else {
        cp_st.error.unwrap_or_else(|| "Chưa đăng ký".to_string())
    };
    win.set_cfg_color_hotkey_status(SharedString::from(cp_text));

    let pro_res = rbw_pro_backend::dispatch(rbw_pro_backend::ProDispatchRequest {
        endpoint: "api.php".to_string(),
        method: "GET".to_string(),
        query: HashMap::from([("action".to_string(), "getSettings".to_string())]),
        body_type: "json".to_string(),
        body: None,
    });
    let data = pro_res.get("data").cloned().unwrap_or_else(|| json!({}));
    if let Some(is_dark) = data.get("dark_mode").and_then(|v| v.as_bool()) {
        crate::Theme::get(win).set_dark_mode(is_dark);
    }
    win.set_cfg_source_path(SharedString::from(data.get("source_path").and_then(|v| v.as_str()).unwrap_or("").to_string()));
    win.set_cfg_source_db_name(SharedString::from(
        data.get("source_db")
            .or_else(|| data.get("source_db_name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    ));
    win.set_cfg_editor_path(SharedString::from(data.get("editor_path").and_then(|v| v.as_str()).unwrap_or("").to_string()));
    win.set_cfg_font_library_path(SharedString::from(data.get("font_source_path").and_then(|v| v.as_str()).unwrap_or("").to_string()));
    win.set_cfg_images_pool_path(SharedString::from(data.get("images_pool_path").and_then(|v| v.as_str()).unwrap_or("").to_string()));
    win.set_cfg_month_folder_format(SharedString::from(data.get("month_folder_format").and_then(|v| v.as_str()).unwrap_or("auto").to_string()));
    win.set_cfg_month_folder_custom(SharedString::from(data.get("month_folder_custom").and_then(|v| v.as_str()).unwrap_or("").to_string()));
    win.set_cfg_gemini_api_key(SharedString::from(
        data.get("gemini_key")
            .or_else(|| data.get("gemini_api_key"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    ));

    let demo_cfg = config::load_demo_config();
    win.set_cfg_db_naming_mode(demo_cfg.db_naming_mode);

    let servers = data
        .get("demo_list")
        .or_else(|| data.get("demo_servers"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    {
        let mut guard = state.lock().unwrap();
        guard.demo_servers = servers.clone();
        guard.demo_servers_raw_settings = data;
    }

    push_demo_servers_to_ui(win, &servers, if servers.is_empty() { -1 } else { 0 });
}

fn push_demo_servers_to_ui(win: &MainWindow, servers: &[Value], select_idx: i32) {
    let mut rows = Vec::with_capacity(servers.len());
    let mut names = Vec::with_capacity(servers.len());
    for (i, s) in servers.iter().enumerate() {
        let g = |k: &str| s.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let nm = g("name");
        names.push(if nm.is_empty() { format!("Server #{}", i + 1) } else { nm.clone() });
        rows.push(DemoServerRow {
            srv_index: i as i32,
            srv_id: SharedString::from(g("id")),
            srv_name: SharedString::from(nm),
            domain: SharedString::from(g("web_domain")),
            ftp_host: SharedString::from(g("ftp_host")),
            ftp_user: SharedString::from(g("ftp_user")),
            ftp_pass: SharedString::from(g("ftp_pass")),
            ftp_port: SharedString::from(
                s.get("ftp_port")
                    .and_then(|v| v.as_u64().map(|n| n.to_string()).or_else(|| v.as_str().map(|x| x.to_string())))
                    .unwrap_or_else(|| "21".to_string()),
            ),
            da_url: SharedString::from(g("da_url")),
            da_user: SharedString::from(g("da_user")),
            da_pass: SharedString::from(g("da_pass")),
            root_path: SharedString::from(g("ftp_root")),
        });
    }
    let overflow: Vec<String> = names.iter().skip(6).cloned().collect();
    win.set_cfg_demo_servers(ModelRc::new(VecModel::from(rows.clone())));
    win.set_cfg_demo_overflow_labels(vec_str_model(overflow));
    win.set_pro_cfg_demo_server_names(vec_str_model(names));
    win.set_cfg_active_server_index(select_idx);
    if select_idx >= 0 {
        if let Some(r) = rows.get(select_idx as usize) {
            win.set_cfg_srv_name(r.srv_name.clone());
            win.set_cfg_srv_domain(r.domain.clone());
            win.set_cfg_srv_ftp_host(r.ftp_host.clone());
            win.set_cfg_srv_ftp_port(r.ftp_port.clone());
            win.set_cfg_srv_ftp_user(r.ftp_user.clone());
            win.set_cfg_srv_ftp_pass(r.ftp_pass.clone());
            win.set_cfg_srv_da_url(r.da_url.clone());
            win.set_cfg_srv_da_user(r.da_user.clone());
            win.set_cfg_srv_da_pass(r.da_pass.clone());
            win.set_cfg_srv_root_path(r.root_path.clone());
        }
    }
}

pub fn parse_quick_server_text(raw: &str) -> Value {
    let trimmed = raw.trim();
    if let Ok(obj) = serde_json::from_str::<Value>(trimmed) {
        if obj.is_object() {
            return obj;
        }
    }
    let mut name = String::new();
    let mut ftp_host = String::new();
    let mut web_domain = String::new();
    let mut ftp_user = String::new();
    let mut ftp_pass = String::new();
    let mut da_port = String::new();
    let mut ftp_root = String::new();
    let mut da_url = String::new();
    let mut da_user = String::new();
    let mut da_pass = String::new();

    let re_ip = Regex::new(r"\b(\d{1,3}(?:\.\d{1,3}){3})\b").unwrap();
    let re_url = Regex::new(r"https?://[^\s]+").unwrap();
    let re_url_port = Regex::new(r":(\d{2,5})(?:/|$)").unwrap();
    let clean_pass = |raw_p: &str| -> String {
        let s = raw_p.trim();
        let lower = s.to_lowercase();
        if let Some(pos) = lower.find(" - ngày hết hạn").or_else(|| lower.find(" - ngay het han")) {
            s[..pos].trim().to_string()
        } else {
            s.to_string()
        }
    };
    let extract_da_url = |u: &str| -> (String, String) {
        let trimmed_u = u.trim_end_matches('/');
        let port = re_url_port
            .captures(trimmed_u)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        let base = if let Some(idx) = trimmed_u.find("/CMD_LOGIN") {
            trimmed_u[..idx].to_string()
        } else {
            trimmed_u.to_string()
        };
        (base, port)
    };

    let lines: Vec<&str> = trimmed.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    let mut in_ftp_section = false;
    let mut in_panel_section = false;
    let mut i = 0usize;

    while i < lines.len() {
        let l = lines[i];
        let lower = l.to_lowercase();

        if lower.contains("thông tin tài khoản ftp") || lower.contains("thong tin tai khoan ftp") || lower == "ftp" || lower.contains("thông tin ftp") {
            in_ftp_section = true;
            in_panel_section = false;
            i += 1;
            continue;
        }
        if lower.contains("control panel") || lower.contains("directadmin") || lower.contains("link đăng nhập") {
            in_panel_section = true;
            in_ftp_section = false;
        }

        if let Some(m) = re_url.find(l) {
            let u = m.as_str();
            if u.contains(":2222") || u.contains(":1111") || lower.contains("panel") || lower.contains("directadmin") || in_panel_section {
                let (base, p) = extract_da_url(u);
                da_url = base;
                if !p.is_empty() {
                    da_port = p;
                }
            }
        }

        let lower_trim = l.to_lowercase();
        let is_bare_url = lower_trim.starts_with("http://") || lower_trim.starts_with("https://");
        // Determine inline value (`Key: Val`, `Key\tVal`, `Key=Val`), or next-line value when line is just a label
        let inline_pair = l
            .split_once('\t')
            .or_else(|| if is_bare_url { None } else { l.split_once(':') })
            .or_else(|| l.split_once('='));

        let (label_lower, val, consumed_next) = if let Some((k, v)) = inline_pair {
            let vt = v.trim();
            if vt.is_empty() && i + 1 < lines.len() {
                (k.trim().to_lowercase(), lines[i + 1].to_string(), true)
            } else {
                (k.trim().to_lowercase(), vt.to_string(), false)
            }
        } else {
            let is_pure_label = matches!(
                lower.as_str(),
                "domain" | "tên miền" | "ten mien" | "control panel" | "link đăng nhập" | "link dang nhap"
                    | "host name" | "hostname" | "host" | "ip" | "ip server" | "server"
                    | "username" | "user" | "user server" | "tài khoản" | "tài khoản ftp" | "tai khoan ftp"
                    | "password" | "pass" | "password server" | "password ftp" | "mật khẩu" | "mật khẩu ftp"
                    | "ftp root" | "root" | "port"
            );
            if is_pure_label && i + 1 < lines.len() {
                (lower.clone(), lines[i + 1].to_string(), true)
            } else {
                (lower.clone(), String::new(), false)
            }
        };

        if consumed_next {
            if label_lower.contains("control panel") || label_lower.contains("directadmin") || label_lower.contains("link đăng nhập") {
                if let Some(m) = re_url.find(&val) {
                    let (base, p) = extract_da_url(m.as_str());
                    da_url = base;
                    if !p.is_empty() {
                        da_port = p;
                    }
                }
            }
        }

        if (label_lower.contains("domain") || label_lower.contains("tên miền")) && !label_lower.contains("hosting cho tên miền") {
            let d = if !val.is_empty() { val.clone() } else { l.split_whitespace().last().unwrap_or("").to_string() };
            let clean = d.trim_start_matches("http://").trim_start_matches("https://").trim_start_matches("ftp.").trim_matches('/').to_string();
            if !clean.is_empty() {
                web_domain = clean;
            }
        } else if (label_lower.contains("host") || label_lower == "server" || label_lower == "ip" || label_lower == "ip server") && !val.is_empty() {
            if let Some(c) = re_ip.captures(&val) {
                ftp_host = c[1].to_string();
            } else if ftp_host.is_empty() || in_ftp_section {
                ftp_host = val.split_whitespace().next().unwrap_or("").to_string();
            }
        } else if (label_lower.contains("user") || label_lower.contains("tài khoản")) && !val.is_empty() {
            let is_ftp_lbl = label_lower.contains("ftp") || in_ftp_section || val.contains('@');
            let is_srv_lbl = label_lower.contains("server") || (in_panel_section && !is_ftp_lbl);
            if is_ftp_lbl {
                ftp_user = val;
            } else if is_srv_lbl {
                da_user = val.clone();
                if ftp_user.is_empty() {
                    ftp_user = val;
                }
            } else {
                ftp_user = val;
            }
        } else if (label_lower.contains("pass") || label_lower.contains("mật khẩu")) && !val.is_empty() {
            let cp = clean_pass(&val);
            let is_ftp_lbl = label_lower.contains("ftp") || in_ftp_section;
            let is_srv_lbl = label_lower.contains("server") || (in_panel_section && !is_ftp_lbl);
            if is_ftp_lbl {
                ftp_pass = cp;
            } else if is_srv_lbl {
                da_pass = cp.clone();
                if ftp_pass.is_empty() {
                    ftp_pass = cp;
                }
            } else {
                ftp_pass = cp;
            }
        } else if label_lower.contains("root") && !val.is_empty() {
            ftp_root = val;
        }

        i += if consumed_next { 2 } else { 1 };
    }
    if web_domain.is_empty() && ftp_user.contains('@') {
        if let Some((_, dom)) = ftp_user.split_once('@') {
            let dom_clean = dom.trim();
            if !dom_clean.is_empty() && dom_clean.contains('.') {
                web_domain = dom_clean.to_string();
            }
        }
    }
    if !da_url.is_empty() {
        let authority = da_url
            .trim()
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .split('/')
            .next()
            .unwrap_or("")
            .trim();
        let (url_host, url_port) = if let Some((h, p)) = authority.rsplit_once(':') {
            if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
                (h.trim(), p.trim())
            } else {
                (authority, "")
            }
        } else {
            (authority, "")
        };
        if ftp_host.is_empty() && !url_host.is_empty() {
            ftp_host = url_host.to_string();
        }
        if da_port.is_empty() && !url_port.is_empty() {
            da_port = url_port.to_string();
        }
    }
    if da_user.is_empty() && !ftp_user.is_empty() && !ftp_user.contains('@') {
        da_user = ftp_user.clone();
    }
    if da_pass.is_empty() && !ftp_pass.is_empty() {
        da_pass = ftp_pass.clone();
    }
    if da_url.is_empty() && !ftp_host.is_empty() && !da_port.is_empty() {
        da_url = format!("https://{}:{}", ftp_host, da_port);
    }
    if ftp_user.is_empty() && !da_user.is_empty() {
        ftp_user = da_user.clone();
    }
    if ftp_pass.is_empty() && !da_pass.is_empty() {
        ftp_pass = da_pass.clone();
    }
    if name.is_empty() {
        name = if !web_domain.is_empty() { web_domain.clone() } else { ftp_host.clone() };
    }
    json!({
        "name": name,
        "ftp_host": ftp_host,
        "web_domain": web_domain,
        "ftp_user": ftp_user,
        "ftp_pass": ftp_pass,
        "da_port": da_port,
        "da_url": da_url,
        "da_user": da_user,
        "da_pass": da_pass,
        "ftp_root": ftp_root
    })
}

pub fn wire_core_callbacks(
    win: &MainWindow,
    state: SharedState,
    app_handle: AppHandle,
    visible_flag: Arc<std::sync::atomic::AtomicBool>,
) {
    let weak = win.as_weak();

    // Theme toggle
    {
        let w = weak.clone();
        win.on_toggle_theme(move || {
            if let Some(win) = w.upgrade() {
                let g = crate::Theme::get(&win);
                let next_dark = !g.get_dark_mode();
                g.set_dark_mode(next_dark);
                let mut settings = crate::rbw_pro_backend::get_settings_data();
                if let Some(obj) = settings.as_object_mut() {
                    obj.insert("dark_mode".to_string(), Value::Bool(next_dark));
                    crate::rbw_pro_backend::save_settings_data(&settings);
                }
            }
        });
    }

    // Quick Code Editor Search & Replace (shared between Host Explorer & Pro File Host)
    fn find_utf8_matches(text: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
        if query.is_empty() || text.is_empty() {
            return Vec::new();
        }
        if case_sensitive {
            return text.match_indices(query).map(|(s, m)| (s, s + m.len())).collect();
        }
        let q_chars: Vec<char> = query.chars().flat_map(|c| c.to_lowercase()).collect();
        if q_chars.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut byte_pos = 0usize;
        let bytes = text.as_bytes();
        while byte_pos < bytes.len() {
            let mut it = text[byte_pos..].char_indices();
            let mut matched_end: Option<usize> = None;
            let mut qi = 0usize;
            for (rel_idx, ch) in it.by_ref() {
                let mut ok = true;
                for lc in ch.to_lowercase() {
                    if qi >= q_chars.len() || lc != q_chars[qi] {
                        ok = false;
                        break;
                    }
                    qi += 1;
                }
                if !ok {
                    break;
                }
                if qi == q_chars.len() {
                    matched_end = Some(byte_pos + rel_idx + ch.len_utf8());
                    break;
                }
            }
            if let Some(end) = matched_end {
                out.push((byte_pos, end));
                byte_pos = end;
            } else if let Some((_, first_ch)) = text[byte_pos..].char_indices().next() {
                byte_pos += first_ch.len_utf8();
            } else {
                break;
            }
        }
        out
    }

    fn apply_editor_search(win: &MainWindow, dir: i32) {
        let is_fz = win.get_active_modal().as_str() == "fz-inline-editor";
        let text = if is_fz {
            win.get_fz_text_editor_content().to_string()
        } else {
            win.get_pro_fm_editor_content().to_string()
        };
        let query = win.get_editor_search_query().to_string();
        if query.is_empty() {
            win.set_editor_match_status(SharedString::from("0 / 0"));
            win.set_editor_match_index(-1);
            return;
        }
        let matches = find_utf8_matches(&text, &query, win.get_editor_case_sensitive());
        if matches.is_empty() {
            win.set_editor_match_status(SharedString::from("0 / 0"));
            win.set_editor_match_index(-1);
            return;
        }
        let cur = win.get_editor_match_index();
        let next = if dir > 0 {
            if cur < 0 || (cur as usize) + 1 >= matches.len() { 0 } else { (cur as usize) + 1 }
        } else if dir < 0 {
            if cur <= 0 { matches.len() - 1 } else { (cur as usize) - 1 }
        } else if cur >= 0 && (cur as usize) < matches.len() {
            cur as usize
        } else {
            0
        };
        let (s, e) = matches[next];
        win.set_editor_match_index(next as i32);
        win.set_editor_match_status(SharedString::from(format!("{} / {}", next + 1, matches.len())));
        win.set_editor_sel_start(s as i32);
        win.set_editor_sel_end(e as i32);
        win.set_editor_sel_focus(dir != 0);
        win.set_editor_sel_tick(win.get_editor_sel_tick() + 1);
    }

    {
        let w = weak.clone();
        win.on_editor_find(move |dir| {
            if let Some(win) = w.upgrade() {
                apply_editor_search(&win, dir);
            }
        });
    }
    {
        let w = weak.clone();
        win.on_editor_replace_one(move || {
            if let Some(win) = w.upgrade() {
                let is_fz = win.get_active_modal().as_str() == "fz-inline-editor";
                let mut text = if is_fz {
                    win.get_fz_text_editor_content().to_string()
                } else {
                    win.get_pro_fm_editor_content().to_string()
                };
                let query = win.get_editor_search_query().to_string();
                let repl = win.get_editor_replace_text().to_string();
                let matches = find_utf8_matches(&text, &query, win.get_editor_case_sensitive());
                if matches.is_empty() {
                    win.set_editor_match_status(SharedString::from("0 / 0"));
                    return;
                }
                let idx = (win.get_editor_match_index().max(0) as usize).min(matches.len() - 1);
                let (s, e) = matches[idx];
                text.replace_range(s..e, &repl);
                if is_fz {
                    win.set_fz_text_editor_content(SharedString::from(text));
                } else {
                    win.set_pro_fm_editor_content(SharedString::from(text));
                }
                apply_editor_search(&win, 0);
            }
        });
    }
    {
        let w = weak.clone();
        win.on_editor_replace_all(move || {
            if let Some(win) = w.upgrade() {
                let is_fz = win.get_active_modal().as_str() == "fz-inline-editor";
                let text = if is_fz {
                    win.get_fz_text_editor_content().to_string()
                } else {
                    win.get_pro_fm_editor_content().to_string()
                };
                let query = win.get_editor_search_query().to_string();
                let repl = win.get_editor_replace_text().to_string();
                let matches = find_utf8_matches(&text, &query, win.get_editor_case_sensitive());
                let count = matches.len();
                if count == 0 {
                    win.set_editor_match_status(SharedString::from("0 / 0"));
                    return;
                }
                let mut new_text = String::with_capacity(text.len());
                let mut last = 0usize;
                for (s, e) in matches {
                    new_text.push_str(&text[last..s]);
                    new_text.push_str(&repl);
                    last = e;
                }
                new_text.push_str(&text[last..]);
                if is_fz {
                    win.set_fz_text_editor_content(SharedString::from(new_text));
                } else {
                    win.set_pro_fm_editor_content(SharedString::from(new_text));
                }
                win.set_editor_match_index(-1);
                win.set_editor_match_status(SharedString::from(format!("Đã thay {}", count)));
            }
        });
    }

    // Hide / Exit
    {
        let w = weak.clone();
        win.on_minimize_window(move || {
            if let Some(m) = w.upgrade() {
                m.window().set_minimized(true);
            }
        });
    }
    {
        let w = weak.clone();
        win.on_maximize_window(move || {
            if let Some(m) = w.upgrade() {
                let next = !m.window().is_maximized();
                m.window().set_maximized(next);
            }
        });
    }
    {
        let w = weak.clone();
        win.on_drag_window(move |dx, dy| {
            if let Some(m) = w.upgrade() {
                let sf = m.window().scale_factor();
                let pos = m.window().position();
                m.window().set_position(slint::WindowPosition::Physical(
                    slint::PhysicalPosition::new(
                        pos.x + (dx * sf).round() as i32,
                        pos.y + (dy * sf).round() as i32,
                    ),
                ));
            }
        });
    }
    {
        let w = weak.clone();
        win.on_resize_window(move |dx_pos, dy_pos, dw, dh| {
            if let Some(m) = w.upgrade() {
                let sf = m.window().scale_factor();
                let size = m.window().size();
                let min_w = (1080.0 * sf).round() as i32;
                let min_h = (680.0 * sf).round() as i32;
                let new_w = (size.width as i32 + (dw * sf).round() as i32).max(min_w);
                let new_h = (size.height as i32 + (dh * sf).round() as i32).max(min_h);
                if dx_pos != 0.0 || dy_pos != 0.0 {
                    let pos = m.window().position();
                    let actual_dx = if new_w > min_w { (dx_pos * sf).round() as i32 } else { 0 };
                    let actual_dy = if new_h > min_h { (dy_pos * sf).round() as i32 } else { 0 };
                    m.window().set_position(slint::WindowPosition::Physical(
                        slint::PhysicalPosition::new(pos.x + actual_dx, pos.y + actual_dy),
                    ));
                }
                m.window().set_size(slint::PhysicalSize::new(new_w as u32, new_h as u32));
            }
        });
    }
    {
        let w = weak.clone();
        let vf = Arc::clone(&visible_flag);
        win.on_hide_to_tray(move || {
            crate::tray_and_bridge::hide_window_to_tray(&w, &vf);
        });
    }
    win.on_exit_app(|| {
        std::thread::spawn(|| {
            let _ = services::stop_web_service();
            let _ = services::stop_php_service();
            let _ = services::stop_mysql_service();
            let _ = slint::invoke_from_event_loop(|| {
                let _ = slint::quit_event_loop();
            });
        });
    });

    // Dashboard / Services
    {
        let w = weak.clone();
        win.on_refresh_services(move || {
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let st = services::get_service_status();
                let settings = config::load_app_settings();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    push_service_status(&win, &st, &settings);
                });
            });
        });
    }
    {
        let w = weak.clone();
        win.on_toggle_service(move |svc, ver| {
            let w_bg = w.clone();
            let svc_s = svc.to_string();
            let ver_s = ver.to_string();
            std::thread::spawn(move || {
                let mut settings = config::load_app_settings();
                let status = services::get_service_status();
                let res: Result<(), String> = match svc_s.as_str() {
                    "web" => {
                        if !ver_s.is_empty() {
                            if settings.default_web_server.eq_ignore_ascii_case("Nginx") {
                                settings.active_nginx_version = ver_s;
                            } else {
                                settings.active_apache_version = ver_s;
                            }
                            let _ = config::save_app_settings(&settings);
                        }
                        if status.web_running { services::stop_web_service() } else { services::start_web_service(&settings) }
                    }
                    "php" => {
                        if !ver_s.is_empty() {
                            settings.active_php_version = ver_s;
                            let _ = config::save_app_settings(&settings);
                        }
                        if status.php_running { services::stop_php_service() } else { services::start_php_service(&settings) }
                    }
                    "mysql" => {
                        if !ver_s.is_empty() {
                            settings.active_mysql_version = ver_s;
                            let _ = config::save_app_settings(&settings);
                        }
                        if status.mysql_running { services::stop_mysql_service() } else { services::start_mysql_service(&settings) }
                    }
                    _ => Ok(()),
                };
                std::thread::sleep(std::time::Duration::from_millis(260));
                let new_st = services::get_service_status();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    push_service_status(&win, &new_st, &settings);
                });
                if let Err(e) = res {
                    show_toast(&w_bg, &e, "error");
                }
            });
        });
    }
    {
        let w = weak.clone();
        win.on_switch_service_version(move |svc, ver| {
            let w_bg = w.clone();
            let svc_s = svc.to_string();
            let ver_s = ver.to_string();
            std::thread::spawn(move || {
                if ver_s.trim().is_empty() {
                    return;
                }
                let mut settings = config::load_app_settings();
                let status = services::get_service_status();
                let res: Result<(), String> = match svc_s.as_str() {
                    "web" => {
                        if settings.default_web_server.eq_ignore_ascii_case("Nginx") {
                            settings.active_nginx_version = ver_s.clone();
                        } else {
                            settings.active_apache_version = ver_s.clone();
                        }
                        let _ = config::save_app_settings(&settings);
                        if status.web_running {
                            let _ = services::stop_web_service();
                            std::thread::sleep(std::time::Duration::from_millis(300));
                            services::start_web_service(&settings)
                        } else { Ok(()) }
                    }
                    "php" => {
                        settings.active_php_version = ver_s.clone();
                        let _ = config::save_app_settings(&settings);
                        let r = if status.php_running {
                            let _ = services::stop_php_service();
                            std::thread::sleep(std::time::Duration::from_millis(300));
                            services::start_php_service(&settings)
                        } else { Ok(()) };
                        if status.web_running {
                            services::generate_vhosts_configs(&settings);
                        }
                        r
                    }
                    "mysql" => {
                        settings.active_mysql_version = ver_s.clone();
                        let _ = config::save_app_settings(&settings);
                        if status.mysql_running {
                            let _ = services::stop_mysql_service();
                            std::thread::sleep(std::time::Duration::from_millis(300));
                            services::start_mysql_service(&settings)
                        } else { Ok(()) }
                    }
                    _ => Ok(()),
                };
                std::thread::sleep(std::time::Duration::from_millis(250));
                let new_st = services::get_service_status();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    push_service_status(&win, &new_st, &settings);
                });
                match res {
                    Ok(_) => show_toast(&w_bg, &format!("Đã chuyển phiên bản {} sang {}", svc_s, ver_s), "success"),
                    Err(e) => show_toast(&w_bg, &e, "error"),
                }
            });
        });
    }
    {
        let w = weak.clone();
        win.on_start_all_services(move || {
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let settings = config::load_app_settings();
                services::start_all_services_fast(&settings);
                std::thread::sleep(std::time::Duration::from_millis(800));
                let st = services::get_service_status();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    push_service_status(&win, &st, &settings);
                });
                show_toast(&w_bg, "Đã bật toàn bộ dịch vụ!", "success");
            });
        });
    }
    {
        let w = weak.clone();
        win.on_stop_all_services(move || {
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let _ = services::stop_web_service();
                let _ = services::stop_php_service();
                let _ = services::stop_mysql_service();
                std::thread::sleep(std::time::Duration::from_millis(500));
                let settings = config::load_app_settings();
                let st = services::get_service_status();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    push_service_status(&win, &st, &settings);
                });
                show_toast(&w_bg, "Đã dừng toàn bộ dịch vụ", "info");
            });
        });
    }
    {
        let w = weak.clone();
        win.on_edit_service_config(move |target| {
            let t = target.to_string();
            match services::get_config_file_path(&t) {
                Ok(p) => {
                    let content = fs::read_to_string(&p).unwrap_or_default();
                    if let Some(win) = w.upgrade() {
                        win.set_modal_cfg_title(SharedString::from(format!("Chỉnh sửa cấu hình ({})", t)));
                        win.set_modal_cfg_path(SharedString::from(p.to_string_lossy().to_string()));
                        win.set_modal_cfg_content(SharedString::from(content));
                        win.set_active_modal(SharedString::from("config-editor"));
                    }
                }
                Err(e) => show_toast(&w, &e, "error"),
            }
        });
    }
    {
        let w = weak.clone();
        win.on_save_service_config(move || {
            if let Some(win) = w.upgrade() {
                let path = win.get_modal_cfg_path().to_string();
                let content = win.get_modal_cfg_content().to_string();
                match fs::write(&path, content) {
                    Ok(_) => {
                        win.set_active_modal(SharedString::from(""));
                        show_toast(&w, "Đã lưu file cấu hình!", "success");
                    }
                    Err(e) => show_toast(&w, &e.to_string(), "error"),
                }
            }
        });
    }
    win.on_open_phpmyadmin(|| {
        let s = config::load_app_settings();
        let p = if s.web_port == 80 { String::new() } else { format!(":{}", s.web_port) };
        let _ = sites::open_url_in_browser(&format!("http://localhost{}/phpmyadmin/", p));
    });
    win.on_open_localhost(|| {
        let s = config::load_app_settings();
        let p = if s.web_port == 80 { String::new() } else { format!(":{}", s.web_port) };
        let _ = sites::open_url_in_browser(&format!("http://localhost{}", p));
    });
    win.on_open_www_folder(|| {
        let root = config::get_www_base_dir();
        let _ = sites::open_in_file_manager(&root.to_string_lossy());
    });

    // Sites Tab
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_search_sites(move |q| {
            if let Some(win) = w.upgrade() {
                let guard = st.lock().unwrap();
                push_sites_to_ui(&win, &guard.sites, q.as_str());
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_refresh_sites(move || {
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let list = sites::get_sites_list();
                {
                    let mut guard = st_bg.lock().unwrap();
                    guard.sites = list.clone();
                }
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    let q = win.get_sites_search_query().to_string();
                    push_sites_to_ui(&win, &list, &q);
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_change_sites_root(move || {
            if let Some(folder) = rfd::FileDialog::new().set_title("Chọn thư mục gốc chứa các dự án").pick_folder() {
                let f_str = folder.to_string_lossy().to_string();
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    if let Err(e) = config::save_text_file("sites_root.txt", &f_str) {
                        show_toast(&w_bg, &e, "error");
                        return;
                    }
                    let settings = config::load_app_settings();
                    services::generate_vhosts_configs(&settings);
                    if services::is_port_in_use(settings.web_port) {
                        let _ = services::stop_web_service();
                        std::thread::sleep(std::time::Duration::from_millis(300));
                        let _ = services::start_web_service(&settings);
                    }
                    let list = sites::get_sites_list();
                    {
                        let mut guard = st_bg.lock().unwrap();
                        guard.sites = list.clone();
                    }
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        let q = win.get_sites_search_query().to_string();
                        push_sites_to_ui(&win, &list, &q);
                        win.set_www_root(SharedString::from(f_str));
                    });
                    show_toast(&w_bg, "Đã cập nhật thư mục gốc!", "success");
                });
            }
        });
    }
    win.on_open_browser(|u| {
        let _ = sites::open_url_in_browser(u.as_str());
    });
    win.on_open_folder(|p| {
        let _ = sites::open_in_file_manager(p.as_str());
    });
    win.on_open_vscode(|p| {
        let _ = sites::open_in_vscode(p.as_str());
    });
    win.on_open_terminal(|p| {
        let _ = sites::open_in_terminal(p.as_str());
    });
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_change_site_engine(move |name, eng| {
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            let n = name.to_string();
            let e = eng.to_string();
            std::thread::spawn(move || {
                match sites::set_site_engine(&n, &e) {
                    Ok(_) => {
                        let list = sites::get_sites_list();
                        { st_bg.lock().unwrap().sites = list.clone(); }
                        let _ = w_bg.upgrade_in_event_loop(move |win| {
                            let q = win.get_sites_search_query().to_string();
                            push_sites_to_ui(&win, &list, &q);
                        });
                        show_toast(&w_bg, &format!("Đã đổi {} sang {}", n, e), "success");
                    }
                    Err(err) => show_toast(&w_bg, &err, "error"),
                }
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_toggle_site_ssl(move |name, enabled| {
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            let n = name.to_string();
            std::thread::spawn(move || {
                match sites::toggle_site_ssl(&n, enabled) {
                    Ok(_) => {
                        let list = sites::get_sites_list();
                        { st_bg.lock().unwrap().sites = list.clone(); }
                        let _ = w_bg.upgrade_in_event_loop(move |win| {
                            let q = win.get_sites_search_query().to_string();
                            push_sites_to_ui(&win, &list, &q);
                        });
                        show_toast(&w_bg, if enabled { "Đã bật HTTPS/SSL" } else { "Đã tắt HTTPS/SSL" }, "success");
                    }
                    Err(err) => show_toast(&w_bg, &err, "error"),
                }
            });
        });
    }
    {
        let w = weak.clone();
        win.on_open_vhost_modal(move |site| {
            if let Some(win) = w.upgrade() {
                let settings = config::load_app_settings();
                let dom = if site.vhost_domain.is_empty() {
                    format!("{}{}", site.site_name, settings.vhost_suffix)
                } else {
                    site.vhost_domain.to_string()
                };
                win.set_modal_vhost_site(site.site_name);
                win.set_modal_vhost_domain(SharedString::from(dom));
                win.set_active_modal(SharedString::from("vhost"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_save_site_vhost(move |enable| {
            if let Some(win) = w.upgrade() {
                let site = win.get_modal_vhost_site().to_string();
                let dom = win.get_modal_vhost_domain().to_string();
                win.set_active_modal(SharedString::from(""));
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match sites::save_vhost(&site, &dom, enable) {
                        Ok(_) => {
                            let list = sites::get_sites_list();
                            { st_bg.lock().unwrap().sites = list.clone(); }
                            let _ = w_bg.upgrade_in_event_loop(move |win| {
                                let q = win.get_sites_search_query().to_string();
                                push_sites_to_ui(&win, &list, &q);
                            });
                            show_toast(&w_bg, if enable { "Đã kích hoạt VHost!" } else { "Đã gỡ VHost" }, "success");
                        }
                        Err(err) => show_toast(&w_bg, &err, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_set_root_project(move |name| {
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            let n = name.to_string();
            std::thread::spawn(move || {
                match sites::set_root_project(&n) {
                    Ok(_) => {
                        let list = sites::get_sites_list();
                        { st_bg.lock().unwrap().sites = list.clone(); }
                        let _ = w_bg.upgrade_in_event_loop(move |win| {
                            let q = win.get_sites_search_query().to_string();
                            push_sites_to_ui(&win, &list, &q);
                        });
                        show_toast(&w_bg, "Đã cập nhật Root Project!", "success");
                    }
                    Err(err) => show_toast(&w_bg, &err, "error"),
                }
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_toggle_node_site(move |name| {
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            let n = name.to_string();
            std::thread::spawn(move || {
                match sites::toggle_node_app(&n) {
                    Ok(running) => {
                        let list = sites::get_sites_list();
                        { st_bg.lock().unwrap().sites = list.clone(); }
                        let _ = w_bg.upgrade_in_event_loop(move |win| {
                            let q = win.get_sites_search_query().to_string();
                            push_sites_to_ui(&win, &list, &q);
                        });
                        show_toast(&w_bg, if running { "Đã khởi chạy Node.js" } else { "Đã dừng Node.js" }, "success");
                    }
                    Err(err) => show_toast(&w_bg, &err, "error"),
                }
            });
        });
    }
    {
        let w = weak.clone();
        win.on_open_node_modal(move |site| {
            if let Some(win) = w.upgrade() {
                win.set_modal_node_site(site.site_name);
                win.set_modal_node_cmd(site.node_cmd);
                win.set_modal_node_autostart(site.node_autostart);
                win.set_active_modal(SharedString::from("node-config"));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_save_node_config(move || {
            if let Some(win) = w.upgrade() {
                let site = win.get_modal_node_site().to_string();
                let cmd = win.get_modal_node_cmd().to_string();
                let auto = win.get_modal_node_autostart();
                win.set_active_modal(SharedString::from(""));
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match sites::set_node_config(&site, auto, &cmd) {
                        Ok(_) => {
                            let list = sites::get_sites_list();
                            { st_bg.lock().unwrap().sites = list.clone(); }
                            let _ = w_bg.upgrade_in_event_loop(move |win| {
                                let q = win.get_sites_search_query().to_string();
                                push_sites_to_ui(&win, &list, &q);
                            });
                            show_toast(&w_bg, "Đã lưu cấu hình Node.js!", "success");
                        }
                        Err(err) => show_toast(&w_bg, &err, "error"),
                    }
                });
            }
        });
    }

    // Mail Sandbox
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_refresh_emails(move || {
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let list = mail::load_emails();
                { st_bg.lock().unwrap().emails = list.clone(); }
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    push_emails_to_ui(&win, &list);
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_select_email(move |id| {
            let id_s = id.to_string();
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                if let Ok(updated) = mail::mark_email_read(&id_s) {
                    { st_bg.lock().unwrap().emails = updated.clone(); }
                    let found = updated.iter().find(|e| e.id == id_s).cloned();
                    let w_ui = w_bg.clone();
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        push_emails_to_ui(&win, &updated);
                        if let Some(m) = found {
                            let render_id = m.id.clone();
                            win.set_mail_selected_id(SharedString::from(m.id));
                            win.set_mail_preview_subject(SharedString::from(m.subject));
                            win.set_mail_preview_meta(SharedString::from(format!("Từ: {}  •  {}\nTới: {}", m.sender, m.received_at, m.recipients)));
                            let (re_html, re_text) = if !m.raw_data.trim().is_empty() {
                                mail::extract_bodies_from_raw(&m.raw_data)
                            } else {
                                (String::new(), String::new())
                            };
                            let html_for_render = if !re_html.trim().is_empty() {
                                re_html.clone()
                            } else if !m.html_body.trim().is_empty() {
                                m.html_body.clone()
                            } else {
                                String::new()
                            };
                            let raw_preview = if !re_text.trim().is_empty() {
                                re_text
                            } else if !m.text_body.trim().is_empty() {
                                m.text_body
                            } else if !re_html.trim().is_empty() {
                                re_html
                            } else if !m.html_body.trim().is_empty() {
                                m.html_body
                            } else {
                                m.raw_data
                            };
                            let body = mail::html_to_readable_text(&raw_preview);
                            win.set_mail_has_preview_image(false);
                            win.set_mail_preview_body(SharedString::from(body));

                            if !html_for_render.is_empty() {
                                let w_img = w_ui.clone();
                                std::thread::spawn(move || {
                                    if let Some(png_path) = mail::render_email_html_to_png(&render_id, &html_for_render) {
                                        let _ = w_img.upgrade_in_event_loop(move |win| {
                                            if win.get_mail_selected_id().as_str() == render_id {
                                                if let Ok(img) = slint::Image::load_from_path(&png_path) {
                                                    win.set_mail_preview_image(img);
                                                    win.set_mail_has_preview_image(true);
                                                }
                                            }
                                        });
                                    }
                                });
                            }
                        }
                    });
                }
            });
        });
    }
    {
        let st = Arc::clone(&state);
        win.on_open_mail_browser(move |id| {
            let id_s = id.to_string();
            let found = st.lock().unwrap().emails.iter().find(|e| e.id == id_s).cloned();
            if let Some(m) = found {
                let tmp = std::env::temp_dir().join(format!("rbw_mail_{}.html", m.id));
                let re_html = if !m.raw_data.trim().is_empty() {
                    mail::extract_bodies_from_raw(&m.raw_data).0
                } else {
                    String::new()
                };
                let body = if !re_html.trim().is_empty() {
                    re_html
                } else if !m.html_body.is_empty() {
                    mail::ensure_html_document(&m.html_body)
                } else {
                    format!(
                        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body><pre style=\"font-family:Segoe UI,sans-serif;white-space:pre-wrap;\">{}</pre></body></html>",
                        m.text_body.replace('<', "&lt;").replace('>', "&gt;")
                    )
                };
                let _ = fs::write(&tmp, body);
                let _ = sites::open_url_in_browser(&tmp.to_string_lossy());
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_delete_email(move |id| {
            let id_s = id.to_string();
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                if let Ok(list) = mail::delete_email(&id_s) {
                    { st_bg.lock().unwrap().emails = list.clone(); }
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        push_emails_to_ui(&win, &list);
                        win.set_mail_selected_id(SharedString::from(""));
                        win.set_mail_has_preview_image(false);
                        win.set_mail_preview_subject(SharedString::from("Chưa chọn email"));
                        win.set_mail_preview_meta(SharedString::from(""));
                        win.set_mail_preview_body(SharedString::from(""));
                    });
                }
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_clear_all_emails(move || {
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                if let Ok(list) = mail::clear_all_emails() {
                    { st_bg.lock().unwrap().emails = list.clone(); }
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        push_emails_to_ui(&win, &list);
                        win.set_mail_selected_id(SharedString::from(""));
                        win.set_mail_has_preview_image(false);
                        win.set_mail_preview_subject(SharedString::from("Chưa chọn email"));
                        win.set_mail_preview_meta(SharedString::from(""));
                        win.set_mail_preview_body(SharedString::from(""));
                    });
                    show_toast(&w_bg, "Đã xóa toàn bộ hộp thư sandbox", "info");
                }
            });
        });
    }

    // Store
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_store_select_category(move |_| {
            if let Some(win) = w.upgrade() {
                push_store_to_ui(&win, &st);
            }
        });
    }
    {
        let w = weak.clone();
        let ah = app_handle.clone();
        win.on_store_sync_online(move || {
            show_toast(&w, "Đang quét phiên bản mới nhất từ máy chủ...", "info");
            downloads::sync_online_versions_background(ah.clone());
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_store_install_item(move |item_id| {
            let id_s = item_id.to_string();
            if id_s == "nasani-extension" {
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    match sites::install_or_open_chrome_extension("install") {
                        Ok(v) => {
                            let path_str = v.get("path").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            if !path_str.is_empty() {
                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                    let _ = cb.set_text(path_str);
                                }
                            }
                            let items = downloads::get_store_items();
                            { st_bg.lock().unwrap().store_items = items; }
                            let _ = w_bg.upgrade_in_event_loop(move |win| {
                                push_store_to_ui(&win, &st_bg);
                            });
                            show_toast(&w_bg, "Đã copy đường dẫn Extension & mở Chrome!", "success");
                        }
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
                return;
            }
            {
                let mut guard = st.lock().unwrap();
                guard.store_progress.insert(
                    id_s.clone(),
                    crate::app_state::StoreDlProgress {
                        downloading: true,
                        progress: 5.0,
                        status: "Đang khởi tạo tải về...".to_string(),
                    },
                );
            }
            if let Some(win) = w.upgrade() {
                push_store_to_ui(&win, &st);
            }
            downloads::install_store_item(ah.clone(), id_s);
        });
    }
    {
        let w = weak.clone();
        win.on_store_brew_install(move || {
            #[cfg(target_os = "macos")]
            {
                let script = r#"tell application "Terminal"
                    do script "echo '=== Cài đặt PHP, MariaDB, Nginx cho RBWStudio qua Homebrew ===' && brew install php mariadb nginx && echo 'Hoàn tất cài đặt! Bạn có thể đóng Terminal và bấm làm mới ứng dụng.'"
                    activate
                end tell"#;
                match std::process::Command::new("osascript").args(["-e", script]).spawn() {
                    Ok(_) => show_toast(&w, "Đã mở Terminal cài đặt qua Homebrew!", "success"),
                    Err(e) => show_toast(&w, &e.to_string(), "error"),
                }
            }
            #[cfg(not(target_os = "macos"))]
            show_toast(&w, "Chỉ hỗ trợ trên macOS", "info");
        });
    }

    // Settings
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_settings_select_demo_server(move |idx| {
            if let Some(win) = w.upgrade() {
                let guard = st.lock().unwrap();
                let list = guard.demo_servers.clone();
                drop(guard);
                push_demo_servers_to_ui(&win, &list, idx);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_settings_set_default_demo_server(move |idx| {
            let mut guard = st.lock().unwrap();
            if idx <= 0 || (idx as usize) >= guard.demo_servers.len() {
                return;
            }
            let item = guard.demo_servers.remove(idx as usize);
            guard.demo_servers.insert(0, item);
            let list = guard.demo_servers.clone();
            let mut pro_settings = guard.demo_servers_raw_settings.as_object().cloned().unwrap_or_default();
            pro_settings.insert("demo_list".to_string(), Value::Array(list.clone()));
            pro_settings.insert("demo_servers".to_string(), Value::Array(list.clone()));
            guard.demo_servers_raw_settings = Value::Object(pro_settings.clone());
            drop(guard);
            if let Some(win) = w.upgrade() {
                push_demo_servers_to_ui(&win, &list, 0);
            }
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let _ = crate::rbw_pro_backend::dispatch(crate::rbw_pro_backend::ProDispatchRequest {
                    endpoint: "api.php".to_string(),
                    method: "POST".to_string(),
                    query: HashMap::from([("action".to_string(), "saveSettings".to_string())]),
                    body_type: "json".to_string(),
                    body: Some(Value::Object(pro_settings)),
                });
                show_toast(&w_bg, "Đã đặt Server Demo làm mặc định!", "success");
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_settings_add_demo_server(move || {
            let mut guard = st.lock().unwrap();
            let next_n = guard.demo_servers.len() + 1;
            let id = format!("srv_{}", next_n);
            guard.demo_servers.push(json!({
                "id": id,
                "name": format!("Server Demo #{}", next_n),
                "web_domain": "",
                "ftp_host": "",
                "ftp_port": 21,
                "ftp_user": "",
                "ftp_pass": "",
                "ftp_root": "/domains/{domain}/public_html",
                "da_url": "",
                "da_user": "",
                "da_pass": ""
            }));
            let list = guard.demo_servers.clone();
            let new_idx = (list.len() as i32) - 1;
            drop(guard);
            if let Some(win) = w.upgrade() {
                push_demo_servers_to_ui(&win, &list, new_idx);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_settings_update_demo_server(move || {
            if let Some(win) = w.upgrade() {
                let idx = win.get_cfg_active_server_index();
                if idx < 0 {
                    return;
                }
                let mut guard = st.lock().unwrap();
                if let Some(srv) = guard.demo_servers.get_mut(idx as usize) {
                    let port_num = win.get_cfg_srv_ftp_port().trim().parse::<u16>().unwrap_or(21);
                    let existing_id = srv.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let da_url_str = win.get_cfg_srv_da_url().to_string();
                    let derived_da_port = da_url_str
                        .trim()
                        .trim_start_matches("http://")
                        .trim_start_matches("https://")
                        .split('/')
                        .next()
                        .and_then(|auth| auth.rsplit_once(':'))
                        .map(|(_, p)| p.trim().to_string())
                        .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
                        .or_else(|| srv.get("da_port").and_then(|v| v.as_str()).map(|s| s.to_string()).filter(|s| !s.is_empty()))
                        .unwrap_or_else(|| "2222".to_string());
                    *srv = json!({
                        "id": if existing_id.is_empty() { format!("srv_{}", idx + 1) } else { existing_id },
                        "name": win.get_cfg_srv_name().to_string(),
                        "web_domain": win.get_cfg_srv_domain().to_string(),
                        "ftp_host": win.get_cfg_srv_ftp_host().to_string(),
                        "ftp_port": port_num,
                        "ftp_user": win.get_cfg_srv_ftp_user().to_string(),
                        "ftp_pass": win.get_cfg_srv_ftp_pass().to_string(),
                        "ftp_root": win.get_cfg_srv_root_path().to_string(),
                        "da_url": da_url_str,
                        "da_port": derived_da_port,
                        "da_user": win.get_cfg_srv_da_user().to_string(),
                        "da_pass": win.get_cfg_srv_da_pass().to_string(),
                    });
                }
                let list = guard.demo_servers.clone();
                drop(guard);
                push_demo_servers_to_ui(&win, &list, idx);
                show_toast(&w, "Đã cập nhật thông tin Server (nhấn 'Lưu cài đặt' để ghi đĩa)", "success");
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_settings_delete_demo_server(move |idx| {
            let mut guard = st.lock().unwrap();
            if idx >= 0 && (idx as usize) < guard.demo_servers.len() {
                guard.demo_servers.remove(idx as usize);
            }
            let list = guard.demo_servers.clone();
            let next_idx = if list.is_empty() { -1 } else { 0 };
            drop(guard);
            if let Some(win) = w.upgrade() {
                push_demo_servers_to_ui(&win, &list, next_idx);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_settings_apply_quick_paste(move || {
            if let Some(win) = w.upgrade() {
                let raw = win.get_modal_quick_paste_text().to_string();
                let parsed = parse_quick_server_text(&raw);
                let mut idx = win.get_cfg_active_server_index();
                let mut guard = st.lock().unwrap();
                if idx < 0 || (idx as usize) >= guard.demo_servers.len() {
                    let next_id = format!("srv_{}", guard.demo_servers.len() + 1);
                    guard.demo_servers.push(json!({ "id": next_id }));
                    idx = (guard.demo_servers.len() as i32) - 1;
                }
                if let Some(obj) = guard.demo_servers.get_mut(idx as usize).and_then(|v| v.as_object_mut()) {
                    for (k, v) in parsed.as_object().cloned().unwrap_or_default() {
                        if let Some(s) = v.as_str() {
                            if !s.is_empty() {
                                obj.insert(k, Value::String(s.to_string()));
                            }
                        }
                    }
                    let da_u_empty = obj.get("da_user").and_then(|x| x.as_str()).map(|s| s.trim().is_empty()).unwrap_or(true);
                    if da_u_empty {
                        if let Some(u) = obj.get("ftp_user").and_then(|x| x.as_str()).map(|x| x.to_string()).filter(|s| !s.is_empty()) {
                            obj.insert("da_user".to_string(), Value::String(u));
                        }
                    }
                    let da_p_empty = obj.get("da_pass").and_then(|x| x.as_str()).map(|s| s.trim().is_empty()).unwrap_or(true);
                    if da_p_empty {
                        if let Some(p) = obj.get("ftp_pass").and_then(|x| x.as_str()).map(|x| x.to_string()).filter(|s| !s.is_empty()) {
                            obj.insert("da_pass".to_string(), Value::String(p));
                        }
                    }
                    let root_empty = obj.get("ftp_root").and_then(|x| x.as_str()).map(|s| s.trim().is_empty()).unwrap_or(true);
                    if root_empty {
                        if let Some(dom) = obj.get("web_domain").and_then(|x| x.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                            obj.insert("ftp_root".to_string(), Value::String(format!("/domains/{}/public_html", dom)));
                        }
                    }
                }
                let list = guard.demo_servers.clone();
                drop(guard);
                win.set_active_modal(SharedString::from(""));
                push_demo_servers_to_ui(&win, &list, idx);
                show_toast(&w, "Đã điền nhanh thông tin Server Demo!", "success");
            }
        });
    }
    {
        let w = weak.clone();
        win.on_settings_test_demo_server(move || {
            if let Some(win) = w.upgrade() {
                let payload = json!({
                    "ftp_host": win.get_cfg_srv_ftp_host().to_string(),
                    "ftp_port": win.get_cfg_srv_ftp_port().to_string().parse::<u16>().unwrap_or(21),
                    "ftp_user": win.get_cfg_srv_ftp_user().to_string(),
                    "ftp_pass": win.get_cfg_srv_ftp_pass().to_string(),
                    "ftp_root": win.get_cfg_srv_root_path().to_string(),
                    "web_domain": win.get_cfg_srv_domain().to_string(),
                    "da_url": win.get_cfg_srv_da_url().to_string(),
                    "da_user": win.get_cfg_srv_da_user().to_string(),
                    "da_pass": win.get_cfg_srv_da_pass().to_string(),
                });
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    let res = rbw_pro_backend::dispatch(rbw_pro_backend::ProDispatchRequest {
                        endpoint: "api.php".to_string(),
                        method: "POST".to_string(),
                        query: HashMap::from([("action".to_string(), "testDemoConnection".to_string())]),
                        body_type: "json".to_string(),
                        body: Some(payload),
                    });
                    let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or(if ok { "Kết nối thành công!" } else { "Kết nối thất bại!" });
                    show_toast(&w_bg, msg, if ok { "success" } else { "error" });
                });
            }
        });
    }
    {
        let w = weak.clone();
        win.on_settings_browse_folder(move |kind| {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                let p = folder.to_string_lossy().to_string();
                if let Some(win) = w.upgrade() {
                    match kind.as_str() {
                        "source" => win.set_cfg_source_path(SharedString::from(p)),
                        "fonts" => win.set_cfg_font_library_path(SharedString::from(p)),
                        "images" => win.set_cfg_images_pool_path(SharedString::from(p)),
                        _ => {}
                    }
                }
            }
        });
    }
    {
        let w = weak.clone();
        win.on_settings_browse_editor(move || {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                if let Some(win) = w.upgrade() {
                    win.set_cfg_editor_path(SharedString::from(file.to_string_lossy().to_string()));
                }
            }
        });
    }
    {
        let w = weak.clone();
        win.on_settings_check_ai_key(move || {
            if let Some(win) = w.upgrade() {
                let key = win.get_cfg_gemini_api_key().to_string();
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    match pro_tools::check_ai_api_key("gemini", &key) {
                        Ok(r) => show_toast(&w_bg, &r.message, if r.valid { "success" } else { "error" }),
                        Err(e) => show_toast(&w_bg, &e, "error"),
                    }
                });
            }
        });
    }
    {
        let w = weak.clone();
        let ah = app_handle.clone();
        win.on_settings_pick_color(move || {
            let ah_bg = ah.clone();
            let w_bg = w.clone();
            std::thread::spawn(move || {
                match color_picker::pick_color_at_cursor(&ah_bg) {
                    Ok(hex) => show_toast(&w_bg, &format!("Đã copy màu {} vào Clipboard!", hex), "success"),
                    Err(e) => show_toast(&w_bg, &e, "error"),
                }
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        let ah = app_handle.clone();
        win.on_settings_save(move || {
            if let Some(win) = w.upgrade() {
                let mut settings = config::load_app_settings();
                settings.default_web_server = win.get_cfg_default_web_server().to_string();
                settings.vhost_suffix = win.get_cfg_vhost_suffix().to_string();
                settings.web_port = win.get_cfg_web_port().trim().parse().unwrap_or(80);
                settings.mysql_port = win.get_cfg_mysql_port().trim().parse().unwrap_or(3306);
                settings.php_cgi_port = win.get_cfg_php_port().trim().parse().unwrap_or(9000);
                settings.color_picker_hotkey = win.get_cfg_color_hotkey().to_string();
                settings.auto_start = win.get_cfg_auto_start();
                settings.minimize_to_tray = win.get_cfg_minimize_to_tray();
                settings.auto_optimize_php = win.get_cfg_auto_optimize_php();
                settings.admin_vhost_mode = win.get_cfg_admin_vhost_mode();
                settings.low_spec_mode = false;

                let mut demo_cfg = config::load_demo_config();
                demo_cfg.db_naming_mode = win.get_cfg_db_naming_mode();

                let guard = st.lock().unwrap();
                let servers = guard.demo_servers.clone();
                let mut pro_settings = guard.demo_servers_raw_settings.as_object().cloned().unwrap_or_default();
                drop(guard);

                pro_settings.insert("demo_list".to_string(), Value::Array(servers.clone()));
                pro_settings.insert("demo_servers".to_string(), Value::Array(servers));
                pro_settings.insert("db_naming_mode".to_string(), json!(demo_cfg.db_naming_mode));
                pro_settings.insert("source_path".to_string(), Value::String(win.get_cfg_source_path().to_string()));
                let sdb = win.get_cfg_source_db_name().to_string();
                pro_settings.insert("source_db".to_string(), Value::String(sdb.clone()));
                pro_settings.insert("source_db_name".to_string(), Value::String(sdb));
                pro_settings.insert("editor_path".to_string(), Value::String(win.get_cfg_editor_path().to_string()));
                pro_settings.insert("font_source_path".to_string(), Value::String(win.get_cfg_font_library_path().to_string()));
                pro_settings.insert("images_pool_path".to_string(), Value::String(win.get_cfg_images_pool_path().to_string()));
                pro_settings.insert("month_folder_format".to_string(), Value::String(win.get_cfg_month_folder_format().to_string()));
                pro_settings.insert("month_folder_custom".to_string(), Value::String(win.get_cfg_month_folder_custom().to_string()));
                let gkey = win.get_cfg_gemini_api_key().to_string();
                pro_settings.insert("gemini_key".to_string(), Value::String(gkey.clone()));
                pro_settings.insert("gemini_api_key".to_string(), Value::String(gkey));

                let w_bg = w.clone();
                let ah_bg = ah.clone();
                std::thread::spawn(move || {
                    if let Err(e) = config::save_app_settings(&settings) {
                        show_toast(&w_bg, &e, "error");
                        return;
                    }
                    let _ = config::save_demo_config(&demo_cfg);
                    services::generate_vhosts_configs(&settings);
                    color_picker::reload_hotkey(&ah_bg);
                    let _ = rbw_pro_backend::dispatch(rbw_pro_backend::ProDispatchRequest {
                        endpoint: "api.php".to_string(),
                        method: "POST".to_string(),
                        query: HashMap::from([("action".to_string(), "saveSettings".to_string())]),
                        body_type: "json".to_string(),
                        body: Some(Value::Object(pro_settings)),
                    });
                    let svc_st = services::get_service_status();
                    let _ = w_bg.upgrade_in_event_loop(move |win| {
                        push_service_status(&win, &svc_st, &settings);
                    });
                    show_toast(&w_bg, "Đã lưu toàn bộ cài đặt thành công!", "success");
                });
            }
        });
    }

    // About / Update
    {
        let w = weak.clone();
        win.on_update_check(move || {
            let w_bg = w.clone();
            show_toast(&w_bg, "Đang kiểm tra bản mới trên GitHub...", "info");
            std::thread::spawn(move || {
                let info = updater::check_github_update_blocking();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_current_version(SharedString::from(info.current_version.clone()));
                    win.set_has_update(info.has_update);
                    win.set_update_badge_visible(info.has_update);
                    win.set_release_notes(SharedString::from(info.release_notes.clone()));
                    win.set_release_url(SharedString::from(info.download_url.clone()));
                    win.set_asset_download_url(SharedString::from(info.asset_download_url.unwrap_or_default()));
                    let ver_rows: Vec<crate::ReleaseVersionRow> = info
                        .versions
                        .into_iter()
                        .map(|v| crate::ReleaseVersionRow {
                            version: SharedString::from(v.version),
                            edition_label: SharedString::from(v.edition_label),
                            published_at: SharedString::from(v.published_at),
                            release_notes: SharedString::from(v.release_notes),
                            download_url: SharedString::from(v.download_url),
                            asset_download_url: SharedString::from(v.asset_download_url.unwrap_or_default()),
                            is_current: v.is_current,
                            is_newer: v.is_newer,
                            is_latest: v.is_latest,
                        })
                        .collect();
                    win.set_release_versions(ModelRc::new(VecModel::from(ver_rows)));
                    let st_msg = if info.has_update {
                        format!("Có bản mới v{} (bấm 'Cập nhật tự động')", info.latest_version)
                    } else {
                        format!("Bạn đang ở bản mới nhất (v{}).", info.current_version)
                    };
                    win.set_latest_update_status(SharedString::from(st_msg));
                });
            });
        });
    }
    {
        let w = weak.clone();
        win.on_update_install(move |url| {
            let u = url.to_string();
            if u.is_empty() {
                show_toast(&w, "Không tìm thấy gói tải tự động phù hợp OS", "warn");
                return;
            }
            if let Some(win) = w.upgrade() {
                win.set_is_updating(true);
                win.set_update_percent(2.0);
            }
            updater::download_and_apply_update_async(w.clone(), u);
        });
    }
    {
        let w = weak.clone();
        win.on_open_release_detail(move |ver, notes| {
            if let Some(win) = w.upgrade() {
                win.set_modal_release_detail_title(SharedString::from(format!("Chi tiết thay đổi — v{}", ver)));
                win.set_modal_release_detail_body(if notes.trim().is_empty() {
                    SharedString::from("Không có nhật ký thay đổi cho phiên bản này.")
                } else {
                    notes
                });
                win.set_active_modal(SharedString::from("release-notes"));
            }
        });
    }
    win.on_update_restart(|| {
        updater::restart_app();
    });
}
