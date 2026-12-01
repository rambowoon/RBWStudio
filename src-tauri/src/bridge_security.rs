use rand::Rng;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

pub const BRIDGE_TOKEN_HEADER: &str = "X-RBW-Token";
pub const BRIDGE_POST_TOKEN_FIELD: &str = "_rbw_tk";

static BRIDGE_SECRET_CACHE: OnceLock<String> = OnceLock::new();
static PRO_BRIDGE_CACHE: OnceLock<String> = OnceLock::new();

const BRIDGE_TEMPLATE_SRC: &str = include_str!("bridge_template.php");

const K_SHA256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Chuẩn FIPS 180-4 SHA-256 thuần Rust.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            let j = i * 4;
            w[i] = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K_SHA256[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, val) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&val.to_be_bytes());
    }
    out
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256_bytes(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

/// Lấy hoặc sinh mới secret ngẫu nhiên 256-bit cho kết nối Bridge và lưu tại data/bridge_secret.key.
pub fn get_or_create_bridge_secret() -> String {
    BRIDGE_SECRET_CACHE
        .get_or_init(|| {
            let key_path = crate::config::get_data_file_path("bridge_secret.key");
            if let Ok(existing) = fs::read_to_string(&key_path) {
                let trimmed = existing.trim().to_string();
                if trimmed.len() >= 32 && trimmed.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                    return trimmed;
                }
            }
            let mut rng = rand::thread_rng();
            let mut buf = [0u8; 32];
            rng.fill(&mut buf);
            let mut hex = String::with_capacity(64);
            for b in buf {
                hex.push_str(&format!("{:02x}", b));
            }
            if let Some(parent) = key_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(&key_path, &hex);
            hex
        })
        .clone()
}

pub fn get_bridge_expected_hash() -> String {
    let secret = get_or_create_bridge_secret();
    sha256_hex(secret.as_bytes())
}

fn derive_rk(secret: &str) -> [u8; 32] {
    sha256_bytes(format!("{}|rbw_k", secret).as_bytes())
}

fn encrypt_php_bytes(raw: &[u8], rk: &[u8; 32], seed_hash: &str, counter: u32) -> String {
    let salt_input = format!("{}:{}", seed_hash, counter);
    let salt_hash = sha256_bytes(salt_input.as_bytes());
    let salt = [salt_hash[0], salt_hash[1]];

    let mut pad_in = Vec::with_capacity(34);
    pad_in.extend_from_slice(rk);
    pad_in.extend_from_slice(&salt);
    let pad = sha256_bytes(&pad_in);

    let mut out_hex = String::with_capacity(4 + raw.len() * 2 + 8);
    out_hex.push_str("_r0('");
    out_hex.push_str(&format!("{:02x}{:02x}", salt[0], salt[1]));
    for (idx, b) in raw.iter().enumerate() {
        let enc = *b ^ pad[idx % 32];
        out_hex.push_str(&format!("{:02x}", enc));
    }
    out_hex.push_str("')");
    out_hex
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

fn is_exempt_var(name: &str) -> bool {
    matches!(
        name,
        "_GET"
            | "_POST"
            | "_SERVER"
            | "_FILES"
            | "_COOKIE"
            | "_REQUEST"
            | "_ENV"
            | "_SESSION"
            | "GLOBALS"
            | "this"
            | "_rbw_tk"
            | "_rbw_rk"
            | "_rbw_eh"
    )
}

fn obfuscated_id(prefix: &str, seed_hash: &str, counter: &mut u32) -> String {
    *counter = counter.wrapping_add(1);
    let h = sha256_bytes(format!("{}:{}:{}", prefix, seed_hash, *counter).as_bytes());
    format!("_{}{:02x}{:02x}{:02x}", prefix, h[0], h[1], h[2])
}

fn decode_single_quoted_php(inner: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        if inner[i] == b'\\' && i + 1 < inner.len() && (inner[i + 1] == b'\\' || inner[i + 1] == b'\'') {
            out.push(inner[i + 1]);
            i += 2;
        } else {
            out.push(inner[i]);
            i += 1;
        }
    }
    out
}

enum DqSegment {
    Bytes(Vec<u8>),
    Var(String),
    ThisProp(String),
}

fn parse_double_quoted_php(
    inner: &[u8],
    var_map: &mut HashMap<String, String>,
    prop_map: &HashMap<String, String>,
    seed_hash: &str,
    id_counter: &mut u32,
) -> Vec<DqSegment> {
    let mut segs: Vec<DqSegment> = Vec::new();
    let mut cur: Vec<u8> = Vec::new();
    let mut i = 0usize;

    let flush_bytes = |segs: &mut Vec<DqSegment>, cur: &mut Vec<u8>| {
        if !cur.is_empty() {
            segs.push(DqSegment::Bytes(std::mem::take(cur)));
        }
    };

    while i < inner.len() {
        let b = inner[i];
        if b == b'\\' && i + 1 < inner.len() {
            let nxt = inner[i + 1];
            match nxt {
                b'n' => { cur.push(b'\n'); i += 2; }
                b'r' => { cur.push(b'\r'); i += 2; }
                b't' => { cur.push(b'\t'); i += 2; }
                b'v' => { cur.push(0x0B); i += 2; }
                b'e' => { cur.push(0x1B); i += 2; }
                b'f' => { cur.push(0x0C); i += 2; }
                b'\\' | b'"' | b'$' => { cur.push(nxt); i += 2; }
                b'x' => {
                    if i + 2 < inner.len() && inner[i + 2].is_ascii_hexdigit() {
                        let mut end = i + 3;
                        if end < inner.len() && inner[end].is_ascii_hexdigit() {
                            end += 1;
                        }
                        if let Ok(hex_str) = std::str::from_utf8(&inner[i + 2..end]) {
                            if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                                cur.push(val);
                                i = end;
                                continue;
                            }
                        }
                    }
                    cur.push(b'\\');
                    cur.push(b'x');
                    i += 2;
                }
                b'0'..=b'7' => {
                    let mut end = i + 2;
                    while end < inner.len() && end < i + 4 && matches!(inner[end], b'0'..=b'7') {
                        end += 1;
                    }
                    if let Ok(oct_str) = std::str::from_utf8(&inner[i + 1..end]) {
                        if let Ok(val) = u8::from_str_radix(oct_str, 8) {
                            cur.push(val);
                            i = end;
                            continue;
                        }
                    }
                    cur.push(b);
                    i += 1;
                }
                _ => {
                    // Trong chuỗi nháy kép PHP, các escape không đặc biệt như \s hay \' giữ nguyên cả dấu '\'
                    cur.push(b'\\');
                    cur.push(nxt);
                    i += 2;
                }
            }
            continue;
        }

        // Xử lý {$this->prop} hoặc {$var}
        if b == b'{' && i + 2 < inner.len() && inner[i + 1] == b'$' {
            let after_dollar = i + 2;
            if is_ident_start(inner[after_dollar]) {
                let mut end = after_dollar + 1;
                while end < inner.len() && is_ident_cont(inner[end]) {
                    end += 1;
                }
                let vname = String::from_utf8_lossy(&inner[after_dollar..end]).to_string();
                if end < inner.len() && inner[end] == b'}' {
                    flush_bytes(&mut segs, &mut cur);
                    let mapped = map_var_name(&vname, var_map, seed_hash, id_counter);
                    segs.push(DqSegment::Var(mapped));
                    i = end + 1;
                    continue;
                }
                if vname == "this" && end + 2 < inner.len() && inner[end] == b'-' && inner[end + 1] == b'>' {
                    let p_start = end + 2;
                    if p_start < inner.len() && is_ident_start(inner[p_start]) {
                        let mut p_end = p_start + 1;
                        while p_end < inner.len() && is_ident_cont(inner[p_end]) {
                            p_end += 1;
                        }
                        if p_end < inner.len() && inner[p_end] == b'}' {
                            let pname = String::from_utf8_lossy(&inner[p_start..p_end]).to_string();
                            let mapped_p = prop_map.get(&pname).cloned().unwrap_or(pname);
                            flush_bytes(&mut segs, &mut cur);
                            segs.push(DqSegment::ThisProp(mapped_p));
                            i = p_end + 1;
                            continue;
                        }
                    }
                }
            }
        }

        // Xử lý $var trực tiếp (bắt buộc sau '$' là ký tự bắt đầu định danh, tránh nhầm $1)
        if b == b'$' && i + 1 < inner.len() && is_ident_start(inner[i + 1]) {
            let mut end = i + 2;
            while end < inner.len() && is_ident_cont(inner[end]) {
                end += 1;
            }
            let vname = String::from_utf8_lossy(&inner[i + 1..end]).to_string();
            flush_bytes(&mut segs, &mut cur);
            let mapped = map_var_name(&vname, var_map, seed_hash, id_counter);
            segs.push(DqSegment::Var(mapped));
            i = end;
            continue;
        }

        cur.push(b);
        i += 1;
    }

    flush_bytes(&mut segs, &mut cur);
    segs
}

fn map_var_name(
    vname: &str,
    var_map: &mut HashMap<String, String>,
    seed_hash: &str,
    id_counter: &mut u32,
) -> String {
    if is_exempt_var(vname) {
        return vname.to_string();
    }
    if let Some(existing) = var_map.get(vname) {
        return existing.clone();
    }
    let obf = obfuscated_id("v", seed_hash, id_counter);
    var_map.insert(vname.to_string(), obf.clone());
    obf
}

/// Quét trước toàn bộ tên class, method và property nội bộ của class để rename đồng bộ.
fn collect_class_symbols(
    bytes: &[u8],
    seed_hash: &str,
    id_counter: &mut u32,
) -> (HashSet<String>, HashMap<String, String>, HashMap<String, String>) {
    let mut class_names: HashSet<String> = HashSet::new();
    let mut method_map: HashMap<String, String> = HashMap::new();
    let mut prop_map: HashMap<String, String> = HashMap::new();

    let mut i = 0usize;
    let mut prev_ident = String::new();
    let mut prev_was_visibility = false;
    while i < bytes.len() {
        let b = bytes[i];
        // Bỏ qua string
        if b == b'\'' || b == b'"' {
            let q = b;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    i += 1;
                    break;
                }
                i += 1;
            }
            prev_ident.clear();
            prev_was_visibility = false;
            continue;
        }
        // Bỏ qua comment // hoặc #
        if (b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/') || b == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Bỏ qua comment /* ... */
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }

        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        if b == b'$' && i + 1 < bytes.len() && is_ident_start(bytes[i + 1]) {
            let mut end = i + 2;
            while end < bytes.len() && is_ident_cont(bytes[end]) {
                end += 1;
            }
            let pname = String::from_utf8_lossy(&bytes[i + 1..end]).to_string();
            if prev_was_visibility && !prop_map.contains_key(&pname) {
                let obf = obfuscated_id("p", seed_hash, id_counter);
                prop_map.insert(pname, obf);
            }
            prev_ident.clear();
            prev_was_visibility = false;
            i = end;
            continue;
        }

        if is_ident_start(b) {
            let mut end = i + 1;
            while end < bytes.len() && is_ident_cont(bytes[end]) {
                end += 1;
            }
            let word = String::from_utf8_lossy(&bytes[i..end]).to_string();
            if prev_ident.eq_ignore_ascii_case("class") {
                class_names.insert(word.clone());
            } else if prev_ident.eq_ignore_ascii_case("function") && !word.starts_with("__") && word != "_r0" {
                method_map
                    .entry(word.clone())
                    .or_insert_with(|| obfuscated_id("m", seed_hash, id_counter));
            }
            prev_was_visibility = word.eq_ignore_ascii_case("private")
                || word.eq_ignore_ascii_case("protected")
                || word.eq_ignore_ascii_case("public");
            prev_ident = word;
            i = end;
            continue;
        }

        prev_ident.clear();
        prev_was_visibility = false;
        i += 1;
    }

    (class_names, method_map, prop_map)
}

/// Làm rối code PHP và mã hóa toàn bộ chuỗi ký tự bằng khóa dẫn xuất từ X-RBW-Token.
pub fn obfuscate_php_body(body: &str, secret: &str, seed_hash: &str) -> String {
    let rk = derive_rk(secret);
    let bytes = body.as_bytes();
    let mut id_counter: u32 = 1;
    let mut str_counter: u32 = 1;

    let (class_names, method_map, prop_map) = collect_class_symbols(bytes, seed_hash, &mut id_counter);
    let mut class_map: HashMap<String, String> = HashMap::new();
    for cname in class_names {
        let obf = obfuscated_id("c", seed_hash, &mut id_counter);
        class_map.insert(cname, obf);
    }
    let mut var_map: HashMap<String, String> = HashMap::new();

    let mut out = String::with_capacity(body.len() * 2);
    let mut i = 0usize;
    let mut prev_word = String::new();
    let mut prev_was_arrow = false;
    let mut expect_func_params = false;
    let mut in_func_params = false;
    let mut func_param_depth: usize = 0;

    let push_space_if_needed = |out: &mut String, next_ch: char| {
        if let Some(last) = out.chars().last() {
            let last_wordy = last.is_ascii_alphanumeric() || last == '_';
            let next_wordy = next_ch.is_ascii_alphanumeric() || next_ch == '_';
            if last_wordy && next_wordy {
                out.push(' ');
            }
        }
    };

    while i < bytes.len() {
        let b = bytes[i];

        // Comment // hoặc #
        if (b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/') || b == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Comment /* ... */
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }

        // Khoảng trắng
        if b.is_ascii_whitespace() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if !out.ends_with(' ') && !out.is_empty() {
                // Chỉ chèn dấu cách khi cần thiết cho cú pháp (giữ nhẹ gọn, tránh dính token)
                let last = out.chars().last().unwrap_or(' ');
                if last.is_ascii_alphanumeric() || last == '_' || last == '$' {
                    out.push(' ');
                }
            }
            continue;
        }

        // Toán tử ->
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'>' {
            out.push_str("->");
            prev_was_arrow = true;
            prev_word.clear();
            i += 2;
            continue;
        }

        // String nháy đơn '...'
        if b == b'\'' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() {
                if bytes[end] == b'\\' && end + 1 < bytes.len() {
                    end += 2;
                    continue;
                }
                if bytes[end] == b'\'' {
                    break;
                }
                end += 1;
            }
            let raw_bytes = decode_single_quoted_php(&bytes[start..end]);
            if in_func_params || raw_bytes.is_empty() {
                out.push('\'');
                out.push_str(&String::from_utf8_lossy(&bytes[start..end]));
                out.push('\'');
            } else {
                str_counter += 1;
                out.push_str(&encrypt_php_bytes(&raw_bytes, &rk, seed_hash, str_counter));
            }
            i = (end + 1).min(bytes.len());
            prev_was_arrow = false;
            prev_word.clear();
            continue;
        }

        // String nháy kép "..."
        if b == b'"' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() {
                if bytes[end] == b'\\' && end + 1 < bytes.len() {
                    end += 2;
                    continue;
                }
                if bytes[end] == b'"' {
                    break;
                }
                end += 1;
            }
            let inner = &bytes[start..end];
            if in_func_params || inner.is_empty() {
                out.push('"');
                out.push_str(&String::from_utf8_lossy(inner));
                out.push('"');
            } else {
                let segs = parse_double_quoted_php(inner, &mut var_map, &prop_map, seed_hash, &mut id_counter);
                if segs.is_empty() {
                    out.push_str("''");
                } else if segs.len() == 1 {
                    match &segs[0] {
                        DqSegment::Bytes(bs) => {
                            str_counter += 1;
                            out.push_str(&encrypt_php_bytes(bs, &rk, seed_hash, str_counter));
                        }
                        DqSegment::Var(v) => {
                            out.push_str(&format!("(string)${}", v));
                        }
                        DqSegment::ThisProp(p) => {
                            out.push_str(&format!("(string)$this->{}", p));
                        }
                    }
                } else {
                    out.push('(');
                    for (idx, seg) in segs.iter().enumerate() {
                        if idx > 0 {
                            out.push('.');
                        }
                        match seg {
                            DqSegment::Bytes(bs) => {
                                str_counter += 1;
                                out.push_str(&encrypt_php_bytes(bs, &rk, seed_hash, str_counter));
                            }
                            DqSegment::Var(v) => {
                                out.push('$');
                                out.push_str(v);
                            }
                            DqSegment::ThisProp(p) => {
                                out.push_str("$this->");
                                out.push_str(p);
                            }
                        }
                    }
                    out.push(')');
                }
            }
            i = (end + 1).min(bytes.len());
            prev_was_arrow = false;
            prev_word.clear();
            continue;
        }

        // Biến $ident
        if b == b'$' && i + 1 < bytes.len() && is_ident_start(bytes[i + 1]) {
            let mut end = i + 2;
            while end < bytes.len() && is_ident_cont(bytes[end]) {
                end += 1;
            }
            let vname = String::from_utf8_lossy(&bytes[i + 1..end]).to_string();
            let is_visibility_decl = prev_word.eq_ignore_ascii_case("private")
                || prev_word.eq_ignore_ascii_case("protected")
                || prev_word.eq_ignore_ascii_case("public");
            out.push('$');
            if is_visibility_decl {
                if let Some(mapped_prop) = prop_map.get(&vname) {
                    out.push_str(mapped_prop);
                } else {
                    out.push_str(&map_var_name(&vname, &mut var_map, seed_hash, &mut id_counter));
                }
            } else {
                out.push_str(&map_var_name(&vname, &mut var_map, seed_hash, &mut id_counter));
            }
            i = end;
            prev_was_arrow = false;
            prev_word.clear();
            continue;
        }

        // Định danh / Từ khóa
        if is_ident_start(b) {
            let mut end = i + 1;
            while end < bytes.len() && is_ident_cont(bytes[end]) {
                end += 1;
            }
            let ident = String::from_utf8_lossy(&bytes[i..end]).to_string();

            // Nhìn trước xem token tiếp theo (bỏ qua space) có phải '(' không
            let mut look = end;
            while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            let next_is_paren = look < bytes.len() && bytes[look] == b'(';

            let replacement = if prev_word.eq_ignore_ascii_case("function") {
                method_map.get(&ident).cloned().unwrap_or_else(|| ident.clone())
            } else if prev_was_arrow {
                if next_is_paren {
                    method_map.get(&ident).cloned().unwrap_or_else(|| ident.clone())
                } else {
                    prop_map.get(&ident).cloned().unwrap_or_else(|| ident.clone())
                }
            } else if let Some(mapped_cls) = class_map.get(&ident) {
                mapped_cls.clone()
            } else {
                ident.clone()
            };

            if !prev_was_arrow {
                if let Some(first_c) = replacement.chars().next() {
                    push_space_if_needed(&mut out, first_c);
                }
            }
            out.push_str(&replacement);

            if ident.eq_ignore_ascii_case("function") || ident.eq_ignore_ascii_case("fn") {
                expect_func_params = true;
            } else if !prev_word.eq_ignore_ascii_case("function") {
                expect_func_params = false;
            }

            prev_word = ident;
            prev_was_arrow = false;
            i = end;
            continue;
        }

        // Dấu ngoặc và ký tự điều khiển
        if b == b'(' {
            if expect_func_params {
                in_func_params = true;
                func_param_depth = 1;
                expect_func_params = false;
            } else if in_func_params {
                func_param_depth += 1;
            }
        } else if b == b')' && in_func_params {
            func_param_depth = func_param_depth.saturating_sub(1);
            if func_param_depth == 0 {
                in_func_params = false;
            }
        }

        out.push(b as char);
        prev_was_arrow = false;
        prev_word.clear();
        i += 1;
    }

    out
}

fn build_auth_preamble(expected_hash: &str) -> String {
    format!(
        r#"<?php
$_rbw_eh = '{expected_hash}';
$_rbw_tk = '';
if (!empty($_SERVER['HTTP_X_RBW_TOKEN'])) {{
    $_rbw_tk = (string)$_SERVER['HTTP_X_RBW_TOKEN'];
}} elseif (!empty($_SERVER['REDIRECT_HTTP_X_RBW_TOKEN'])) {{
    $_rbw_tk = (string)$_SERVER['REDIRECT_HTTP_X_RBW_TOKEN'];
}} elseif (function_exists('getallheaders')) {{
    foreach ((array)getallheaders() as $_k => $_v) {{
        if (strcasecmp((string)$_k, 'X-RBW-Token') === 0) {{
            $_rbw_tk = (string)$_v;
            break;
        }}
    }}
}} elseif (function_exists('apache_request_headers')) {{
    foreach ((array)apache_request_headers() as $_k => $_v) {{
        if (strcasecmp((string)$_k, 'X-RBW-Token') === 0) {{
            $_rbw_tk = (string)$_v;
            break;
        }}
    }}
}}
if ($_rbw_tk === '' && isset($_POST['_rbw_tk']) && is_string($_POST['_rbw_tk'])) {{
    $_rbw_tk = $_POST['_rbw_tk'];
}}
if (strlen($_rbw_eh) !== 64 || $_rbw_tk === '' || !hash_equals($_rbw_eh, hash('sha256', (string)$_rbw_tk))) {{
    http_response_code(404);
    exit;
}}
$_rbw_rk = hash('sha256', $_rbw_tk . '|rbw_k', true);
function _r0($h) {{
    global $_rbw_rk;
    $b = hex2bin($h);
    if ($b === false || strlen($b) < 2) return '';
    $s = substr($b, 0, 2);
    $c = substr($b, 2);
    $n = strlen($c);
    if ($n === 0) return '';
    $k = hash('sha256', $_rbw_rk . $s, true);
    if ($n > 32) $k = str_repeat($k, (int)ceil($n / 32));
    return $c ^ substr($k, 0, $n);
}}
"#,
        expected_hash = expected_hash
    )
}

/// Tạo nội dung bridge.php bảo mật (đã nhúng hash + obfuscate + mã hóa chuỗi) cho RBW Pro.
pub fn render_secure_pro_bridge_php() -> String {
    PRO_BRIDGE_CACHE
        .get_or_init(|| {
            let secret = get_or_create_bridge_secret();
            let expected_hash = sha256_hex(secret.as_bytes());
            let marker = "/*__RBW_OBF_START__*/";
            let (header_part, body_part) = match BRIDGE_TEMPLATE_SRC.split_once(marker) {
                Some((h, b)) => (h.replace("{{RBW_EXPECTED_HASH}}", &expected_hash), b),
                None => (build_auth_preamble(&expected_hash), BRIDGE_TEMPLATE_SRC),
            };
            let obf_body = obfuscate_php_body(body_part, &secret, &expected_hash);
            format!("{}\n{}", header_part.trim_end(), obf_body)
        })
        .clone()
}

/// Ghi tệp bridge.php bảo mật ra temp_conv để sẵn sàng upload FTP.
pub fn write_secure_pro_bridge_temp_file() -> Result<PathBuf, String> {
    let dir = crate::config::get_base_dir()
        .join("config")
        .join("rbwmanager")
        .join("temp_conv");
    fs::create_dir_all(&dir).map_err(|e| format!("Không thể tạo thư mục tạm bridge: {}", e))?;
    let path = dir.join("bridge.php");
    let code = render_secure_pro_bridge_php();
    fs::write(&path, code).map_err(|e| format!("Không thể ghi tệp bridge bảo mật: {}", e))?;
    Ok(path)
}

/// Đồng bộ bản bridge.php đã bảo mật lên ổ đĩa runtime (tránh lộ mã nguồn thô).
pub fn sync_protected_bridge_files_on_disk() {
    let base = crate::config::get_base_dir();
    let code = render_secure_pro_bridge_php();

    let cfg_bridge = base.join("config").join("rbwmanager").join("bridge.php");
    if let Some(p) = cfg_bridge.parent() {
        let _ = fs::create_dir_all(p);
    }
    let _ = fs::write(&cfg_bridge, &code);

    let legacy_dir = base.join("www").join("RBWManager");
    if legacy_dir.is_dir() {
        let _ = fs::write(legacy_dir.join("bridge.php"), &code);
    }
}

/// Tạo bản bridge.php rút gọn bảo mật cho luồng deploy.rs chuẩn.
pub fn render_secure_lite_deploy_bridge_php(db_name: &str, db_pass: &str) -> String {
    let secret = get_or_create_bridge_secret();
    let expected_hash = sha256_hex(secret.as_bytes());
    let esc_single = |s: &str| s.replace('\\', "\\\\").replace('\'', "\\'");

    let raw_body = format!(
        r#"error_reporting(0);
@set_time_limit(300);
$action = $_GET['action'] ?? 'deploy';
$dbHost = 'localhost';
$dbName = '{db_name}';
$dbUser = '{db_name}';
$dbPass = '{db_pass}';

if ($action === 'deploy' && file_exists('payload.zip')) {{
    $zip = new ZipArchive();
    if ($zip->open('payload.zip') === TRUE) {{
        $zip->extractTo(__DIR__);
        $zip->close();
        @unlink('payload.zip');
        echo "Unzipped OK. ";
    }}
}}

if (($action === 'deploy' || $action === 'deployDb') && file_exists('database.sql')) {{
    if ($action === 'deployDb' && file_exists('payload.zip')) {{
        $zip = new ZipArchive();
        if ($zip->open('payload.zip') === TRUE) {{
            $zip->extractTo(__DIR__);
            $zip->close();
            @unlink('payload.zip');
        }}
    }}
    $mysqli = @new mysqli($dbHost, $dbUser, $dbPass, $dbName);
    if (!$mysqli->connect_errno) {{
        $mysqli->set_charset("utf8mb4");
        $sql = file_get_contents('database.sql');
        $mysqli->multi_query($sql);
        do {{
            if ($res = $mysqli->store_result()) {{ $res->free(); }}
        }} while ($mysqli->more_results() && $mysqli->next_result());
        $mysqli->close();
        @unlink('database.sql');
        echo "DB Imported OK.";
    }} else {{
        echo "DB Connect Error: " . $mysqli->connect_error;
    }}
}}

if ($action === 'cleanup') {{
    @unlink('payload.zip');
    @unlink('database.sql');
    @unlink(__FILE__);
    echo "Cleaned.";
}}

if ($action === 'destroyAll') {{
    @unlink(__FILE__);
    echo "Removed.";
}}
"#,
        db_name = esc_single(db_name),
        db_pass = esc_single(db_pass),
    );

    let preamble = build_auth_preamble(&expected_hash);
    let obf = obfuscate_php_body(&raw_body, &secret, &expected_hash);
    format!("{}\n{}", preamble.trim_end(), obf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_sha256_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn test_bridge_no_plaintext_secrets_or_keywords() {
        let secret = get_or_create_bridge_secret();
        let expected_hash = get_bridge_expected_hash();
        let pro_php = render_secure_pro_bridge_php();
        let lite_db = "demo_secret_db_name";
        let lite_pass = "SuperSecretPass#2026";
        let lite_php = render_secure_lite_deploy_bridge_php(lite_db, lite_pass);

        assert!(pro_php.contains(&expected_hash));
        assert!(!pro_php.contains(&secret), "Must NEVER embed raw secret in bridge.php");
        for forbidden in [
            "RamboWoonBridge",
            "SHOW TABLES",
            "DROP TABLE",
            "DB_PASSWORD",
            "libraries/config.php",
            "mysqldump",
            "Bridge self-destructed",
        ] {
            assert!(
                !pro_php.contains(forbidden),
                "Pro bridge still contains forbidden plaintext: {}",
                forbidden
            );
        }

        assert!(lite_php.contains(&expected_hash));
        assert!(!lite_php.contains(&secret));
        assert!(!lite_php.contains(lite_db));
        assert!(!lite_php.contains(lite_pass));
    }

    #[test]
    fn test_bridge_php_lint_and_runtime_auth_across_all_installed_php() {
        let php_root = Path::new(r"D:\RBWStudio\bin\php");
        if !php_root.is_dir() {
            return;
        }
        let mut php_exes: Vec<PathBuf> = Vec::new();
        if let Ok(entries) = fs::read_dir(php_root) {
            for e in entries.flatten() {
                let exe = e.path().join("php.exe");
                if exe.is_file() {
                    php_exes.push(exe);
                }
            }
        }
        if php_exes.is_empty() {
            return;
        }

        let tmp_dir = std::env::temp_dir().join("rbw_bridge_test_suite");
        let _ = fs::create_dir_all(&tmp_dir);
        let pro_file = tmp_dir.join("bridge_pro.php");
        let lite_file = tmp_dir.join("bridge_lite.php");
        fs::write(&pro_file, render_secure_pro_bridge_php()).unwrap();
        fs::write(&lite_file, render_secure_lite_deploy_bridge_php("t_db", "t_pass")).unwrap();

        let secret = get_or_create_bridge_secret();
        let expected_hash = get_bridge_expected_hash();
        let runner = tmp_dir.join("runner.php");
        let runner_code = r#"<?php
$mode = $argv[1] ?? '';
$token = $argv[2] ?? '';
$target = $argv[3] ?? '';
$action = $argv[4] ?? 'ping';
if ($mode === 'with_token') {
    $_SERVER['HTTP_X_RBW_TOKEN'] = $token;
}
$_GET['action'] = $action;
include $target;
"#;
        fs::write(&runner, runner_code).unwrap();

        for php_exe in &php_exes {
            // 1. php -l cho cả Pro bridge và Lite bridge
            for f in [&pro_file, &lite_file] {
                let out = std::process::Command::new(php_exe)
                    .args(["-l", &f.to_string_lossy()])
                    .output()
                    .expect("failed to run php -l");
                assert!(
                    out.status.success(),
                    "php -l failed on {} for {}: {}{}",
                    php_exe.display(),
                    f.display(),
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
            }

            // 2. Không có X-RBW-Token -> phải im lặng hoàn toàn
            let out_no_tok = std::process::Command::new(php_exe)
                .args([
                    &runner.to_string_lossy(),
                    "no_token",
                    "",
                    &pro_file.to_string_lossy(),
                    "ping",
                ])
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out_no_tok.stdout).trim(),
                "",
                "Bridge should output nothing without token on {}",
                php_exe.display()
            );

            // 3. Gửi chính hash (giả mạo khi đọc file) -> phải từ chối
            let out_bad_tok = std::process::Command::new(php_exe)
                .args([
                    &runner.to_string_lossy(),
                    "with_token",
                    &expected_hash,
                    &pro_file.to_string_lossy(),
                    "ping",
                ])
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out_bad_tok.stdout).trim(),
                "",
                "Bridge should reject hash-as-token on {}",
                php_exe.display()
            );

            // 4. Đúng secret + ping -> JSON hợp lệ
            let out_ping = std::process::Command::new(php_exe)
                .args([
                    &runner.to_string_lossy(),
                    "with_token",
                    &secret,
                    &pro_file.to_string_lossy(),
                    "ping",
                ])
                .output()
                .unwrap();
            let ping_stdout = String::from_utf8_lossy(&out_ping.stdout);
            assert!(
                ping_stdout.contains("\"status\":\"success\"") && ping_stdout.contains("\"pong\""),
                "ping failed on {}: {}",
                php_exe.display(),
                ping_stdout
            );

            // 5. Đúng secret + scanFiles -> JSON v8_secure_bridge
            let scan_runner = tmp_dir.join("scan_runner.php");
            fs::write(
                &scan_runner,
                format!(
                    r#"<?php
chdir({});
$_SERVER['HTTP_X_RBW_TOKEN'] = '{}';
$_GET['action'] = 'scanFiles';
include {};
"#,
                    serde_json::to_string(&tmp_dir.to_string_lossy()).unwrap(),
                    secret,
                    serde_json::to_string(&pro_file.to_string_lossy()).unwrap()
                ),
            )
            .unwrap();
            let out_scan = std::process::Command::new(php_exe)
                .arg(&scan_runner)
                .output()
                .unwrap();
            let scan_stdout = String::from_utf8_lossy(&out_scan.stdout);
            assert!(
                scan_stdout.contains("\"status\":\"success\"") && scan_stdout.contains("\"v8_secure_bridge\""),
                "scanFiles failed on {}: {}",
                php_exe.display(),
                scan_stdout
            );
        }

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}

