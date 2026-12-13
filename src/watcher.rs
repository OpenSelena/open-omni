
use crate::args::{MetadataOptions, SubtitleOptions, ThumbnailOptions};
use crate::clipboard::read_clipboard_async;
use crate::dispatcher::{download_unified_item, probe_unified, DownloadItemOpts, ProbeUnifiedOpts, UnifiedProbeResult};
use crate::ledger::{get_completed_download, record_download_with_stat, LedgerEntry};
use crate:: platforms::{detect_platform, is_private_or_loopback_host, is_probably_url};
use crate::playlist::{build_quality_tier_args, resolve_playlist_dir, sanitize_extension, sanitize_filename, QualityTier};
use crate::pool::async_pool;
use crate::sanitizer::{sanitize_error_message, strip_terminal_controls};
use crate::time::normalize_to_ytdlp_section;
use crate::util::Result;
use crate::ytdlp::{build_choices, cleanup_info_json, download, ensure_yt_dlp, find_ffmpeg, DownloadChoice, DownloadOpts};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct WatchOpts {
    pub out_dir: PathBuf, pub format: Option<crate::args::FormatMode>, pub audio_format: Option<crate::args::AudioFormat>, pub video_format: Option<crate::args::VideoFormat>,
    pub subtitles: Option<SubtitleOptions>, pub thumbnail: Option<ThumbnailOptions>, pub metadata: Option<MetadataOptions>,
    pub photos_only: bool, pub videos_only: bool, pub proxy: Option<String>, pub geo_bypass: bool, pub geo_country: Option<String>,
    pub limit_rate: Option<String>, pub sponsorblock: bool, pub sponsorblock_remove: Option<String>, pub output_template: Option<String>,
    pub concurrency: Option<u64>, pub skip_existing: bool, pub force: bool, pub time: Option<String>,
    pub cookie_file: Option<String>, pub cookie_header: Option<String>, pub allow_generic_urls: bool, pub poll_interval_ms: u64,
}

pub enum WatchEvent { Detected(String), Started(String), Complete(String, String), Error(String, String), Skip(String, String), Log(String) }

pub fn extract_url_from_text(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') { return None; }
    let candidate = if is_probably_url(trimmed) { Some(trimmed.to_string()) } else {
        let re = regex::Regex::new(r#"(?i)(https?://[^\s"'<>]+)"#).unwrap();
        re.captures(trimmed).and_then(|c| { let m = c[1].to_string(); if is_probably_url(&m) { Some(m) } else { None } })
    }?;
    let parsed = url::Url::parse(&candidate).ok()?;
    if is_private_or_loopback_host(parsed.host_str()?) { return None; }
    Some(strip_terminal_controls(&candidate, false))
}

pub async fn watch_download(url: &str, opts: &WatchOpts, log: &mut (dyn FnMut(&str) + Send)) -> Result<String> {
    let parsed = url::Url::parse(url).map_err(|_| "Invalid clipboard URL".to_string())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" { return Err(format!("Unsupported URL protocol in watch mode: {}:", parsed.scheme())); }
    let host = parsed.host_str().unwrap_or("").to_string();
    if is_private_or_loopback_host(&host) { return Err(format!("Blocked watcher request to private/loopback host: {}", host)); }
    if detect_platform(url).key == "generic" && !opts.allow_generic_urls { return Err(format!("Skipped unrecognized non-platform URL in --watch mode: {}", host)); }
    let _ = tokio::fs::create_dir_all(&opts.out_dir).await;
    let ytdlp = ensure_yt_dlp(&mut |s| log(&format!("[watch] {}", strip_terminal_controls(s, false)))).await?;
    let ffmpeg_location = find_ffmpeg().await;
    let media_filter = if opts.photos_only { "photos" } else if opts.videos_only { "videos" } else { "all" }.to_string();
    let probe_opts = ProbeUnifiedOpts { url: url.to_string(), ytdlp: ytdlp.clone(), gallerydl: None, media_filter, cookie_file: opts.cookie_file.clone(), cookie_header: opts.cookie_header.clone(), proxy: opts.proxy.clone(), geo_bypass: opts.geo_bypass, geo_country: opts.geo_country.clone(), limit_rate: opts.limit_rate.clone() };
    let probe_result = probe_unified(&probe_opts, &mut |s| log(&format!("[watch] {}", strip_terminal_controls(s, false)))).await?;

    match probe_result {
        UnifiedProbeResult::SinglePhoto { item, post_title, .. } => {
            let safe_ext = sanitize_extension(&item.ext, "jpg");
            let filename = format!("{}.{}", sanitize_filename(&post_title), safe_ext);
            let playlist_entry = crate::playlist::PlaylistEntry { id: item.id.clone(), title: post_title.clone(), url: item.url.clone(), duration: None, index: 1, kind: Some("photo".into()), ext: Some(safe_ext.clone()), engine: Some(item.engine.clone()), completed: false };
            download_unified_item(&DownloadItemOpts {
                item: playlist_entry, dest_dir: opts.out_dir.clone(), filename: Some(filename), total_count: None, ytdlp: ytdlp.clone(), gallerydl: None, ffmpeg_location: None,
                choice: DownloadChoice { label: "original photo".into(), kind: "photo".into(), args: vec![] },
                subtitles: None, thumbnail: None, metadata: None, cookie_file: opts.cookie_file.clone(), cookie_header: opts.cookie_header.clone(),
                skip_existing: opts.skip_existing, force: opts.force, time: opts.time.clone(), proxy: opts.proxy.clone(), geo_bypass: opts.geo_bypass, geo_country: opts.geo_country.clone(),
                limit_rate: opts.limit_rate.clone(), sponsorblock: opts.sponsorblock, sponsorblock_remove: opts.sponsorblock_remove.clone(), output_template: opts.output_template.clone(),
            }, &mut |_| {}, &mut || {}, None).await
        }
        UnifiedProbeResult::Playlist { playlist, .. } | UnifiedProbeResult::MixedPost { playlist, .. } => {
            let playlist_dir = resolve_playlist_dir(&opts.out_dir, &playlist.title)?;
            let _ = tokio::fs::create_dir_all(&playlist_dir).await;
            let tier = opts.format.map(|f| match f { crate::args::FormatMode::Best => QualityTier::Best, crate::args::FormatMode::Mp3 => QualityTier::Mp3 }).unwrap_or(if opts.audio_format.is_some() { QualityTier::Mp3 } else { QualityTier::Best });
            let choice = DownloadChoice { label: if tier == QualityTier::Mp3 && opts.audio_format.is_some() { format!("audio ({})", opts.audio_format.unwrap().as_str()) } else { tier.as_str().into() }, kind: if tier == QualityTier::Mp3 { "audio".into() } else { "video".into() }, args: build_quality_tier_args(tier, opts.audio_format.map(|f| f.as_str()), opts.video_format.map(|f| f.as_str())) };
            let all_photo = playlist.valid_entries.iter().all(|e| e.kind.as_deref() == Some("photo"));
            let concurrency = opts.concurrency.unwrap_or(if all_photo { 4 } else { 1 }) as usize;
            let total = playlist.valid_entries.len() as u32;
            let entries = playlist.valid_entries.clone();
            let opts_clone = opts.clone(); let ytdlp_c = ytdlp.clone(); let ffmpeg_c = ffmpeg_location.clone(); let choice_c = choice.clone(); let dir_c = playlist_dir.clone();
            let results = async_pool(concurrency, entries, move |entry| {
                let opts2 = opts_clone.clone(); let yt = ytdlp_c.clone(); let ff = ffmpeg_c.clone(); let ch = choice_c.clone(); let dir = dir_c.clone();
                async move {
                    if opts2.skip_existing && !opts2.force && entry.completed { return String::new(); }
                    let dl = DownloadItemOpts { item: entry, dest_dir: dir, filename: None, total_count: Some(total), ytdlp: yt, gallerydl: None, ffmpeg_location: ff, choice: ch, subtitles: opts2.subtitles.clone(), thumbnail: opts2.thumbnail.clone(), metadata: opts2.metadata.clone(), cookie_file: opts2.cookie_file.clone(), cookie_header: opts2.cookie_header.clone(), skip_existing: opts2.skip_existing, force: opts2.force, time: opts2.time.clone(), proxy: opts2.proxy.clone(), geo_bypass: opts2.geo_bypass, geo_country: opts2.geo_country.clone(), limit_rate: opts2.limit_rate.clone(), sponsorblock: opts2.sponsorblock, sponsorblock_remove: opts2.sponsorblock_remove.clone(), output_template: opts2.output_template.clone() };
                    download_unified_item(&dl, &mut |_| {}, &mut || {}, None).await.unwrap_or_default()
                }
            }).await;
            Ok(results.into_iter().filter(|s| !s.is_empty()).last().unwrap_or_else(|| playlist_dir.to_string_lossy().into_owned()))
        }
        UnifiedProbeResult::SingleVideo { info, info_json_path } => {
            let choices = build_choices(&info, opts.audio_format, opts.video_format);
            let is_audio = opts.format == Some(crate::args::FormatMode::Mp3) || (opts.format.is_none() && opts.audio_format.is_some());
            let choice = if is_audio { choices.iter().find(|c| c.kind == "audio").cloned().or_else(|| choices.last().cloned()) } else { choices.iter().find(|c| c.kind == "video").cloned().or_else(|| choices.first().cloned()) };
            let choice = choice.ok_or("no downloadable formats found".to_string())?;
            let section = opts.time.as_ref().and_then(|t| normalize_to_ytdlp_section(t));
            let template = opts.output_template.as_ref().map(|t| if PathBuf::from(t).is_absolute() { t.clone() } else { opts.out_dir.join(t).to_string_lossy().into_owned() });
            let dl = DownloadOpts { ytdlp: ytdlp.clone(), ffmpeg_location, has_ffmpeg: None, url: url.to_string(), info_json_path: Some(info_json_path.clone()), choice: choice.clone(), out_dir: opts.out_dir.clone(), output_template: template, subtitles: opts.subtitles.clone(), thumbnail: opts.thumbnail.clone(), metadata: opts.metadata.clone(), cookie_file: opts.cookie_file.clone(), section, proxy: opts.proxy.clone(), geo_bypass: opts.geo_bypass, geo_country: opts.geo_country.clone(), limit_rate: opts.limit_rate.clone(), sponsorblock: opts.sponsorblock, sponsorblock_remove: opts.sponsorblock_remove.clone() };
            let filepath = download(&dl, &mut |_| {}, &mut || {}, None).await;
            cleanup_info_json(Some(&info_json_path)).await;
            let filepath = filepath?;
            let platform = detect_platform(url).key;
            record_download_with_stat(LedgerEntry { media_id: info.id.clone().unwrap_or_else(|| PathBuf::from(&filepath).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()), platform: if platform.is_empty() { "yt-dlp".into() } else { platform }, url: url.to_string(), title: if info.title.is_empty() { filepath.clone() } else { info.title.clone() }, output_path: filepath.clone(), file_size_bytes: None, format: Some(choice.label.clone()), completed_at: String::new() });
            Ok(filepath)
        }
    }
}

pub async fn run_clipboard_watcher(opts: WatchOpts, tx: mpsc::Sender<WatchEvent>, cancelled: Arc<AtomicBool>) {
    let mut seen: VecDeque<String> = VecDeque::new();
    let remember = |seen: &mut VecDeque<String>, u: &str| {
        if !seen.contains(&u.to_string()) { seen.push_back(u.to_string()); }
        while seen.len() > 500 { seen.pop_front(); }
    };
    if let Some(initial) = extract_url_from_text(&read_clipboard_async().await) { remember(&mut seen, &initial); }
    let skip_default = true;
    let mut queue: VecDeque<String> = VecDeque::new();
    loop {
        if cancelled.load(Ordering::SeqCst) { break; }
        if let Some(u) = extract_url_from_text(&read_clipboard_async().await) {
            if !seen.contains(&u) {
                remember(&mut seen, &u);
                let _ = tx.send(WatchEvent::Detected(u.clone())).await;
                let recorded = get_completed_download(Some(&u), None);
                if recorded.is_some() && (opts.skip_existing || skip_default) && !opts.force {
                    let _ = tx.send(WatchEvent::Skip(u.clone(), format!("already downloaded \u{2192} {}", recorded.unwrap().output_path))).await;
                } else { queue.push_back(u); }
            }
        }
        while let Some(u) = queue.pop_front() {
            if cancelled.load(Ordering::SeqCst) { break; }
            let _ = tx.send(WatchEvent::Started(u.clone())).await;
            match watch_download(&u, &opts, &mut |m| { let _ = tx.try_send(WatchEvent::Log(m.to_string())); }).await {
                Ok(fp) => { let _ = tx.send(WatchEvent::Complete(u.clone(), fp)).await; }
                Err(e) => { let _ = tx.send(WatchEvent::Error(u.clone(), sanitize_error_message(&e))).await; }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(if opts.poll_interval_ms == 0 { 1500 } else { opts.poll_interval_ms })).await;
    }
}
