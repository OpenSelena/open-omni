
use crate::proxy_fetch::{download_to_file, fetch_json, validate_remote_http_url};
use crate::sanitizer::strip_terminal_controls;
use crate::util::Result;
use serde_json::Value;
use std::path::Path;
use std::process::Stdio;

pub const BLUESKY_PUBLIC_API: &str = "https://public.api.bsky.app/xrpc/app.bsky.feed.getPostThread";
const BLUESKY_HOSTS: &[&str] = &["bsky.app", "www.bsky.app", "main.bsky.app"];

#[derive(Clone, Debug)]
pub struct BlueskyMediaItem { pub url: String, pub kind: String, pub ext: String, pub width: Option<u64>, pub height: Option<u64>, pub alt: Option<String> }
#[derive(Clone, Debug)]
pub struct BlueskyMediaResult { pub rkey: String, pub author: String, pub handle: String, pub title: String, pub caption: String, pub items: Vec<BlueskyMediaItem> }

pub fn is_bluesky_url(raw: &str) -> bool {
    if raw.trim().is_empty() { return false; }
    let trimmed = raw.trim();
    if trimmed.starts_with("at://") { return trimmed.contains("/app.bsky.feed.post/"); }
    match url::Url::parse(trimmed) { Ok(u) => { let host = u.host_str().unwrap_or("").to_lowercase(); let host = host.strip_prefix("www.").unwrap_or(&host).to_string(); BLUESKY_HOSTS.contains(&host.as_str()) || host == "bsky.app" }, Err(_) => false }
}
pub fn is_bluesky_cdn_url(raw: &str) -> bool {
    match url::Url::parse(raw.trim()) { Ok(u) => { if u.scheme() != "http" && u.scheme() != "https" { return false; } let host = u.host_str().unwrap_or("").to_lowercase(); host == "bsky.app" || host.ends_with(".bsky.app") || host == "bsky.network" || host.ends_with(".bsky.network") }, Err(_) => false }
}
pub fn extract_bluesky_post_info(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.starts_with("at://") {
        let re = regex::Regex::new(r"(?i)^at://([^/]+)/app\.bsky\.feed\.post/([^/?#]+)").unwrap();
        if let Some(caps) = re.captures(trimmed) { return Some((caps[1].to_string(), caps[2].to_string())); }
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    let segments: Vec<&str> = parsed.path().split('/').filter(|s| !s.is_empty()).collect();
    let profile_idx = segments.iter().position(|s| s.eq_ignore_ascii_case("profile"))?;
    let post_idx = segments.iter().position(|s| s.eq_ignore_ascii_case("post"))?;
    if post_idx == profile_idx + 2 {
        let handle = segments.get(profile_idx + 1)?; let rkey = segments.get(post_idx + 1)?;
        if !handle.is_empty() && !rkey.is_empty() { return Some((handle.to_string(), rkey.to_string())); }
    }
    None
}
pub fn build_bluesky_at_uri(handle: &str, rkey: &str) -> String { format!("at://{}/app.bsky.feed.post/{}", handle, rkey) }
pub fn build_bluesky_api_url(handle: &str, rkey: &str) -> String {
    let at_uri = build_bluesky_at_uri(handle, rkey);
    let mut params = url::form_urlencoded::Serializer::new(String::new());
    params.append_pair("uri", &at_uri); params.append_pair("depth", "0");
    format!("{}?{}", BLUESKY_PUBLIC_API, params.finish())
}
fn parse_image_ext(url: &str) -> String {
    if url.contains("@png") { "png".into() } else if url.contains("@webp") { "webp".into() } else if url.contains("@gif") { "gif".into() } else { "jpg".into() }
}
fn safe_url(candidate: Option<&Value>) -> Option<String> {
    let s = candidate?.as_str()?;
    if s.is_empty() { return None; }
    validate_remote_http_url(s, false, true).ok().map(|u| u.to_string())
}
fn dim(v: &Value, key: &str) -> Option<u64> { v.get(key).and_then(|x| x.as_u64().or_else(|| x.as_f64().map(|f| f as u64))) }

pub fn parse_bluesky_thread(data: &Value, rkey: &str) -> Result<BlueskyMediaResult> {
    if !data.is_object() { return Err("Invalid Bluesky API response: expected JSON object".into()); }
    let thread = match data.get("thread") { Some(t) if t.is_object() => t.clone(), _ => return Err("Bluesky thread not found or post has been deleted".into()) };
    match thread.get("$type").and_then(|v| v.as_str()) { Some("app.bsky.feed.defs#notFoundPost") => return Err("Bluesky post not found".into()), Some("app.bsky.feed.defs#blockedPost") => return Err("Bluesky post is blocked or author account is suspended".into()), _ => {} }
    let post = thread.get("post").cloned().unwrap_or_else(|| thread.clone());
    let author_obj = post.get("author").cloned().unwrap_or(Value::Null);
    let handle = strip_terminal_controls(author_obj.get("handle").and_then(|v| v.as_str()).unwrap_or("unknown"), false);
    let author = strip_terminal_controls(author_obj.get("displayName").and_then(|v| v.as_str()).or_else(|| author_obj.get("handle").and_then(|v| v.as_str())).unwrap_or("Bluesky User"), false);
    let caption = strip_terminal_controls(post.get("record").and_then(|r| r.get("text")).and_then(|v| v.as_str()).unwrap_or(""), false).trim().to_string();
    let title = if !caption.is_empty() { if caption.chars().count() > 60 { caption.chars().take(60).collect() } else { caption.clone() } } else { format!("Post by @{}", handle) };
    let mut items: Vec<BlueskyMediaItem> = Vec::new();
    fn inspect(embed: &Value, items: &mut Vec<BlueskyMediaItem>) {
        if !embed.is_object() { return; }
        let typ = embed.get("$type").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if typ.contains("app.bsky.embed.images") {
            if let Some(images) = embed.get("images").and_then(|v| v.as_array()).cloned() {
                for img in &images {
                    if let Some(u) = safe_url(img.get("fullsize")).or_else(|| safe_url(img.get("thumb"))) {
                        let aspect = img.get("aspectRatio").cloned().unwrap_or(Value::Null);
                        items.push(BlueskyMediaItem { ext: parse_image_ext(&u), url: u.clone(), kind: "photo".into(), width: dim(&aspect, "width"), height: dim(&aspect, "height"), alt: img.get("alt").and_then(|v| v.as_str()).map(|s| strip_terminal_controls(s, false)) });
                    }
                }
            }
        }
        if typ.contains("app.bsky.embed.video") {
            if let Some(u) = safe_url(embed.get("playlist")) {
                let aspect = embed.get("aspectRatio").cloned().unwrap_or(Value::Null);
                items.push(BlueskyMediaItem { url: u, kind: "video".into(), ext: "mp4".into(), width: dim(&aspect, "width"), height: dim(&aspect, "height"), alt: None });
            }
        }
        if typ.contains("app.bsky.embed.recordWithMedia") {
            if let Some(media) = embed.get("media").cloned() { inspect(&media, items); }
        }
        if typ.contains("app.bsky.embed.external") && items.is_empty() {
            if let Some(ext_obj) = embed.get("external") {
                if let Some(u) = safe_url(ext_obj.get("thumb")) {
                    items.push(BlueskyMediaItem { ext: parse_image_ext(&u), url: u, kind: "photo".into(), width: None, height: None, alt: None });
                }
            }
        }
    }
    if let Some(embed) = post.get("embed").cloned() { inspect(&embed, &mut items); }
    if items.is_empty() { return Err("No downloadable media (images or videos) found in Bluesky post".into()); }
    Ok(BlueskyMediaResult { rkey: rkey.to_string(), author, handle, title, caption, items })
}

pub async fn resolve_bluesky_media(url: &str, proxy: Option<&str>) -> Result<BlueskyMediaResult> {
    let (handle, rkey) = extract_bluesky_post_info(url).ok_or_else(|| format!("Could not extract Bluesky post information from URL: {}", url))?;
    let api_url = build_bluesky_api_url(&handle, &rkey);
    let headers = [("User-Agent", "OpenOmni-Media-Resolver/1.5"), ("Accept", "application/json")];
    let (status, data, _) = fetch_json(&api_url, &headers, proxy).await?;
    if !(200..300).contains(&status) { return Err(format!("Bluesky public API request failed: HTTP {}", status)); }
    parse_bluesky_thread(&data, &rkey)
}

pub async fn download_bluesky_item(item: &BlueskyMediaItem, out_path: &Path, ffmpeg_location: Option<&str>, proxy: Option<&str>, on_progress: &mut (dyn FnMut(u64, Option<u64>) + Send)) -> Result<()> {
    validate_remote_http_url(&item.url, false, true)?;
    if let Some(parent) = out_path.parent() { let _ = tokio::fs::create_dir_all(parent).await; }
    if item.kind == "video" && item.url.contains(".m3u8") {
        let ffmpeg_bin = ffmpeg_location.unwrap_or("ffmpeg").to_string();
        let mut cmd = tokio::process::Command::new(&ffmpeg_bin);
        cmd.args(["-y", "-protocol_whitelist", "http,https,tls,rtp,tcp,udp,crypto,httpproxy", "-i", &item.url, "-c", "copy", "-bsf:a", "aac_adtstoasc"]).arg(out_path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(p) = proxy {
            let parsed = url::Url::parse(p).map_err(|_| "Invalid proxy URL for Bluesky video stream".to_string())?;
            if parsed.scheme() != "http" || !parsed.username().is_empty() || parsed.password().is_some() {
                return Err(format!("Proxy protocol \"{}:\" is not supported directly by ffmpeg HLS download; failing closed to prevent proxy bypass", parsed.scheme()));
            }
            for k in ["http_proxy","https_proxy","HTTP_PROXY","HTTPS_PROXY"] { cmd.env(k, p); }
        }
        cmd.kill_on_drop(true);
        match cmd.status().await {
            Ok(st) if st.success() => return Ok(()),
            Ok(st) => return Err(format!("ffmpeg failed to convert Bluesky video stream (exit code {})", st.code().unwrap_or(-1))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err("ffmpeg is required to download Bluesky video streams: executable not found on PATH or via ffmpeg-static.".into()),
            Err(e) => return Err(e.to_string()),
        }
    }
    download_to_file(&item.url, out_path, &[("User-Agent", "OpenOmni-Media-Resolver/1.5")], proxy, false, on_progress).await
        .map_err(|e| if e.starts_with("HTTP ") { format!("Failed to download Bluesky media: {}", e) } else { e })
}
