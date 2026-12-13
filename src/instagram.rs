
use crate::proxy_fetch::{download_to_file, fetch_text, validate_remote_http_url};
use crate::sanitizer::strip_terminal_controls;
use crate::util::Result;
use serde_json::Value;
use std::path::Path;

const INSTAGRAM_HOSTS: &[&str] = &["instagram.com","www.instagram.com","instagr.am","www.instagr.am","ddinstagram.com","www.ddinstagram.com"];
const OFFICIAL_HOSTS: &[&str] = &["instagram.com","www.instagram.com","instagr.am","www.instagr.am"];
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn host_of(raw: &str) -> Option<String> { url::Url::parse(raw).ok().map(|u| u.host_str().unwrap_or("").to_lowercase()) }

pub fn is_instagram_url(raw: &str) -> bool {
    let parsed = match url::Url::parse(raw) { Ok(p) => p, Err(_) => return false };
    if parsed.scheme() != "http" && parsed.scheme() != "https" { return false; }
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    INSTAGRAM_HOSTS.contains(&host.as_str()) || host.ends_with(".instagram.com")
}
pub fn is_instagram_cdn_url(raw: &str) -> bool {
    let host = match host_of(raw) { Some(h) => h, None => return false };
    let parsed = match url::Url::parse(raw) { Ok(p) => p, Err(_) => return false };
    if parsed.scheme() != "http" && parsed.scheme() != "https" { return false; }
    host == "cdninstagram.com" || host.ends_with(".cdninstagram.com") || host == "fbcdn.net" || host.ends_with(".fbcdn.net")
        || (host.starts_with("instagram.") && host.ends_with(".fna.fbcdn.net"))
}
pub fn is_official_instagram_https_url(raw: &str) -> bool {
    let parsed = match url::Url::parse(raw) { Ok(p) => p, Err(_) => return false };
    if parsed.scheme() != "https" { return false; }
    if is_instagram_cdn_url(raw) { return false; }
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    if host == "ddinstagram.com" || host.ends_with(".ddinstagram.com") { return false; }
    OFFICIAL_HOSTS.contains(&host.as_str()) || host.ends_with(".instagram.com")
}
pub fn extract_instagram_post_id(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw).ok()?;
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    if !INSTAGRAM_HOSTS.contains(&host.as_str()) && !host.ends_with(".instagram.com") { return None; }
    let segments: Vec<&str> = parsed.path().split('/').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() { return None; }
    let first = segments[0].to_lowercase();
    if first == "stories" || first == "explore" { return None; }
    let post_id: Option<&str> = if first == "p" || first == "reel" || first == "reels" || first == "tv" { segments.get(1).copied() }
        else if first == "share" { if segments.get(1).map(|s| s.eq_ignore_ascii_case("p")).unwrap_or(false) { segments.get(2).copied() } else { segments.get(1).copied() } }
        else { None };
    match post_id { Some(id) if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') => Some(id.to_string()), _ => None }
}
pub fn build_instagram_embed_url(post_id: &str) -> String { format!("https://www.instagram.com/p/{}/embed/captioned/", post_id) }

#[derive(Clone, Debug)]
pub struct InstagramMediaItem { pub url: String, pub kind: String, pub width: Option<u64>, pub height: Option<u64> }
#[derive(Clone, Debug)]
pub struct InstagramMediaResult { pub post_id: String, pub title: String, pub caption: Option<String>, pub author: Option<String>, pub items: Vec<InstagramMediaItem> }

fn get_str<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = v;
    for p in path { cur = cur.get(p)?; }
    cur.as_str()
}
fn get_u64(v: &Value, path: &[&str]) -> Option<u64> {
    let mut cur = v;
    for p in path { cur = cur.get(p)?; }
    cur.as_u64().or_else(|| cur.as_f64().map(|f| f as u64))
}
fn get_val<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = v;
    for p in path { cur = cur.get(p)?; }
    Some(cur)
}

fn allowed_media_url(raw: Option<&str>) -> Option<String> {
    let s = raw?;
    let parsed = validate_remote_http_url(s, true, true).ok()?;
    let url_str = parsed.to_string();
    if is_instagram_cdn_url(&url_str) || is_official_instagram_https_url(&url_str) { Some(url_str) } else { None }
}

pub fn parse_instagram_embed(html: &str, post_id: &str) -> Result<InstagramMediaResult> {
    let lower = html.to_lowercase();
    if lower.contains("/accounts/login") || lower.contains("\"loginpage\"") || (lower.contains("\"require_login\"") && lower.contains("true")) {
        return Err("Instagram login required or post is private".into());
    }
    let mut raw_data: Option<Value> = None;
    let init_re = regex::Regex::new(r#"(?s)"init",\s*\[\],\s*\[(.*?)\]\s*,"#).unwrap();
    if let Some(caps) = init_re.captures(html) {
        if let Ok(wrapper) = serde_json::from_str::<Value>(&caps[1]) {
            if let Some(ctx) = get_str(&wrapper, &["contextJSON"]) {
                if let Ok(v) = serde_json::from_str::<Value>(ctx) { raw_data = Some(v); }
            } else if let Some(v) = get_val(&wrapper, &["contextJSON"]) { raw_data = Some(v.clone()); }
        }
    }
    if raw_data.is_none() {
        let extra_re = regex::Regex::new(r"(?s)window\.__additionalDataLoaded\('extra',\s*(\{.*?\})\s*\)").unwrap();
        if let Some(caps) = extra_re.captures(html) {
            if let Ok(v) = serde_json::from_str::<Value>(&caps[1]) { raw_data = Some(v); }
        }
    }
    let raw_data = match raw_data { Some(v) => v, None => return Err("No media entries found in Instagram embed".into()) };
    let media_node: Value = get_val(&raw_data, &["gql_data", "shortcode_media"]).cloned()
        .or_else(|| get_val(&raw_data, &["gql_data", "xdt_shortcode_media"]).cloned())
        .or_else(|| get_val(&raw_data, &["shortcode_media"]).cloned())
        .or_else(|| get_val(&raw_data, &["xdt_shortcode_media"]).cloned())
        .unwrap_or_else(|| raw_data.clone());
    let author = get_str(&media_node, &["owner", "username"]).or_else(|| get_str(&raw_data, &["owner", "username"])).map(|s| strip_terminal_controls(s, false));
    let caption = get_str(&media_node, &["edge_media_to_caption", "edges", "0", "node", "text"]).map(|s| strip_terminal_controls(s, false));
    // edges[0] via array index helper
    let caption = caption.or_else(|| {
        get_val(&media_node, &["edge_media_to_caption", "edges"]).and_then(|e| e.as_array()).and_then(|a| a.get(0)).and_then(|first| get_str(first, &["node", "text"])).map(|s| strip_terminal_controls(s, false))
    });
    let mut items: Vec<InstagramMediaItem> = Vec::new();
    if let Some(edges) = get_val(&media_node, &["edge_sidecar_to_children", "edges"]).and_then(|v| v.as_array()).cloned() {
        for edge in &edges {
            let node = match edge.get("node") { Some(n) => n, None => continue };
            let is_video = node.get("is_video").and_then(|v| v.as_bool()).unwrap_or(false);
            if is_video {
                if let Some(u) = allowed_media_url(get_str(node, &["video_url"])) {
                    items.push(InstagramMediaItem { url: u, kind: "video".into(), width: get_u64(node, &["dimensions", "width"]), height: get_u64(node, &["dimensions", "height"]) });
                    continue;
                }
            }
            if let Some(u) = allowed_media_url(get_str(node, &["display_url"])) {
                items.push(InstagramMediaItem { url: u, kind: "photo".into(), width: get_u64(node, &["dimensions", "width"]), height: get_u64(node, &["dimensions", "height"]) });
            }
        }
    }
    if items.is_empty() {
        if let Some(u) = allowed_media_url(get_str(&media_node, &["video_url"])) {
            items.push(InstagramMediaItem { url: u, kind: "video".into(), width: get_u64(&media_node, &["dimensions", "width"]), height: get_u64(&media_node, &["dimensions", "height"]) });
        } else {
            let single = get_str(&media_node, &["display_url"]).or_else(|| get_str(&media_node, &["media", "display_url"]));
            if let Some(u) = allowed_media_url(single) {
                items.push(InstagramMediaItem { url: u, kind: "photo".into(), width: get_u64(&media_node, &["dimensions", "width"]), height: get_u64(&media_node, &["dimensions", "height"]) });
            }
        }
    }
    if items.is_empty() { return Err("No media entries found in Instagram embed".into()); }
    let title = match &author { Some(a) => format!("{}_{}", a, post_id), None => format!("instagram_{}", post_id) };
    Ok(InstagramMediaResult { post_id: post_id.to_string(), title, caption, author, items })
}

pub async fn resolve_instagram_media(url: &str, cookie_header: Option<&str>, proxy: Option<&str>) -> Result<InstagramMediaResult> {
    let post_id = extract_instagram_post_id(url).ok_or_else(|| format!("Could not extract Instagram post ID from URL: {}", url))?;
    let embed_url = build_instagram_embed_url(&post_id);
    let mut headers: Vec<(&str, &str)> = vec![
        ("User-Agent", DEFAULT_USER_AGENT),
        ("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        ("Accept-Language", "en-GB,en;q=0.9"),
        ("Sec-Fetch-Dest", "iframe"), ("Sec-Fetch-Mode", "navigate"), ("Sec-Fetch-Site", "cross-site"),
        ("Referer", "https://www.instagram.com/"),
    ];
    let cookie_owned;
    if let Some(c) = cookie_header { if is_official_instagram_https_url(&embed_url) { cookie_owned = c.to_string(); headers.push(("Cookie", Box::leak(cookie_owned.clone().into_boxed_str()) as &str)); } }
    let (status, html, _) = fetch_text(&embed_url, &headers, proxy).await?;
    if !(200..300).contains(&status) { return Err(format!("Instagram embed request failed: HTTP {}", status)); }
    parse_instagram_embed(&html, &post_id)
}

pub async fn download_instagram_item(item: &InstagramMediaItem, out_path: &Path, cookie_header: Option<&str>, proxy: Option<&str>, on_progress: &mut (dyn FnMut(u64, Option<u64>) + Send)) -> Result<()> {
    validate_remote_http_url(&item.url, true, true)?;
    let mut headers: Vec<(&str, &str)> = vec![
        ("User-Agent", DEFAULT_USER_AGENT),
        ("Referer", "https://www.instagram.com/"),
        ("Sec-Fetch-Dest", if item.kind == "video" { "video" } else { "image" }),
    ];
    let cookie_owned;
    if let Some(c) = cookie_header { if is_official_instagram_https_url(&item.url) { cookie_owned = c.to_string(); headers.push(("Cookie", Box::leak(cookie_owned.clone().into_boxed_str()) as &str)); } }
    download_to_file(&item.url, out_path, &headers, proxy, true, on_progress).await.map_err(|e| {
        if e.starts_with("HTTP ") { format!("Failed to download media from Instagram CDN: {}", e) } else { e }
    })
}
