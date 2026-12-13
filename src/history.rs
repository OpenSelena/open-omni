
use crate::util::{config_dir, ensure_dir_private, home_dir, set_mode};
use std::path::{Path, PathBuf};
pub const LIMIT: usize = 50;
pub fn get_history_path() -> PathBuf {
    if let Ok(p) = std::env::var("OPEN_OMNI_HISTORY_FILE") { if !p.is_empty() { return PathBuf::from(p); } }
    config_dir().join("history.json")
}
pub fn legacy_history_path() -> PathBuf { home_dir().join(".config").join("yoinks").join("history.json") }
pub fn load_history_from(path: &Path) -> Vec<String> {
    match std::fs::read_to_string(path) { Ok(c) => match serde_json::from_str::<serde_json::Value>(&c) { Ok(serde_json::Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect(), _ => vec![] }, Err(_) => vec![] }
}
pub fn load_history() -> Vec<String> {
    let primary = get_history_path();
    if std::env::var("OPEN_OMNI_HISTORY_FILE").is_ok() { return load_history_from(&primary); }
    if !primary.exists() { return load_history_from(&legacy_history_path()); }
    load_history_from(&primary)
}
pub fn add_to_history_at(url: &str, path: &Path) -> Vec<String> {
    let mut next = vec![url.to_string()];
    for e in load_history_from(path) { if e != url { next.push(e); } }
    next.truncate(LIMIT);
    if let Some(dir) = path.parent() { ensure_dir_private(dir); }
    if let Ok(text) = serde_json::to_string_pretty(&next) { let _ = std::fs::write(path, text + "\n"); set_mode(path, 0o600); }
    next
}
pub fn add_to_history(url: &str) -> Vec<String> { add_to_history_at(url, &get_history_path()) }
