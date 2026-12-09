use crate::{ProSchemaFieldRow, ProSchemaPresetChoiceRow, ProSchemaTypeTabRow};
use serde_json::{json, Map, Value};
use slint::SharedString;
use std::collections::{HashMap, HashSet};

pub const STANDARD_SCHEMA_FILES: [&str; 6] = [
    "type-products.php",
    "type-news.php",
    "type-static.php",
    "type-photo.php",
    "type-newsletters.php",
    "type-tags.php",
];

const MASTER_ORDER: [&str; 28] = [
    "title_main",
    "website",
    "status",
    "slug",
    "seo",
    "schema",
    "copy",
    "tags",
    "view",
    "comment",
    "datePublish",
    "code",
    "regular_price",
    "sale_price",
    "discount",
    "name",
    "desc",
    "desc_cke",
    "content",
    "content_cke",
    "properties",
    "options2",
    "show_images",
    "images",
    "gallery",
    "group",
    "brand",
    "categories",
];

const GROUP_LOGIC: [&str; 13] = [
    "website",
    "slug",
    "slug_categories",
    "slug_brand",
    "view",
    "datePublish",
    "schema",
    "seo",
    "seo_categories",
    "seo_brand",
    "copy",
    "copy_categories",
    "copy_brand",
];

const GROUP_STANDARD: [&str; 28] = [
    "title_main",
    "title_main_categories",
    "title_main_brand",
    "name",
    "name_categories",
    "name_brand",
    "desc",
    "desc_categories",
    "desc_brand",
    "desc_cke",
    "desc_categories_cke",
    "desc_brand_cke",
    "content",
    "content_categories",
    "content_brand",
    "content_cke",
    "content_categories_cke",
    "content_brand_cke",
    "tags",
    "comment",
    "properties",
    "code",
    "regular_price",
    "sale_price",
    "discount",
    "options2",
    "file",
    "send_email",
];

const GROUP_IMAGES: [&str; 6] = [
    "show_images",
    "show_images_categories",
    "show_images_brand",
    "images",
    "gallery",
    "gallery_categories",
];

const GROUP_CATEGORIES: [&str; 2] = ["categories", "brand"];
const GROUP_HIDDEN: [&str; 3] = ["admin_lang", "group", "dropdown"];
const FORCE_MANAGERS: [&str; 4] = ["gallery", "gallery_categories", "options2", "categories"];

const GALLERY_HIDDEN_FIELDS: [&str; 7] = [
    "title_sub_photo",
    "status_photo",
    "number_photo",
    "images_photo",
    "avatar_photo",
    "name_photo",
    "title_main_photo",
];

const LEVEL_ORDER: [&str; 9] = [
    "slug_categories",
    "seo_categories",
    "slug_brand",
    "seo_brand",
    "show_images_categories",
    "show_images_brand",
    "images",
    "gallery",
    "brand",
];

pub struct SchemaBuilderState {
    pub files: Vec<String>,
    pub existing_files: HashSet<String>,
    pub current_file: String,
    pub current_data: Value,
    pub presets: Value,
    pub active_module: String,
    pub admin_lang: bool,
    pub extra_master_keys: Vec<String>,
}

impl Default for SchemaBuilderState {
    fn default() -> Self {
        let embedded = serde_json::from_str::<Value>(include_str!(
            "../../ui/pro/assets/data/schema_presets.json"
        ))
        .unwrap_or_else(|_| json!({}));
        Self {
            files: STANDARD_SCHEMA_FILES.iter().map(|s| (*s).to_string()).collect(),
            existing_files: HashSet::new(),
            current_file: "type-products.php".to_string(),
            current_data: json!({}),
            presets: embedded,
            active_module: String::new(),
            admin_lang: false,
            extra_master_keys: Vec::new(),
        }
    }
}

pub fn slugify_vi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.trim().chars() {
        let mapped = match ch {
            'á' | 'à' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ấ' | 'ầ'
            | 'ẩ' | 'ẫ' | 'ậ' | 'Á' | 'À' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ' | 'Ặ'
            | 'Â' | 'Ấ' | 'Ầ' | 'Ẩ' | 'Ẫ' | 'Ậ' => 'a',
            'đ' | 'Đ' => 'd',
            'é' | 'è' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' | 'É' | 'È' | 'Ẻ'
            | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ' => 'e',
            'í' | 'ì' | 'ỉ' | 'ĩ' | 'ị' | 'Í' | 'Ì' | 'Ỉ' | 'Ĩ' | 'Ị' => 'i',
            'ó' | 'ò' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ớ' | 'ờ'
            | 'ở' | 'ỡ' | 'ợ' | 'Ó' | 'Ò' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ố' | 'Ồ' | 'Ổ' | 'Ỗ' | 'Ộ'
            | 'Ơ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ' => 'o',
            'ú' | 'ù' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' | 'Ú' | 'Ù' | 'Ủ'
            | 'Ũ' | 'Ụ' | 'Ư' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => 'u',
            'ý' | 'ỳ' | 'ỷ' | 'ỹ' | 'ỵ' | 'Ý' | 'Ỳ' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'y',
            c => c.to_ascii_lowercase(),
        };
        if mapped.is_ascii_lowercase() || mapped.is_ascii_digit() {
            out.push(mapped);
        } else {
            out.push('-');
        }
    }
    let mut collapsed = String::with_capacity(out.len());
    let mut prev_dash = false;
    for ch in out.chars() {
        if ch == '-' {
            if !prev_dash && !collapsed.is_empty() {
                collapsed.push('-');
                prev_dash = true;
            }
        } else {
            collapsed.push(ch);
            prev_dash = false;
        }
    }
    collapsed.trim_end_matches('-').to_string()
}

pub fn sanitize_type_key(s: &str) -> String {
    let mut out = String::new();
    for ch in s.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    out
}

fn format_field_label(key: &str) -> String {
    key.replace("_categories", "")
        .replace("_CATEGORIES", "")
        .replace("_brand", "")
        .replace("_BRAND", "")
        .replace("_photo", "")
        .replace("_PHOTO", "")
        .replace('_', " ")
        .trim()
        .to_uppercase()
}

fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.max(1)
}

fn deep_merge(dst: &mut Value, src: &Value) {
    match (dst, src) {
        (Value::Object(dmap), Value::Object(smap)) => {
            for (k, v) in smap {
                if let Some(existing) = dmap.get_mut(k) {
                    if existing.is_object() && v.is_object() {
                        deep_merge(existing, v);
                    } else {
                        *existing = v.clone();
                    }
                } else {
                    dmap.insert(k.clone(), v.clone());
                }
            }
        }
        (d, s) => *d = s.clone(),
    }
}

fn master_default(key: &str) -> Option<Value> {
    match key {
        "title_main" => Some(json!("Tên module")),
        "name" => Some(json!(true)),
        "slug" | "copy" | "tags" | "view" | "comment" | "datePublish" | "code"
        | "regular_price" | "sale_price" | "discount" | "desc" | "desc_cke" | "content"
        | "content_cke" | "show_images" | "properties" | "brand" | "file" => Some(json!(false)),
        "website" => Some(json!({
            "type": {
                "index": "object",
                "detail": "article"
            },
            "title": "tentype",
            "amp": true,
            "route": {
                "controller": "Controller@index",
                "name": "tentype",
                "method": "get",
                "slugs": {
                    "vi": "ten-type"
                }
            }
        })),
        _ => None,
    }
}

fn sort_object_keys(obj: &Map<String, Value>, priority: &[String]) -> Map<String, Value> {
    let mut keys: Vec<String> = obj.keys().cloned().collect();
    let idx_map: HashMap<&str, usize> = priority
        .iter()
        .enumerate()
        .map(|(i, k)| (k.as_str(), i))
        .collect();
    let orig_pos: HashMap<String, usize> =
        keys.iter().enumerate().map(|(i, k)| (k.clone(), i)).collect();

    keys.sort_by(|a, b| {
        let pa = idx_map.get(a.as_str()).copied().unwrap_or(usize::MAX);
        let pb = idx_map.get(b.as_str()).copied().unwrap_or(usize::MAX);
        pa.cmp(&pb)
            .then_with(|| orig_pos.get(a).cmp(&orig_pos.get(b)))
    });

    let mut out = Map::new();
    for k in keys {
        if let Some(v) = obj.get(&k) {
            out.insert(k, v.clone());
        }
    }
    out
}

fn priority_for(ctx: &str, key: &str) -> i32 {
    match ctx {
        "categories" => match key {
            "list" => 10,
            "cat" => 20,
            "item" => 30,
            "sub" => 40,
            _ => 5000,
        },
        "imageItem" => match key {
            "title" => 10,
            "width" => 20,
            "height" => 30,
            "thumb" => 40,
            _ => 5000,
        },
        "galleryItem" => match key {
            "title_main_photo" => 10,
            "title_sub_photo" => 20,
            "status_photo" => 30,
            "number_photo" => 40,
            "images_photo" => 50,
            "avatar_photo" => 60,
            "name_photo" => 70,
            "photo_width" => 80,
            "photo_height" => 90,
            "photo_thumb" => 100,
            "width_photo" => 110,
            "height_photo" => 120,
            "thumb_photo" => 130,
            _ => 5000,
        },
        "website" => match key {
            "type" => 10,
            "title" => 20,
            "bre" => 30,
            "view_page" => 40,
            "amp" => 50,
            "route" => 60,
            _ => 5000,
        },
        "websiteType" => match key {
            "index" => 10,
            "detail" => 20,
            _ => 5000,
        },
        "status" => match key {
            "is_featured" | "noibat" => 10,
            "moi" => 20,
            "banchay" => 30,
            "hienthi" | "is_show" => 10000,
            _ => 5000,
        },
        _ => match key {
            "title_main" => 10,
            "title_main_categories" => 20,
            "title_main_brand" => 30,
            "website" => 40,
            "amp" => 41,
            "route" => 42,
            "controller" => 43,
            "method" => 44,
            "slugs" => 45,
            "send_email" => 50,
            "type" => 60,
            "copy" => 100,
            "copy_categories" => 110,
            "copy_brand" => 120,
            "tags" => 150,
            "slug" => 200,
            "slug_categories" => 210,
            "slug_brand" => 220,
            "status" => 250,
            "status_categories" => 260,
            "status_brand" => 270,
            "show_images" => 300,
            "show_images_categories" => 310,
            "show_images_brand" => 320,
            "images" => 350,
            "gallery" => 400,
            "gallery_categories" => 410,
            "gallery_brand" => 420,
            "view" => 450,
            "comment" => 460,
            "properties" => 470,
            "code" => 480,
            "regular_price" => 490,
            "sale_price" => 500,
            "discount" => 510,
            "datePublish" => 520,
            "name" => 550,
            "name_categories" => 560,
            "name_brand" => 570,
            "desc" => 600,
            "desc_cke" => 610,
            "desc_categories" => 620,
            "desc_categories_cke" => 630,
            "desc_brand" => 640,
            "desc_brand_cke" => 650,
            "content" => 700,
            "content_cke" => 710,
            "content_categories" => 720,
            "content_categories_cke" => 730,
            "content_brand" => 740,
            "content_brand_cke" => 750,
            "schema" => 800,
            "seo" => 850,
            "seo_categories" => 860,
            "seo_brand" => 870,
            "group" => 900,
            "categories" => 920,
            "brand" => 940,
            "options2" => 960,
            "hienthi" | "is_show" => 10000,
            _ => 5000,
        },
    }
}

fn child_context(parent_ctx: &str, key: &str) -> &'static str {
    if parent_ctx == "categories" {
        return "module";
    }
    if parent_ctx == "website" && key == "type" {
        return "websiteType";
    }
    if parent_ctx == "galleryItem" && key == "status_photo" {
        return "status";
    }
    match key {
        "categories" => "categories",
        "images" => "images",
        "gallery" | "gallery_categories" | "gallery_brand" => "gallery",
        "website" => "website",
        "status" | "status_categories" | "status_brand" | "status_photo" => "status",
        _ => "module",
    }
}

pub fn reorder_keys(val: &Value, ctx: &str) -> Value {
    match val {
        Value::Array(arr) => Value::Array(arr.iter().map(|v| reorder_keys(v, ctx)).collect()),
        Value::Object(obj) => {
            let orig_keys: Vec<String> = obj.keys().cloned().collect();
            if ctx == "root" {
                let mut keys = orig_keys.clone();
                let pos: HashMap<String, usize> =
                    orig_keys.iter().enumerate().map(|(i, k)| (k.clone(), i)).collect();
                keys.sort_by(|a, b| {
                    let wa = if a == "hinh-thuc-thanh-toan" { 1 } else { 0 };
                    let wb = if b == "hinh-thuc-thanh-toan" { 1 } else { 0 };
                    wa.cmp(&wb).then_with(|| pos.get(a).cmp(&pos.get(b)))
                });
                let mut out = Map::new();
                for k in keys {
                    if let Some(v) = obj.get(&k) {
                        out.insert(k, reorder_keys(v, "module"));
                    }
                }
                return Value::Object(out);
            }
            if ctx == "images" {
                let mut out = Map::new();
                for k in &orig_keys {
                    if let Some(v) = obj.get(k) {
                        out.insert(k.clone(), reorder_keys(v, "imageItem"));
                    }
                }
                return Value::Object(out);
            }
            if ctx == "gallery" {
                let mut out = Map::new();
                for k in &orig_keys {
                    if let Some(v) = obj.get(k) {
                        out.insert(k.clone(), reorder_keys(v, "galleryItem"));
                    }
                }
                return Value::Object(out);
            }

            let pos: HashMap<String, usize> =
                orig_keys.iter().enumerate().map(|(i, k)| (k.clone(), i)).collect();
            let mut keys = orig_keys;
            keys.sort_by(|a, b| {
                priority_for(ctx, a)
                    .cmp(&priority_for(ctx, b))
                    .then_with(|| pos.get(a).cmp(&pos.get(b)))
            });

            let mut out = Map::new();
            for k in keys {
                if let Some(v) = obj.get(&k) {
                    let sub_ctx = child_context(ctx, &k);
                    out.insert(k, reorder_keys(v, sub_ctx));
                }
            }
            Value::Object(out)
        }
        _ => val.clone(),
    }
}

pub fn deep_clean(val: &Value) -> Value {
    match val {
        Value::Object(obj) => {
            let mut out = Map::new();
            for (k, v) in obj {
                if k == "sync_with_main" {
                    continue;
                }
                if k == "brand" && v.as_bool() == Some(false) {
                    continue;
                }
                out.insert(k.clone(), deep_clean(v));
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(deep_clean).collect()),
        _ => val.clone(),
    }
}

fn value_as_u32(v: Option<&Value>, default: u32) -> u32 {
    match v {
        Some(Value::Number(n)) => n.as_u64().map(|x| x as u32).unwrap_or(default),
        Some(Value::String(s)) => s.trim().parse::<u32>().unwrap_or(default),
        _ => default,
    }
}

impl SchemaBuilderState {
    pub fn set_files_from_api(&mut self, api_files: Vec<String>) {
        self.existing_files = api_files.iter().cloned().collect();
        let mut merged = api_files;
        for std_f in STANDARD_SCHEMA_FILES {
            if !merged.iter().any(|f| f == std_f) {
                merged.push(std_f.to_string());
            }
        }
        self.files = merged;
        if !self.files.iter().any(|f| f == &self.current_file) {
            if self.files.iter().any(|f| f == "type-products.php") {
                self.current_file = "type-products.php".to_string();
            } else if let Some(first) = self.files.first() {
                self.current_file = first.clone();
            }
        }
    }

    pub fn merge_server_presets(&mut self, server_presets: &Value) {
        let mut base = serde_json::from_str::<Value>(include_str!(
            "../../ui/pro/assets/data/schema_presets.json"
        ))
        .unwrap_or_else(|_| json!({}));
        if server_presets.is_object() {
            deep_merge(&mut base, server_presets);
        }
        self.presets = base;
    }

    pub fn file_display_label(&self, fname: &str) -> String {
        if self.existing_files.contains(fname) {
            fname.to_string()
        } else {
            format!("{} (mẫu)", fname)
        }
    }

    pub fn file_labels(&self) -> Vec<String> {
        self.files
            .iter()
            .map(|f| self.file_display_label(f))
            .collect()
    }

    pub fn current_file_label(&self) -> String {
        self.file_display_label(&self.current_file)
    }

    pub fn file_from_label(&self, label: &str) -> String {
        label.trim_end_matches(" (mẫu)").to_string()
    }

    pub fn set_loaded_data(&mut self, data: Value) {
        self.current_data = if data.is_object() { data } else { json!({}) };
        self.extra_master_keys.clear();
        self.normalize_loaded_data();
        let keys = self.editable_keys();
        if self.active_module != "__ALL__" && !keys.iter().any(|k| k == &self.active_module) {
            self.active_module = keys.first().cloned().unwrap_or_default();
        }
        if self.active_module.is_empty() && !keys.is_empty() {
            self.active_module = keys[0].clone();
        }
    }

    pub fn normalize_loaded_data(&mut self) {
        let is_news_or_static =
            self.current_file.contains("news") || self.current_file.contains("static");
        let order = self.master_order();
        if let Some(root) = self.current_data.as_object_mut() {
            let mut keys: Vec<String> = root.keys().cloned().collect();
            keys.sort_by(|a, b| {
                let wa = if a == "hinh-thuc-thanh-toan" { 1 } else { 0 };
                let wb = if b == "hinh-thuc-thanh-toan" { 1 } else { 0 };
                wa.cmp(&wb)
            });
            for k in keys {
                if k == "brand" || k == "default" {
                    continue;
                }
                if let Some(mod_val) = root.get_mut(&k) {
                    if let Some(mod_map) = mod_val.as_object_mut() {
                        if is_news_or_static {
                            mod_map.remove("brand");
                        } else if !mod_map.contains_key("brand") {
                            mod_map.insert("brand".to_string(), json!(false));
                        }
                        *mod_map = sort_object_keys(mod_map, &order);
                    }
                }
            }
        }
    }

    fn master_order(&self) -> Vec<String> {
        let mut out: Vec<String> = MASTER_ORDER.iter().map(|s| (*s).to_string()).collect();
        for extra in &self.extra_master_keys {
            if !out.contains(extra) {
                out.push(extra.clone());
            }
        }
        out
    }

    pub fn editable_keys(&self) -> Vec<String> {
        let Some(root) = self.current_data.as_object() else {
            return Vec::new();
        };
        let mut keys: Vec<String> = root
            .keys()
            .filter(|k| {
                let s = k.as_str();
                if s == "brand" || s == "default" {
                    return false;
                }
                if self.current_file.contains("news") && s == "hinh-thuc-thanh-toan" {
                    return false;
                }
                true
            })
            .cloned()
            .collect();
        keys.sort_by(|a, b| {
            let wa = if a == "hinh-thuc-thanh-toan" { 1 } else { 0 };
            let wb = if b == "hinh-thuc-thanh-toan" { 1 } else { 0 };
            wa.cmp(&wb)
        });
        keys
    }

    pub fn type_tab_rows(&self) -> Vec<ProSchemaTypeTabRow> {
        self.editable_keys()
            .into_iter()
            .enumerate()
            .map(|(idx, k)| {
                let title = self
                    .current_data
                    .get(&k)
                    .and_then(|v| v.get("title_main"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("No Title")
                    .to_string();
                ProSchemaTypeTabRow {
                    is_active: self.active_module == k,
                    type_key: SharedString::from(k),
                    title: SharedString::from(title),
                    index_num: (idx + 1) as i32,
                }
            })
            .collect()
    }

    pub fn live_preview_json(&self) -> String {
        let ordered = reorder_keys(&self.current_data, "root");
        let cleaned = deep_clean(&ordered);
        serde_json::to_string_pretty(&cleaned).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn clean_for_save(&self) -> Value {
        let ordered = reorder_keys(&self.current_data, "root");
        deep_clean(&ordered)
    }

    pub fn skeleton_button_label(&self) -> String {
        let f = &self.current_file;
        if f.contains("newsletters") {
            "Khởi tạo bộ khung Newsletters chuẩn".to_string()
        } else if f.contains("news") {
            "Khởi tạo bộ khung Tin tức chuẩn".to_string()
        } else if f.contains("static") {
            "Khởi tạo bộ khung Trang tĩnh chuẩn".to_string()
        } else if f.contains("product") {
            "Khởi tạo bộ khung Sản phẩm chuẩn".to_string()
        } else if f.contains("photo") {
            "Khởi tạo bộ khung Hình ảnh chuẩn".to_string()
        } else {
            String::new()
        }
    }

    pub fn skeleton_confirm_message(&self) -> String {
        let f = &self.current_file;
        if f.contains("newsletters") {
            "Bạn có muốn khởi tạo bộ khung chuẩn cho Newsletters (Liên hệ, Đặt lịch)?".to_string()
        } else if f.contains("news") {
            "Bạn có muốn khởi tạo bộ khung chuẩn cho News (Tin tức, Thư viện ảnh, Tiêu chí)?"
                .to_string()
        } else if f.contains("static") {
            "Bạn có muốn khởi tạo bộ khung chuẩn cho Trang tĩnh (Giới thiệu, Slogan, Footer)?"
                .to_string()
        } else if f.contains("product") {
            "Bạn có muốn khởi tạo bộ khung chuẩn cho Sản phẩm (Sản phẩm)?".to_string()
        } else if f.contains("photo") {
            "Bạn có muốn khởi tạo bộ khung chuẩn cho Hình ảnh (Logo, Favicon, Slideshow, Đối tác, Mạng xã hội)?"
                .to_string()
        } else {
            "Khởi tạo bộ khung chuẩn cho file này?".to_string()
        }
    }

    pub fn sync_labels(&mut self) {
        let Some(root) = self.current_data.as_object_mut() else {
            return;
        };
        let keys: Vec<String> = root.keys().cloned().collect();
        for key in keys {
            let Some(module) = root.get_mut(&key).and_then(|v| v.as_object_mut()) else {
                continue;
            };
            let title = module
                .get("title_main")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if let Some(website) = module.get_mut("website").and_then(|v| v.as_object_mut()) {
                website.insert("title".to_string(), json!(title));
            }
            if let Some(gallery) = module.get_mut("gallery").and_then(|v| v.as_object_mut()) {
                for g_val in gallery.values_mut() {
                    if let Some(g_obj) = g_val.as_object_mut() {
                        let txt = if self.admin_lang {
                            format!("hinhanh{}", title)
                        } else {
                            format!("Hình ảnh {}", title)
                        };
                        g_obj.insert("title_main_photo".to_string(), json!(txt));
                    }
                }
            }
        }
    }

    pub fn toggle_global_lang(&mut self, active: bool) {
        self.admin_lang = active;
        self.sync_labels();
    }

    pub fn preset_choices_for_create(&self) -> (Vec<String>, Vec<String>) {
        let mut labels = vec!["-- Trống (Mặc định) --".to_string()];
        let mut keys = vec!["".to_string()];
        if let Some(groups) = self.presets.as_object() {
            for (g_key, g_val) in groups {
                if let Some(g_map) = g_val.as_object() {
                    for (p_key, p_val) in g_map {
                        let pname = p_val
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or(p_key);
                        labels.push(format!("[{}] {}", g_key.to_uppercase(), pname));
                        keys.push(format!("preset:{}.{}", g_key, p_key));
                    }
                }
            }
        }
        for k in self.editable_keys() {
            labels.push(format!("Nhân bản: {}", k));
            keys.push(format!("clone:{}", k));
        }
        (labels, keys)
    }

    pub fn preset_choices_for_apply(&self) -> Vec<ProSchemaPresetChoiceRow> {
        let mut rows = Vec::new();
        let mut cat_guess = "products";
        if self.current_file.contains("newsletters") {
            cat_guess = "newsletters";
        } else if self.current_file.contains("news") {
            cat_guess = "news";
        } else if self.current_file.contains("static") {
            cat_guess = "static";
        } else if self.current_file.contains("photo") {
            cat_guess = "photos";
        }

        if let Some(g_map) = self.presets.get(cat_guess).and_then(|v| v.as_object()) {
            rows.push(ProSchemaPresetChoiceRow {
                group_label: SharedString::from(cat_guess.to_uppercase()),
                value_key: SharedString::from(""),
                display_label: SharedString::from("CHỌN CẤU HÌNH MẪU"),
                is_header: true,
            });
            for (p_key, p_val) in g_map {
                let pname = p_val
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(p_key);
                rows.push(ProSchemaPresetChoiceRow {
                    group_label: SharedString::from(cat_guess.to_uppercase()),
                    value_key: SharedString::from(format!("preset:{}.{}", cat_guess, p_key)),
                    display_label: SharedString::from(pname),
                    is_header: false,
                });
            }
        }

        if let Some(groups) = self.presets.as_object() {
            let mut added_other = false;
            for (g_key, g_val) in groups {
                if g_key == cat_guess {
                    continue;
                }
                if let Some(g_map) = g_val.as_object() {
                    if !added_other {
                        rows.push(ProSchemaPresetChoiceRow {
                            group_label: SharedString::from("OTHER"),
                            value_key: SharedString::from(""),
                            display_label: SharedString::from("MẪU NHÓM KHÁC"),
                            is_header: true,
                        });
                        added_other = true;
                    }
                    for (p_key, p_val) in g_map {
                        let pname = p_val
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or(p_key);
                        rows.push(ProSchemaPresetChoiceRow {
                            group_label: SharedString::from(g_key.to_uppercase()),
                            value_key: SharedString::from(format!("preset:{}.{}", g_key, p_key)),
                            display_label: SharedString::from(format!(
                                "[{}] {}",
                                g_key.to_uppercase(),
                                pname
                            )),
                            is_header: false,
                        });
                    }
                }
            }
        }
        rows
    }

    pub fn create_type(
        &mut self,
        preset_val: &str,
        raw_key: &str,
        raw_title: &str,
    ) -> Result<String, String> {
        let key = sanitize_type_key(raw_key);
        if key.is_empty() {
            return Err("Vui lòng nhập tên Type (ví dụ: tin-tuc)".to_string());
        }
        let root = self
            .current_data
            .as_object()
            .cloned()
            .unwrap_or_default();
        if root.contains_key(&key) {
            return Err("Type này đã tồn tại trong file!".to_string());
        }
        let title_val = raw_title.trim().to_string();

        let mut new_mod = if let Some(src_key) = preset_val.strip_prefix("clone:") {
            let Some(src) = root.get(src_key).cloned() else {
                return Err(format!("Không tìm thấy Type gốc '{}'", src_key));
            };
            let mut cloned = src;
            if let Some(m) = cloned.as_object_mut() {
                let src_title = m
                    .get("title_main")
                    .and_then(|v| v.as_str())
                    .unwrap_or(src_key)
                    .to_string();
                let new_title = if title_val.is_empty() {
                    format!("Copy of {}", src_title)
                } else {
                    title_val
                };
                m.insert("title_main".to_string(), json!(new_title));
            }
            cloned
        } else if let Some(rest) = preset_val.strip_prefix("preset:") {
            let Some((grp, pk)) = rest.split_once('.') else {
                return Err("Preset không hợp lệ".to_string());
            };
            let Some(p_obj) = self.presets.get(grp).and_then(|g| g.get(pk)) else {
                return Err("Không tìm thấy khuôn mẫu Preset!".to_string());
            };
            let mut cfg = p_obj
                .get("data")
                .or_else(|| p_obj.get("config"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            if let Some(m) = cfg.as_object_mut() {
                let pname = p_obj
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&key);
                let new_title = if title_val.is_empty() {
                    pname.to_string()
                } else {
                    title_val
                };
                m.insert("title_main".to_string(), json!(new_title));
            }
            cfg
        } else {
            let is_news_or_static =
                self.current_file.contains("news") || self.current_file.contains("static");
            let new_title = if title_val.is_empty() {
                key.clone()
            } else {
                title_val
            };
            let mut obj = json!({
                "title_main": new_title,
                "slug": true,
                "copy": true,
                "tags": false,
                "view": true,
                "comment": false,
                "datePublish": true,
                "status": {
                    "is_featured": "noibat",
                    "is_show": "hienthi"
                },
                "images": {
                    "photo": {
                        "title": "anhdaidien",
                        "width": 800,
                        "height": 800,
                        "thumb": "500x500x1"
                    }
                },
                "show_images": true,
                "gallery": {
                    key.clone(): {
                        "title_main_photo": format!("Hình ảnh {}", key),
                        "title_sub_photo": "hinhanh",
                        "status_photo": { "is_show": "hienthi" },
                        "number_photo": 3,
                        "images_photo": true,
                        "avatar_photo": true,
                        "name_photo": true,
                        "photo_width": 800,
                        "photo_height": 800,
                        "photo_thumb": "800x800x1",
                        "sync_with_main": true
                    }
                },
                "code": true,
                "regular_price": true,
                "sale_price": true,
                "discount": true,
                "name": true,
                "desc": true,
                "desc_cke": true,
                "content": true,
                "content_cke": true,
                "seo": true,
                "schema": true,
                "categories": {
                    "list": {
                        "title_main_categories": "danhmuccap1",
                        "images": {
                            "photo": {
                                "title": "anhdaidien",
                                "width": "500",
                                "height": "500",
                                "thumb": "500x500x1"
                            }
                        },
                        "copy_categories": true,
                        "show_images_categories": true,
                        "slug_categories": true,
                        "status_categories": { "is_featured": "noibat", "is_show": "hienthi" },
                        "name_categories": true,
                        "desc_categories": false,
                        "desc_categories_cke": false,
                        "content_categories": true,
                        "content_categories_cke": true,
                        "seo_categories": true
                    }
                }
            });
            if !is_news_or_static {
                if let Some(m) = obj.as_object_mut() {
                    m.insert(
                        "brand".to_string(),
                        json!({
                            "title_main_brand": "danhmuchang",
                            "images": {
                                "photo": {
                                    "title": "anhdaidien",
                                    "width": "500",
                                    "height": "500",
                                    "thumb": "500x500x1"
                                }
                            },
                            "copy_brand": true,
                            "show_images_brand": true,
                            "slug_brand": true,
                            "status_brand": { "is_show": "hienthi" },
                            "name_brand": true,
                            "desc_brand": false,
                            "desc_brand_cke": false,
                            "content_brand": true,
                            "content_brand_cke": true,
                            "seo_brand": true
                        }),
                    );
                }
            }
            obj
        };

        if let Some(m) = new_mod.as_object_mut() {
            if self.current_file.contains("news") || self.current_file.contains("static") {
                m.remove("brand");
            }
        }
        if !self.current_data.is_object() {
            self.current_data = json!({});
        }
        if let Some(root_mut) = self.current_data.as_object_mut() {
            root_mut.insert(key.clone(), new_mod);
        }
        self.active_module = key.clone();
        self.sync_labels();
        self.normalize_loaded_data();
        Ok(key)
    }

    pub fn delete_type(&mut self, mod_key: &str) {
        if let Some(root) = self.current_data.as_object_mut() {
            root.remove(mod_key);
        }
        let keys = self.editable_keys();
        if self.active_module == mod_key {
            self.active_module = keys.first().cloned().unwrap_or_default();
        }
    }

    pub fn apply_preset_to_type(&mut self, mod_key: &str, preset_val: &str) -> Result<String, String> {
        let rest = preset_val.strip_prefix("preset:").unwrap_or(preset_val);
        let Some((grp, pk)) = rest.split_once('.') else {
            return Err("Preset không hợp lệ".to_string());
        };
        let Some(p_obj) = self.presets.get(grp).and_then(|g| g.get(pk)).cloned() else {
            return Err("Không tìm thấy Preset".to_string());
        };
        let tpl = p_obj
            .get("data")
            .or_else(|| p_obj.get("config"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Some(target) = self
            .current_data
            .as_object_mut()
            .and_then(|m| m.get_mut(mod_key))
        {
            deep_merge(target, &tpl);
        }
        self.normalize_loaded_data();
        let pname = p_obj
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(pk)
            .to_string();
        Ok(pname)
    }

    pub fn init_skeleton(&mut self) -> Result<String, String> {
        if !self.current_data.is_object() {
            self.current_data = json!({});
        }
        let f = self.current_file.clone();
        let presets = self.presets.clone();
        let mut added: Vec<String> = Vec::new();

        let mut insert_from = |mod_key: &str, grp: &str, pk: &str, fallback: Option<Value>| {
            if let Some(root) = self.current_data.as_object_mut() {
                if root.contains_key(mod_key) {
                    return;
                }
                if let Some(p_obj) = presets.get(grp).and_then(|g| g.get(pk)) {
                    let mut cfg = p_obj
                        .get("data")
                        .or_else(|| p_obj.get("config"))
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    if let Some(m) = cfg.as_object_mut() {
                        if let Some(pname) = p_obj.get("name").and_then(|v| v.as_str()) {
                            m.insert("title_main".to_string(), json!(pname));
                        }
                    }
                    root.insert(mod_key.to_string(), cfg);
                    added.push(mod_key.to_string());
                } else if let Some(fb) = fallback {
                    root.insert(mod_key.to_string(), fb);
                    added.push(mod_key.to_string());
                }
            }
        };

        let msg = if f.contains("newsletters") {
            insert_from("lien-he", "newsletters", "lien_he", None);
            insert_from(
                "dat-lich",
                "newsletters",
                "dat_lich",
                Some(json!({
                    "title_main": "datlich",
                    "file": true,
                    "send_email": true,
                    "email": true,
                    "fullname": true,
                    "phone": true,
                    "address": true,
                    "subject": true,
                    "show_subject": true,
                    "show_fullname": true,
                    "show_phone": false
                })),
            );
            "Đã khởi tạo bộ khung Newsletters!"
        } else if f.contains("news") {
            insert_from("tin-tuc", "news", "tin_tuc_full", None);
            insert_from("tieu-chi", "news", "tieu_chi", None);
            insert_from("thu-vien-anh", "news", "thu_vien_anh", None);
            "Đã khởi tạo bộ khung Tin tức!"
        } else if f.contains("static") {
            insert_from("gioi-thieu", "static", "gioi_thieu", None);
            insert_from("slogan", "static", "slogan", None);
            insert_from("footer", "static", "footer", None);
            "Đã khởi tạo bộ khung Trang tĩnh!"
        } else if f.contains("product") {
            insert_from("san-pham", "products", "san_pham", None);
            "Đã khởi tạo bộ khung Sản phẩm!"
        } else if f.contains("photo") {
            for k in ["logo", "favicon", "slideshow", "doi-tac", "social"] {
                let pk = k.replace('-', "_");
                insert_from(k, "photos", &pk, None);
            }
            "Đã khởi tạo bộ khung Hình ảnh!"
        } else {
            return Err("File này không có bộ khung mẫu!".to_string());
        };

        self.normalize_loaded_data();
        if let Some(first) = self.editable_keys().first() {
            self.active_module = first.clone();
        }
        Ok(msg.to_string())
    }

    fn get_mut_at(&mut self, parts: &[&str]) -> Option<&mut Value> {
        let mut cur = &mut self.current_data;
        for &p in parts {
            cur = cur.as_object_mut()?.get_mut(p)?;
        }
        Some(cur)
    }

    fn get_at(&self, parts: &[&str]) -> Option<&Value> {
        let mut cur = &self.current_data;
        for &p in parts {
            cur = cur.as_object()?.get(p)?;
        }
        Some(cur)
    }

    fn set_at(&mut self, parts: &[&str], val: Value) {
        if parts.is_empty() {
            return;
        }
        let mut cur = &mut self.current_data;
        for &p in &parts[..parts.len() - 1] {
            if !cur.is_object() {
                *cur = json!({});
            }
            let map = cur.as_object_mut().unwrap();
            if !map.contains_key(p) || !map.get(p).map(|v| v.is_object()).unwrap_or(false) {
                map.insert(p.to_string(), json!({}));
            }
            cur = map.get_mut(p).unwrap();
        }
        if let Some(last) = parts.last() {
            if let Some(map) = cur.as_object_mut() {
                map.insert((*last).to_string(), val);
            }
        }
    }

    fn delete_at(&mut self, parts: &[&str]) {
        if parts.is_empty() {
            return;
        }
        let Some(parent) = self.get_mut_at(&parts[..parts.len() - 1]) else {
            return;
        };
        if let Some(map) = parent.as_object_mut() {
            if let Some(last) = parts.last() {
                map.remove(*last);
            }
        }
    }

    fn is_product_context(&self, path: &str) -> bool {
        let cf = self.current_file.to_ascii_lowercase();
        let parts: Vec<&str> = path.split('.').collect();
        cf.ends_with("type-products.php")
            || cf.ends_with("type-product.php")
            || cf.contains("product")
            || parts.first().copied() == Some("san-pham")
            || parts.contains(&"products")
    }

    fn sync_gallery_to_main(&mut self, gallery_path: &str) {
        let g_parts: Vec<&str> = gallery_path.split('.').collect();
        if g_parts.is_empty() {
            return;
        }
        let mut parent_parts = g_parts[..g_parts.len() - 1].to_vec();
        let g_key = g_parts[g_parts.len() - 1];

        let main_img_val = {
            let mut img_parts = parent_parts.clone();
            img_parts.push("images");
            self.get_at(&img_parts).and_then(|imgs| {
                imgs.get("photo")
                    .or_else(|| imgs.as_object().and_then(|m| m.values().next()))
            }).cloned()
        };

        let Some(main_img) = main_img_val else {
            return;
        };
        let w_u = value_as_u32(main_img.get("width"), 800);
        let h_u = value_as_u32(main_img.get("height"), 800);
        let scale = parse_thumb_scale(main_img.get("thumb").and_then(|v| v.as_str()).unwrap_or(""));
        let w = json!(w_u);
        let h = json!(h_u);
        let t = json!(format!("{}x{}x{}", w_u, h_u, scale));

        parent_parts.push(g_key);
        if let Some(gal_map) = self.get_mut_at(&parent_parts).and_then(|v| v.as_object_mut()) {
            for (_alb_k, alb_v) in gal_map.iter_mut() {
                if let Some(alb) = alb_v.as_object_mut() {
                    if alb.get("sync_with_main").and_then(|v| v.as_bool()) == Some(false) {
                        continue;
                    }
                    if alb.contains_key("width_photo") {
                        alb.insert("width_photo".to_string(), w.clone());
                        alb.insert("height_photo".to_string(), h.clone());
                        alb.insert("thumb_photo".to_string(), t.clone());
                    } else if alb.contains_key("width") {
                        alb.insert("width".to_string(), w.clone());
                        alb.insert("height".to_string(), h.clone());
                        alb.insert("thumb".to_string(), t.clone());
                    } else {
                        alb.insert("photo_width".to_string(), w.clone());
                        alb.insert("photo_height".to_string(), h.clone());
                        alb.insert("photo_thumb".to_string(), t.clone());
                    }
                }
            }
        }
    }

    fn find_sibling_gallery_path(&self, img_item_path: &str) -> Option<String> {
        let parts: Vec<&str> = img_item_path.split('.').collect();
        let idx = parts
            .iter()
            .position(|&p| p == "images" || p == "images_categories" || p == "images_brand")?;
        let base_parts = &parts[..idx];
        let g_name = if parts.get(idx) == Some(&"images_categories") {
            "gallery_categories"
        } else if parts.get(idx) == Some(&"images_brand") {
            "gallery_brand"
        } else {
            "gallery"
        };
        if base_parts.is_empty() {
            return Some(g_name.to_string());
        }
        Some(format!("{}.{}", base_parts.join("."), g_name))
    }

    pub fn update_bool(&mut self, path: &str, val: bool) -> bool {
        let parts: Vec<&str> = path.split('.').collect();
        let Some(&last_key) = parts.last() else {
            return false;
        };
        let parent_parts = &parts[..parts.len() - 1];
        let is_product = self.is_product_context(path);

        self.set_at(&parts, json!(val));

        let mut rebuild = false;
        match last_key {
            "sync_with_main" => {
                if val {
                    if let Some(gal_path) = self.find_sibling_gallery_path_from_gallery_item(path) {
                        self.sync_gallery_to_main(&gal_path);
                    }
                }
                rebuild = true;
            }
            "slug" => {
                let deps = ["view", "datePublish", "schema", "seo", "content", "content_cke"];
                for d in deps {
                    let mut dp = parent_parts.to_vec();
                    dp.push(d);
                    if !val {
                        self.delete_at(&dp);
                    } else {
                        self.set_at(&dp, json!(true));
                    }
                }
                rebuild = true;
            }
            "slug_categories" => {
                let mut dp = parent_parts.to_vec();
                dp.push("seo_categories");
                if !val {
                    self.delete_at(&dp);
                } else {
                    self.set_at(&dp, json!(true));
                }
                rebuild = true;
            }
            "slug_brand" => {
                let mut dp = parent_parts.to_vec();
                dp.push("seo_brand");
                if !val {
                    self.delete_at(&dp);
                } else {
                    self.set_at(&dp, json!(true));
                }
                rebuild = true;
            }
            "show_images" => {
                let mut p_img = parent_parts.to_vec();
                p_img.push("images");
                let mut p_gal = parent_parts.to_vec();
                p_gal.push("gallery");
                if !val {
                    self.delete_at(&p_img);
                    self.delete_at(&p_gal);
                } else {
                    let existing_imgs = self.get_at(&p_img).map(|v| v.is_object()).unwrap_or(false);
                    if !existing_imgs {
                        self.set_at(
                            &p_img,
                            json!({
                                "photo": {
                                    "title": "anhdaidien",
                                    "width": if is_product { 800 } else { 400 },
                                    "height": if is_product { 800 } else { 400 },
                                    "thumb": if is_product { "500x500x1" } else { "400x400x1" }
                                }
                            }),
                        );
                    }
                    let existing_gal = self
                        .get_at(&p_gal)
                        .and_then(|v| v.as_object())
                        .map(|m| !m.is_empty())
                        .unwrap_or(false);
                    if !existing_gal {
                        let alb_key = if !self.active_module.is_empty() && self.active_module != "__ALL__" {
                            self.active_module.clone()
                        } else if let Some(first) = parts.first() {
                            (*first).to_string()
                        } else {
                            "album".to_string()
                        };
                        self.set_at(
                            &p_gal,
                            json!({
                                alb_key: {
                                    "title_main_photo": "Hình ảnh",
                                    "title_sub_photo": "hinhanh",
                                    "status_photo": { "is_show": "hienthi" },
                                    "number_photo": 3,
                                    "images_photo": true,
                                    "avatar_photo": true,
                                    "name_photo": true,
                                    "photo_width": 800,
                                    "photo_height": 800,
                                    "photo_thumb": "800x800x1"
                                }
                            }),
                        );
                    }
                }
                rebuild = true;
            }
            "show_images_categories" | "show_images_brand" => {
                let mut p_img = parent_parts.to_vec();
                p_img.push("images");
                if !val {
                    self.delete_at(&p_img);
                } else {
                    let existing_imgs = self.get_at(&p_img).map(|v| v.is_object()).unwrap_or(false);
                    if !existing_imgs {
                        self.set_at(
                            &p_img,
                            json!({
                                "photo": {
                                    "title": "anhdaidien",
                                    "width": "500",
                                    "height": "500",
                                    "thumb": "500x500x1"
                                }
                            }),
                        );
                    }
                }
                rebuild = true;
            }
            "gallery" | "gallery_categories" | "options2" => {
                if val {
                    if !self.get_at(&parts).map(|v| v.is_object()).unwrap_or(false) {
                        self.set_at(&parts, json!({}));
                    }
                } else {
                    self.delete_at(&parts);
                }
                rebuild = true;
            }
            _ => {}
        }
        rebuild
    }

    fn find_sibling_gallery_path_from_gallery_item(&self, item_path: &str) -> Option<String> {
        let parts: Vec<&str> = item_path.split('.').collect();
        let idx = parts
            .iter()
            .position(|&p| p == "gallery" || p == "gallery_categories" || p == "gallery_brand")?;
        Some(parts[..=idx].join("."))
    }

    pub fn update_text(&mut self, path: &str, val: &str) -> bool {
        let parts: Vec<&str> = path.split('.').collect();
        let Some(&last_key) = parts.last() else {
            return false;
        };
        let trimmed = val.trim();
        let new_val = if let Ok(num) = trimmed.parse::<i64>() {
            if trimmed == num.to_string() && last_key != "title_main" {
                json!(num)
            } else {
                json!(val)
            }
        } else {
            json!(val)
        };
        self.set_at(&parts, new_val);
        if last_key == "title_main" {
            self.sync_labels();
            return true;
        }
        false
    }

    pub fn delete_option(&mut self, path: &str) {
        let parts: Vec<&str> = path.split('.').collect();
        if parts.last().copied() == Some("brand") {
            self.set_at(&parts, json!(false));
        } else {
            self.delete_at(&parts);
        }
    }

    pub fn add_custom_option(&mut self, mod_key: &str, raw_key: &str) -> Result<bool, String> {
        let key = raw_key.trim().to_string();
        if key.is_empty() {
            return Err("Vui lòng nhập tên key!".to_string());
        }
        let Some(mod_map) = self
            .current_data
            .as_object_mut()
            .and_then(|r| r.get_mut(mod_key))
            .and_then(|v| v.as_object_mut())
        else {
            return Err("Không tìm thấy Type!".to_string());
        };
        if mod_map.contains_key(&key) {
            return Err(format!("Key '{}' đã tồn tại!", key));
        }
        if key == "gallery" || key == "gallery_categories" {
            mod_map.insert(key, json!({}));
            return Ok(true);
        }
        mod_map.insert(key.clone(), json!(true));
        if !MASTER_ORDER.contains(&key.as_str()) && !self.extra_master_keys.contains(&key) {
            self.extra_master_keys.push(key);
        }
        Ok(false)
    }

    pub fn add_website_amp(&mut self, website_path: &str) {
        let mut parts: Vec<&str> = website_path.split('.').collect();
        parts.push("amp");
        self.set_at(&parts, json!(true));
    }

    pub fn add_website_route(&mut self, website_path: &str) {
        let mut parts: Vec<&str> = website_path.split('.').collect();
        parts.push("route");
        self.set_at(
            &parts,
            json!({
                "controller": "Controller@index",
                "name": "route_name",
                "method": "get",
                "slugs": { "vi": "slug-vi" }
            }),
        );
    }

    pub fn update_status_entry(
        &mut self,
        status_path: &str,
        old_key: &str,
        new_key: &str,
        new_val: &str,
    ) {
        let nk = new_key.trim();
        let parts: Vec<&str> = status_path.split('.').collect();
        let Some(obj) = self.get_mut_at(&parts).and_then(|v| v.as_object_mut()) else {
            return;
        };
        if nk.is_empty() || nk == old_key {
            obj.insert(old_key.to_string(), json!(new_val));
            return;
        }
        let mut rebuilt = Map::new();
        for (k, v) in obj.iter() {
            if k == old_key {
                rebuilt.insert(nk.to_string(), json!(new_val));
            } else {
                rebuilt.insert(k.clone(), v.clone());
            }
        }
        *obj = rebuilt;
    }

    pub fn add_status_entry(
        &mut self,
        status_path: &str,
        raw_key: &str,
        raw_val: &str,
    ) -> Result<(), String> {
        let k = raw_key.trim().to_string();
        if k.is_empty() {
            return Err("Vui lòng nhập Key trạng thái!".to_string());
        }
        let v = if raw_val.trim().is_empty() {
            default_status_val(&k)
        } else {
            raw_val.trim().to_string()
        };
        let parts: Vec<&str> = status_path.split('.').collect();
        if !self.get_at(&parts).map(|x| x.is_object()).unwrap_or(false) {
            self.set_at(&parts, json!({}));
        }
        if let Some(obj) = self.get_mut_at(&parts).and_then(|x| x.as_object_mut()) {
            obj.insert(k, json!(v));
        }
        Ok(())
    }

    pub fn update_image_dims(
        &mut self,
        img_path: &str,
        w_str: &str,
        rw_str: &str,
        rh_str: &str,
        scale_str: &str,
    ) {
        let nw = w_str.trim().parse::<f64>().unwrap_or(800.0).max(1.0);
        let rw = rw_str.trim().parse::<f64>().unwrap_or(1.0).max(0.1);
        let rh = rh_str.trim().parse::<f64>().unwrap_or(1.0).max(0.1);
        let sc = scale_str.trim();
        let sc_val = if sc.is_empty() { "1" } else { sc };

        let nh = ((nw * rh) / rw).round().max(1.0) as u32;
        let nw_u = nw.round() as u32;
        let parts: Vec<&str> = img_path.split('.').collect();
        let in_gallery = parts
            .iter()
            .any(|&p| p == "gallery" || p == "gallery_categories" || p == "gallery_brand");
        let is_product = self.is_product_context(img_path);
        let thumb_w = if is_product && !in_gallery {
            nw_u.min(500)
        } else {
            nw_u
        };
        let thumb_h = if thumb_w == nw_u {
            nh
        } else {
            (((thumb_w as f64) * rh) / rw).round().max(1.0) as u32
        };
        let nt = format!("{}x{}x{}", thumb_w, thumb_h, sc_val);

        if let Some(obj) = self.get_mut_at(&parts).and_then(|v| v.as_object_mut()) {
            let (kw, kh, kt) = detect_img_keys(obj);
            obj.insert(kw, json!(nw_u));
            obj.insert(kh, json!(nh));
            obj.insert(kt, json!(nt));
        }

        if let Some(gal_path) = self.find_sibling_gallery_path(img_path) {
            self.sync_gallery_to_main(&gal_path);
        }
    }

    pub fn override_image_thumb(&mut self, img_path: &str, raw_thumb: &str) {
        let cleaned = raw_thumb.trim();
        if cleaned.is_empty() {
            return;
        }
        let parts: Vec<&str> = img_path.split('.').collect();
        if let Some(obj) = self.get_mut_at(&parts).and_then(|v| v.as_object_mut()) {
            let (_kw, _kh, kt) = detect_img_keys(obj);
            obj.insert(kt, json!(cleaned));
        }
        if let Some(gal_path) = self.find_sibling_gallery_path(img_path) {
            self.sync_gallery_to_main(&gal_path);
        }
    }

    pub fn compute_auto_size_type_key(path: &str) -> String {
        let parts: Vec<&str> = path.split('.').collect();
        let base_type = parts.first().copied().unwrap_or("");
        if parts.contains(&"brand")
            || parts.contains(&"gallery_brand")
            || parts.contains(&"images_brand")
        {
            format!("brand-{}", base_type)
        } else if parts.contains(&"categories")
            || parts.contains(&"gallery_categories")
            || parts.contains(&"images_categories")
        {
            format!("list-{}", base_type)
        } else {
            base_type.to_string()
        }
    }

    pub fn apply_auto_image_size(&mut self, img_path: &str, img_w: u32, img_h: u32) -> (u32, u32) {
        let new_w = img_w.max(1);
        let new_h = img_h.max(1);
        let g = gcd_u32(new_w, new_h);
        let rw = (new_w / g).max(1);
        let rh = (new_h / g).max(1);

        let parts: Vec<&str> = img_path.split('.').collect();
        let is_cat = parts.contains(&"categories") || parts.contains(&"brand");
        let is_product = self.is_product_context(img_path);
        let default_floor = if is_cat {
            500
        } else if is_product {
            800
        } else {
            400
        };
        let applied_w = new_w.max(default_floor);

        let existing_scale = self
            .get_at(&parts)
            .and_then(|v| v.as_object())
            .map(|m| {
                let (_kw, _kh, kt) = detect_img_keys(m);
                parse_thumb_scale(m.get(&kt).and_then(|x| x.as_str()).unwrap_or(""))
            })
            .unwrap_or_else(|| "1".to_string());

        self.update_image_dims(
            img_path,
            &applied_w.to_string(),
            &rw.to_string(),
            &rh.to_string(),
            &existing_scale,
        );
        (new_w, new_h)
    }

    pub fn add_image_entry(
        &mut self,
        images_path: &str,
        raw_name: &str,
        raw_key: &str,
    ) -> Result<(), String> {
        let name = if raw_name.trim().is_empty() {
            "Ảnh mới".to_string()
        } else {
            raw_name.trim().to_string()
        };
        let key = sanitize_type_key(if raw_key.trim().is_empty() {
            &name
        } else {
            raw_key
        });
        if key.is_empty() {
            return Err("Key ảnh không hợp lệ!".to_string());
        }
        let parts: Vec<&str> = images_path.split('.').collect();
        if !self.get_at(&parts).map(|v| v.is_object()).unwrap_or(false) {
            self.set_at(&parts, json!({}));
        }
        if let Some(obj) = self.get_mut_at(&parts).and_then(|v| v.as_object_mut()) {
            obj.insert(
                key,
                json!({
                    "title": name,
                    "width": 800,
                    "height": 800,
                    "thumb": "400x400x1"
                }),
            );
        }
        Ok(())
    }

    pub fn add_album_entry(
        &mut self,
        gallery_path: &str,
        raw_name: &str,
        raw_key: &str,
    ) -> Result<(), String> {
        let name = if raw_name.trim().is_empty() {
            "Hình ảnh".to_string()
        } else {
            raw_name.trim().to_string()
        };
        let key = slugify_vi(if raw_key.trim().is_empty() {
            &name
        } else {
            raw_key
        });
        if key.is_empty() {
            return Err("Key Album không hợp lệ!".to_string());
        }
        let parts: Vec<&str> = gallery_path.split('.').collect();
        if !self.get_at(&parts).map(|v| v.is_object()).unwrap_or(false) {
            self.set_at(&parts, json!({}));
        }
        if let Some(obj) = self.get_mut_at(&parts).and_then(|v| v.as_object_mut()) {
            obj.insert(
                key,
                json!({
                    "title_main_photo": name,
                    "title_sub_photo": "hinhanh",
                    "status_photo": { "is_show": "hienthi" },
                    "number_photo": 3,
                    "images_photo": true,
                    "avatar_photo": true,
                    "name_photo": true,
                    "photo_width": 800,
                    "photo_height": 800,
                    "photo_thumb": "800x800x1"
                }),
            );
        }
        Ok(())
    }

    pub fn add_category_level(&mut self, mod_key: &str, level: &str) {
        let title_map = match level {
            "list" => "danhmuccap1",
            "cat" => "danhmuccap2",
            "item" => "danhmuccap3",
            "sub" => "danhmuccap4",
            "brand" => "danhmuchang",
            _ => "danhmuc",
        };
        let suffix = if level == "brand" {
            "_brand"
        } else {
            "_categories"
        };
        let mut lvl_obj = Map::new();
        lvl_obj.insert(format!("title_main{}", suffix), json!(title_map));
        lvl_obj.insert(
            "images".to_string(),
            json!({
                "photo": {
                    "title": "anhdaidien",
                    "width": "500",
                    "height": "500",
                    "thumb": "500x500x1"
                }
            }),
        );
        lvl_obj.insert(format!("copy{}", suffix), json!(true));
        lvl_obj.insert(format!("show_images{}", suffix), json!(true));
        lvl_obj.insert(format!("slug{}", suffix), json!(true));
        lvl_obj.insert(format!("status{}", suffix), json!({ "is_show": "hienthi" }));
        lvl_obj.insert(format!("name{}", suffix), json!(true));
        lvl_obj.insert(format!("desc{}", suffix), json!(false));
        lvl_obj.insert(format!("desc{}_cke", suffix), json!(false));
        lvl_obj.insert(format!("content{}", suffix), json!(true));
        lvl_obj.insert(format!("content{}_cke", suffix), json!(true));
        lvl_obj.insert(format!("seo{}", suffix), json!(true));

        if level == "brand" {
            self.set_at(&[mod_key, "brand"], Value::Object(lvl_obj));
        } else {
            self.set_at(&[mod_key, "categories", level], Value::Object(lvl_obj));
        }
    }

    pub fn add_options2_entry(
        &mut self,
        opts_path: &str,
        raw_key: &str,
        raw_title: &str,
        raw_type: &str,
        lang: bool,
    ) -> Result<(), String> {
        let key = raw_key.trim().to_string();
        if key.is_empty() {
            return Err("Vui lòng nhập key cho Options2!".to_string());
        }
        let title = if raw_title.trim().is_empty() {
            key.clone()
        } else {
            raw_title.trim().to_string()
        };
        let typ = if raw_type.trim().is_empty() {
            "text".to_string()
        } else {
            raw_type.trim().to_string()
        };
        let parts: Vec<&str> = opts_path.split('.').collect();
        if !self.get_at(&parts).map(|v| v.is_object()).unwrap_or(false) {
            self.set_at(&parts, json!({}));
        }
        if let Some(obj) = self.get_mut_at(&parts).and_then(|v| v.as_object_mut()) {
            let mut entry = Map::new();
            entry.insert("title".to_string(), json!(title));
            entry.insert("type".to_string(), json!(typ));
            if lang {
                entry.insert("lang".to_string(), json!(true));
            }
            obj.insert(key, Value::Object(entry));
        }
        Ok(())
    }

    pub fn toggle_options2_lang(&mut self, opts_path: &str, opt_key: &str, lang: bool) {
        let parts: Vec<&str> = opts_path.split('.').collect();
        if let Some(entry) = self
            .get_mut_at(&parts)
            .and_then(|v| v.as_object_mut())
            .and_then(|m| m.get_mut(opt_key))
            .and_then(|v| v.as_object_mut())
        {
            if lang {
                entry.insert("lang".to_string(), json!(true));
            } else {
                entry.remove("lang");
            }
        }
    }

    pub fn move_module(&mut self, mod_key: &str, dir: &str) -> Result<String, String> {
        let Some(root) = self.current_data.as_object() else {
            return Err("Không có dữ liệu Schema".to_string());
        };
        let mut keys: Vec<String> = root
            .keys()
            .filter(|k| k.as_str() != "brand" && k.as_str() != "default")
            .cloned()
            .collect();
        let Some(idx) = keys.iter().position(|k| k == mod_key) else {
            return Err("Không tìm thấy Type".to_string());
        };
        let target_idx = if dir == "up" && idx > 0 {
            idx - 1
        } else if dir == "down" && idx + 1 < keys.len() {
            idx + 1
        } else {
            return Ok(String::new());
        };
        keys.swap(idx, target_idx);

        let mut new_root = Map::new();
        for k in keys {
            if let Some(v) = root.get(&k) {
                new_root.insert(k, v.clone());
            }
        }
        if let Some(v) = root.get("brand") {
            new_root.insert("brand".to_string(), v.clone());
        }
        if let Some(v) = root.get("default") {
            new_root.insert("default".to_string(), v.clone());
        }
        self.current_data = Value::Object(new_root);
        Ok(format!(
            "Đã chuyển {} {}",
            mod_key,
            if dir == "up" { "lên" } else { "xuống" }
        ))
    }

    pub fn reorder_module(&mut self, mod_key: &str, target_idx: usize) -> Result<String, String> {
        let Some(root) = self.current_data.as_object() else {
            return Err("Không có dữ liệu Schema".to_string());
        };
        let mut keys: Vec<String> = root
            .keys()
            .filter(|k| k.as_str() != "brand" && k.as_str() != "default")
            .cloned()
            .collect();
        let Some(idx) = keys.iter().position(|k| k == mod_key) else {
            return Err("Không tìm thấy Type".to_string());
        };
        if keys.is_empty() {
            return Ok(String::new());
        }
        let clamped_target = target_idx.min(keys.len() - 1);
        if idx == clamped_target {
            return Ok(String::new());
        }
        let item = keys.remove(idx);
        keys.insert(clamped_target, item);

        let mut new_root = Map::new();
        for k in keys {
            if let Some(v) = root.get(&k) {
                new_root.insert(k, v.clone());
            }
        }
        if let Some(v) = root.get("brand") {
            new_root.insert("brand".to_string(), v.clone());
        }
        if let Some(v) = root.get("default") {
            new_root.insert("default".to_string(), v.clone());
        }
        self.current_data = Value::Object(new_root);
        Ok(format!(
            "Đã chuyển {} tới vị trí #{}",
            mod_key,
            clamped_target + 1
        ))
    }

    pub fn build_form_rows(&self) -> Vec<ProSchemaFieldRow> {
        let mut rows = Vec::new();
        let keys = self.editable_keys();
        if keys.is_empty() {
            return rows;
        }
        let target_keys: Vec<String> = if self.active_module == "__ALL__" {
            keys
        } else if keys.contains(&self.active_module) {
            vec![self.active_module.clone()]
        } else {
            vec![keys[0].clone()]
        };

        let is_news = self.current_file.contains("news");
        let is_static = self.current_file.contains("static");
        let is_newsletters = self.current_file.contains("newsletters");
        let is_content = is_news || is_static || is_newsletters;
        let is_product = self.current_file.contains("product");

        let mut forbidden: HashSet<&'static str> = [
            "comment",
            "code",
            "regular_price",
            "sale_price",
            "discount",
            "brand",
            "properties",
            "dropdown",
        ]
        .into_iter()
        .collect();
        if is_product {
            forbidden.remove("brand");
        }
        if is_static || is_newsletters {
            for k in [
                "slug",
                "copy",
                "schema",
                "view",
                "datePublish",
                "tags",
                "categories",
            ] {
                forbidden.insert(k);
            }
        }
        if is_newsletters {
            for k in [
                "images",
                "gallery",
                "status",
                "name",
                "desc",
                "desc_cke",
                "content",
                "content_cke",
                "desc_categories_cke",
                "content_categories_cke",
                "file",
                "email",
                "fullname",
                "phone",
                "address",
                "subject",
                "show_subject",
                "show_fullname",
                "show_phone",
                "dat-lich",
                "show_images",
                "show_images_categories",
                "show_images_brand",
                "options2",
            ] {
                forbidden.insert(k);
            }
        }

        let order = self.master_order();

        for mod_key in target_keys {
            let Some(mod_obj) = self
                .current_data
                .get(&mod_key)
                .and_then(|v| v.as_object())
            else {
                continue;
            };
            let title_main = mod_obj
                .get("title_main")
                .and_then(|v| v.as_str())
                .unwrap_or(&mod_key)
                .to_string();

            let mut mod_header = base_row("module-header", &mod_key, &mod_key, &title_main);
            mod_header.sub_label = SharedString::from(
                "Cấu hình các trường dữ liệu, SEO, hình ảnh và phân cấp danh mục",
            );
            rows.push(mod_header);

            let mut all_keys = order.clone();
            for k in mod_obj.keys() {
                if !all_keys.contains(k) {
                    all_keys.push(k.clone());
                }
            }

            let mut g_logic: Vec<(String, Value)> = Vec::new();
            let mut g_standard: Vec<(String, Value)> = Vec::new();
            let mut g_others: Vec<(String, Value)> = Vec::new();
            let mut g_images: Vec<(String, Value)> = Vec::new();
            let mut g_categories: Vec<(String, Value)> = Vec::new();

            for fk in all_keys {
                if GROUP_HIDDEN.contains(&fk.as_str()) {
                    continue;
                }
                let raw_val = mod_obj.get(&fk).cloned();
                let is_forced = FORCE_MANAGERS.contains(&fk.as_str());
                if (is_content && forbidden.contains(fk.as_str()))
                    || (!is_forced && raw_val.is_none() && master_default(&fk).is_none())
                {
                    continue;
                }
                let fval = if let Some(v) = raw_val {
                    if is_forced && v.is_null() {
                        json!({})
                    } else {
                        v
                    }
                } else if is_forced {
                    json!({})
                } else if let Some(def) = master_default(&fk) {
                    def
                } else {
                    continue;
                };

                if GROUP_LOGIC.contains(&fk.as_str()) {
                    g_logic.push((fk, fval));
                } else if GROUP_STANDARD.contains(&fk.as_str()) {
                    g_standard.push((fk, fval));
                } else if GROUP_IMAGES.contains(&fk.as_str()) {
                    g_images.push((fk, fval));
                } else if GROUP_CATEGORIES.contains(&fk.as_str()) {
                    g_categories.push((fk, fval));
                } else {
                    g_others.push((fk, fval));
                }
            }

            if !g_logic.is_empty() {
                rows.push(base_row("group-header", &mod_key, "logic", "LOGIC & SEO"));
                self.emit_mixed_fields(&g_logic, &mod_key, 0, is_news || is_static, &mut rows);
            }

            if !g_standard.is_empty() {
                let mut gh = base_row("group-header", &mod_key, "standard", "NỘI DUNG & THÔNG TIN");
                gh.has_extra_btn = true;
                rows.push(gh);
                self.emit_mixed_fields(&g_standard, &mod_key, 0, is_news || is_static, &mut rows);
            }

            if !g_others.is_empty() {
                rows.push(base_row(
                    "group-header",
                    &mod_key,
                    "others",
                    "TRẠNG THÁI & TÙY CHỌN KHÁC",
                ));
                self.emit_mixed_fields(&g_others, &mod_key, 0, is_news || is_static, &mut rows);
            }

            if !g_images.is_empty() {
                rows.push(base_row(
                    "group-header",
                    &mod_key,
                    "images",
                    "HÌNH ẢNH & GALLERY",
                ));
                self.emit_mixed_fields(&g_images, &mod_key, 0, is_news || is_static, &mut rows);
            }

            if !g_categories.is_empty() {
                let has_brand_only = g_categories.len() == 1 && g_categories[0].0 == "brand";
                if !has_brand_only {
                    rows.push(base_row(
                        "group-header",
                        &mod_key,
                        "categories",
                        "DANH MỤC",
                    ));
                    let filtered: Vec<(String, Value)> = g_categories
                        .into_iter()
                        .filter(|(fk, _)| fk != "brand")
                        .collect();
                    self.emit_mixed_fields(&filtered, &mod_key, 0, is_news || is_static, &mut rows);
                }
            }
        }
        rows
    }

    fn emit_mixed_fields(
        &self,
        items: &[(String, Value)],
        parent_path: &str,
        indent: i32,
        is_news_or_static: bool,
        rows: &mut Vec<ProSchemaFieldRow>,
    ) {
        let mut prim_buf: Vec<(String, Value)> = Vec::new();
        let flush_prims = |buf: &mut Vec<(String, Value)>, out: &mut Vec<ProSchemaFieldRow>| {
            let mut i = 0;
            while i < buf.len() {
                let (ref lk, ref lv) = buf[i];
                let lp = format!("{}.{}", parent_path, lk);
                let mut row = make_prim_row(lk, lv, &lp, indent);
                if i + 1 < buf.len() {
                    let (ref rk, ref rv) = buf[i + 1];
                    let rp = format!("{}.{}", parent_path, rk);
                    fill_right_prim(&mut row, rk, rv, &rp);
                    i += 2;
                } else {
                    i += 1;
                }
                out.push(row);
            }
            buf.clear();
        };

        for (fk, fv) in items {
            if is_prim_value(fv) {
                prim_buf.push((fk.clone(), fv.clone()));
            } else {
                flush_prims(&mut prim_buf, rows);
                let p = format!("{}.{}", parent_path, fk);
                self.emit_field_rows(fk, fv, &p, indent, is_news_or_static, rows);
            }
        }
        flush_prims(&mut prim_buf, rows);
    }

    fn emit_field_rows(
        &self,
        key: &str,
        val: &Value,
        path: &str,
        indent: i32,
        is_news_or_static: bool,
        rows: &mut Vec<ProSchemaFieldRow>,
    ) {
        if let Some(b) = val.as_bool() {
            let mut r = base_row("toggle", path, key, &format_field_label(key));
            r.bool_val = b;
            r.indent_level = indent;
            r.can_delete = true;
            rows.push(r);
            return;
        }
        if let Some(s) = val.as_str() {
            let mut r = base_row("input", path, key, &format_field_label(key));
            r.str_val = SharedString::from(s);
            r.indent_level = indent;
            r.can_delete = true;
            rows.push(r);
            return;
        }
        if let Some(n) = val.as_i64() {
            let mut r = base_row("input", path, key, &format_field_label(key));
            r.str_val = SharedString::from(n.to_string());
            r.indent_level = indent;
            r.can_delete = true;
            rows.push(r);
            return;
        }
        if let Some(n) = val.as_f64() {
            let mut r = base_row("input", path, key, &format_field_label(key));
            r.str_val = SharedString::from(n.to_string());
            r.indent_level = indent;
            r.can_delete = true;
            rows.push(r);
            return;
        }
        let Some(obj) = val.as_object() else {
            return;
        };

        if key == "categories" {
            self.emit_categories_manager(obj, path, indent, is_news_or_static, rows);
            return;
        }
        if key == "gallery" || key == "gallery_categories" || key == "gallery_brand" {
            self.emit_gallery_manager(key, obj, path, indent, rows);
            return;
        }
        if key == "images" || key == "images_categories" || key == "images_brand" {
            self.emit_images_manager(key, obj, path, indent, rows);
            return;
        }
        if is_image_editor_object(obj) {
            self.emit_image_editor(key, obj, path, indent, false, false, rows);
            return;
        }
        if key == "status"
            || key == "status_categories"
            || key == "status_brand"
            || key == "status_photo"
        {
            self.emit_status_editor(key, obj, path, indent, rows);
            return;
        }
        if key == "options2" {
            self.emit_options2_editor(key, obj, path, indent, rows);
            return;
        }

        let mut hdr = base_row("nested-header", path, key, &key.to_uppercase());
        hdr.indent_level = indent;
        hdr.can_delete = true;
        if key == "website" {
            hdr.can_add_amp = !obj.contains_key("amp");
            hdr.can_add_route = !obj.contains_key("route");
        }
        rows.push(hdr);

        let mut prim_items: Vec<(String, Value)> = Vec::new();
        let mut obj_items: Vec<(String, Value)> = Vec::new();
        for (fk, fv) in obj {
            if fv.is_object() {
                obj_items.push((fk.clone(), fv.clone()));
            } else if is_prim_value(fv) {
                prim_items.push((fk.clone(), fv.clone()));
            }
        }
        if !prim_items.is_empty() {
            self.emit_mixed_fields(&prim_items, path, indent + 1, is_news_or_static, rows);
        }
        for (fk, fv) in obj_items {
            let p = format!("{}.{}", path, fk);
            self.emit_field_rows(&fk, &fv, &p, indent + 1, is_news_or_static, rows);
        }
    }

    fn emit_status_editor(
        &self,
        key: &str,
        obj: &Map<String, Value>,
        path: &str,
        indent: i32,
        rows: &mut Vec<ProSchemaFieldRow>,
    ) {
        let mut hdr = base_row("status-header", path, key, &format!("Status Flags ({})", key));
        hdr.sub_label = SharedString::from("Key (DB/Code) → Value (Label/Lang)");
        hdr.indent_level = indent;
        hdr.can_delete = true;
        rows.push(hdr);

        for (st_k, st_v) in obj {
            let mut r = base_row("status-row", path, st_k, st_k);
            r.str_val = SharedString::from(st_v.as_str().unwrap_or(""));
            r.indent_level = indent + 1;
            r.can_delete = true;
            rows.push(r);
        }

        let mut add = base_row("status-add", path, key, "");
        add.indent_level = indent + 1;
        rows.push(add);
    }

    fn emit_images_manager(
        &self,
        key: &str,
        obj: &Map<String, Value>,
        path: &str,
        indent: i32,
        rows: &mut Vec<ProSchemaFieldRow>,
    ) {
        let mut hdr = base_row(
            "images-header",
            path,
            key,
            &format!("Image Manager: {}", key.to_uppercase()),
        );
        hdr.indent_level = indent;
        hdr.has_extra_btn = true;
        hdr.can_delete = true;
        rows.push(hdr);

        for (img_k, img_v) in obj {
            let p = format!("{}.{}", path, img_k);
            if let Some(img_obj) = img_v.as_object() {
                if is_image_editor_object(img_obj) {
                    self.emit_image_editor(img_k, img_obj, &p, indent + 1, false, false, rows);
                } else {
                    self.emit_field_rows(img_k, img_v, &p, indent + 1, false, rows);
                }
            }
        }
    }

    fn emit_image_editor(
        &self,
        key: &str,
        obj: &Map<String, Value>,
        path: &str,
        indent: i32,
        is_gallery_flag: bool,
        hide_title: bool,
        rows: &mut Vec<ProSchemaFieldRow>,
    ) {
        let really_gallery = is_gallery_flag
            || path
                .split('.')
                .any(|p| p == "gallery" || p == "gallery_categories" || p == "gallery_brand");
        let is_sync = really_gallery && obj.get("sync_with_main").and_then(|v| v.as_bool()) != Some(false);

        let (kw, kh, kt) = detect_img_keys(obj);
        let w = value_as_u32(obj.get(&kw), 800);
        let h = value_as_u32(obj.get(&kh), 800);
        let g = gcd_u32(w, h);
        let rw = (w / g).max(1);
        let rh = (h / g).max(1);

        let raw_thumb = obj.get(&kt).and_then(|v| v.as_str()).unwrap_or("");
        let scale = parse_thumb_scale(raw_thumb);

        let is_prod = self.is_product_context(path);
        let default_tw = if is_prod && !really_gallery { w.min(500) } else { w };
        let default_th = ((default_tw as f64) * (rh as f64) / (rw as f64)).round().max(1.0) as u32;
        let display_thumb = if raw_thumb.is_empty() {
            format!("{}x{}x{}", default_tw, default_th, scale)
        } else {
            raw_thumb.to_string()
        };

        let title = if really_gallery {
            format!("Gallery Image: {}", key)
        } else {
            format!("Image: {}", key)
        };

        let mut r = base_row("image-editor", path, key, &title);
        r.indent_level = indent;
        r.is_gallery = really_gallery;
        r.hide_title = hide_title;
        r.bool_val = is_sync;
        r.can_delete = !hide_title;
        r.img_w = SharedString::from(w.to_string());
        r.img_h = SharedString::from(h.to_string());
        r.img_rw = SharedString::from(rw.to_string());
        r.img_rh = SharedString::from(rh.to_string());
        r.img_scale = SharedString::from(scale);
        r.img_thumb = SharedString::from(display_thumb);
        rows.push(r);
    }

    fn emit_gallery_manager(
        &self,
        key: &str,
        obj: &Map<String, Value>,
        path: &str,
        indent: i32,
        rows: &mut Vec<ProSchemaFieldRow>,
    ) {
        let parts: Vec<&str> = path.split('.').collect();
        let parent_key = parts.iter().rev().nth(1).copied().unwrap_or("");
        let title = match parent_key {
            "list" => "Gallery: Danh mục cấp 1".to_string(),
            "cat" => "Gallery: Danh mục cấp 2".to_string(),
            "item" => "Gallery: Danh mục cấp 3".to_string(),
            "sub" => "Gallery: Danh mục cấp 4".to_string(),
            "brand" => "Gallery: Danh mục Hãng".to_string(),
            _ => format!("Gallery Manager: {}", key),
        };

        let mut hdr = base_row("gallery-header", path, key, &title);
        hdr.indent_level = indent;
        hdr.can_delete = true;
        rows.push(hdr);

        for (alb_k, alb_v) in obj {
            let alb_path = format!("{}.{}", path, alb_k);
            let mut ah = base_row(
                "gallery-album-header",
                &alb_path,
                alb_k,
                &format!("Album: {}", alb_k),
            );
            ah.indent_level = indent + 1;
            ah.can_delete = true;
            rows.push(ah);

            if let Some(alb_obj) = alb_v.as_object() {
                if alb_obj.contains_key("photo_width")
                    || alb_obj.contains_key("width_photo")
                    || alb_obj.contains_key("width")
                {
                    self.emit_image_editor(alb_k, alb_obj, &alb_path, indent + 2, true, true, rows);
                }
                for (fk, fv) in alb_obj {
                    if GALLERY_HIDDEN_FIELDS.contains(&fk.as_str())
                        || fk == "photo_width"
                        || fk == "photo_height"
                        || fk == "photo_thumb"
                        || fk == "width_photo"
                        || fk == "height_photo"
                        || fk == "thumb_photo"
                        || fk == "width"
                        || fk == "height"
                        || fk == "thumb"
                        || fk == "sync_with_main"
                    {
                        continue;
                    }
                    let fp = format!("{}.{}", alb_path, fk);
                    self.emit_field_rows(fk, fv, &fp, indent + 2, false, rows);
                }
            }
        }

        let is_cat_or_brand = parts.contains(&"categories") || parts.contains(&"brand");
        let is_list_level = parts.contains(&"list");
        let allow_add_album = !is_cat_or_brand || is_list_level;
        if allow_add_album {
            let mut add = base_row("gallery-add", path, key, "+ Thêm Album mới");
            add.indent_level = indent + 1;
            rows.push(add);
        }
    }

    fn emit_categories_manager(
        &self,
        obj: &Map<String, Value>,
        path: &str,
        indent: i32,
        is_news_or_static: bool,
        rows: &mut Vec<ProSchemaFieldRow>,
    ) {
        let mut hdr = base_row(
            "categories-header",
            path,
            "categories",
            "QUẢN LÝ PHÂN CẤP DANH MỤC",
        );
        hdr.indent_level = indent;
        rows.push(hdr);

        let mod_key = path.split('.').next().unwrap_or("");
        let levels: &[(&str, &str, &str)] = if is_news_or_static {
            &[
                ("list", "Danh mục cấp 1 (list)", "#8b5cf6"),
                ("cat", "Danh mục cấp 2 (cat)", "#7c3aed"),
                ("item", "Danh mục cấp 3 (item)", "#6d28d9"),
                ("sub", "Danh mục cấp 4 (sub)", "#5b21b6"),
            ]
        } else {
            &[
                ("list", "Danh mục cấp 1 (list)", "#8b5cf6"),
                ("cat", "Danh mục cấp 2 (cat)", "#7c3aed"),
                ("item", "Danh mục cấp 3 (item)", "#6d28d9"),
                ("sub", "Danh mục cấp 4 (sub)", "#5b21b6"),
                ("brand", "Danh mục Hãng (brand)", "#ec4899"),
            ]
        };

        let mut present: HashSet<&'static str> = HashSet::new();

        for &(lvl, label, color) in levels {
            let (lvl_val_opt, lvl_path) = if lvl == "brand" {
                let v = self
                    .current_data
                    .get(mod_key)
                    .and_then(|m| m.get("brand"))
                    .filter(|b| b.is_object());
                (v, format!("{}.brand", mod_key))
            } else {
                (obj.get(lvl).filter(|v| v.is_object()), format!("{}.{}", path, lvl))
            };

            let Some(lvl_obj) = lvl_val_opt.and_then(|v| v.as_object()) else {
                continue;
            };
            present.insert(lvl);

            let mut lh = base_row("category-level-header", &lvl_path, lvl, label);
            lh.indent_level = indent + 1;
            lh.accent_hex = SharedString::from(color);
            lh.can_delete = true;
            rows.push(lh);

            let mut ordered_keys: Vec<String> = Vec::new();
            for k in LEVEL_ORDER {
                if lvl_obj.contains_key(k) {
                    ordered_keys.push(k.to_string());
                }
            }
            for k in lvl_obj.keys() {
                if !ordered_keys.contains(k) {
                    ordered_keys.push(k.clone());
                }
            }

            let lvl_items: Vec<(String, Value)> = ordered_keys
                .into_iter()
                .filter(|fk| fk != "title_main_categories" && fk != "title_main_brand")
                .filter_map(|fk| lvl_obj.get(&fk).cloned().map(|fv| (fk, fv)))
                .collect();
            self.emit_mixed_fields(&lvl_items, &lvl_path, indent + 2, is_news_or_static, rows);
        }

        let mut add = base_row("categories-add", mod_key, "categories", "");
        add.indent_level = indent + 1;
        add.can_add_list = !present.contains("list");
        add.can_add_cat = !present.contains("cat");
        add.can_add_item = !present.contains("item");
        add.can_add_sub = !present.contains("sub");
        add.can_add_brand = !is_news_or_static && !present.contains("brand");
        if add.can_add_list
            || add.can_add_cat
            || add.can_add_item
            || add.can_add_sub
            || add.can_add_brand
        {
            rows.push(add);
        }
    }

    fn emit_options2_editor(
        &self,
        key: &str,
        obj: &Map<String, Value>,
        path: &str,
        indent: i32,
        rows: &mut Vec<ProSchemaFieldRow>,
    ) {
        let mut hdr = base_row("options2-header", path, key, &format!("Options2 Manager: {}", key));
        hdr.indent_level = indent;
        hdr.can_delete = true;
        rows.push(hdr);

        for (opt_k, opt_v) in obj {
            let mut r = base_row("options2-row", path, opt_k, opt_k);
            r.indent_level = indent + 1;
            r.str_val = SharedString::from(
                opt_v.get("title").and_then(|v| v.as_str()).unwrap_or(""),
            );
            r.sub_label = SharedString::from(
                opt_v.get("type").and_then(|v| v.as_str()).unwrap_or("text"),
            );
            r.bool_val = opt_v.get("lang").and_then(|v| v.as_bool()).unwrap_or(false);
            r.can_delete = true;
            rows.push(r);
        }

        let mut add = base_row("options2-add", path, key, "");
        add.indent_level = indent + 1;
        rows.push(add);
    }
}

fn default_status_val(key: &str) -> String {
    match key.trim().to_ascii_lowercase().as_str() {
        "is_show" | "hienthi" => "hienthi".to_string(),
        "is_featured" | "noibat" => "noibat".to_string(),
        "moi" => "moi".to_string(),
        "banchay" => "banchay".to_string(),
        _ => key.trim().to_string(),
    }
}

fn is_image_editor_object(obj: &Map<String, Value>) -> bool {
    (obj.contains_key("width") && obj.contains_key("height") && obj.contains_key("thumb"))
        || (obj.contains_key("photo_width")
            && obj.contains_key("photo_height")
            && obj.contains_key("photo_thumb"))
        || (obj.contains_key("width_photo")
            && obj.contains_key("height_photo")
            && obj.contains_key("thumb_photo"))
}

fn detect_img_keys(obj: &Map<String, Value>) -> (String, String, String) {
    if obj.contains_key("width_photo") {
        (
            "width_photo".to_string(),
            "height_photo".to_string(),
            "thumb_photo".to_string(),
        )
    } else if obj.contains_key("width") {
        ("width".to_string(), "height".to_string(), "thumb".to_string())
    } else {
        (
            "photo_width".to_string(),
            "photo_height".to_string(),
            "photo_thumb".to_string(),
        )
    }
}

fn parse_thumb_scale(thumb: &str) -> String {
    let parts: Vec<&str> = thumb.split('x').collect();
    if parts.len() > 2 && !parts[2].trim().is_empty() {
        parts[2].trim().to_string()
    } else {
        "1".to_string()
    }
}

fn base_row(kind: &str, path: &str, field_key: &str, label: &str) -> ProSchemaFieldRow {
    ProSchemaFieldRow {
        row_kind: SharedString::from(kind),
        path: SharedString::from(path),
        field_key: SharedString::from(field_key),
        label: SharedString::from(label),
        sub_label: SharedString::default(),
        bool_val: false,
        str_val: SharedString::default(),
        indent_level: 0,
        accent_hex: SharedString::default(),
        can_delete: false,
        has_extra_btn: false,
        can_add_amp: false,
        can_add_route: false,
        is_gallery: false,
        hide_title: false,
        img_w: SharedString::default(),
        img_h: SharedString::default(),
        img_rw: SharedString::default(),
        img_rh: SharedString::default(),
        img_scale: SharedString::default(),
        img_thumb: SharedString::default(),
        can_add_list: false,
        can_add_cat: false,
        can_add_item: false,
        can_add_sub: false,
        can_add_brand: false,
        has_right: false,
        right_kind: SharedString::default(),
        right_path: SharedString::default(),
        right_field_key: SharedString::default(),
        right_label: SharedString::default(),
        right_bool_val: false,
        right_str_val: SharedString::default(),
        right_can_delete: false,
    }
}

fn is_prim_value(v: &Value) -> bool {
    v.is_boolean() || v.is_string() || v.is_number()
}

fn prim_kind_and_vals(v: &Value) -> (&'static str, bool, String) {
    if let Some(b) = v.as_bool() {
        ("toggle", b, String::new())
    } else if let Some(s) = v.as_str() {
        ("input", false, s.to_string())
    } else if let Some(n) = v.as_i64() {
        ("input", false, n.to_string())
    } else if let Some(n) = v.as_f64() {
        ("input", false, n.to_string())
    } else {
        ("input", false, String::new())
    }
}

fn make_prim_row(key: &str, val: &Value, path: &str, indent: i32) -> ProSchemaFieldRow {
    let (kind, b, s) = prim_kind_and_vals(val);
    let mut r = base_row("field-pair", path, key, &format_field_label(key));
    r.sub_label = SharedString::from(kind);
    r.bool_val = b;
    r.str_val = SharedString::from(s);
    r.indent_level = indent;
    r.can_delete = true;
    r
}

fn fill_right_prim(row: &mut ProSchemaFieldRow, key: &str, val: &Value, path: &str) {
    let (kind, b, s) = prim_kind_and_vals(val);
    row.has_right = true;
    row.right_kind = SharedString::from(kind);
    row.right_path = SharedString::from(path);
    row.right_field_key = SharedString::from(key);
    row.right_label = SharedString::from(format_field_label(key));
    row.right_bool_val = b;
    row.right_str_val = SharedString::from(s);
    row.right_can_delete = true;
}
