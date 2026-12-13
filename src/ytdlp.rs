
use crate::args::{AudioFormat, VideoFormat};
use crate::format::format_bytes;
use crate::playlist::{parse_playlist_output, PlaylistMetadata};
use crate::sanitizer::{assert_contained_path, sanitize_error_message, strip_terminal_controls};
use crate::util::{command_works_async, ensure_dir_private, home_dir, make_temp_dir, run_capture, set_mode, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub const RELEASE_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
pub fn open_omni_bin_dir() -> PathBuf { home_dir().join(".open-omni").join("bin") }
pub fn legacy_yoinks_bin_dir() -> PathBuf { home_dir().join(".yoinks").join("bin") }

pub fn yt_dlp_asset_name() -> String {
    if cfg!(windows) { "yt-dlp.exe".into() }
    else if cfg!(target_os = "macos") { "yt-dlp_macos".into() }
    else if cfg!(target_arch = "aarch64") { "yt-dlp_linux_aarch64".into() }
    else { "yt-dlp_linux".into() }
}
fn binary_name() -> String { if cfg!(windows) { "yt-dlp.exe".into() } else { "yt-dlp".into() } }

pub async fn ensure_yt_dlp(on_status: &mut (dyn FnMut(&str) + Send)) -> Result<String> {
    if command_works_async("yt-dlp", &["--version"]).await { return Ok("yt-dlp".into()); }
    let local = open_omni_bin_dir().join(binary_name());
    if command_works_async(&local.to_string_lossy(), &["--version"]).await { return Ok(local.to_string_lossy().into_owned()); }
    let legacy = legacy_yoinks_bin_dir().join(binary_name());
    if command_works_async(&legacy.to_string_lossy(), &["--version"]).await { return Ok(legacy.to_string_lossy().into_owned()); }
    on_status("first run: fetching yt-dlp\u{2026}");
    download_latest_yt_dlp(&open_omni_bin_dir()).await
}

pub fn is_yt_dlp_up_to_date_message(output: &str) -> bool { regex::Regex::new(r"(?i)up[- ]to[- ]date|latest version").unwrap().is_match(output) }
pub fn is_yt_dlp_package_managed(output: &str) -> bool { regex::Regex::new(r"(?i)pip|homebrew|apt|pacman|package manager|wheel from pypi").unwrap().is_match(output) }
pub fn is_extractor_error(message: &str) -> bool { regex::Regex::new(r"(?i)extractor|signature|unsupported url|sign in to confirm|bot|cloudflare|403|unable to extract").unwrap().is_match(message) }

pub async fn get_yt_dlp_version(exe: &str) -> Option<String> {
    let out = tokio::process::Command::new(exe).arg("--version").stdin(std::process::Stdio::null()).output().await.ok()?;
    if out.status.success() { let s = String::from_utf8_lossy(&out.stdout).trim().to_string(); if !s.is_empty() { return Some(s); } }
    None
}

const ALLOWED_HOSTS: &[&str] = &["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];
fn is_allowed_release_url(raw: &str) -> bool {
    match url::Url::parse(raw) { Ok(u) => u.scheme() == "https" && ALLOWED_HOSTS.contains(&u.host_str().unwrap_or("")), Err(_) => false }
}

async fn fetch_expected_sha256(asset: &str) -> Option<String> {
    let (status, body, _) = crate::proxy_fetch::fetch_text(&format!("{}/SHA2-256SUMS", RELEASE_BASE), &[], None).await.ok()?;
    if !(200..300).contains(&status) { return None; }
    for line in body.lines() {
        let parts: Vec<&str> = line.trim().split_whitespace().collect();
        if parts.len() >= 2 {
            let name = parts[1].trim_start_matches('*');
            if name == asset && parts[0].len() == 64 { return Some(parts[0].to_lowercase()); }
        }
    }
    None
}

pub async fn download_latest_yt_dlp(target_dir: &Path) -> Result<String> {
    ensure_dir_private(target_dir);
    let bin = binary_name();
    let asset = yt_dlp_asset_name();
    let local = target_dir.join(&bin);
    let url = format!("{}/{}", RELEASE_BASE, asset);
    let expected = fetch_expected_sha256(&asset).await;
    let client = crate::proxy_fetch::build_client(None)?;
    let mut resp = client.get(&url).send().await.map_err(|e| sanitize_error_message(&e.to_string()))?;
    if !is_allowed_release_url(resp.url().as_str()) { return Err(format!("Refusing yt-dlp download from untrusted host: {}", resp.url())); }
    if !resp.status().is_success() { return Err(format!("Could not download yt-dlp ({}). Check your connection and try again.", resp.status().as_u16())); }
    let stage_dir = make_temp_dir(".ytdlp-stage");
    let _ = std::fs::create_dir_all(&stage_dir);
    set_mode(&stage_dir, 0o700);
    if let Ok(entries) = std::fs::read_dir(target_dir) { for _e in entries {} }
    // stage inside target dir for same-filesystem rename
    let stage_inside = target_dir.join(format!(".ytdlp-stage-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0)));
    let _ = std::fs::create_dir_all(&stage_inside);
    set_mode(&stage_inside, 0o700);
    let tmp = stage_inside.join(&bin);
    let mut hasher = Sha256::new();
    let result: Result<()> = async {
        let mut file = tokio::fs::File::create(&tmp).await.map_err(|e| e.to_string())?;
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
            hasher.update(&chunk);
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        }
        file.flush().await.map_err(|e| e.to_string())?;
        Ok(())
    }.await;
    if let Err(e) = result { let _ = std::fs::remove_dir_all(&stage_inside); let _ = std::fs::remove_dir_all(&stage_dir); return Err(e); }
    if let Some(exp) = &expected {
        let actual = format!("{:x}", hasher.finalize());
        if actual != *exp { let _ = std::fs::remove_dir_all(&stage_inside); return Err(format!("yt-dlp checksum mismatch (expected {}, got {})", exp, actual)); }
    }
    set_mode(&tmp, 0o755);
    std::fs::rename(&tmp, &local).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&stage_inside);
    let _ = std::fs::remove_dir_all(&stage_dir);
    Ok(local.to_string_lossy().into_owned())
}

#[derive(Clone, Debug)]
pub struct UpdateResult { pub previous_version: Option<String>, pub current_version: String, pub updated: bool }

pub async fn update_yt_dlp(force: bool, mut on_status: &mut (dyn FnMut(&str) + Send)) -> Result<UpdateResult> {
    if force {
        on_status("downloading fresh standalone yt-dlp from GitHub releases\u{2026}");
        let p = download_latest_yt_dlp(&open_omni_bin_dir()).await?;
        let cur = get_yt_dlp_version(&p).await.unwrap_or_else(|| "unknown".into());
        return Ok(UpdateResult { previous_version: None, current_version: cur, updated: true });
    }
    let binary = ensure_yt_dlp(&mut on_status).await?;
    let previous = get_yt_dlp_version(&binary).await;
    on_status(&format!("checking for updates (current: {})\u{2026}", previous.as_deref().unwrap_or("unknown")));
    let (code, stdout, stderr) = run_capture(&binary, &["-U".to_string()], &[]).await;
    let combined = format!("{}{}", stdout, stderr);
    if code != Some(0) || is_yt_dlp_package_managed(&combined) {
        on_status(&format!("system binary cannot self-update; downloading standalone release into {}\u{2026}", open_omni_bin_dir().display()));
        let p = download_latest_yt_dlp(&open_omni_bin_dir()).await?;
        let cur = get_yt_dlp_version(&p).await.unwrap_or_else(|| "unknown".into());
        return Ok(UpdateResult { previous_version: previous, current_version: cur, updated: true });
    }
    let current = get_yt_dlp_version(&binary).await.or_else(|| previous.clone()).unwrap_or_else(|| "unknown".into());
    let up_to_date = is_yt_dlp_up_to_date_message(&combined);
    let updated = match &previous { Some(prev) => current != *prev, None => !up_to_date };
    Ok(UpdateResult { previous_version: previous, current_version: current, updated })
}

pub async fn find_ffmpeg() -> Option<String> {
    if command_works_async("ffmpeg", &["-version"]).await { return None; }
    let local = open_omni_bin_dir().join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    if command_works_async(&local.to_string_lossy(), &["-version"]).await { return Some(local.to_string_lossy().into_owned()); }
    None
}
pub async fn is_ffmpeg_available(loc: Option<&str>) -> bool {
    if let Some(l) = loc { if command_works_async(l, &["-version"]).await { return true; } }
    command_works_async("ffmpeg", &["-version"]).await
}

#[derive(Clone, Debug, Deserialize)]
pub struct RawFormat {
    pub format_id: String,
    #[serde(default)] pub ext: Option<String>,
    #[serde(default)] pub vcodec: Option<String>,
    #[serde(default)] pub acodec: Option<String>,
    #[serde(default)] pub height: Option<u32>,
    #[serde(default)] pub width: Option<u32>,
    #[serde(default)] pub abr: Option<f64>,
    #[serde(default)] pub tbr: Option<f64>,
    #[serde(default)] pub filesize: Option<f64>,
    #[serde(default)] pub filesize_approx: Option<f64>,
}
#[derive(Clone, Debug, Deserialize)]
pub struct VideoInfo {
    #[serde(default)] pub id: Option<String>,
    pub title: String,
    #[serde(default)] pub uploader: Option<String>,
    #[serde(default)] pub duration: Option<f64>,
    #[serde(default)] pub webpage_url: Option<String>,
    #[serde(default)] pub extractor: Option<String>,
    #[serde(default)] pub extractor_key: Option<String>,
    #[serde(default)] pub formats: Option<Vec<RawFormat>>,
}

pub fn extract_single_video_url(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw).ok()?;
    let v = parsed.query_pairs().find(|(k, _)| k == "v").map(|(_, val)| val.into_owned())?;
    if v.is_empty() { return None; }
    Some(format!("{}://{}{}?v={}", parsed.scheme(), parsed.host_str()?, parsed.path(), v))
}

pub enum ProbeResult {
    Single { info: VideoInfo, info_json_path: PathBuf },
    Playlist { playlist: PlaylistMetadata, single_video_url: Option<String> },
}

pub fn parse_probe_output(stdout: &str, original_url: &str, info_json_path: &Path) -> Result<ProbeResult> {
    let data: serde_json::Value = serde_json::from_str(stdout).map_err(|_| "Could not parse video info from yt-dlp.".to_string())?;
    let is_playlist = data.get("_type").and_then(|v| v.as_str()) == Some("playlist")
        || data.get("entries").and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false);
    if is_playlist {
        let playlist = parse_playlist_output(stdout)?;
        return Ok(ProbeResult::Playlist { single_video_url: extract_single_video_url(original_url), playlist });
    }
    let mut info: VideoInfo = serde_json::from_value(data).map_err(|_| "Could not parse video info from yt-dlp.".to_string())?;
    info.title = strip_terminal_controls(&info.title, false);
    if let Some(u) = &info.uploader { info.uploader = Some(strip_terminal_controls(u, false)); }
    Ok(ProbeResult::Single { info, info_json_path: info_json_path.to_path_buf() })
}

pub fn build_proxy_env_pairs(proxy: Option<&str>) -> Vec<(String, String)> {
    let mut v = vec![("PYTHONIOENCODING".to_string(), "utf-8".to_string())];
    if let Some(p) = proxy { for k in ["ALL_PROXY","HTTPS_PROXY","HTTP_PROXY","all_proxy","https_proxy","http_proxy"] { v.push((k.to_string(), p.to_string())); } }
    v
}
pub fn build_proxy_args(geo_bypass: bool, geo_country: Option<&str>) -> Vec<String> {
    let mut a = Vec::new();
    if geo_bypass { a.push("--geo-bypass".to_string()); }
    if let Some(c) = geo_country { a.push("--geo-bypass-country".to_string()); a.push(c.to_string()); }
    a
}
pub fn build_rate_limit_args(limit: Option<&str>) -> Vec<String> { match limit { Some(l) => vec!["--limit-rate".into(), l.into()], None => vec![] } }

pub async fn probe(ytdlp: &str, url: &str, cookie_file: Option<&str>, proxy: Option<&str>, geo_bypass: bool, geo_country: Option<&str>) -> Result<ProbeResult> {
    let mut probe_args: Vec<String> = vec!["-J".into(), "--flat-playlist".into(), "--no-warnings".into()];
    if let Some(c) = cookie_file { probe_args.push("--cookies".into()); probe_args.push(c.into()); }
    probe_args.extend(build_proxy_args(geo_bypass, geo_country));
    probe_args.push(url.to_string());
    let env_pairs = build_proxy_env_pairs(proxy);
    let base_env: Vec<(String,String)> = env_pairs.iter().filter(|(k,_)| k != &"PYTHONIOENCODING").cloned().collect();
    let mut cmd_env: Vec<(String,String)> = vec![("PYTHONIOENCODING".into(), "utf-8".into())];
    cmd_env.extend(base_env);
    let _ = cmd_env;
    let mut full_cmd = tokio::process::Command::new(ytdlp);
    full_cmd.args(&probe_args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    for (k, v) in &env_pairs { full_cmd.env(k, v); }
    let output = full_cmd.output().await.map_err(|e| sanitize_error_message(&e.to_string()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let cleaned = clean_yt_dlp_error(&stderr);
        if !cleaned.is_empty() { return Err(cleaned); }
        let trimmed = sanitize_error_message(stderr.trim());
        if !trimmed.is_empty() { return Err(trimmed); }
        return Err(format!("yt-dlp exited with code {}", output.status.code().unwrap_or(-1)));
    }
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let info_dir = make_temp_dir("open-omni-info");
    let _ = std::fs::create_dir_all(&info_dir);
    set_mode(&info_dir, 0o700);
    let info_path = info_dir.join("info.json");
    let _ = std::fs::write(&info_path, &stdout);
    set_mode(&info_path, 0o600);
    parse_probe_output(&stdout, url, &info_path)
}

pub async fn cleanup_info_json(path: Option<&Path>) {
    if let Some(p) = path {
        let _ = tokio::fs::remove_file(p).await;
        if let Some(parent) = p.parent() {
            if parent.file_name().map(|n| n.to_string_lossy().starts_with("open-omni-info-")).unwrap_or(false) {
                let _ = tokio::fs::remove_dir_all(parent).await;
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct DownloadChoice { pub label: String, pub kind: String, pub args: Vec<String> }

fn score_video(f: &RawFormat) -> f64 {
    let mut score = f.tbr.unwrap_or(0.0);
    if f.ext.as_deref() == Some("mp4") { score += 10_000.0; }
    if f.vcodec.as_deref().map(|v| v.starts_with("avc")).unwrap_or(false) { score += 5_000.0; }
    score
}

pub fn build_choices(info: &VideoInfo, audio_format: Option<AudioFormat>, video_format: Option<VideoFormat>) -> Vec<DownloadChoice> {
    let formats: Vec<RawFormat> = info.formats.clone().unwrap_or_default();
    let video_fmt = video_format.map(|v| v.as_str()).unwrap_or("mp4");
    let audio_only: Vec<&RawFormat> = formats.iter().filter(|f| f.acodec.as_deref().map(|a| a != "none").unwrap_or(false) && f.vcodec.as_deref().map(|v| v == "none").unwrap_or(true)).collect();
    let best_audio = audio_only.iter().max_by(|a, b| (a.abr.or(a.tbr).unwrap_or(0.0)).partial_cmp(&b.abr.or(b.tbr).unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal));
    let audio_size = best_audio.and_then(|f| f.filesize.or(f.filesize_approx));
    let videos: Vec<&RawFormat> = formats.iter().filter(|f| f.vcodec.as_deref().map(|v| v != "none").unwrap_or(false) && f.height.is_some()).collect();
    let mut heights: Vec<u32> = videos.iter().filter_map(|f| f.height).collect();
    heights.sort_by(|a, b| b.cmp(a)); heights.dedup();
    let mut choices: Vec<DownloadChoice> = Vec::new();
    for height in heights.iter().take(8) {
        let mut candidates: Vec<&&RawFormat> = videos.iter().filter(|f| f.height == Some(*height)).collect();
        candidates.sort_by(|a, b| score_video(b).partial_cmp(&score_video(a)).unwrap_or(std::cmp::Ordering::Equal));
        if let Some(best) = candidates.into_iter().next() {
            let muxed = best.acodec.as_deref().map(|a| a != "none").unwrap_or(false);
            let size = best.filesize.or(best.filesize_approx).unwrap_or(0.0) + if muxed { 0.0 } else { audio_size.unwrap_or(0.0) };
            let size_label = if size > 0.0 { format!(" \u{00b7} ~{}", format_bytes(size)) } else { String::new() };
            choices.push(DownloadChoice { kind: "video".into(), label: format!("{}p \u{00b7} {}{}", height, video_fmt, size_label),
                args: vec!["-f".into(), format!("bv*[height={}]+ba/b[height<={}]/bv*[height<={}]+ba/b", height, height, height), "--merge-output-format".into(), video_fmt.into()] });
        }
    }
    if choices.is_empty() {
        choices.push(DownloadChoice { kind: "video".into(), label: format!("best available \u{00b7} {}", video_fmt), args: vec!["-f".into(), "bv*+ba/b".into(), "--merge-output-format".into(), video_fmt.into()] });
    }
    let audio_fmt = audio_format.unwrap_or(AudioFormat::Mp3);
    let audio_size_label = audio_size.map(|s| format!(" \u{00b7} ~{}", format_bytes(s))).unwrap_or_default();
    let audio_args = if audio_fmt == AudioFormat::Best {
        vec!["-f".into(), "ba/b".into(), "-x".into(), "--audio-format".into(), "best".into()]
    } else {
        vec!["-f".into(), "ba/b".into(), "-x".into(), "--audio-format".into(), audio_fmt.as_str().into(), "--audio-quality".into(), "0".into()]
    };
    choices.push(DownloadChoice { kind: "audio".into(), label: format!("audio only \u{00b7} {}{}", audio_fmt.as_str(), audio_size_label), args: audio_args });
    choices
}

#[derive(Clone, Debug)]
pub struct DownloadProgress { pub downloaded_bytes: f64, pub total_bytes: Option<f64>, pub speed: Option<f64>, pub eta: Option<f64>, pub part: u32, pub total_parts: u32 }

pub fn build_subtitle_args(opts: &Option<crate::args::SubtitleOptions>) -> Vec<String> {
    let opts = match opts { Some(o) if o.enabled => o, _ => return vec![] };
    let langs = opts.languages.as_ref().filter(|s| !s.trim().is_empty()).cloned().unwrap_or_else(|| "en.*,en".into());
    let mut a = vec!["--write-subs".into(), "--write-auto-subs".into(), "--sub-langs".into(), langs, "--convert-subs".into(), "srt".into()];
    if opts.embed.unwrap_or(false) { a.push("--embed-subs".into()); }
    a
}
pub fn build_thumbnail_args(opts: &Option<crate::args::ThumbnailOptions>, has_ffmpeg: bool) -> Vec<String> {
    let opts = match opts { Some(o) if o.enabled => o, _ => return vec![] };
    let mut a = Vec::new();
    if opts.write.unwrap_or(true) { a.push("--write-thumbnail".into()); if has_ffmpeg { a.push("--convert-thumbnails".into()); a.push("jpg".into()); } }
    if opts.embed.unwrap_or(false) { a.push("--embed-thumbnail".into()); }
    a
}
pub fn build_metadata_args(opts: &Option<crate::args::MetadataOptions>) -> Vec<String> {
    let opts = match opts { Some(o) => o, _ => return vec![] };
    let mut a = Vec::new();
    if opts.enabled.unwrap_or(false) { a.push("--add-metadata".into()); }
    if opts.embed_chapters.unwrap_or(false) { a.push("--embed-chapters".into()); }
    a
}
pub fn build_sponsorblock_args(enabled: bool, categories: Option<&str>, has_ffmpeg: bool) -> Vec<String> {
    if !enabled || !has_ffmpeg { return vec![]; }
    let raw = categories.filter(|s| !s.trim().is_empty()).unwrap_or("all");
    let cats: Vec<&str> = raw.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    vec!["--sponsorblock-remove".into(), if cats.is_empty() { "all".into() } else { cats.join(",") }]
}

#[derive(Clone)]
pub struct DownloadOpts {
    pub ytdlp: String, pub ffmpeg_location: Option<String>, pub has_ffmpeg: Option<bool>,
    pub url: String, pub info_json_path: Option<PathBuf>, pub choice: DownloadChoice,
    pub out_dir: PathBuf, pub output_template: Option<String>,
    pub subtitles: Option<crate::args::SubtitleOptions>, pub thumbnail: Option<crate::args::ThumbnailOptions>, pub metadata: Option<crate::args::MetadataOptions>,
    pub cookie_file: Option<String>, pub section: Option<String>, pub proxy: Option<String>,
    pub geo_bypass: bool, pub geo_country: Option<String>, pub limit_rate: Option<String>,
    pub sponsorblock: bool, pub sponsorblock_remove: Option<String>,
}

const PROGRESS_PREFIX: &str = "OMNI|";
const PROGRESS_TEMPLATE: &str = "OMNI|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s";

fn to_number(v: Option<&str>) -> Option<f64> {
    let v = v?;
    if v == "NA" || v == "None" || v.is_empty() { return None; }
    v.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

pub async fn download(opts: &DownloadOpts, on_progress: &mut (dyn FnMut(DownloadProgress) + Send), on_processing: &mut (dyn FnMut() + Send), cancelled: Option<Arc<AtomicBool>>) -> Result<String> {
    let has_ffmpeg = match opts.has_ffmpeg { Some(b) => b, None => is_ffmpeg_available(opts.ffmpeg_location.as_deref()).await };
    let mut args: Vec<String> = Vec::new();
    if let Some(p) = &opts.info_json_path { args.push("--load-info-json".into()); args.push(p.to_string_lossy().into_owned()); } else { args.push(opts.url.clone()); }
    args.extend(opts.choice.args.iter().cloned());
    args.extend(build_subtitle_args(&opts.subtitles));
    args.extend(build_thumbnail_args(&opts.thumbnail, has_ffmpeg));
    args.extend(build_metadata_args(&opts.metadata));
    args.extend(build_proxy_args(opts.geo_bypass, opts.geo_country.as_deref()));
    args.extend(build_rate_limit_args(opts.limit_rate.as_deref()));
    args.extend(build_sponsorblock_args(opts.sponsorblock || opts.sponsorblock_remove.is_some(), opts.sponsorblock_remove.as_deref(), has_ffmpeg));
    if let Some(s) = &opts.section { args.push("--download-sections".into()); args.push(s.clone()); }
    args.extend(["--no-playlist".into(), "--no-warnings".into(), "--newline".into(), "--no-quiet".into(), "--progress".into(), "--progress-template".into(), format!("download:{}", PROGRESS_TEMPLATE), "--print".into(), "after_move:filepath".into(), "--no-simulate".into(), "-o".into()]);
    let out_template = opts.output_template.clone().unwrap_or_else(|| opts.out_dir.join("%(title).60s.%(ext)s").to_string_lossy().into_owned());
    args.push(out_template);
    if let Some(c) = &opts.cookie_file { args.push("--cookies".into()); args.push(c.clone()); }
    if let Some(f) = &opts.ffmpeg_location { args.push("--ffmpeg-location".into()); args.push(f.clone()); }

    let mut cmd = tokio::process::Command::new(&opts.ytdlp);
    cmd.args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    for (k, v) in build_proxy_env_pairs(opts.proxy.as_deref()) { cmd.env(k, v); }
    cmd.kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| sanitize_error_message(&e.to_string()))?;
    let stdout = child.stdout.take().unwrap();
    let stderr_pipe = child.stderr.take().unwrap();
    let stderr_buf = Arc::new(std::sync::Mutex::new(String::new()));
    let stderr_task = {
        let buf = stderr_buf.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr_pipe).lines();
            while let Ok(Some(line)) = lines.next_line().await { buf.lock().unwrap().push_str(&line); buf.lock().unwrap().push('\n'); }
        })
    };
    let mut reader = BufReader::new(stdout).lines();
    let mut filepath = String::new();
    let mut part: u32 = 0;
    let mut total_parts: u32 = 1;
    let mut last_downloaded: f64 = 0.0;
    let mut destinations: Vec<String> = Vec::new();
    let mut is_cancelled = false;
    loop {
        let line_res = tokio::time::timeout(std::time::Duration::from_millis(120), reader.next_line()).await;
        if let Some(flag) = &cancelled { if flag.load(Ordering::SeqCst) { is_cancelled = true; let _ = child.kill().await; break; } }
        match line_res {
            Ok(Ok(Some(raw_line))) => {
                let line = raw_line.trim().to_string();
                if line.is_empty() { continue; }
                if let Some(rest) = line.strip_prefix(PROGRESS_PREFIX) {
                    let fields: Vec<&str> = rest.split('|').collect();
                    let downloaded = to_number(fields.get(0).copied()).unwrap_or(0.0);
                    if downloaded < last_downloaded { part += 1; }
                    last_downloaded = downloaded;
                    on_progress(DownloadProgress { downloaded_bytes: downloaded, total_bytes: to_number(fields.get(1).copied()).or_else(|| to_number(fields.get(2).copied())), speed: to_number(fields.get(3).copied()), eta: to_number(fields.get(4).copied()), part, total_parts });
                } else if line.contains("Downloading 1 format(s):") {
                    if let Some(after) = line.split("format(s):").nth(1) { total_parts = after.trim().split('+').count() as u32; }
                } else if line.contains("[Merger]") || line.contains("[ExtractAudio]") {
                    let target = extract_quoted(&line);
                    if let Some(t) = target { destinations.push(t); }
                    on_processing();
                } else if let Some(dest) = line.strip_prefix("[download] Destination: ") {
                    destinations.push(dest.trim().to_string());
                } else if Path::new(&line).is_absolute() {
                    filepath = line.clone();
                }
            }
            Ok(Ok(None)) => break,
            Ok(Err(e)) => { let _ = child.kill().await; return Err(sanitize_error_message(&e.to_string())); }
            Err(_) => {
                match child.try_wait() { Ok(Some(_)) => break, Ok(None) => continue, Err(_) => continue }
            }
        }
    }
    let status = child.wait().await.map_err(|e| e.to_string())?;
    let _ = stderr_task.await;
    if is_cancelled || cancelled.as_ref().map(|f| f.load(Ordering::SeqCst)).unwrap_or(false) {
        remove_partials(&destinations, &opts.out_dir).await;
        return Err("Download cancelled.".into());
    }
    if status.success() && !filepath.is_empty() { Ok(filepath) } else {
        let stderr = stderr_buf.lock().unwrap().clone();
        let cleaned = clean_yt_dlp_error(&stderr);
        if !cleaned.is_empty() { Err(cleaned) }
        else {
            let t = sanitize_error_message(stderr.trim());
            if !t.is_empty() { Err(t) } else { Err(format!("Download failed (yt-dlp exit code {}).", status.code().unwrap_or(-1))) }
        }
    }
}

fn extract_quoted(line: &str) -> Option<String> {
    if line.starts_with("[Merger]") {
        if let Some(start) = line.rfind('"') { let _ = start; }
        let re = regex::Regex::new(r#"^\[Merger\] Merging formats into "(.+)"$"#).unwrap();
        if let Some(c) = re.captures(line) { return Some(c[1].to_string()); }
    }
    if line.contains("[ExtractAudio] Destination: ") {
        return line.split("[ExtractAudio] Destination: ").nth(1).map(|s| s.trim().to_string());
    }
    None
}

async fn remove_partials(destinations: &[String], out_dir: &Path) {
    for dest in destinations {
        for cand in [dest.clone(), format!("{}.part", dest), format!("{}.ytdl", dest)] {
            if let Ok(p) = assert_contained_path(out_dir, Path::new(&cand), true) { let _ = tokio::fs::remove_file(p).await; }
        }
    }
}

pub fn clean_yt_dlp_error(stderr: &str) -> String {
    let mut last: Option<String> = None;
    for line in stderr.lines() {
        let t = line.trim();
        if t.starts_with("ERROR:") { last = Some(t.to_string()); }
    }
    match last {
        Some(l) => {
            let re = regex::Regex::new(r"^ERROR:\s*(\[[^\]]+\]\s*)?").unwrap();
            sanitize_error_message(&re.replace(&l, ""))
        }
        None => String::new(),
    }
}
