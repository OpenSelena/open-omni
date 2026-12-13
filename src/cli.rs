
use crate::args::{CliArgs, FormatMode};
use crate::config::RuntimeConfig;
use crate::dispatcher::{download_unified_item, probe_unified, DownloadItemOpts, ProbeUnifiedOpts, UnifiedProbeResult};
use crate::ledger::{get_completed_download, record_download_with_stat, LedgerEntry};
use crate::platforms::detect_platform;
use crate::playlist::{build_quality_tier_args, resolve_playlist_dir, sanitize_extension, sanitize_filename, QualityTier};
use crate::pool::async_pool;
use crate::sanitizer::{sanitize_error_message, strip_terminal_controls};
use crate::time::normalize_to_ytdlp_section;
use crate::util::Result;
use crate::ytdlp::{build_choices, cleanup_info_json, download, ensure_yt_dlp, find_ffmpeg, DownloadChoice, DownloadOpts};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub async fn run_direct(args: &CliArgs, runtime: &RuntimeConfig, cookie_file: Option<String>, cookie_header: Option<String>) -> Result<String> {
    let url = args.initial_url.clone().unwrap_or_default();
    let out_dir = runtime.out_dir.clone();
    let _ = tokio::fs::create_dir_all(&out_dir).await;
    let ytdlp = ensure_yt_dlp(&mut |s| eprintln!("[open-omni] {}", s)).await?;
    eprintln!("[open-omni] fetching media info\u{2026}");
    let media_filter = if args.photos_only { "photos" } else if args.videos_only { "videos" } else { "all" }.to_string();
    let probe_opts = ProbeUnifiedOpts { url: url.clone(), ytdlp: ytdlp.clone(), gallerydl: None, media_filter, cookie_file: cookie_file.clone(), cookie_header: cookie_header.clone(), proxy: runtime.proxy.clone(), geo_bypass: runtime.geo_bypass.unwrap_or(false), geo_country: runtime.geo_country.clone(), limit_rate: runtime.limit_rate.clone() };
    let probe_result = probe_unified(&probe_opts, &mut |s| eprintln!("[open-omni] {}", s)).await?;

    match probe_result {
        UnifiedProbeResult::SinglePhoto { item, post_title, .. } => {
            let safe_ext = sanitize_extension(&item.ext, "jpg");
            let filename = format!("{}.{}", sanitize_filename(&post_title), safe_ext);
            if args.skip_existing && !args.force {
                if let Some(rec) = get_completed_download(Some(&url), Some(&item.id)) {
                    println!("\u{2713} already downloaded (ledger) \u{2192} {}", strip_terminal_controls(&rec.output_path, false));
                    return Ok(rec.output_path);
                }
            }
            eprintln!("[open-omni] downloading photo \u{201c}{}\u{201d}\u{2026}", strip_terminal_controls(&post_title, false));
            let entry = crate::playlist::PlaylistEntry { id: item.id.clone(), title: post_title.clone(), url: item.url.clone(), duration: None, index: 1, kind: Some("photo".into()), ext: Some(safe_ext.clone()), engine: Some(item.engine.clone()), completed: false };
            let filepath = download_unified_item(&DownloadItemOpts {
                item: entry, dest_dir: out_dir.clone(), filename: Some(filename), total_count: None, ytdlp: ytdlp.clone(), gallerydl: None, ffmpeg_location: None,
                choice: DownloadChoice { label: "original photo".into(), kind: "photo".into(), args: vec![] },
                subtitles: None, thumbnail: None, metadata: None, cookie_file: cookie_file.clone(), cookie_header: cookie_header.clone(),
                skip_existing: args.skip_existing, force: args.force, time: args.time.clone(), proxy: runtime.proxy.clone(), geo_bypass: runtime.geo_bypass.unwrap_or(false), geo_country: runtime.geo_country.clone(),
                limit_rate: runtime.limit_rate.clone(), sponsorblock: runtime.sponsorblock.unwrap_or(false), sponsorblock_remove: runtime.sponsorblock_remove.clone(), output_template: runtime.output_template.clone(),
            }, &mut |_| {}, &mut || {}, None).await?;
            println!("\u{2713} downloaded \u{2192} {}", filepath);
            Ok(filepath)
        }
        UnifiedProbeResult::Playlist { playlist, .. } | UnifiedProbeResult::MixedPost { playlist, .. } => {
            let playlist_dir = resolve_playlist_dir(&out_dir, &playlist.title)?;
            let _ = tokio::fs::create_dir_all(&playlist_dir).await;
            eprintln!("[open-omni] found \u{201c}{}\u{201d} ({} items)", strip_terminal_controls(&playlist.title, false), playlist.valid_entries.len());
            let ffmpeg_location = find_ffmpeg().await;
            let tier = runtime.format.map(|f| match f { FormatMode::Best => QualityTier::Best, FormatMode::Mp3 => QualityTier::Mp3 }).unwrap_or(if runtime.audio_format.is_some() { QualityTier::Mp3 } else { QualityTier::Best });
            let choice = DownloadChoice {
                label: if tier == QualityTier::Mp3 && runtime.audio_format.is_some() { format!("audio ({})", runtime.audio_format.unwrap().as_str()) } else { tier.as_str().to_string() },
                kind: if tier == QualityTier::Mp3 { "audio".into() } else { "video".into() },
                args: build_quality_tier_args(tier, runtime.audio_format.map(|f| f.as_str()), runtime.video_format.map(|f| f.as_str())),
            };
            let is_instagram_batch = playlist.valid_entries.iter().any(|e| e.engine.as_deref() == Some("instagram") || crate::instagram::is_instagram_cdn_url(&e.url));
            let all_photo = playlist.valid_entries.iter().all(|e| e.kind.as_deref() == Some("photo"));
            let default_concurrency = if is_instagram_batch { 2 } else if all_photo { 4 } else { 1 };
            let concurrency = runtime.concurrency.unwrap_or(default_concurrency) as usize;
            eprintln!("[open-omni] downloading batch (concurrency: {})\u{2026}", concurrency);
            let total_count = playlist.valid_entries.len() as u32;
            let total_len = playlist.valid_entries.len();
            let entries = playlist.valid_entries.clone();
            let ytdlp_c = ytdlp.clone(); let ff = ffmpeg_location.clone(); let choice_c = choice.clone(); let dir_c = playlist_dir.clone();
            let runtime_c = runtime.clone(); let args_c = args.clone(); let (cf, ch) = (cookie_file.clone(), cookie_header.clone());
            let results = async_pool(concurrency, entries, move |entry| {
                let yt = ytdlp_c.clone(); let ff2 = ff.clone(); let ch2 = choice_c.clone(); let dir2 = dir_c.clone(); let rt = runtime_c.clone(); let a2 = args_c.clone(); let (cf2, chdr2) = (cf.clone(), ch.clone());
                async move {
                    if a2.skip_existing && !a2.force && entry.completed {
                        eprintln!("[open-omni] [{}/{}] skipping already downloaded \u{201c}{}\u{201d}\u{2026}", entry.index, total_len, strip_terminal_controls(&entry.title, false));
                        return Err::<String, String>("skipped".to_string());
                    }
                    eprintln!("[open-omni] [{}/{}] downloading \u{201c}{}\u{201d}\u{2026}", entry.index, total_len, strip_terminal_controls(&entry.title, false));
                    let dl = DownloadItemOpts {
                        item: entry, dest_dir: dir2, filename: None, total_count: Some(total_count), ytdlp: yt, gallerydl: None, ffmpeg_location: ff2,
                        choice: ch2, subtitles: rt.subtitles.clone(), thumbnail: rt.thumbnail.clone(), metadata: rt.metadata.clone(),
                        cookie_file: cf2, cookie_header: chdr2, skip_existing: a2.skip_existing, force: a2.force, time: a2.time.clone(),
                        proxy: rt.proxy.clone(), geo_bypass: rt.geo_bypass.unwrap_or(false), geo_country: rt.geo_country.clone(), limit_rate: rt.limit_rate.clone(),
                        sponsorblock: rt.sponsorblock.unwrap_or(false), sponsorblock_remove: rt.sponsorblock_remove.clone(), output_template: rt.output_template.clone(),
                    };
                    download_unified_item(&dl, &mut |p| {
                        if concurrency == 1 { if let Some(t) = p.total_bytes { if t > 0.0 { eprint!("\r[open-omni] downloading: {}%", (p.downloaded_bytes / t * 100.0) as i64); } } }
                    }, &mut || { if concurrency == 1 { eprint!("\r[open-omni] processing\u{2026}\n"); } }, None).await.map_err(|e| sanitize_error_message(&e))
                }
            }).await;
            let mut succeeded = 0; let mut skipped = 0;
            for r in &results { match r { Ok(_) => succeeded += 1, Err(m) => { skipped += 1; if m != "skipped" { eprintln!("[open-omni] \u{26a0} {}", m); } } } }
            if concurrency == 1 { eprintln!(); }
            println!("\u{2713} downloaded {} items to {}{}", succeeded, strip_terminal_controls(&playlist_dir.to_string_lossy(), false), if skipped > 0 { format!(" ({} skipped)", skipped) } else { String::new() });
            Ok(playlist_dir.to_string_lossy().into_owned())
        }
        UnifiedProbeResult::SingleVideo { info, info_json_path } => {
            let choices = build_choices(&info, runtime.audio_format, runtime.video_format);
            if choices.is_empty() { return Err("no downloadable formats found for this media.".into()); }
            let is_audio = runtime.format == Some(FormatMode::Mp3) || (runtime.format.is_none() && runtime.audio_format.is_some());
            let choice = if is_audio { choices.iter().find(|c| c.kind == "audio").cloned().or_else(|| choices.last().cloned()).unwrap() } else { choices.iter().find(|c| c.kind == "video").cloned().or_else(|| choices.first().cloned()).unwrap() };
            if args.skip_existing && !args.force {
                if let Some(rec) = get_completed_download(Some(&url), info.id.as_deref()) {
                    cleanup_info_json(Some(&info_json_path)).await;
                    println!("\u{2713} already downloaded (ledger) \u{2192} {}", rec.output_path);
                    return Ok(rec.output_path);
                }
            }
            eprintln!("[open-omni] downloading {}{}({})\u{2026}", if info.title.is_empty() { String::new() } else { format!("\u{201c}{}\u{201d} ", strip_terminal_controls(&info.title, false)) }, "", choice.label);
            let ffmpeg_location = find_ffmpeg().await;
            let section = args.time.as_ref().and_then(|t| normalize_to_ytdlp_section(t));
            let template = runtime.output_template.as_ref().map(|t| if PathBuf::from(t).is_absolute() { t.clone() } else { out_dir.join(t).to_string_lossy().into_owned() });
            let dl = DownloadOpts {
                ytdlp: ytdlp.clone(), ffmpeg_location, has_ffmpeg: None, url: url.clone(), info_json_path: Some(info_json_path.clone()), choice: choice.clone(),
                out_dir: out_dir.clone(), output_template: template, subtitles: runtime.subtitles.clone(), thumbnail: runtime.thumbnail.clone(), metadata: runtime.metadata.clone(),
                cookie_file: cookie_file.clone(), section, proxy: runtime.proxy.clone(), geo_bypass: runtime.geo_bypass.unwrap_or(false), geo_country: runtime.geo_country.clone(),
                limit_rate: runtime.limit_rate.clone(), sponsorblock: runtime.sponsorblock.unwrap_or(false), sponsorblock_remove: runtime.sponsorblock_remove.clone(),
            };
            let filepath = download(&dl, &mut |p| { if let Some(t) = p.total_bytes { if t > 0.0 { eprint!("\r[open-omni] downloading: {}%", (p.downloaded_bytes / t * 100.0) as i64); } } }, &mut || eprint!("\r[open-omni] processing\u{2026}\n"), None).await;
            eprintln!();
            let filepath = match filepath { Ok(f) => f, Err(e) => { cleanup_info_json(Some(&info_json_path)).await; return Err(e); } };
            let platform_key = detect_platform(&url).key;
            record_download_with_stat(LedgerEntry {
                media_id: info.id.clone().unwrap_or_else(|| PathBuf::from(&filepath).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()),
                platform: if platform_key.is_empty() { info.extractor.clone().unwrap_or_else(|| "yt-dlp".into()) } else { platform_key },
                url: url.clone(), title: if info.title.is_empty() { filepath.clone() } else { info.title.clone() },
                output_path: filepath.clone(), file_size_bytes: None, format: Some(choice.label.clone()), completed_at: String::new(),
            });
            cleanup_info_json(Some(&info_json_path)).await;
            println!("\u{2713} downloaded \u{2192} {}", strip_terminal_controls(&filepath, false));
            Ok(filepath)
        }
    }
}

pub fn cancelled_flag() -> Arc<AtomicBool> { Arc::new(AtomicBool::new(false)) }
