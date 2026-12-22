use crate::downloads::DownloadItem;
use crate::mail::CaughtEmail;
use crate::sites::SiteInfo;
use crate::{MainWindow, ProImageItemRow};
use image::GenericImageView;
use serde_json::Value;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel, Weak};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub struct DecodedThumb {
    pub index: usize,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct StoreDlProgress {
    pub downloading: bool,
    pub progress: f32,
    pub status: String,
}

#[derive(Clone, Debug)]
pub struct FzHistoryRecord {
    pub id: i32,
    pub pane: String,
    pub label: String,
    pub item_name: String,
    pub from_dir: String,
    pub to_dir: String,
    pub moved_names: Vec<String>,
    pub time_str: String,
    pub undoable: bool,
    pub undone: bool,
}

#[derive(Default)]
pub struct UiRuntimeState {
    pub sites: Vec<SiteInfo>,
    pub emails: Vec<CaughtEmail>,
    pub store_items: Vec<DownloadItem>,
    pub store_progress: HashMap<String, StoreDlProgress>,
    pub demo_servers: Vec<Value>,
    pub demo_servers_raw_settings: Value,

    // FileZilla state
    pub fz_presets: Vec<Value>,
    pub fz_demo_servers: Vec<Value>,
    pub fz_custom_tree: Value,
    pub fz_sm_working_tree: Vec<Value>,
    pub fz_sm_selected_key: String,
    pub fz_server_key: String,
    pub fz_active_server: Option<crate::ftp_explorer::FzServerInput>,
    pub fz_local_entries: Vec<Value>,
    pub fz_local_selected: Vec<bool>,
    pub fz_last_local_path: String,
    pub fz_remote_entries: Vec<Value>,
    pub fz_remote_selected: Vec<bool>,
    pub fz_last_remote_path: String,
    pub fz_history: Vec<FzHistoryRecord>,
    pub fz_history_next_id: i32,
    pub fz_editing_is_local: bool,
    pub fz_editing_path: String,
    pub fz_drag_pane: String,
    pub fz_drag_origin_dir: String,
    pub fz_drag_sources: Vec<(String, String, bool)>,
    pub fz_pending_delete_pane: String,
    pub fz_pending_delete_local_paths: Vec<String>,
    pub fz_pending_delete_remote_items: Vec<(String, bool)>,

    // RBW Pro state
    pub pro_projects: Vec<Value>,
    pub pro_active_project: String,
    pub pro_active_category: String,
    pub pro_active_config: Value,
    pub pro_schema_raw: Value,
    pub pro_schema_state: crate::schema_builder::SchemaBuilderState,
    pub pro_font_results: Vec<Value>,
    pub pro_webp_images: Vec<Value>,
    pub pro_webp_selected: Vec<bool>,
    pub pro_trim_images: Vec<Value>,
    pub pro_trim_selected: Vec<bool>,
    pub pro_am_groups: Vec<Value>,
    pub pro_am_selected: Vec<bool>,
    pub pro_seed_types_cache: HashMap<String, Value>,
    pub pro_seed_subtypes: Value,
    pub pro_seed_images: Vec<Value>,
    pub pro_seed_selected: HashMap<String, Vec<String>>, // sub_key -> rel/file names
    pub pro_fm_entries: Vec<Value>,
    pub pro_sync_diff: Vec<Value>,
    pub pro_backups: Vec<Value>,
    pub pro_demo_server_options: Vec<(String, String)>,
    pub pro_pending_deploy_options: Value,
    pub pro_pending_deploy_db_pass: String,
    pub pro_pending_deploy_pw_updated: bool,
}

pub type SharedState = Arc<Mutex<UiRuntimeState>>;

pub fn new_shared_state() -> SharedState {
    Arc::new(Mutex::new(UiRuntimeState::default()))
}

static TOAST_GEN: AtomicU64 = AtomicU64::new(0);

pub fn show_toast(weak: &Weak<MainWindow>, msg: &str, kind: &str) {
    let gen = TOAST_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let m = msg.to_string();
    let k = kind.to_string();
    let w_clone = weak.clone();
    let _ = weak.upgrade_in_event_loop(move |win| {
        win.set_toast_message(SharedString::from(m));
        win.set_toast_kind(SharedString::from(k));
        win.set_toast_shown(true);
    });
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(3600));
        if TOAST_GEN.load(Ordering::SeqCst) == gen {
            let _ = w_clone.upgrade_in_event_loop(|win| {
                win.set_toast_shown(false);
            });
        }
    });
}

pub fn vec_str_model(items: Vec<String>) -> ModelRc<SharedString> {
    let v: Vec<SharedString> = items.into_iter().map(SharedString::from).collect();
    ModelRc::new(VecModel::from(v))
}

pub fn format_bytes_human(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

pub fn decode_thumbnail_rgba(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()
        .or_else(|| image::open(path).ok())?;
    let (orig_w, orig_h) = img.dimensions();
    let thumb = if orig_w > 240 || orig_h > 180 {
        img.resize(240, 180, image::imageops::FilterType::CatmullRom)
            .to_rgba8()
    } else {
        img.to_rgba8()
    };
    let (w, h) = thumb.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h, thumb.into_raw()))
}

pub fn spawn_async_thumbs(
    weak: Weak<MainWindow>,
    paths: Vec<(usize, String)>,
    target: &'static str, // "webp" | "trim" | "seed"
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        for (idx, p_str) in paths {
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            if let Some((w, h, rgba)) = decode_thumbnail_rgba(Path::new(&p_str)) {
                let w_ui = weak.clone();
                let _ = w_ui.upgrade_in_event_loop(move |win| {
                    let model = match target {
                        "webp" => win.get_pro_webp_images(),
                        "trim" => win.get_pro_trim_images(),
                        _ => win.get_pro_seed_images(),
                    };
                    if let Some(mut row) = model.row_data(idx) {
                        let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, w, h);
                        row.thumb_img = Image::from_rgba8(buf);
                        row.has_thumb = true;
                        let _: () = {
                            if let Some(vec_model) = model.as_any().downcast_ref::<VecModel<ProImageItemRow>>() {
                                vec_model.set_row_data(idx, row);
                            }
                        };
                    }
                });
            }
        }
    });
}
