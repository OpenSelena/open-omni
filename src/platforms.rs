
use crate::util::resolve_absolute;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Debug)]
pub struct Platform { pub key: String, pub label: String }

const PLATFORMS: &[(&[&str], &str, &str)] = &[
    (&["youtube.com", "youtu.be", "music.youtube.com"], "youtube", "YouTube"),
    (&["x.com", "twitter.com"], "x", "X / Twitter"),
    (&["instagram.com"], "instagram", "Instagram"),
    (&["threads.net", "threads.com"], "threads", "Threads"),
    (&["tiktok.com"], "tiktok", "TikTok"),
    (&["vimeo.com"], "vimeo", "Vimeo"),
    (&["twitch.tv"], "twitch", "Twitch"),
    (&["reddit.com"], "reddit", "Reddit"),
    (&["facebook.com", "fb.watch"], "facebook", "Facebook"),
    (&["bsky.app"], "bluesky", "Bluesky"),
];

pub fn detect_platform(url: &str) -> Platform {
    let hostname = match url::Url::parse(url) { Ok(u) => u.host_str().unwrap_or("").to_lowercase(), Err(_) => return Platform { key: "unknown".into(), label: "Unknown site".into() } };
    for (hosts, key, label) in PLATFORMS {
        if hosts.iter().any(|h| hostname == *h || hostname.ends_with(&format!(".{}", h))) {
            return Platform { key: key.to_string(), label: label.to_string() };
        }
    }
    Platform { key: "generic".into(), label: hostname }
}

fn ipv4_private(ip: &str) -> bool {
    let parts: Vec<i64> = ip.split('.').map(|p| p.parse().unwrap_or(-1)).collect();
    if parts.len() != 4 || parts.iter().any(|&n| n < 0 || n > 255) { return false; }
    let (a, b) = (parts[0], parts[1]);
    a == 0 || a == 10 || a == 127 || (a == 169 && b == 254) || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) || (a == 100 && (64..=127).contains(&b))
}

pub fn is_private_or_loopback_host(hostname: &str) -> bool {
    let bare = hostname.trim().to_lowercase().trim_start_matches('[').trim_end_matches(']').split('%').next().unwrap_or("").to_string();
    if bare.is_empty() { return true; }
    if bare == "localhost" || bare.ends_with(".localhost") || bare.ends_with(".local") || bare.ends_with(".internal") { return true; }
    if bare.split('.').count() == 4 && bare.chars().all(|c| c.is_ascii_digit() || c == '.') { return ipv4_private(&bare); }
    if bare == "::" || bare == "::1" || bare == "0:0:0:0:0:0:0:1" { return true; }
    if let Some(mapped) = bare.strip_prefix("::ffff:") { if mapped.split('.').count() == 4 { return ipv4_private(mapped); } }
    if !bare.contains('.') {
        if let Some(first) = bare.split(':').next() {
            if !first.is_empty() && first.len() <= 4 && first.chars().all(|c| c.is_ascii_hexdigit()) {
                if let Ok(val) = i64::from_str_radix(first, 16) {
                    if (val & 0xfe00) == 0xfc00 || (val & 0xffc0) == 0xfe80 { return true; }
                }
            }
        }
    }
    false
}

pub fn is_probably_url(input: &str) -> bool {
    if input.is_empty() { return false; }
    let trimmed = input.trim();
    if trimmed.chars().any(|c| { let cp = c as u32; cp <= 0x20 || (0x7f..=0x9f).contains(&cp) }) { return false; }
    match url::Url::parse(trimmed) { Ok(u) => u.scheme() == "http" || u.scheme() == "https", Err(_) => false }
}

pub fn get_open_browser_command(raw_url: &str) -> Result<(String, Vec<String>), String> {
    let parsed = url::Url::parse(raw_url.trim()).map_err(|_| "Invalid URL".to_string())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" { return Err(format!("Unsupported browser URL protocol: {}:", parsed.scheme())); }
    let safe = parsed.to_string();
    if cfg!(target_os = "macos") { Ok(("open".into(), vec![safe])) }
    else if cfg!(windows) { Ok(("rundll32.exe".into(), vec!["url.dll,FileProtocolHandler".into(), safe])) }
    else { Ok(("xdg-open".into(), vec![safe])) }
}

pub fn open_browser(raw_url: &str) {
    if let Ok((cmd, args)) = get_open_browser_command(raw_url) {
        let _ = Command::new(&cmd).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

pub fn get_reveal_command(target: &Path, is_directory: Option<bool>) -> (String, Vec<String>) {
    let resolved = resolve_absolute(target);
    let is_dir = is_directory.unwrap_or_else(|| {
        if resolved.exists() { resolved.is_dir() } else { resolved.extension().is_none() }
    });
    let s = resolved.to_string_lossy().into_owned();
    if cfg!(target_os = "macos") {
        if is_dir { ("open".into(), vec![s]) } else { ("open".into(), vec!["-R".into(), s]) }
    } else if cfg!(windows) {
        if is_dir { ("explorer.exe".into(), vec![s]) } else { ("explorer.exe".into(), vec![format!("/select,\"{}\"", s)]) }
    } else if is_dir { ("xdg-open".into(), vec![s]) } else {
        ("xdg-open".into(), vec![resolved.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or(s)])
    }
}

pub fn reveal_in_file_manager(target: &Path) {
    if std::env::var("OPEN_OMNI_TEST").map(|v| v == "1").unwrap_or(false) { return; }
    if std::env::var("NODE_ENV").map(|v| v == "test").unwrap_or(false) { return; }
    let resolved = resolve_absolute(target);
    let path_to_reveal = if resolved.exists() { resolved.clone() } else {
        match resolved.parent() { Some(d) if d.exists() => d.to_path_buf(), _ => return }
    };
    let (cmd, args) = get_reveal_command(&path_to_reveal, Some(path_to_reveal.is_dir()));
    let _ = Command::new(&cmd).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}
