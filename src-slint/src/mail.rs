use base64::Engine;
use chrono::Local;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaughtEmail {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Subject")]
    pub subject: String,
    #[serde(rename = "Sender")]
    pub sender: String,
    #[serde(rename = "Recipients")]
    pub recipients: String,
    #[serde(rename = "ReceivedAt")]
    pub received_at: String,
    #[serde(rename = "RawData")]
    pub raw_data: String,
    #[serde(rename = "HtmlBody")]
    pub html_body: String,
    #[serde(rename = "TextBody")]
    pub text_body: String,
    #[serde(rename = "IsRead")]
    pub is_read: bool,
}

static SMTP_RUNNING: AtomicBool = AtomicBool::new(false);
pub fn load_emails() -> Vec<CaughtEmail> {
    crate::db::load_caught_emails()
}

pub fn mark_email_read(id: &str) -> Result<Vec<CaughtEmail>, String> {
    crate::db::mark_caught_email_read(id).map_err(|e| e.to_string())
}

pub fn delete_email(id: &str) -> Result<Vec<CaughtEmail>, String> {
    crate::db::delete_caught_email(id).map_err(|e| e.to_string())
}

pub fn clear_all_emails() -> Result<Vec<CaughtEmail>, String> {
    crate::db::clear_all_caught_emails().map_err(|e| e.to_string())
}

pub fn start_smtp_server() {
    if SMTP_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }

    thread::spawn(move || {
        let listener = match TcpListener::bind("127.0.0.1:1025") {
            Ok(l) => l,
            Err(_) => {
                SMTP_RUNNING.store(false, Ordering::SeqCst);
                return;
            }
        };

        for stream in listener.incoming() {
            if !SMTP_RUNNING.load(Ordering::SeqCst) {
                break;
            }
            if let Ok(s) = stream {
                thread::spawn(move || handle_smtp_client(s));
            }
        }
    });
}

fn handle_smtp_client(mut stream: TcpStream) {
    let _ = stream.write_all(b"220 RBWStack Local SMTP Server Ready\r\n");
    let cloned = match stream.try_clone() {
        Ok(c) => c,
        Err(_) => return,
    };
    let mut reader = BufReader::new(cloned);
    let mut sender = String::new();
    let mut recipients: Vec<String> = Vec::new();
    let mut raw_data = String::new();
    let mut in_data = false;
    let mut in_auth = false;

    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }

        if in_data {
            if line.trim_end_matches(&['\r', '\n'][..]) == "." {
                in_data = false;
                let _ = stream.write_all(b"250 2.0.0 OK: Message queued\r\n");
                process_and_store_email(&sender, &recipients.join(", "), &raw_data);
                raw_data.clear();
            } else {
                let clean = if line.starts_with("..") {
                    &line[1..]
                } else {
                    &line[..]
                };
                raw_data.push_str(clean);
            }
            continue;
        }

        let trimmed = line.trim();
        let upper = trimmed.to_uppercase();

        if in_auth {
            in_auth = false;
            let _ = stream.write_all(b"235 2.7.0 Authentication successful\r\n");
            continue;
        }

        if upper.starts_with("EHLO") || upper.starts_with("HELO") {
            let _ = stream.write_all(b"250-rbwstack.local\r\n250-SIZE 52428800\r\n250-AUTH LOGIN PLAIN\r\n250 8BITMIME\r\n");
        } else if upper.starts_with("AUTH PLAIN") || upper.starts_with("AUTH LOGIN") {
            if upper == "AUTH LOGIN" {
                in_auth = true;
                let _ = stream.write_all(b"334 VXNlcm5hbWU6\r\n");
            } else {
                let _ = stream.write_all(b"235 2.7.0 Authentication successful\r\n");
            }
        } else if upper.starts_with("MAIL FROM:") {
            sender = extract_email_addr(&trimmed[10..]);
            let _ = stream.write_all(b"250 2.1.0 Ok\r\n");
        } else if upper.starts_with("RCPT TO:") {
            recipients.push(extract_email_addr(&trimmed[8..]));
            let _ = stream.write_all(b"250 2.1.5 Ok\r\n");
        } else if upper == "DATA" {
            in_data = true;
            let _ = stream.write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n");
        } else if upper == "RSET" {
            sender.clear();
            recipients.clear();
            raw_data.clear();
            let _ = stream.write_all(b"250 2.0.0 Ok\r\n");
        } else if upper == "NOOP" {
            let _ = stream.write_all(b"250 2.0.0 Ok\r\n");
        } else if upper == "QUIT" {
            let _ = stream.write_all(b"221 2.0.0 Bye\r\n");
            break;
        } else {
            let _ = stream.write_all(b"250 Ok\r\n");
        }
    }
}

fn extract_email_addr(input: &str) -> String {
    let s = input.trim();
    if let (Some(start), Some(end)) = (s.find('<'), s.find('>')) {
        if end > start {
            return s[start + 1..end].trim().to_string();
        }
    }
    s.to_string()
}

fn decode_mime_header(input: &str) -> String {
    let re = match Regex::new(r"=\?([^?]+)\?([bBqQ])\?([^?]*)\?=") {
        Ok(r) => r,
        Err(_) => return input.to_string(),
    };
    let out = re.replace_all(input, |caps: &regex::Captures| {
        let encoding = caps[2].to_uppercase();
        let encoded_text = &caps[3];
        if encoding == "B" {
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded_text) {
                return String::from_utf8_lossy(&bytes).to_string();
            }
        } else if encoding == "Q" {
            let replaced = encoded_text.replace('_', " ");
            return decode_quoted_printable(&replaced);
        }
        caps[0].to_string()
    })
    .to_string();
    let trimmed = out.trim();
    if trimmed.is_empty() { "(No Subject)".to_string() } else { out }
}

pub fn decode_quoted_printable(input: &str) -> String {
    let cleaned = input.replace("=\r\n", "").replace("=\n", "");
    let bytes = cleaned.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' && i + 2 < bytes.len() {
            if let (Some(h1), Some(h2)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h1 << 4) | h2) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn unfold_headers(headers: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in headers.lines() {
        if (line.starts_with(' ') || line.starts_with('\t')) && !lines.is_empty() {
            if let Some(last) = lines.last_mut() {
                last.push(' ');
                last.push_str(line.trim());
            }
        } else {
            lines.push(line.to_string());
        }
    }
    lines
}

fn extract_boundary(content_type: &str) -> Option<String> {
    let re = Regex::new(r#"(?i)boundary\s*=\s*"?([^";\s]+)"?"#).ok()?;
    re.captures(content_type).map(|c| c[1].to_string())
}

fn decode_part_body(body: &str, encoding: &str) -> String {
    let enc = encoding.trim().to_lowercase();
    if enc.contains("base64") {
        let clean_b64: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(clean_b64)
            .map(|b| String::from_utf8_lossy(&b).to_string())
            .unwrap_or_else(|_| body.to_string())
    } else if enc.contains("quoted-printable") {
        decode_quoted_printable(body)
    } else {
        body.to_string()
    }
}

fn collect_mime_parts(raw: &str, out_html: &mut Option<String>, out_text: &mut Option<String>) {
    let normalized = raw.replace("\r\n", "\n");
    let (headers_part, body_part) = match normalized.find("\n\n") {
        Some(idx) => (&normalized[..idx], &normalized[idx + 2..]),
        None => ("", normalized.as_str()),
    };

    let mut content_type = String::new();
    let mut transfer_encoding = String::new();
    for line in unfold_headers(headers_part) {
        let lower = line.to_lowercase();
        if lower.starts_with("content-type:") {
            content_type = line[13..].trim().to_string();
        } else if lower.starts_with("content-transfer-encoding:") {
            transfer_encoding = line[26..].trim().to_string();
        }
    }

    if let Some(boundary) = extract_boundary(&content_type) {
        let delim = format!("--{}", boundary);
        for chunk in body_part.split(&delim) {
            let trimmed = chunk.trim();
            if trimmed.is_empty() || trimmed == "--" || trimmed.starts_with("--\n") {
                continue;
            }
            let part = chunk.trim_start_matches('\n');
            collect_mime_parts(part, out_html, out_text);
        }
        return;
    }

    let decoded = if transfer_encoding.is_empty() {
        decode_quoted_printable(body_part)
    } else {
        decode_part_body(body_part, &transfer_encoding)
    };

    let ct_lower = content_type.to_lowercase();
    if ct_lower.contains("text/html") {
        if out_html.is_none() {
            *out_html = Some(decoded);
        }
    } else if ct_lower.contains("text/plain") {
        if out_text.is_none() {
            *out_text = Some(decoded);
        }
    } else if out_html.is_none() {
        let d_lower = decoded.to_lowercase();
        if d_lower.contains("<html")
            || d_lower.contains("<!doctype")
            || d_lower.contains("<body")
            || d_lower.contains("<style")
            || d_lower.contains("<div")
            || d_lower.contains("<table")
        {
            *out_html = Some(decoded);
        } else if out_text.is_none() {
            *out_text = Some(decoded);
        }
    }
}

pub fn ensure_html_document(html: &str) -> String {
    let lower = html.to_lowercase();
    if lower.contains("<html") || lower.contains("<!doctype") {
        if !lower.contains("charset=") {
            if let Some(idx) = lower.find("<head>") {
                let mut out = String::with_capacity(html.len() + 32);
                out.push_str(&html[..idx + 6]);
                out.push_str("<meta charset=\"utf-8\">");
                out.push_str(&html[idx + 6..]);
                return out;
            }
        }
        html.to_string()
    } else {
        format!(
            "<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body>{}</body></html>",
            html
        )
    }
}

pub fn extract_bodies_from_raw(raw_data: &str) -> (String, String) {
    let mut found_html: Option<String> = None;
    let mut found_text: Option<String> = None;
    collect_mime_parts(raw_data, &mut found_html, &mut found_text);

    match (found_html, found_text) {
        (Some(html), Some(text)) => {
            let clean_text = if text.trim().is_empty() {
                html_to_readable_text(&html)
            } else {
                text
            };
            (ensure_html_document(&html), clean_text)
        }
        (Some(html), None) => {
            let clean_text = html_to_readable_text(&html);
            (ensure_html_document(&html), clean_text)
        }
        (None, Some(text)) => {
            let html = format!(
                "<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body><pre style=\"font-family:Segoe UI,sans-serif;white-space:pre-wrap;\">{}</pre></body></html>",
                text.replace('<', "&lt;").replace('>', "&gt;")
            );
            (html, text)
        }
        (None, None) => (String::new(), String::new()),
    }
}

fn process_and_store_email(sender: &str, recipients: &str, raw_data: &str) {
    let normalized = raw_data.replace("\r\n", "\n");
    let (headers_part, _) = match normalized.find("\n\n") {
        Some(idx) => (&normalized[..idx], &normalized[idx + 2..]),
        None => (normalized.as_str(), ""),
    };

    let mut subject = "(No Subject)".to_string();
    let mut from_header = sender.to_string();
    let mut to_header = recipients.to_string();

    for line in unfold_headers(headers_part) {
        let lower = line.to_lowercase();
        if lower.starts_with("subject:") {
            subject = decode_mime_header(line[8..].trim());
        } else if lower.starts_with("from:") && from_header.is_empty() {
            from_header = decode_mime_header(line[5..].trim());
        } else if lower.starts_with("to:") && to_header.is_empty() {
            to_header = decode_mime_header(line[3..].trim());
        }
    }

    let (html_body, text_body) = extract_bodies_from_raw(raw_data);

    let email = CaughtEmail {
        id: format!("{}", Local::now().timestamp_millis()),
        subject,
        sender: from_header,
        recipients: to_header,
        received_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        raw_data: raw_data.to_string(),
        html_body,
        text_body,
        is_read: false,
    };

    let _ = crate::db::insert_caught_email(&email);
}

/// Renders an email HTML document to a PNG image via headless Edge/Chrome (if available) so Mail Sandbox displays full CSS.
pub fn render_email_html_to_png(mail_id: &str, html: &str) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    let tmp_dir = std::env::temp_dir().join("rbw_mail_preview");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let safe_id: String = mail_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    if safe_id.is_empty() {
        return None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    html.hash(&mut hasher);
    let content_hash = hasher.finish();
    let html_path = tmp_dir.join(format!("mail_{}_{:016x}.html", safe_id, content_hash));
    let png_path = tmp_dir.join(format!("mail_{}_{:016x}.png", safe_id, content_hash));

    if png_path.is_file() {
        return Some(png_path);
    }

    let doc = ensure_html_document(html);
    std::fs::write(&html_path, doc).ok()?;

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ];
        let browser = candidates.iter().find(|p| std::path::Path::new(p).is_file())?;
        let file_url = format!("file:///{}", html_path.to_string_lossy().replace('\\', "/"));
        let status = std::process::Command::new(browser)
            .args([
                "--headless=new",
                "--disable-gpu",
                "--no-sandbox",
                "--disable-extensions",
                "--disable-background-networking",
                "--disable-sync",
                "--hide-scrollbars",
                "--virtual-time-budget=1200",
                "--window-size=720,1080",
                &format!("--screenshot={}", png_path.to_string_lossy()),
                &file_url,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .ok()?;
        if status.success() && png_path.is_file() {
            return Some(png_path);
        }
    }
    None
}

/// Converts raw HTML (or MIME-wrapped HTML) into clean, readable plain text for the in-app preview.
pub fn html_to_readable_text(input: &str) -> String {
    let lower = input.to_lowercase();
    let looks_like_html = lower.contains("<html")
        || lower.contains("<body")
        || lower.contains("<div")
        || lower.contains("<table")
        || lower.contains("<p>")
        || lower.contains("<p ")
        || lower.contains("<br")
        || lower.contains("<!doctype");
    if !looks_like_html {
        return input.to_string();
    }

    // If multipart MIME precedes <html>, slice from <html or <body
    let mut s = if let Some(idx) = lower.find("<html") {
        &input[idx..]
    } else if let Some(idx) = lower.find("<body") {
        &input[idx..]
    } else {
        input
    }
    .to_string();

    if let Some(end) = s.to_lowercase().rfind("</html>") {
        s.truncate(end + 7);
    }

    // Strip <head>, <style>, <script> blocks
    for tag in ["head", "style", "script"] {
        let re = Regex::new(&format!(r"(?is)<{tag}\b[^>]*>.*?</{tag}>")).unwrap();
        s = re.replace_all(&s, "").into_owned();
    }
    // Strip HTML comments
    let re_comment = Regex::new(r"(?is)<!--.*?-->").unwrap();
    s = re_comment.replace_all(&s, "").into_owned();

    // Block / line-break tags -> newlines
    let re_br = Regex::new(r"(?i)<br\s*/?>").unwrap();
    s = re_br.replace_all(&s, "\n").into_owned();

    let re_li = Regex::new(r"(?i)<li\b[^>]*>").unwrap();
    s = re_li.replace_all(&s, "\n• ").into_owned();

    let re_block_end = Regex::new(r"(?i)</(p|div|tr|li|h[1-6]|blockquote|section|article|header|footer|table)>").unwrap();
    s = re_block_end.replace_all(&s, "\n").into_owned();

    let re_cell = Regex::new(r"(?i)<(td|th)\b[^>]*>").unwrap();
    s = re_cell.replace_all(&s, "  ").into_owned();

    // Strip remaining tags
    let re_tags = Regex::new(r"(?s)<[^>]+>").unwrap();
    s = re_tags.replace_all(&s, "").into_owned();

    // Decode common HTML entities
    s = s
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&ndash;", "–")
        .replace("&mdash;", "—");

    let re_num_ent = Regex::new(r"&#(\d+);").unwrap();
    s = re_num_ent
        .replace_all(&s, |caps: &regex::Captures| {
            caps[1]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string())
                .unwrap_or_else(|| caps[0].to_string())
        })
        .into_owned();

    // Normalize whitespace per line and collapse excessive blank lines
    let mut out_lines: Vec<String> = Vec::new();
    let mut blank_run = 0usize;
    for line in s.lines() {
        let cleaned: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out_lines.is_empty() {
                out_lines.push(String::new());
            }
        } else {
            blank_run = 0;
            out_lines.push(cleaned);
        }
    }
    out_lines.join("\n").trim().to_string()
}

