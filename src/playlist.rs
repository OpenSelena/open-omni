
use crate::sanitizer::{assert_contained_path, strip_terminal_controls};
use crate::util::Result;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QualityTier { Best, H1080p, H720p, Mp3 }
impl QualityTier {
    pub fn as_str(&self) -> &'static str { match self { Self::Best=>"best", Self::H1080p=>"1080p", Self::H720p=>"720p", Self::Mp3=>"mp3" } }
    pub fn parse(v: &str) -> Option<Self> { match v { "best"=>Some(Self::Best), "1080p"=>Some(Self::H1080p), "720p"=>Some(Self::H720p), "mp3"=>Some(Self::Mp3), _=>None } }
}

#[derive(Clone, Debug)]
pub struct PlaylistEntry {
    pub id: String, pub title: String, pub url: String, pub duration: Option<f64>,
    pub index: u32, pub kind: Option<String>, pub ext: Option<String>, pub engine: Option<String>, pub completed: bool,
}

#[derive(Clone, Debug)]
pub struct PlaylistMetadata {
    pub id: String, pub title: String, pub uploader: Option<String>, pub webpage_url: Option<String>,
    pub entries: Vec<Value>, pub valid_entries: Vec<PlaylistEntry>,
}

pub fn sanitize_filename(name: &str) -> String { sanitize_filename_max(name, 100) }
pub fn sanitize_filename_max(name: &str, max_len: usize) -> String {
    let cleaned = strip_terminal_controls(name, false);
    let mut out = String::new();
    for c in cleaned.chars() { if !"/\\:*?\"<>|".contains(c) { out.push(c); } }
    let collapsed: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_end_matches(['.', ' ']).trim().to_string();
    if trimmed.chars().count() > max_len {
        let cut: String = trimmed.chars().take(max_len).collect();
        cut.trim_end_matches(['.', ' ']).trim().to_string()
    } else { trimmed }
}

pub fn sanitize_extension(ext: &str, fallback: &str) -> String {
    let clean = strip_terminal_controls(ext, false).trim_start_matches('.').to_lowercase().trim().to_string();
    if !clean.is_empty() && clean.len() <= 10 && clean.chars().all(|c| c.is_ascii_alphanumeric()) { clean } else { fallback.to_string() }
}

pub fn format_track_filename(index: u32, total: u32, title: &str, ext: &str) -> String {
    let pad = std::cmp::max(2, total.to_string().len());
    let clean_ext = if ext == "%(ext)s" { "%(ext)s".to_string() } else { sanitize_extension(ext, "mp4") };
    format!("{:0width$} - {}.{}", index, sanitize_filename(title), clean_ext, width = pad)
}

pub fn resolve_playlist_dir(base: &Path, title: &str) -> Result<PathBuf> {
    let clean = sanitize_filename(title);
    let name = if clean.is_empty() { "Playlist" } else { &clean };
    let joined = base.join(name);
    assert_contained_path(base, &joined, false)?;
    Ok(joined)
}

pub fn get_quality_tier_ext(tier: QualityTier, audio_format: Option<&str>, video_format: Option<&str>) -> String {
    if tier == QualityTier::Mp3 {
        match audio_format { Some("best") => "m4a".into(), Some(f) => f.to_string(), None => "mp3".into() }
    } else { video_format.unwrap_or("mp4").to_string() }
}

pub fn build_quality_tier_args(tier: QualityTier, audio_format: Option<&str>, video_format: Option<&str>) -> Vec<String> {
    let vfmt = video_format.unwrap_or("mp4");
    match tier {
        QualityTier::Best => vec!["-f".into(), "bv*+ba/b".into(), "--merge-output-format".into(), vfmt.into()],
        QualityTier::H1080p => vec!["-f".into(), "bv*[height<=1080]+ba/b[height<=1080]/best[height<=1080]".into(), "--merge-output-format".into(), vfmt.into()],
        QualityTier::H720p => vec!["-f".into(), "bv*[height<=720]+ba/b[height<=720]/best[height<=720]".into(), "--merge-output-format".into(), vfmt.into()],
        QualityTier::Mp3 => { let f = audio_format.unwrap_or("mp3"); vec!["-f".into(), "ba/b".into(), "-x".into(), "--audio-format".into(), f.into()] }
    }
}

pub fn parse_playlist_output(raw: &str) -> Result<PlaylistMetadata> {
    let data: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let raw_entries: Vec<Value> = match data.get("entries") { Some(Value::Array(a)) => a.clone(), _ => vec![] };
    let extractor = data.get("extractor").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
    let data_webpage = data.get("webpage_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mut valid = Vec::new();
    let mut current = 1u32;
    for entry in &raw_entries {
        let obj = match entry.as_object() { Some(o) => o, None => continue };
        let raw_title = obj.get("title").and_then(|v| v.as_str()).map(|s| strip_terminal_controls(s, false).trim().to_string()).unwrap_or_default();
        let id_raw = obj.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let id = if !id_raw.is_empty() { strip_terminal_controls(id_raw, false) } else { current.to_string() };
        let title = if !raw_title.is_empty() { raw_title } else if id != current.to_string() { format!("Item {}", id) } else { format!("Item {}", current) };
        if title.eq_ignore_ascii_case("[deleted video]") || title.eq_ignore_ascii_case("[private video]") { continue; }
        let url_from = |key: &str| obj.get(key).and_then(|v| v.as_str()).filter(|s| s.starts_with("http")).map(|s| s.to_string());
        let url = url_from("url").or_else(|| url_from("webpage_url"))
            .unwrap_or_else(|| if extractor.contains("youtube") { format!("https://www.youtube.com/watch?v={}", id) }
                else if !data_webpage.is_empty() { data_webpage.clone() }
                else if let Some(u) = obj.get("url").and_then(|v| v.as_str()) { if u.is_empty() { id.clone() } else { u.to_string() } }
                else { id.clone() });
        let duration = obj.get("duration").and_then(|v| v.as_f64());
        valid.push(PlaylistEntry { id, title, url, duration, index: current, kind: None, ext: None, engine: None, completed: false });
        current += 1;
    }
    Ok(PlaylistMetadata {
        id: data.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        title: data.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| strip_terminal_controls(s, false)).unwrap_or_else(|| "Playlist".into()),
        uploader: data.get("uploader").and_then(|v| v.as_str()).map(|s| strip_terminal_controls(s, false)),
        webpage_url: data.get("webpage_url").and_then(|v| v.as_str()).map(|s| s.to_string()),
        entries: raw_entries, valid_entries: valid,
    })
}
