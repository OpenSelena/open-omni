
use crate::sanitizer::{assert_contained_path, sanitize_error_message, strip_terminal_controls};
use crate::util::{command_works_async, ensure_dir_private, get_version_output, home_dir, resolve_absolute, set_mode, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;

pub const CODEBERG_RELEASE_API: &str = "https://codeberg.org/api/v1/repos/mikf/gallery-dl/releases/latest";
pub const CODEBERG_MASTER_ARCHIVE: &str = "https://codeberg.org/mikf/gallery-dl/archive/master.tar.gz";
const PHOTO_EXTS: &[&str] = &["jpg","jpeg","png","webp","gif","avif","bmp","tiff"];
const VIDEO_EXTS: &[&str] = &["mp4","webm","mov","mkv","m4v","ts"];

pub fn is_photo_extension(ext: &str) -> bool { PHOTO_EXTS.contains(&ext.trim_start_matches('.').to_lowercase().as_str()) }
pub fn is_video_extension(ext: &str) -> bool { VIDEO_EXTS.contains(&ext.trim_start_matches('.').to_lowercase().as_str()) }
pub fn gallery_dl_asset_name() -> String { if cfg!(windows) { "gallery-dl.exe".into() } else { "gallery-dl.bin".into() } }
pub fn resolve_gallery_dl_path() -> PathBuf {
    let dir = std::env::var("OPEN_OMNI_BIN_DIR").map(PathBuf::from).unwrap_or_else(|_| home_dir().join(".open-omni").join("bin"));
    dir.join(if cfg!(windows) { "gallery-dl.exe" } else { "gallery-dl" })
}
pub fn open_omni_bin_dir() -> PathBuf { home_dir().join(".open-omni").join("bin") }

#[derive(Clone, Debug)]
pub struct GalleryDlItem { pub url: String, pub filename: String, pub ext: String, pub kind: String, pub title: Option<String>, pub uploader: Option<String>, pub width: Option<u64>, pub height: Option<u64>, pub index: u32 }

fn normalize_extension(ext: Option<&str>, filename: &str, url: &str) -> String {
    if let Some(e) = ext { let c = crate::playlist::sanitize_extension(e, ""); if !c.is_empty() { return c; } }
    let candidate = if !filename.is_empty() { filename } else { url };
    let re = regex::Regex::new(r"\.([a-zA-Z0-9]+)(?:[?#:]|$)").unwrap();
    if let Some(c) = re.captures(candidate) { return crate::playlist::sanitize_extension(&c[1], "jpg"); }
    "jpg".into()
}

pub fn parse_gallery_dl_output(raw: &str) -> Result<Vec<GalleryDlItem>> {
    let parsed: Value = serde_json::from_str(raw.trim()).map_err(|e| format!("failed to parse gallery-dl json: {}", e))?;
    let mut items: Vec<GalleryDlItem> = Vec::new();
    let mut abort_error: Option<String> = None;
    if let Some(arr) = parsed.as_array() {
        let mut index: u32 = 1;
        for entry in arr {
            if let Some(tuple) = entry.as_array() {
                if tuple.len() >= 2 {
                    let item_type = tuple[0].as_i64();
                    if item_type == Some(-1) && tuple[1].is_object() {
                        let err_obj = &tuple[1];
                        abort_error = Some(err_obj.get("message").and_then(|v| v.as_str()).map(|s| s.to_string()).unwrap_or_else(|| err_obj.get("error").and_then(|v| v.as_str()).unwrap_or("extraction aborted").to_string()));
                        continue;
                    }
                    if item_type == Some(1) || item_type == Some(6) { continue; }
                    if let Some(media_url) = tuple[1].as_str() {
                        if media_url.starts_with("http") {
                            let meta = tuple.get(2).cloned().unwrap_or(Value::Null);
                            let raw_ext = meta.get("extension").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let raw_filename = meta.get("filename").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let ext = normalize_extension(Some(&raw_ext), &raw_filename, media_url);
                            let kind = if is_video_extension(&ext) { "video" } else { "photo" }.to_string();
                            let raw_title = ["title","content","description"].iter().find_map(|k| meta.get(*k).and_then(|v| v.as_str())).map(|s| strip_terminal_controls(s, false));
                            let raw_uploader = meta.get("uploader").and_then(|v| v.as_str()).map(|s| s.to_string())
                                .or_else(|| meta.get("author").and_then(|a| a.get("nick")).map(|v| v.to_string().trim_matches('"').to_string()));
                            items.push(GalleryDlItem {
                                filename: { let f = strip_terminal_controls(&raw_filename, false); if f.is_empty() { format!("item_{}.{}", index, ext) } else { f } },
                                url: media_url.to_string(), ext, kind, title: raw_title,
                                uploader: raw_uploader.map(|s| strip_terminal_controls(&s, false)),
                                width: meta.get("width").and_then(|v| v.as_u64()), height: meta.get("height").and_then(|v| v.as_u64()), index,
                            });
                            index += 1;
                        }
                    }
                    continue;
                }
            }
            if let Some(obj) = entry.as_object() {
                if let Some(media_url) = obj.get("url").and_then(|v| v.as_str()) {
                    if media_url.starts_with("http") {
                        let raw_ext = obj.get("extension").and_then(|v| v.as_str()).unwrap_or("");
                        let raw_filename = obj.get("filename").and_then(|v| v.as_str()).unwrap_or("");
                        let ext = normalize_extension(Some(raw_ext), raw_filename, media_url);
                        let kind = if is_video_extension(&ext) { "video" } else { "photo" }.to_string();
                        items.push(GalleryDlItem {
                            filename: { let f = strip_terminal_controls(raw_filename, false); if f.is_empty() { format!("item_{}.{}", index, ext) } else { f } },
                            url: media_url.to_string(), ext, kind,
                            title: obj.get("title").and_then(|v| v.as_str()).map(|s| strip_terminal_controls(s, false)),
                            uploader: obj.get("uploader").and_then(|v| v.as_str()).map(|s| strip_terminal_controls(s, false)),
                            width: obj.get("width").and_then(|v| v.as_u64()), height: obj.get("height").and_then(|v| v.as_u64()), index,
                        });
                        index += 1;
                    }
                }
            }
        }
    }
    if items.is_empty() {
        if let Some(ae) = abort_error { return Err(format!("gallery-dl extraction aborted: {}", ae)); }
        return Err("no media entries found in gallery-dl output".into());
    }
    Ok(items)
}

pub fn is_gallery_dl_up_to_date_message(o: &str) -> bool { regex::Regex::new(r"(?i)up-to-date|already up to date|latest version is already installed").unwrap().is_match(o) }
pub fn is_gallery_dl_package_managed(o: &str) -> bool { regex::Regex::new(r"(?i)pip|homebrew|apt|pacman|dnf|package manager").unwrap().is_match(o) }
pub fn get_gallery_dl_version_sync(path: &str) -> Option<String> { get_version_output(path) }

fn is_allowed_codeberg_url(raw: &str) -> bool {
    match url::Url::parse(raw) { Ok(u) => u.scheme() == "https" && (u.host_str() == Some("codeberg.org") || u.host_str().map(|h| h.ends_with(".codeberg.org")).unwrap_or(false)), Err(_) => false }
}

pub async fn get_gallery_dl_download_urls(asset: &str) -> Vec<String> {
    let mut urls = Vec::new();
    if let Ok((status, data, _)) = crate::proxy_fetch::fetch_json(CODEBERG_RELEASE_API, &[("User-Agent", "open-omni")], None).await {
        if (200..300).contains(&status) {
            if let Some(assets) = data.get("assets").and_then(|v| v.as_array()) {
                for a in assets {
                    if a.get("name").and_then(|v| v.as_str()) == Some(asset) {
                        if let Some(u) = a.get("browser_download_url").and_then(|v| v.as_str()).or_else(|| a.get("download_url").and_then(|v| v.as_str())) {
                            if is_allowed_codeberg_url(u) { urls.push(u.to_string()); }
                        }
                    }
                }
            }
            if urls.is_empty() {
                if let Some(tag) = data.get("tag_name").and_then(|v| v.as_str()) {
                    if tag.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) && !tag.contains("..") {
                        urls.push(format!("https://codeberg.org/mikf/gallery-dl/releases/download/{}/{}", tag, asset));
                    }
                }
            }
        }
    }
    urls
}

pub async fn download_latest_gallery_dl(target_dir: &Path, on_status: &mut (dyn FnMut(&str) + Send)) -> Result<String> {
    if cfg!(target_os = "macos") { return Err("Standalone gallery-dl binary is not distributed for macOS. Please install it via Homebrew: 'brew install gallery-dl'".into()); }
    ensure_dir_private(target_dir);
    let bin = if cfg!(windows) { "gallery-dl.exe" } else { "gallery-dl" };
    let local = target_dir.join(bin);
    let asset = gallery_dl_asset_name();
    let candidates = get_gallery_dl_download_urls(&asset).await;
    let client = crate::proxy_fetch::build_client(None)?;
    let mut last_error = String::new();
    let mut downloaded: Option<PathBuf> = None;
    for candidate in &candidates {
        if !is_allowed_codeberg_url(candidate) { continue; }
        on_status("fetching gallery-dl from Codeberg\u{2026}");
        match client.get(candidate).send().await {
            Ok(mut resp) => {
                if !is_allowed_codeberg_url(resp.url().as_str()) { last_error = format!("Untrusted redirect host: {}", resp.url()); continue; }
                if !resp.status().is_success() { last_error = format!("HTTP {}", resp.status().as_u16()); continue; }
                let stage = target_dir.join(format!(".gallerydl-stage-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0)));
                let _ = std::fs::create_dir_all(&stage); set_mode(&stage, 0o700);
                let tmp = stage.join(bin);
                let dl: Result<()> = async {
                    let mut file = tokio::fs::File::create(&tmp).await.map_err(|e| e.to_string())?;
                    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? { file.write_all(&chunk).await.map_err(|e| e.to_string())?; }
                    file.flush().await.map_err(|e| e.to_string())?; Ok(())
                }.await;
                match dl {
                    Ok(()) => { set_mode(&tmp, 0o755); std::fs::rename(&tmp, &local).map_err(|e| e.to_string())?; let _ = std::fs::remove_dir_all(&stage); downloaded = Some(local.clone()); break; }
                    Err(e) => { last_error = e; let _ = std::fs::remove_dir_all(&stage); }
                }
            }
            Err(e) => { last_error = sanitize_error_message(&e.to_string()); }
        }
    }
    match downloaded { Some(_) => Ok(local.to_string_lossy().into_owned()), None => Err(format!("Could not download gallery-dl from Codeberg ({}). Check your connection and try again.", if last_error.is_empty() { "unknown error".to_string() } else { last_error })) }
}

#[derive(Clone, Debug)]
pub struct GalleryDlUpdateResult { pub previous_version: Option<String>, pub current_version: String, pub updated: bool }

pub async fn detect_mac_package_manager() -> Option<String> {
    if command_works_async("brew", &["--version"]).await { return Some("brew".into()); }
    if command_works_async("python3", &["-m", "pip", "--version"]).await { return Some("pip".into()); }
    None
}
pub fn prompt_confirmation(question: &str) -> bool {
    use std::io::{BufRead, IsTerminal};
    if !std::io::stdin().is_terminal() { return false; }
    print!("{} ", question);
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() { return false; }
    matches!(line.trim().to_lowercase().as_str(), "" | "y" | "yes")
}
async fn run_manager_install(manager: &str, upgrade: bool, on_status: &mut (dyn FnMut(&str) + Send)) -> Result<()> {
    let (cmd, args): (&str, Vec<String>) = if manager == "brew" {
        ("brew", vec![if upgrade { "upgrade" } else { "install" }.into(), "gallery-dl".into()])
    } else {
        ("python3", vec!["-m".into(), "pip".into(), "install".into()] .into_iter().chain(if upgrade { vec!["--upgrade".into()] } else { vec![] }).chain(vec!["--user".into(), "gallery-dl".into()]).collect())
    };
    on_status(&format!("{} gallery-dl via {}\u{2026}", if upgrade { "Upgrading" } else { "Installing" }, if manager == "brew" { "Homebrew" } else { "pip" }));
    let out = tokio::process::Command::new(cmd).args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).output().await.map_err(|e| format!("Failed to run {}: {}", cmd, e))?;
    if out.status.success() { Ok(()) } else { Err(format!("{} exited with code {}: {}", cmd, out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).trim())) }
}

pub async fn install_gallery_dl_macos(mut on_status: &mut (dyn FnMut(&str) + Send)) -> Result<String> {
    let manager = match detect_mac_package_manager().await { Some(m) => m, None => return Err("gallery-dl is required for photo downloads on macOS. Please install it via Homebrew: 'brew install gallery-dl' or pip: 'python3 -m pip install --user gallery-dl'".into()) };
    let label = if manager == "brew" { "Homebrew" } else { "pip" };
    let manager_cmd = if manager == "brew" { "brew install gallery-dl" } else { "python3 -m pip install --user gallery-dl" };
    if !prompt_confirmation(&format!("gallery-dl is required for photo downloads. Install via {}? [Y/n]", label)) {
        return Err(format!("gallery-dl installation cancelled. You can install it manually with: '{}'", manager_cmd));
    }
    run_manager_install(&manager, false, &mut on_status).await?;
    if command_works_async("gallery-dl", &["--version"]).await { return Ok("gallery-dl".into()); }
    for cand in ["/opt/homebrew/bin/gallery-dl", "/usr/local/bin/gallery-dl"] { if command_works_async(cand, &["--version"]).await { return Ok(cand.into()); } }
    Ok("gallery-dl".into())
}

pub async fn ensure_gallery_dl(on_status: &mut (dyn FnMut(&str) + Send)) -> Result<String> {
    if command_works_async("gallery-dl", &["--version"]).await { return Ok("gallery-dl".into()); }
    let local = resolve_gallery_dl_path();
    if command_works_async(&local.to_string_lossy(), &["--version"]).await { return Ok(local.to_string_lossy().into_owned()); }
    if cfg!(target_os = "macos") { return install_gallery_dl_macos(&mut *on_status).await; }
    on_status("Setting up gallery-dl for image downloads...");
    let dir = local.parent().map(|p| p.to_path_buf()).unwrap_or_else(open_omni_bin_dir);
    download_latest_gallery_dl(&dir, &mut *on_status).await
}

pub async fn update_gallery_dl(force: bool, mut on_status: &mut (dyn FnMut(&str) + Send)) -> Result<GalleryDlUpdateResult> {
    if cfg!(target_os = "macos") {
        let is_installed = command_works_async("gallery-dl", &["--version"]).await;
        let binary = if is_installed { "gallery-dl".to_string() } else { resolve_gallery_dl_path().to_string_lossy().into_owned() };
        let previous = get_gallery_dl_version_sync(&binary);
        on_status(&format!("checking for gallery-dl updates on macOS (current: {})\u{2026}", previous.as_deref().unwrap_or("unknown")));
        let manager = match detect_mac_package_manager().await { Some(m) => m, None => return Err("Cannot manage gallery-dl on macOS automatically: neither Homebrew nor pip was found. Install manually with 'brew install gallery-dl' or 'python3 -m pip install --user gallery-dl'".into()) };
        run_manager_install(&manager, is_installed, &mut on_status).await?;
        let current = get_gallery_dl_version_sync("gallery-dl").or_else(|| get_gallery_dl_version_sync(&binary)).or_else(|| previous.clone()).unwrap_or_else(|| "unknown".into());
        let updated = match &previous { Some(p) => current != *p, None => current != "unknown" };
        return Ok(GalleryDlUpdateResult { previous_version: previous, current_version: current, updated });
    }
    if force {
        on_status("downloading fresh standalone gallery-dl from Codeberg\u{2026}");
        let p = download_latest_gallery_dl(&open_omni_bin_dir(), &mut *on_status).await?;
        let cur = get_gallery_dl_version_sync(&p).unwrap_or_else(|| "unknown".into());
        return Ok(GalleryDlUpdateResult { previous_version: None, current_version: cur, updated: true });
    }
    let binary = ensure_gallery_dl(&mut *on_status).await?;
    let previous = get_gallery_dl_version_sync(&binary);
    on_status(&format!("checking for gallery-dl updates (current: {})\u{2026}", previous.as_deref().unwrap_or("unknown")));
    let (code, stdout, stderr) = crate::util::run_capture(&binary, &["--update".to_string()], &[]).await;
    let combined = format!("{}{}", stdout, stderr);
    if code != Some(0) || is_gallery_dl_package_managed(&combined) {
        on_status(&format!("system binary cannot self-update; downloading standalone release into {}\u{2026}", open_omni_bin_dir().display()));
        let p = download_latest_gallery_dl(&open_omni_bin_dir(), &mut *on_status).await?;
        let cur = get_gallery_dl_version_sync(&p).unwrap_or_else(|| "unknown".into());
        return Ok(GalleryDlUpdateResult { previous_version: previous, current_version: cur, updated: true });
    }
    let current = get_gallery_dl_version_sync(&binary).or_else(|| previous.clone()).unwrap_or_else(|| "unknown".into());
    let updated = match &previous { Some(p) => current != *p, None => !is_gallery_dl_up_to_date_message(&combined) };
    Ok(GalleryDlUpdateResult { previous_version: previous, current_version: current, updated })
}

pub fn build_gallery_dl_probe_args(url: &str, cookie_file: Option<&str>, limit_rate: Option<&str>) -> Vec<String> {
    let mut a = vec!["-J".to_string(), "--no-part".to_string()];
    if let Some(c) = cookie_file { a.push("--cookies".into()); a.push(c.into()); }
    if let Some(l) = limit_rate { a.push("--limit-rate".into()); a.push(l.into()); }
    a.push(url.to_string());
    a
}

pub async fn probe_gallery_dl(gallerydl: &str, url: &str, cookie_file: Option<&str>, proxy: Option<&str>, limit_rate: Option<&str>) -> Result<Vec<GalleryDlItem>> {
    let args = build_gallery_dl_probe_args(url, cookie_file, limit_rate);
    let mut cmd = tokio::process::Command::new(gallerydl);
    cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in crate::ytdlp::build_proxy_env_pairs(proxy) { cmd.env(k, v); }
    cmd.kill_on_drop(true);
    let output = cmd.output().await.map_err(|e| sanitize_error_message(&format!("failed to spawn gallery-dl: {}", e)))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else if !stdout.is_empty() { stdout } else { format!("gallery-dl exited with code {}", output.status.code().unwrap_or(-1)) };
        return Err(sanitize_error_message(&msg));
    }
    parse_gallery_dl_output(&String::from_utf8_lossy(&output.stdout))
}

#[derive(Clone, Debug)]
pub struct PhotoDownloadProgress { pub downloaded_bytes: f64, pub total_bytes: Option<f64>, pub speed: Option<f64>, pub eta: Option<f64>, pub part: u32, pub total_parts: u32 }

pub fn build_gallery_dl_download_args(url: &str, dest_dir: &Path, filename: Option<&str>, cookie_file: Option<&str>, limit_rate: Option<&str>) -> Vec<String> {
    let mut a = vec!["-D".into(), dest_dir.to_string_lossy().into_owned(), "--no-part".into()];
    if let Some(c) = cookie_file { a.push("--cookies".into()); a.push(c.into()); }
    if let Some(l) = limit_rate { a.push("--limit-rate".into()); a.push(l.into()); }
    if let Some(f) = filename { a.push("-f".into()); a.push(f.replace('{', "{{").replace('}', "}}")); }
    a.push(url.to_string());
    a
}

pub async fn download_photo_item(gallerydl: &str, url: &str, dest_dir: &Path, filename: Option<&str>, cookie_file: Option<&str>, proxy: Option<&str>, limit_rate: Option<&str>, on_progress: Option<&mut (dyn FnMut(PhotoDownloadProgress) + Send)>) -> Result<String> {
    let _ = on_progress;
    let contained = match filename { Some(f) => Some(assert_contained_path(dest_dir, &dest_dir.join(f), false)?), None => None };
    let _ = tokio::fs::create_dir_all(dest_dir).await;
    let args = build_gallery_dl_download_args(url, dest_dir, filename, cookie_file, limit_rate);
    let mut cmd = tokio::process::Command::new(gallerydl);
    cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in crate::ytdlp::build_proxy_env_pairs(proxy) { cmd.env(k, v); }
    cmd.kill_on_drop(true);
    let output = cmd.output().await.map_err(|e| sanitize_error_message(&format!("failed to spawn gallery-dl for download: {}", e)))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { format!("gallery-dl download exited with code {}", output.status.code().unwrap_or(-1)) };
        return Err(sanitize_error_message(&msg));
    }
    Ok(match contained { Some(p) => resolve_absolute(&p).to_string_lossy().into_owned(), None => resolve_absolute(dest_dir).to_string_lossy().into_owned() })
}
