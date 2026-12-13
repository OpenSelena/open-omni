
use crate::util::{config_dir, ensure_dir_private, now_iso, set_mode};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerEntry {
    pub media_id: String, pub platform: String, pub url: String, pub title: String, pub output_path: String,
    #[serde(skip_serializing_if = "Option::is_none")] pub file_size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")] pub format: Option<String>,
    pub completed_at: String,
}
pub const LEDGER_LIMIT: usize = 1000;
pub fn get_ledger_path() -> PathBuf {
    if let Ok(p) = std::env::var("OPEN_OMNI_LEDGER_FILE") { if !p.is_empty() { return PathBuf::from(p); } }
    config_dir().join("ledger.json")
}
pub fn load_ledger_from(path: &Path) -> Vec<LedgerEntry> {
    if let Ok(c) = std::fs::read_to_string(path) {
        if let Ok(serde_json::Value::Array(a)) = serde_json::from_str::<serde_json::Value>(&c) {
            let mut out = Vec::new();
            for item in a { if let Ok(e) = serde_json::from_value::<LedgerEntry>(item.clone()) { if !e.media_id.is_empty() && !e.output_path.is_empty() { out.push(e); } } }
            return out;
        }
    }
    vec![]
}
pub fn load_ledger() -> Vec<LedgerEntry> { load_ledger_from(&get_ledger_path()) }
fn save_ledger_to(entries: &[LedgerEntry], path: &Path) {
    if let Some(dir) = path.parent() { ensure_dir_private(dir); }
    let slice = &entries[..std::cmp::min(entries.len(), LEDGER_LIMIT)];
    if let Ok(text) = serde_json::to_string_pretty(slice) { let _ = std::fs::write(path, text + "\n"); set_mode(path, 0o600); }
}
pub fn record_download_at(mut entry: LedgerEntry, path: &Path) -> LedgerEntry {
    if entry.completed_at.is_empty() { entry.completed_at = now_iso(); }
    let current = load_ledger_from(path);
    let mut filtered: Vec<LedgerEntry> = current.into_iter().filter(|item| {
        if !entry.media_id.is_empty() && item.media_id == entry.media_id { return false; }
        if !entry.url.is_empty() && item.url == entry.url { return false; }
        true
    }).collect();
    let mut updated = vec![entry.clone()];
    updated.append(&mut filtered);
    updated.truncate(LEDGER_LIMIT);
    save_ledger_to(&updated, path);
    entry
}
pub fn record_download(entry: LedgerEntry) -> LedgerEntry { record_download_at(entry, &get_ledger_path()) }
pub fn find_in_ledger(entries: &[LedgerEntry], url: Option<&str>, media_id: Option<&str>) -> Option<LedgerEntry> {
    if url.is_none() && media_id.is_none() { return None; }
    entries.iter().find(|e| (media_id.map(|m| e.media_id == m).unwrap_or(false)) || (url.map(|u| e.url == u).unwrap_or(false))).cloned()
}
pub fn is_completed_on_disk(entry: &LedgerEntry) -> bool { Path::new(&entry.output_path).exists() }
pub fn get_completed_download(url: Option<&str>, media_id: Option<&str>) -> Option<LedgerEntry> {
    let e = find_in_ledger(&load_ledger(), url, media_id)?;
    if is_completed_on_disk(&e) { Some(e) } else { None }
}
static LEDGER_WRITE_LOCK: Mutex<()> = Mutex::new(());
pub fn record_download_with_stat(mut entry: LedgerEntry) -> LedgerEntry {
    if entry.file_size_bytes.is_none() { if let Ok(md) = std::fs::metadata(&entry.output_path) { entry.file_size_bytes = Some(md.len()); } }
    let _guard = LEDGER_WRITE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    record_download(entry)
}
