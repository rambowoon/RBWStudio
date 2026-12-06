use crate::app_state::{format_bytes_human, show_toast, spawn_async_thumbs, vec_str_model, SharedState};
use crate::{
    pro_tools, rbw_pro_backend, services, sites, CacheItemRow, HostEntryRow, MainWindow,
    ProBackupItemRow, ProCategoryRow, ProFontItemRow, ProHistoryItemRow, ProHostFileRow,
    ProImageItemRow, ProMediaGroupRow, ProProjectRow, ProSchemaItemRow, ProSeedSubTypeRow,
    ProStepItemRow, Theme,
};
use base64::Engine;
use serde_json::{json, Map, Value};
use slint::{ComponentHandle, Global, Image, ModelRc, SharedString, VecModel, Weak};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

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

        let is_cfg = p.get("is_configured").and_then(|v| v.as_bool()).unwrap_or(false);
        let demo_url = p.get("demo_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let has_demo = p.get("has_demo").and_then(|v| v.as_bool()).unwrap_or(!demo_url.is_empty());
        if is_cfg { configured += 1; }
        if has_demo { demo_cnt += 1; }
        if let Some(sz) = p.get("size").and_then(|v| v.as_f64()) {
            total_sz += sz;
        }

        let deadline = ni.and_then(|n| n.get("deadline").or_else(|| n.get("completed_at"))).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let days_left = ni.and_then(|n| n.get("days_left")).and_then(|v| v.as_i64()).map(|d| format!("{} ngày", d)).unwrap_or_default();
        let is_done = ni.and_then(|n| n.get("is_done")).and_then(|v| v.as_bool()).unwrap_or(false);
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

        rows.push(ProProjectRow {
            proj_name: SharedString::from(name),
            category: SharedString::from(cat),
            proj_path: SharedString::from(p.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            php_version: SharedString::from(p.get("php_short").or_else(|| p.get("php")).and_then(|v| v.as_str()).unwrap_or("PHP").to_string()),
            has_demo,
            demo_url: SharedString::from(demo_url),
            has_prod: p.get("has_prod").and_then(|v| v.as_bool()).unwrap_or(false),
            lock_demo: p.get("lock_demo").and_then(|v| v.as_bool()).unwrap_or(false),
            lock_prod: p.get("lock_production").and_then(|v| v.as_bool()).unwrap_or(false),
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

pub fn init_pro_dashboard(weak: &Weak<MainWindow>, state: &SharedState) {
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
                let (m_num, lbl, yr) = if let Some((y, m)) = c.split_once('_') {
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
        let projs = proj_res.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        {
            st_bg.lock().unwrap().pro_projects = projs.clone();
        }
        let sys_php = services::get_service_status().active_php;
        let cat_for_ui = active_cat.clone();

        let _ = w_bg.upgrade_in_event_loop(move |win| {
            win.set_pro_sys_php_label(SharedString::from(if sys_php.is_empty() { "PHP --".to_string() } else { sys_php }));
            win.set_pro_active_category(SharedString::from(cat_for_ui));
            win.set_pro_categories(ModelRc::new(VecModel::from(cat_rows)));
            let q = win.get_pro_search_query().to_string();
            push_projects_to_ui(&win, &projs, &q);
        });
    });
}

fn load_category_projects(weak: Weak<MainWindow>, state: SharedState, category: String) {
    std::thread::spawn(move || {
        let proj_res = call_api("getProjects", HashMap::from([("category".to_string(), category)]), None);
        let projs = proj_res.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        {
            state.lock().unwrap().pro_projects = projs.clone();
        }
        let _ = weak.upgrade_in_event_loop(move |win| {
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
                let mode_str = mode.as_str();
                projs.sort_by(|a, b| {
                    if mode_str == "Tên: A → Z" {
                        let na = a.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                        let nb = b.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                        na.cmp(&nb)
                    } else if mode_str == "Tên: Z → A" {
                        let na = a.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                        let nb = b.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                        nb.cmp(&na)
                    } else if mode_str == "Dung lượng: Lớn → Nhỏ" {
                        let sa = a.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let sb = b.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
                    } else if mode_str == "Dung lượng: Nhỏ → Lớn" {
                        let sa = a.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let sb = b.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
                    } else if mode_str == "Cũ nhất trước" {
                        let ma = a.get("mtime").and_then(|v| v.as_u64()).unwrap_or(0);
                        let mb = b.get("mtime").and_then(|v| v.as_u64()).unwrap_or(0);
                        ma.cmp(&mb)
                    } else {
                        let ma = a.get("mtime").and_then(|v| v.as_u64()).unwrap_or(0);
                        let mb = b.get("mtime").and_then(|v| v.as_u64()).unwrap_or(0);
                        mb.cmp(&ma)
                    }
                });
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
                let txt = serde_json::to_string_pretty(&res).unwrap_or_default();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_modal_check_status_report(SharedString::from(txt));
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
                let cat = win.get_modal_new_proj_cat().trim().to_string();
                let db = win.get_modal_new_proj_db().trim().to_string();
                let open_vs = win.get_modal_new_proj_vscode();
                if name.is_empty() {
                    show_toast(&w, "Nhập tên dự án mới!", "warn");
                    return;
                }
                win.set_active_modal(SharedString::from(""));
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                show_toast(&w_bg, &format!("Đang khởi tạo {}...", name), "info");
                std::thread::spawn(move || {
                    let res = call_api(
                        "setupLocalSource",
                        HashMap::from([
                            ("name".to_string(), name.clone()),
                            ("category".to_string(), cat.clone()),
                            ("db_name".to_string(), if db.is_empty() { name.clone() } else { db }),
                        ]),
                        Some(json!({ "forceOverwriteDb": false })),
                    );
                    if open_vs {
                        if let Some(p) = rbw_pro_backend::find_project(&name, if cat.is_empty() { None } else { Some(&cat) }) {
                            let _ = sites::open_in_vscode(&p.path);
                        }
                    }
                    let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Hoàn tất khởi tạo dự án");
                    show_toast(&w_bg, msg, if res.get("status").and_then(|v| v.as_str()) == Some("success") { "success" } else { "error" });
                    init_pro_dashboard(&w_bg, &st_bg);
                });
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_batch_screenshots(move || {
            let cat = w.upgrade().map(|win| win.get_pro_active_category().to_string()).unwrap_or_else(|| "all".to_string());
            let w_bg = w.clone();
            show_toast(&w_bg, "Đang chụp ảnh hàng loạt...", "info");
            std::thread::spawn(move || {
                let res = call_api("batchCaptureScreenshots", HashMap::from([("category".to_string(), cat)]), None);
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Hoàn tất chụp ảnh");
                show_toast(&w_bg, msg, "success");
            });
        });
    }

    // Row quick actions
    {
        let w = weak.clone();
        win.on_pro_auto_login(move |name, cat| {
            let n = name.to_string();
            let c = cat.to_string();
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("autoLoginAdmin", HashMap::from([("name".to_string(), n), ("category".to_string(), c)]), None);
                if let Some(url) = res.get("url").and_then(|v| v.as_str()) {
                    let _ = sites::open_url_in_browser(url);
                } else {
                    show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Không tạo được link Auto-Login"), "error");
                }
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_capture_screenshot(move |name, cat| {
            let n = name.to_string();
            let c = cat.to_string();
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("captureScreenshot", HashMap::from([("name".to_string(), n), ("category".to_string(), c)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã chụp screenshot"), "info");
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
                let res = call_api("toggleLock", HashMap::from([("name".to_string(), n), ("category".to_string(), c)]), None);
                let locked = res.get("locked").and_then(|v| v.as_bool()).unwrap_or(false);
                show_toast(&w_bg, if locked { "Đã khóa Demo!" } else { "Đã mở khóa Demo!" }, "success");
                init_pro_dashboard(&w_bg, &st_bg);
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

                let demo_url = matched_proj.as_ref().and_then(|p| p.get("demo_url")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                let sz = matched_proj.as_ref().and_then(|p| p.get("size_formatted")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                let ni = matched_proj.as_ref().and_then(|p| p.get("nasani_info")).cloned();

                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_in_detail(true);
                    win.set_pro_active_sub_tab(SharedString::from("config"));
                    win.set_pro_detail_name(SharedString::from(n.clone()));
                    win.set_pro_detail_category(SharedString::from(c.clone()));
                    win.set_pro_available_phps(vec_str_model(vers));
                    win.set_pro_detail_php(SharedString::from(cur_php));
                    win.set_pro_detail_has_demo(!demo_url.is_empty());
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
                    "schema" => win.invoke_pro_schema_select_module(win.get_pro_schema_module()),
                    "fonts" => win.invoke_pro_font_search(win.get_pro_font_search_query()),
                    "webp" => win.invoke_pro_webp_scan(),
                    "trim" => win.invoke_pro_trim_scan(),
                    "auto-media" => win.invoke_pro_am_scan(win.get_pro_am_main_key()),
                    "seed" => {
                        st.lock().unwrap().pro_seed_types_cache.clear();
                        load_seed_types_internal(w.clone(), Arc::clone(&st), win.get_pro_seed_main_key().to_string(), true);
                        load_seed_folder_internal(w.clone(), Arc::clone(&st), win.get_pro_seed_folder().to_string());
                    }
                    "filemanager" => win.invoke_pro_fm_list(win.get_pro_fm_current_path()),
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
        win.on_pro_trigger_report(move || {
            if let Some(win) = w.upgrade() {
                let url = win.get_pro_detail_demo_url().to_string();
                if !url.is_empty() {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(url);
                    }
                }
                let _ = sites::open_url_in_browser("https://projects.nasani.vn/ky-thuat/program/list/");
                show_toast(&w, "Đã copy link Demo & mở trang báo cáo Nasani!", "success");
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
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_deploy_demo(move |db_only| {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            if let Some(win) = w.upgrade() {
                win.set_modal_step_title(SharedString::from(format!("Deploy Demo — {}", proj)));
                win.set_modal_step_progress(15.0);
                win.set_modal_step_status_text(SharedString::from("Đang đóng gói & triển khai lên Hosting..."));
                win.set_modal_step_log_text(SharedString::from("Đang thực thi..."));
                win.set_modal_step_items(ModelRc::new(VecModel::from(vec![
                    ProStepItemRow { step_num: 1, step_title: SharedString::from("Chuẩn bị Database & Payload"), step_sub: SharedString::from("Export SQL & nén mã nguồn"), step_state: SharedString::from("running") },
                    ProStepItemRow { step_num: 2, step_title: SharedString::from("Upload & Kích hoạt Bridge"), step_sub: SharedString::from("Giải nén & nạp Database trên server"), step_state: SharedString::from("waiting") },
                ])));
                win.set_active_modal(SharedString::from("pro-step-modal"));
            }
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("deployDemo", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), Some(json!({ "db_only": db_only })));
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Hoàn tất").to_string();
                let log = serde_json::to_string_pretty(&res).unwrap_or(msg.clone());
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_modal_step_progress(100.0);
                    win.set_modal_step_status_text(SharedString::from(msg));
                    win.set_modal_step_log_text(SharedString::from(log));
                    let st_lbl = if ok { "done" } else { "error" };
                    win.set_modal_step_items(ModelRc::new(VecModel::from(vec![
                        ProStepItemRow { step_num: 1, step_title: SharedString::from("Chuẩn bị Database & Payload"), step_sub: SharedString::from("Export SQL & nén mã nguồn"), step_state: SharedString::from(st_lbl) },
                        ProStepItemRow { step_num: 2, step_title: SharedString::from("Upload & Kích hoạt Bridge"), step_sub: SharedString::from("Giải nén & nạp Database trên server"), step_state: SharedString::from(st_lbl) },
                    ])));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_publish_prod(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            show_toast(&w_bg, "Đang Publish lên Production...", "info");
            std::thread::spawn(move || {
                let res = call_api("publishToProduction", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Hoàn tất Publish"), "info");
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_install_ssl(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("installSSL", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Hoàn tất SSL"), "success");
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_integrate_amp(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("integrateAMP", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã tích hợp AMP"), "success");
            });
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
                let saved_url = cfg.get("demo_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let url = if !saved_url.is_empty() {
                    saved_url
                } else if let Some(s) = matched_srv {
                    let dom = s.get("domain").and_then(|v| v.as_str()).unwrap_or("").trim_end_matches('/');
                    if dom.is_empty() { String::new() } else { format!("https://{}/{}", dom, folder.trim_start_matches('/')) }
                } else {
                    String::new()
                };
                win.set_modal_set_demo_url(SharedString::from(url));
                win.set_modal_set_demo_domain(SharedString::from(cfg.get("domain").and_then(|v| v.as_str()).unwrap_or("")));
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
                if let Some(s) = servers.iter().find(|s| s.get("name").and_then(|v| v.as_str()) == Some(chosen.as_str()) || s.get("domain").and_then(|v| v.as_str()) == Some(chosen.as_str())) {
                    let dom = s.get("domain").and_then(|v| v.as_str()).unwrap_or("").trim_end_matches('/');
                    if !dom.is_empty() {
                        win.set_modal_set_demo_url(SharedString::from(format!("https://{}/{}", dom, folder.trim_start_matches('/'))));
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
                win.set_active_modal(SharedString::from(""));
                if !proj.is_empty() {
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
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("pushTools", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã push tools"), "info");
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_cleanup_tools(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("cleanupTools", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã cleanup tools"), "info");
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_download_package(move || {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("downloadPackage", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat)]), None);
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Hoàn tất tải package"), "info");
            });
        });
    }

    // Sub-tab 2: Schema Builder
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_select_module(move |module| {
            let m = module.to_string();
            let file = if m.ends_with(".php") { m.clone() } else { format!("{}.php", m) };
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let res = call_api("loadModuleSchema", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("file".to_string(), file)]), None);
                let presets = call_api("getSchemaPresets", HashMap::new(), None);
                let preset_names: Vec<String> = presets
                    .get("data")
                    .and_then(|v| v.as_object())
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();

                let data = res.get("data").cloned().unwrap_or_else(|| json!({}));
                st_bg.lock().unwrap().pro_schema_raw = data.clone();
                let pretty = serde_json::to_string_pretty(&data).unwrap_or_else(|_| "{}".to_string());
                let items: Vec<ProSchemaItemRow> = data
                    .as_object()
                    .map(|obj| {
                        obj.iter()
                            .map(|(k, v)| ProSchemaItemRow {
                                sub_key: SharedString::from(k),
                                sub_title: SharedString::from(v.get("title_main").or_else(|| v.get("title")).and_then(|x| x.as_str()).unwrap_or(k)),
                                table_name: SharedString::from(""),
                                kind_str: SharedString::from(if v.get("kind").and_then(|x| x.as_str()) == Some("static") { "static" } else { "list" }),
                                ratio_str: SharedString::from(format!("{}×{}", v.get("width").and_then(|x| x.as_u64()).unwrap_or(0), v.get("height").and_then(|x| x.as_u64()).unwrap_or(0))),
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_schema_module(SharedString::from(m));
                    win.set_pro_schema_items(ModelRc::new(VecModel::from(items)));
                    win.set_pro_schema_editor_json(SharedString::from(pretty));
                    win.set_pro_schema_preset_names(vec_str_model(preset_names));
                });
            });
        });
    }
    {
        let w = weak.clone();
        win.on_pro_schema_add_subtype(move |new_key| {
            let nk = new_key.trim().to_string();
            if nk.is_empty() { return; }
            if let Some(win) = w.upgrade() {
                let raw = win.get_pro_schema_editor_json().to_string();
                let mut map = serde_json::from_str::<Map<String, Value>>(&raw).unwrap_or_default();
                map.insert(nk.clone(), json!({ "title_main": nk, "title": true, "images": true, "width": 800, "height": 600 }));
                win.set_pro_schema_editor_json(SharedString::from(serde_json::to_string_pretty(&map).unwrap_or(raw)));
            }
        });
    }
    {
        let w = weak.clone();
        win.on_pro_schema_apply_preset(move |pname| {
            let p = pname.to_string();
            if p.is_empty() { return; }
            let presets = call_api("getSchemaPresets", HashMap::new(), None);
            if let Some(val) = presets.get("data").and_then(|d| d.get(&p)) {
                if let Some(win) = w.upgrade() {
                    let pretty = serde_json::to_string_pretty(val).unwrap_or_default();
                    win.set_pro_schema_editor_json(SharedString::from(pretty));
                    show_toast(&w, &format!("Đã nạp Preset '{}'", p), "success");
                }
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_schema_save(move || {
            if let Some(win) = w.upgrade() {
                let raw = win.get_pro_schema_editor_json().to_string();
                let parsed: Value = match serde_json::from_str(&raw) {
                    Ok(v) => v,
                    Err(e) => {
                        show_toast(&w, &format!("JSON Schema không hợp lệ: {}", e), "error");
                        return;
                    }
                };
                let m = win.get_pro_schema_module().to_string();
                let file = if m.ends_with(".php") { m } else { format!("{}.php", m) };
                let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
                let w_bg = w.clone();
                let st_bg = Arc::clone(&st);
                std::thread::spawn(move || {
                    let res = call_api(
                        "saveModuleSchema",
                        HashMap::new(),
                        Some(json!({ "name": proj, "category": cat, "file": file, "config": parsed })),
                    );
                    if res.get("status").and_then(|v| v.as_str()) == Some("success") {
                        let mut g = st_bg.lock().unwrap();
                        g.pro_seed_types_cache.clear();
                        g.pro_am_groups.clear();
                        show_toast(&w_bg, "Đã lưu Schema & làm mới cache Type!", "success");
                    } else {
                        show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Lỗi lưu Schema"), "error");
                    }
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

                let rows: Vec<ProFontItemRow> = arr
                    .iter()
                    .take(150)
                    .map(|f| {
                        let fam_raw = f.get("family").or_else(|| f.get("name")).and_then(|v| v.as_str()).unwrap_or("");
                        let display_fam = fam_raw.split(" > ").last().unwrap_or(fam_raw);
                        let src = f.get("source").and_then(|v| v.as_str()).unwrap_or("local");
                        let v_list: Vec<String> = f
                            .get("variants")
                            .and_then(|v| v.as_array())
                            .or_else(|| f.get("convert_variants").and_then(|v| v.as_array()))
                            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                            .unwrap_or_default();
                        let v_str = if !v_list.is_empty() {
                            let shown: Vec<String> = v_list.iter().take(6).cloned().collect();
                            if v_list.len() > 6 {
                                format!("{} (+{})", shown.join(", "), v_list.len() - 6)
                            } else {
                                shown.join(", ")
                            }
                        } else {
                            f.get("variants_count").and_then(|v| v.as_u64()).map(|n| format!("{} kiểu", n)).unwrap_or_default()
                        };
                        ProFontItemRow {
                            family_name: SharedString::from(display_fam),
                            variants_str: SharedString::from(v_str),
                            source_kind: SharedString::from(src),
                            is_installed: false,
                            font_path: SharedString::from(f.get("path").or_else(|| f.get("family")).and_then(|v| v.as_str()).unwrap_or("")),
                            font_id: SharedString::from(f.get("id").and_then(|v| v.as_str()).unwrap_or("")),
                        }
                    })
                    .collect();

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
                let mut inst_rows: Vec<ProFontItemRow> = Vec::new();
                for i in &inst_arr {
                    let fam = i.get("family").or_else(|| i.get("name")).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                    let tp = i.get("type").and_then(|v| v.as_str()).unwrap_or("local").to_string();
                    if fam.is_empty() || !seen_fams.insert((fam.clone(), tp.clone())) {
                        continue;
                    }
                    inst_rows.push(ProFontItemRow {
                        family_name: SharedString::from(fam),
                        variants_str: SharedString::from(""),
                        source_kind: SharedString::from(tp),
                        is_installed: true,
                        font_path: SharedString::from(i.get("file").and_then(|v| v.as_str()).unwrap_or("")),
                        font_id: SharedString::from(""),
                    });
                }

                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_font_results(ModelRc::new(VecModel::from(rows)));
                    win.set_pro_installed_fonts(ModelRc::new(VecModel::from(inst_rows)));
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
        let st = Arc::clone(&state);
        win.on_pro_font_install(move |idx| {
            let (proj, cat, f) = {
                let g = st.lock().unwrap();
                (g.pro_active_project.clone(), g.pro_active_category.clone(), g.pro_font_results.get(idx as usize).cloned())
            };
            if let Some(font) = f {
                let w_bg = w.clone();
                std::thread::spawn(move || {
                    let fam_raw = font.get("family").or_else(|| font.get("name")).and_then(|v| v.as_str()).unwrap_or("");
                    let fam = fam_raw.split(" > ").last().unwrap_or(fam_raw);
                    let src = font.get("source").and_then(|v| v.as_str()).unwrap_or("local");
                    let res = if src == "google" {
                        let url = format!("@import url('https://fonts.googleapis.com/css?family={}:400,400i,700,700i&display=swap');", fam.replace(' ', "+"));
                        call_api(
                            "addGoogleFont",
                            HashMap::new(),
                            Some(json!({ "name": proj, "category": cat, "family": fam, "importUrl": url })),
                        )
                    } else {
                        let fp = font.get("path").and_then(|v| v.as_str()).unwrap_or("");
                        let fid = font.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let variants: Vec<String> = font
                            .get("variants")
                            .and_then(|v| v.as_array())
                            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                            .unwrap_or_default();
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
                let res = call_endpoint(
                    "scan_images.php",
                    HashMap::from([("project".to_string(), proj), ("category".to_string(), cat), ("main_key".to_string(), mk.clone())]),
                    None,
                );
                let groups = res.get("groups").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let sel: Vec<bool> = groups
                    .iter()
                    .map(|g| g.get("images").and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false))
                    .collect();
                {
                    let mut g = st_bg.lock().unwrap();
                    g.pro_am_groups = groups.clone();
                    g.pro_am_selected = sel.clone();
                }
                let mut total_cnt: i32 = 0;
                let mut sel_cnt: i32 = 0;
                let rows: Vec<ProMediaGroupRow> = groups
                    .iter()
                    .enumerate()
                    .map(|(i, gr)| {
                        let imgs = gr.get("images").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                        let cnt = imgs.len() as i32;
                        total_cnt += cnt;
                        let is_sel = *sel.get(i).unwrap_or(&false);
                        if is_sel { sel_cnt += cnt; }
                        let preview: Vec<&str> = imgs.iter().take(4).filter_map(|x| x.get("file").and_then(|v| v.as_str())).collect();
                        ProMediaGroupRow {
                            group_key: SharedString::from(gr.get("sub_type").or_else(|| gr.get("key")).and_then(|v| v.as_str()).unwrap_or("")),
                            group_title: SharedString::from(gr.get("title").and_then(|v| v.as_str()).unwrap_or("")),
                            table_name: SharedString::from(gr.get("table").and_then(|v| v.as_str()).unwrap_or("")),
                            ratio_str: SharedString::from(gr.get("ratio_text").and_then(|v| v.as_str()).unwrap_or("—")),
                            matched_count: cnt,
                            files_preview: SharedString::from(preview.join(", ")),
                            is_selected: is_sel,
                        }
                    })
                    .collect();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_am_main_key(SharedString::from(mk));
                    win.set_pro_am_groups(ModelRc::new(VecModel::from(rows)));
                    win.set_pro_am_total_count(total_cnt);
                    win.set_pro_am_selected_count(sel_cnt);
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_am_toggle_group(move |idx| {
            let mut g = st.lock().unwrap();
            if let Some(b) = g.pro_am_selected.get_mut(idx as usize) { *b = !*b; }
            let mut sel_cnt: i32 = 0;
            let rows: Vec<ProMediaGroupRow> = g.pro_am_groups.iter().enumerate().map(|(i, gr)| {
                let imgs = gr.get("images").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let cnt = imgs.len() as i32;
                let is_sel = *g.pro_am_selected.get(i).unwrap_or(&false);
                if is_sel { sel_cnt += cnt; }
                let preview: Vec<&str> = imgs.iter().take(4).filter_map(|x| x.get("file").and_then(|v| v.as_str())).collect();
                ProMediaGroupRow {
                    group_key: SharedString::from(gr.get("sub_type").or_else(|| gr.get("key")).and_then(|v| v.as_str()).unwrap_or("")),
                    group_title: SharedString::from(gr.get("title").and_then(|v| v.as_str()).unwrap_or("")),
                    table_name: SharedString::from(gr.get("table").and_then(|v| v.as_str()).unwrap_or("")),
                    ratio_str: SharedString::from(gr.get("ratio_text").and_then(|v| v.as_str()).unwrap_or("—")),
                    matched_count: cnt,
                    files_preview: SharedString::from(preview.join(", ")),
                    is_selected: is_sel,
                }
            }).collect();
            drop(g);
            if let Some(win) = w.upgrade() {
                win.set_pro_am_groups(ModelRc::new(VecModel::from(rows)));
                win.set_pro_am_selected_count(sel_cnt);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_am_toggle_all(move || {
            let mut g = st.lock().unwrap();
            let any_unselected = g.pro_am_selected.iter().any(|&b| !b);
            for b in &mut g.pro_am_selected { *b = any_unselected; }
            let mut sel_cnt: i32 = 0;
            let rows: Vec<ProMediaGroupRow> = g.pro_am_groups.iter().enumerate().map(|(i, gr)| {
                let imgs = gr.get("images").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let cnt = imgs.len() as i32;
                let is_sel = *g.pro_am_selected.get(i).unwrap_or(&false);
                if is_sel { sel_cnt += cnt; }
                let preview: Vec<&str> = imgs.iter().take(4).filter_map(|x| x.get("file").and_then(|v| v.as_str())).collect();
                ProMediaGroupRow {
                    group_key: SharedString::from(gr.get("sub_type").or_else(|| gr.get("key")).and_then(|v| v.as_str()).unwrap_or("")),
                    group_title: SharedString::from(gr.get("title").and_then(|v| v.as_str()).unwrap_or("")),
                    table_name: SharedString::from(gr.get("table").and_then(|v| v.as_str()).unwrap_or("")),
                    ratio_str: SharedString::from(gr.get("ratio_text").and_then(|v| v.as_str()).unwrap_or("—")),
                    matched_count: cnt,
                    files_preview: SharedString::from(preview.join(", ")),
                    is_selected: is_sel,
                }
            }).collect();
            drop(g);
            if let Some(win) = w.upgrade() {
                win.set_pro_am_groups(ModelRc::new(VecModel::from(rows)));
                win.set_pro_am_selected_count(sel_cnt);
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_am_execute(move || {
            let mk = w.upgrade().map(|win| win.get_pro_am_main_key().to_string()).unwrap_or_else(|| "type-photo".to_string());
            let (proj, cat, flat_imgs) = {
                let g = st.lock().unwrap();
                let mut imgs_out = Vec::new();
                for (i, gr) in g.pro_am_groups.iter().enumerate() {
                    if *g.pro_am_selected.get(i).unwrap_or(&false) {
                        let sub = gr.get("sub_type").or_else(|| gr.get("key")).and_then(|v| v.as_str()).unwrap_or("");
                        if let Some(arr) = gr.get("images").and_then(|v| v.as_array()) {
                            for im in arr {
                                if let Some(f) = im.get("file").and_then(|v| v.as_str()) {
                                    imgs_out.push(json!({ "file": f, "sub_type": sub }));
                                }
                            }
                        }
                    }
                }
                (g.pro_active_project.clone(), g.pro_active_category.clone(), imgs_out)
            };
            if flat_imgs.is_empty() {
                show_toast(&w, "Không có ảnh nào được chọn để Map", "warn");
                return;
            }
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_endpoint(
                    "auto_update.php",
                    HashMap::new(),
                    Some(json!({ "project_name": proj, "category": cat, "main_key": mk, "images": flat_imgs })),
                );
                let ok = res.get("status").and_then(|v| v.as_str()) == Some("success");
                let msg = res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã Map ảnh vào DB!");
                show_toast(&w_bg, msg, if ok { "success" } else { "error" });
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
                if let Some(win) = w.upgrade() {
                    win.set_modal_seed_ai_image_path(SharedString::from(f.to_string_lossy().to_string()));
                }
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
                show_toast(&w_bg, "Đang tạo dữ liệu mẫu...", "info");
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
    {
        let w = weak.clone();
        win.on_pro_fm_set_env(move |env| {
            if let Some(win) = w.upgrade() {
                win.set_pro_fm_env(env);
                win.set_pro_fm_current_path(SharedString::from("/"));
                win.set_pro_fm_editor_path(SharedString::from(""));
                win.set_pro_fm_editor_content(SharedString::from(""));
                win.invoke_pro_fm_list(SharedString::from("/"));
            }
        });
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
            }).map(|e| {
                let is_dir = e.get("is_dir").or_else(|| e.get("isDir")).and_then(|v| v.as_bool()).unwrap_or(false) || e.get("type").and_then(|v| v.as_str()) == Some("dir");
                ProHostFileRow {
                    entry_name: SharedString::from(e.get("name").and_then(|v| v.as_str()).unwrap_or("")),
                    entry_path: SharedString::from(e.get("path").and_then(|v| v.as_str()).unwrap_or("")),
                    is_dir,
                    size_str: SharedString::from(e.get("size_formatted").and_then(|v| v.as_str()).unwrap_or("")),
                    modified: SharedString::from(e.get("modified").and_then(|v| v.as_str()).unwrap_or("")),
                    sync_badge: SharedString::from(""),
                }
            }).collect();
            if let Some(win) = w.upgrade() {
                win.set_pro_fm_entries(ModelRc::new(VecModel::from(rows)));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_fm_list(move |path| {
            let p = path.to_string();
            let env = w.upgrade().map(|win| win.get_pro_fm_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            std::thread::spawn(move || {
                let res = call_api("fmList", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("path".to_string(), p.clone()), ("env".to_string(), env)]), None);
                let arr = res.get("data").or_else(|| res.get("files")).and_then(|v| v.as_array()).cloned().unwrap_or_default();
                { st_bg.lock().unwrap().pro_fm_entries = arr.clone(); }
                let rows: Vec<ProHostFileRow> = arr.iter().map(|e| {
                    let is_dir = e.get("is_dir").or_else(|| e.get("isDir")).and_then(|v| v.as_bool()).unwrap_or(false) || e.get("type").and_then(|v| v.as_str()) == Some("dir");
                    ProHostFileRow {
                        entry_name: SharedString::from(e.get("name").and_then(|v| v.as_str()).unwrap_or("")),
                        entry_path: SharedString::from(e.get("path").and_then(|v| v.as_str()).unwrap_or("")),
                        is_dir,
                        size_str: SharedString::from(e.get("size_formatted").and_then(|v| v.as_str()).unwrap_or("")),
                        modified: SharedString::from(e.get("modified").and_then(|v| v.as_str()).unwrap_or("")),
                        sync_badge: SharedString::from(""),
                    }
                }).collect();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_fm_current_path(SharedString::from(p));
                    win.set_pro_fm_entries(ModelRc::new(VecModel::from(rows)));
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
                let content = res.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_fm_editor_path(SharedString::from(p));
                    win.set_pro_fm_editor_content(SharedString::from(content));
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
                    show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã lưu lên Host!"), "success");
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
        let st = Arc::clone(&state);
        win.on_pro_fm_open_vscode(move |path| {
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let _ = call_api("fmOpenInEditor", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("path".to_string(), path.to_string())]), None);
        });
    }

    // Sub-tab 9: Sync Center & Backups
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_sync_set_env(move |env| {
            st.lock().unwrap().pro_sync_diff.clear();
            if let Some(win) = w.upgrade() {
                win.set_pro_sync_env(env);
                win.set_pro_sync_diff_entries(ModelRc::new(VecModel::from(Vec::<ProHostFileRow>::new())));
            }
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_sync_compare(move || {
            let (env, inc_clear) = w
                .upgrade()
                .map(|win| (win.get_pro_sync_env().to_string(), win.get_pro_sync_clear_data()))
                .unwrap_or_else(|| ("demo".to_string(), false));
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            let st_bg = Arc::clone(&st);
            show_toast(&w_bg, "Đang so sánh Local ↔ Host...", "info");
            std::thread::spawn(move || {
                let res = call_api(
                    "fmSyncCenterCompare",
                    HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("env".to_string(), env)]),
                    Some(json!({ "include_cleardata": inc_clear })),
                );
                let diffs = res.get("files").or_else(|| res.get("data")).and_then(|v| v.as_array()).cloned().unwrap_or_default();
                { st_bg.lock().unwrap().pro_sync_diff = diffs.clone(); }
                let rows: Vec<ProHostFileRow> = diffs.iter().map(|d| {
                    ProHostFileRow {
                        entry_name: SharedString::from(d.get("name").and_then(|v| v.as_str()).unwrap_or("")),
                        entry_path: SharedString::from(d.get("path").and_then(|v| v.as_str()).unwrap_or("")),
                        is_dir: false,
                        size_str: SharedString::from(""),
                        modified: SharedString::from(""),
                        sync_badge: SharedString::from(d.get("status").and_then(|v| v.as_str()).unwrap_or("changed")),
                    }
                }).collect();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_sync_diff_entries(ModelRc::new(VecModel::from(rows)));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_sync_execute_files(move || {
            let env = w.upgrade().map(|win| win.get_pro_sync_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat, diffs) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone(), g.pro_sync_diff.clone()) };
            let mut actions_map = Map::new();
            for d in diffs {
                if let Some(p) = d.get("path").and_then(|v| v.as_str()) {
                    actions_map.insert(p.to_string(), Value::String("upload".to_string()));
                }
            }
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("fmSyncCenterExecute", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("env".to_string(), env)]), Some(json!({ "actions": Value::Object(actions_map) })));
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã đồng bộ file!"), "success");
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_sync_execute_db(move || {
            let env = w.upgrade().map(|win| win.get_pro_sync_env().to_string()).unwrap_or_else(|| "demo".to_string());
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("fmSyncCenterExecuteDb", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("env".to_string(), env), ("direction".to_string(), "push".to_string())]), Some(json!({ "queries": [] })));
                show_toast(&w_bg, res.get("message").and_then(|v| v.as_str()).unwrap_or("Đã đồng bộ Database!"), "info");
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
                let rows: Vec<ProBackupItemRow> = arr.iter().map(|b| {
                    ProBackupItemRow {
                        backup_id: SharedString::from(b.get("file").or_else(|| b.get("id")).and_then(|v| v.as_str()).unwrap_or("")),
                        created_at: SharedString::from(b.get("time_formatted").or_else(|| b.get("created_at")).and_then(|v| v.as_str()).unwrap_or("")),
                        source_kind: SharedString::from(b.get("type").or_else(|| b.get("source")).and_then(|v| v.as_str()).unwrap_or("backup")),
                        files_count_str: SharedString::from(b.get("size_formatted").and_then(|v| v.as_str()).unwrap_or("")),
                        note: SharedString::from(b.get("path").and_then(|v| v.as_str()).unwrap_or("")),
                    }
                }).collect();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_backup_items(ModelRc::new(VecModel::from(rows)));
                });
            });
        });
    }
    {
        let w = weak.clone();
        let st = Arc::clone(&state);
        win.on_pro_backup_view(move |id| {
            let id_s = id.to_string();
            let (proj, cat) = { let g = st.lock().unwrap(); (g.pro_active_project.clone(), g.pro_active_category.clone()) };
            let w_bg = w.clone();
            std::thread::spawn(move || {
                let res = call_api("fmGetBackupContent", HashMap::from([("name".to_string(), proj), ("category".to_string(), cat), ("backup_file".to_string(), id_s)]), None);
                let content = res.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let _ = w_bg.upgrade_in_event_loop(move |win| {
                    win.set_pro_backup_preview_content(SharedString::from(content));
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
