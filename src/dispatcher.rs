
use crate::args::{MetadataOptions, SubtitleOptions, ThumbnailOptions};
use crate::bluesky::{download_bluesky_item, is_bluesky_cdn_url, is_bluesky_url, resolve_bluesky_media, BlueskyMediaItem};
use crate::cookies::{parse_netscape_cookie_file, resolve_cookie_jar, CookieJar};
use crate::gallerydl::{download_photo_item, ensure_gallery_dl, probe_gallery_dl};
use crate::instagram::{download_instagram_item, is_instagram_cdn_url, is_instagram_url, resolve_instagram_media, InstagramMediaItem};
use crate::ledger::{get_completed_download, record_download_with_stat, LedgerEntry};
use crate::platforms::detect_platform;
use crate::playlist::{format_track_filename, sanitize_extension, PlaylistEntry, PlaylistMetadata};
use crate::sanitizer::assert_contained_path;
use crate::template::render_output_template;
use crate::time::normalize_to_ytdlp_section;
use crate::util::Result;
use crate::ytdlp::{download, probe, DownloadChoice, DownloadProgress, ProbeResult, VideoInfo};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub const MIXED_OR_PHOTO_DOMAINS: &[&str] = &["x.com","twitter.com","t.co","instagram.com","instagr.am","reddit.com","redd.it","facebook.com","fb.com","fb.watch","pinterest.com","pin.it","flickr.com","pixiv.net","bsky.app","threads.net","tiktok.com","vt.tiktok.com","tumblr.com","weibo.com"];

pub fn is_mixed_or_photo_platform(url: &str) -> bool {
    match url::Url::parse(url) { Ok(u) => { let host = u.host_str().unwrap_or("").to_lowercase(); let host = host.strip_prefix("www.").unwrap_or(&host).to_string(); MIXED_OR_PHOTO_DOMAINS.iter().any(|d| host == *d || host.ends_with(&format!(".{}", d))) }, Err(_) => false }
}

#[derive(Clone, Debug)]
pub struct UnifiedMediaItem { pub id: String, pub index: u32, pub title: String, pub kind: String, pub engine: String, pub url: String, pub ext: String, pub width: Option<u64>, pub height: Option<u64>, pub duration: Option<f64>, pub size_estimate: Option<u64> }

#[derive(Clone, Debug)]
pub struct UnifiedPostResult { pub id: String, pub title: String, pub uploader: Option<String>, pub webpage_url: String, pub is_single: bool, pub items: Vec<UnifiedMediaItem> }

pub fn filter_media_items(items: Vec<UnifiedMediaItem>, filter: &str) -> Vec<UnifiedMediaItem> {
    match filter {
        "photos" => items.into_iter().filter(|i| i.kind == "photo").collect(),
        "videos" => items.into_iter().filter(|i| i.kind == "video" || i.kind == "audio").collect(),
        _ => items,
    }
}

pub fn normalize_gallery_dl_to_unified(gallery_items: &[crate::gallerydl::GalleryDlItem], original_url: &str) -> Result<UnifiedPostResult> {
    if gallery_items.is_empty() { return Err("No items to normalize".into()); }
    let first = &gallery_items[0];
    let post_title = first.title.clone().unwrap_or_else(|| match &first.uploader { Some(u) => format!("Post by {}", u), None => "Post".into() });
    let is_single = gallery_items.len() == 1;
    let items = gallery_items.iter().enumerate().map(|(idx, g)| {
        let index = if g.index > 0 { g.index } else { idx as u32 + 1 };
        UnifiedMediaItem {
            id: format!("{}", index), index,
            title: g.title.clone().unwrap_or_else(|| format!("Item {}", index)),
            kind: g.kind.clone(),
            engine: if g.kind == "photo" { "gallerydl".into() } else { "ytdlp".into() },
            url: g.url.clone(),
            ext: if g.ext.is_empty() { if g.kind == "photo" { "jpg" } else { "mp4" }.into() } else { g.ext.clone() },
            width: g.width, height: g.height, duration: None, size_estimate: None,
        }
    }).collect();
    Ok(UnifiedPostResult { id: first.title.clone().unwrap_or_else(|| "post".into()), title: post_title, uploader: first.uploader.clone(), webpage_url: original_url.to_string(), is_single, items })
}

pub fn normalize_yt_dlp_to_unified(probe_result: &ProbeResult, original_url: &str) -> UnifiedPostResult {
    match probe_result {
        ProbeResult::Single { info, .. } => {
            let title = if info.title.is_empty() { "Video".to_string() } else { info.title.clone() };
            UnifiedPostResult { id: info.webpage_url.clone().unwrap_or_else(|| original_url.to_string()), title: title.clone(), uploader: info.uploader.clone(), webpage_url: original_url.to_string(), is_single: true,
                items: vec![UnifiedMediaItem { id: "1".into(), index: 1, title, kind: "video".into(), engine: "ytdlp".into(), url: original_url.to_string(), ext: "mp4".into(), width: None, height: None, duration: info.duration, size_estimate: None }] }
        }
        ProbeResult::Playlist { playlist, .. } => {
            let items = playlist.valid_entries.iter().map(|e| UnifiedMediaItem {
                id: e.id.clone(), index: e.index, title: e.title.clone(), kind: e.kind.clone().unwrap_or_else(|| "video".into()), engine: "ytdlp".into(), url: e.url.clone(), ext: e.ext.clone().unwrap_or_else(|| "mp4".into()), width: None, height: None, duration: e.duration, size_estimate: None,
            }).collect();
            UnifiedPostResult { id: playlist.id.clone(), title: playlist.title.clone(), uploader: playlist.uploader.clone(), webpage_url: original_url.to_string(), is_single: false, items }
        }
    }
}

pub fn post_to_playlist_metadata(post: &UnifiedPostResult) -> PlaylistMetadata {
    let valid_entries: Vec<PlaylistEntry> = post.items.iter().map(|item| {
        let completed = get_completed_download(Some(&item.url), Some(&item.id)).is_some();
        PlaylistEntry { id: item.id.clone(), title: item.title.clone(), url: item.url.clone(), duration: item.duration, index: item.index, kind: Some(item.kind.clone()), ext: Some(item.ext.clone()), engine: Some(item.engine.clone()), completed }
    }).collect();
    PlaylistMetadata { id: post.id.clone(), title: post.title.clone(), uploader: post.uploader.clone(), webpage_url: Some(post.webpage_url.clone()), entries: vec![], valid_entries }
}

pub enum UnifiedProbeResult {
    SinglePhoto { item: UnifiedMediaItem, post_title: String, uploader: Option<String>, jar: Option<CookieJar> },
    SingleVideo { info: VideoInfo, info_json_path: PathBuf },
    Playlist { playlist: PlaylistMetadata, single_video_url: Option<String> },
    MixedPost { post: UnifiedPostResult, playlist: PlaylistMetadata },
}

#[derive(Clone)]
pub struct ProbeUnifiedOpts {
    pub url: String, pub ytdlp: String, pub gallerydl: Option<String>, pub media_filter: String,
    pub cookie_file: Option<String>, pub cookie_header: Option<String>, pub proxy: Option<String>,
    pub geo_bypass: bool, pub geo_country: Option<String>, pub limit_rate: Option<String>,
}

pub fn is_login_redirect_error(msg: &str) -> bool {
    let m = msg.to_lowercase();
    ["http redirect to login page","login required","sign in to confirm you\u{2019}re not a bot","sign in to confirm you are not a bot","sign in to confirm your age","this video is only available to registered users","private video. sign in","403: forbidden","403 forbidden","http error 403","status 403","401: unauthorized","401 unauthorized","http error 401","status 401","checkpoint_required","action_blocked"].iter().any(|p| m.contains(p))
}

fn recovery_jar(ytdlp: &str, proxy: Option<&str>, opts: &ProbeUnifiedOpts) -> Option<(Option<String>, Option<String>, Option<CookieJar>)> {
    let cookie_opts = crate::config::CookieOptions { file: None, browser: Some("auto".into()) };
    match resolve_cookie_jar(&cookie_opts, Some(ytdlp), proxy) {
        Ok(Some(jar)) => {
            let header = parse_netscape_cookie_file(&jar.file_path, Some("instagram.com"));
            let file = jar.file_path.to_string_lossy().into_owned();
            Some((Some(file), if header.is_empty() { opts.cookie_header.clone() } else { Some(header) }, Some(jar)))
        }
        _ => None,
    }
}

pub async fn probe_unified(opts: &ProbeUnifiedOpts, on_status: &mut (dyn FnMut(&str) + Send)) -> Result<UnifiedProbeResult> {
    probe_unified_inner(opts, on_status, false).await
}

async fn probe_unified_inner(opts: &ProbeUnifiedOpts, on_status: &mut (dyn FnMut(&str) + Send), recovered: bool) -> Result<UnifiedProbeResult> {
    let url = opts.url.as_str();
    let mut gallery_err: Option<String> = None;

    if is_instagram_url(url) {
        on_status("Probing Instagram post via embed resolver\u{2026}");
        let ig_cookies_from_file = opts.cookie_file.as_ref().map(|f| parse_netscape_cookie_file(Path::new(f), Some("instagram.com"))).unwrap_or_default();
        let ig_cookie = if !ig_cookies_from_file.is_empty() { Some(ig_cookies_from_file) } else { opts.cookie_header.clone() };
        match resolve_instagram_media(url, ig_cookie.as_deref(), opts.proxy.as_deref()).await {
            Ok(ig) => {
                let unified: Vec<UnifiedMediaItem> = ig.items.iter().enumerate().map(|(idx, it)| UnifiedMediaItem {
                    id: format!("{}_{}", ig.post_id, idx + 1), index: idx as u32 + 1,
                    title: if ig.title.is_empty() { format!("Media {}", idx + 1) } else { format!("{} ({})", ig.title, idx + 1) },
                    kind: it.kind.clone(), engine: "instagram".into(), url: it.url.clone(),
                    ext: if it.kind == "video" { "mp4".into() } else { "jpg".into() }, width: it.width, height: it.height, duration: None, size_estimate: None,
                }).collect();
                let filtered = filter_media_items(unified, &opts.media_filter);
                if filtered.is_empty() { return Err(format!("No media items found matching the specified filter ({})", opts.media_filter)); }
                if filtered.len() == 1 && filtered[0].kind == "photo" {
                    return Ok(UnifiedProbeResult::SinglePhoto { item: filtered[0].clone(), post_title: ig.title.clone(), uploader: ig.author.clone(), jar: None });
                }
                let post = UnifiedPostResult { id: ig.post_id.clone(), title: ig.title.clone(), uploader: ig.author.clone(), webpage_url: url.to_string(), is_single: filtered.len() == 1, items: filtered };
                let playlist = post_to_playlist_metadata(&post);
                return Ok(UnifiedProbeResult::MixedPost { post, playlist });
            }
            Err(e) => { if e.contains("No media items found matching") { return Err(e); } }
        }
    }

    if is_bluesky_url(url) {
        on_status("Probing Bluesky post via AT Protocol resolver\u{2026}");
        if let Ok(bsky) = resolve_bluesky_media(url, opts.proxy.as_deref()).await {
            let unified: Vec<UnifiedMediaItem> = bsky.items.iter().enumerate().map(|(idx, it)| UnifiedMediaItem {
                id: format!("{}_{}", bsky.rkey, idx + 1), index: idx as u32 + 1,
                title: if bsky.title.is_empty() { format!("Media {}", idx + 1) } else { format!("{} ({})", bsky.title, idx + 1) },
                kind: it.kind.clone(), engine: "bluesky".into(), url: it.url.clone(), ext: it.ext.clone(), width: it.width, height: it.height, duration: None, size_estimate: None,
            }).collect();
            let filtered = filter_media_items(unified, &opts.media_filter);
            if filtered.is_empty() { return Err(format!("No media items found matching the specified filter ({})", opts.media_filter)); }
            if filtered.len() == 1 && filtered[0].kind == "photo" {
                return Ok(UnifiedProbeResult::SinglePhoto { item: filtered[0].clone(), post_title: bsky.title.clone(), uploader: Some(bsky.author.clone()), jar: None });
            }
            let post = UnifiedPostResult { id: bsky.rkey.clone(), title: bsky.title.clone(), uploader: Some(bsky.author.clone()), webpage_url: url.to_string(), is_single: filtered.len() == 1, items: filtered };
            let playlist = post_to_playlist_metadata(&post);
            return Ok(UnifiedProbeResult::MixedPost { post, playlist });
        }
    }

    if is_mixed_or_photo_platform(url) {
        let gdl_result: Result<String> = match &opts.gallerydl { Some(g) => Ok(g.clone()), None => ensure_gallery_dl(&mut *on_status).await };
        if let Ok(gdl) = gdl_result {
            on_status("Probing post items with gallery-dl\u{2026}");
            match probe_gallery_dl(&gdl, url, opts.cookie_file.as_deref(), opts.proxy.as_deref(), opts.limit_rate.as_deref()).await {
                Ok(raw_items) if !raw_items.is_empty() => {
                    let unified_post = normalize_gallery_dl_to_unified(&raw_items, url)?;
                    let filtered = filter_media_items(unified_post.items.clone(), &opts.media_filter);
                    if filtered.is_empty() { return Err(format!("No media items found matching the specified filter ({})", opts.media_filter)); }
                    if filtered.len() == 1 && filtered[0].kind == "photo" {
                        return Ok(UnifiedProbeResult::SinglePhoto { item: filtered[0].clone(), post_title: unified_post.title.clone(), uploader: unified_post.uploader.clone(), jar: None });
                    }
                    if filtered.len() == 1 && filtered[0].kind == "video" {
                        on_status("Fetching video formats with yt-dlp\u{2026}");
                        if let Ok(yt_probe) = probe(&opts.ytdlp, url, opts.cookie_file.as_deref(), opts.proxy.as_deref(), opts.geo_bypass, opts.geo_country.as_deref()).await {
                            if let ProbeResult::Single { info, info_json_path } = yt_probe {
                                return Ok(UnifiedProbeResult::SingleVideo { info, info_json_path });
                            }
                        }
                    }
                    let post = UnifiedPostResult { is_single: filtered.len() == 1, items: filtered, ..unified_post.clone() };
                    let playlist = post_to_playlist_metadata(&post);
                    return Ok(UnifiedProbeResult::MixedPost { post, playlist });
                }
                Ok(_) => {}
                Err(e) => {
                    if e.contains("No media items found matching") { return Err(e); }
                    gallery_err = Some(e.clone());
                    if opts.cookie_file.is_none() && !recovered && is_login_redirect_error(&e) {
                        on_status("Login required: auto-detecting browser session to retry\u{2026}");
                        if let Some((file, header, _jar)) = recovery_jar(&opts.ytdlp, opts.proxy.as_deref(), opts) {
                            let mut retry = opts.clone();
                            retry.cookie_file = file.or(opts.cookie_file.clone());
                            retry.cookie_header = header.or(opts.cookie_header.clone());
                            return Box::pin(probe_unified_inner(&retry, on_status, true)).await;
                        }
                    }
                }
            }
        }
    }

    on_status("fetching video info\u{2026}");
    match probe(&opts.ytdlp, url, opts.cookie_file.as_deref(), opts.proxy.as_deref(), opts.geo_bypass, opts.geo_country.as_deref()).await {
        Ok(yt_probe) => {
            match yt_probe {
                ProbeResult::Playlist { playlist, single_video_url } => {
                    if opts.media_filter == "photos" { return Err("No photos found in video playlist (--photos-only specified)".into()); }
                    let mut pl = playlist;
                    for e in &mut pl.valid_entries { e.completed = get_completed_download(Some(&e.url), Some(&e.id)).is_some(); }
                    Ok(UnifiedProbeResult::Playlist { playlist: pl, single_video_url })
                }
                ProbeResult::Single { info, info_json_path } => {
                    if opts.media_filter == "photos" { return Err("No photos found in video link (--photos-only specified)".into()); }
                    Ok(UnifiedProbeResult::SingleVideo { info, info_json_path })
                }
            }
        }
        Err(yt_err) => {
            if yt_err.contains("No photos found") { return Err(yt_err); }
            if let Some(ge) = &gallery_err { if ge.contains("gallery-dl extraction aborted") { return Err(ge.clone()); } }
            if opts.cookie_file.is_none() && !recovered && is_login_redirect_error(&yt_err) {
                on_status("Login required: auto-detecting browser session to retry\u{2026}");
                if let Some((file, header, _jar)) = recovery_jar(&opts.ytdlp, opts.proxy.as_deref(), opts) {
                    let mut retry = opts.clone();
                    retry.cookie_file = file.or(opts.cookie_file.clone());
                    retry.cookie_header = header.or(opts.cookie_header.clone());
                    return Box::pin(probe_unified_inner(&retry, on_status, true)).await;
                }
            }
            if !is_mixed_or_photo_platform(url) {
                let gdl = match &opts.gallerydl { Some(g) => Ok(g.clone()), None => ensure_gallery_dl(&mut *on_status).await };
                if let Ok(gdl) = gdl {
                    on_status("Probing post items with gallery-dl\u{2026}");
                    if let Ok(raw_items) = probe_gallery_dl(&gdl, url, opts.cookie_file.as_deref(), opts.proxy.as_deref(), opts.limit_rate.as_deref()).await {
                        if !raw_items.is_empty() {
                            let unified_post = normalize_gallery_dl_to_unified(&raw_items, url)?;
                            let filtered = filter_media_items(unified_post.items.clone(), &opts.media_filter);
                            if filtered.is_empty() { return Err(format!("No media items found matching the specified filter ({})", opts.media_filter)); }
                            if filtered.len() == 1 && filtered[0].kind == "photo" {
                                return Ok(UnifiedProbeResult::SinglePhoto { item: filtered[0].clone(), post_title: unified_post.title.clone(), uploader: unified_post.uploader.clone(), jar: None });
                            }
                            let post = UnifiedPostResult { is_single: filtered.len() == 1, items: filtered, ..unified_post.clone() };
                            let playlist = post_to_playlist_metadata(&post);
                            return Ok(UnifiedProbeResult::MixedPost { post, playlist });
                        }
                    }
                }
            }
            Err(yt_err)
        }
    }
}

pub struct DownloadItemOpts {
    pub item: PlaylistEntry, pub dest_dir: PathBuf, pub filename: Option<String>, pub total_count: Option<u32>,
    pub ytdlp: String, pub gallerydl: Option<String>, pub ffmpeg_location: Option<String>,
    pub choice: DownloadChoice, pub subtitles: Option<SubtitleOptions>, pub thumbnail: Option<ThumbnailOptions>, pub metadata: Option<MetadataOptions>,
    pub cookie_file: Option<String>, pub cookie_header: Option<String>, pub skip_existing: bool, pub force: bool,
    pub time: Option<String>, pub proxy: Option<String>, pub geo_bypass: bool, pub geo_country: Option<String>, pub limit_rate: Option<String>,
    pub sponsorblock: bool, pub sponsorblock_remove: Option<String>, pub output_template: Option<String>,
}

fn template_vars(title: &str, id: &str, index: u32, ext: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    m.insert("title".into(), title.to_string()); m.insert("id".into(), id.to_string());
    m.insert("index".into(), format!("{}", index)); m.insert("playlist_index".into(), format!("{}", index));
    m.insert("ext".into(), ext.to_string());
    m
}

pub async fn download_unified_item(opts: &DownloadItemOpts, on_progress: &mut (dyn FnMut(DownloadProgress) + Send), on_processing: &mut (dyn FnMut() + Send), cancelled: Option<Arc<AtomicBool>>) -> Result<String> {
    let item = &opts.item;
    if !opts.force && opts.skip_existing {
        if let Some(existing) = get_completed_download(Some(&item.url), Some(&item.id)) { return Ok(existing.output_path); }
    }
    let downloaded_path: String;
    let kind = item.kind.as_deref().unwrap_or("video");
    let engine = item.engine.as_deref().unwrap_or("");
    let total = opts.total_count.unwrap_or_else(|| std::cmp::max(item.index, 1));

    if engine == "instagram" || is_instagram_cdn_url(&item.url) {
        let final_ext = sanitize_extension(item.ext.as_deref().unwrap_or(""), if kind == "video" { "mp4" } else { "jpg" });
        let final_filename = match &opts.filename { Some(f) => f.clone(), None => match &opts.output_template {
            Some(t) => render_output_template(t, &template_vars(&item.title, &item.id, item.index, &final_ext), item.index),
            None => format_track_filename(item.index, total, &item.title, &final_ext),
        }};
        let out_path = assert_contained_path(&opts.dest_dir, &opts.dest_dir.join(&final_filename), false)?;
        if let Some(parent) = out_path.parent() { let _ = tokio::fs::create_dir_all(parent).await; }
        let ig_from_file = opts.cookie_file.as_ref().map(|f| parse_netscape_cookie_file(Path::new(f), Some("instagram.com"))).unwrap_or_default();
        let ig_cookie = if !ig_from_file.is_empty() { Some(ig_from_file) } else { opts.cookie_header.clone() };
        let ig_item = InstagramMediaItem { url: item.url.clone(), kind: if kind == "photo" { "photo".into() } else { "video".into() }, width: None, height: None };
        let idx = item.index; let tot = opts.total_count.unwrap_or(1);
        download_instagram_item(&ig_item, &out_path, ig_cookie.as_deref(), opts.proxy.as_deref(), &mut |downloaded, total_bytes| {
            on_progress(DownloadProgress { downloaded_bytes: downloaded as f64, total_bytes: total_bytes.map(|t| t as f64), speed: None, eta: None, part: idx, total_parts: tot });
        }).await?;
        downloaded_path = out_path.to_string_lossy().into_owned();
    } else if (engine == "bluesky" || is_bluesky_cdn_url(&item.url)) && !(kind == "video" && item.url.contains(".m3u8") && opts.proxy.as_ref().map(|p| !p.starts_with("http://") || p.contains("://") && p.split('@').count() > 1 && regex::Regex::new(r"://[^/@]+@").unwrap().is_match(p)).unwrap_or(false)) {
        let final_ext = sanitize_extension(item.ext.as_deref().unwrap_or(""), if kind == "video" { "mp4" } else { "jpg" });
        let final_filename = match &opts.filename { Some(f) => f.clone(), None => match &opts.output_template {
            Some(t) => render_output_template(t, &template_vars(&item.title, &item.id, item.index, &final_ext), item.index),
            None => format_track_filename(item.index, total, &item.title, &final_ext),
        }};
        let out_path = assert_contained_path(&opts.dest_dir, &opts.dest_dir.join(&final_filename), false)?;
        if let Some(parent) = out_path.parent() { let _ = tokio::fs::create_dir_all(parent).await; }
        let b_item = BlueskyMediaItem { url: item.url.clone(), kind: if kind == "video" { "video".into() } else { "photo".into() }, ext: final_ext.clone(), width: None, height: None, alt: None };
        let idx = item.index; let tot = opts.total_count.unwrap_or(1);
        download_bluesky_item(&b_item, &out_path, opts.ffmpeg_location.as_deref(), opts.proxy.as_deref(), &mut |downloaded, total_bytes| {
            on_progress(DownloadProgress { downloaded_bytes: downloaded as f64, total_bytes: total_bytes.map(|t| t as f64), speed: None, eta: None, part: idx, total_parts: tot });
        }).await?;
        downloaded_path = out_path.to_string_lossy().into_owned();
    } else if kind == "photo" {
        let ext = sanitize_extension(item.ext.as_deref().unwrap_or("jpg"), "jpg");
        let resolved_filename = match &opts.filename { Some(f) => f.clone(), None => match &opts.output_template {
            Some(t) => render_output_template(t, &template_vars(&item.title, &item.id, item.index, &ext), item.index),
            None => format_track_filename(item.index, total, &item.title, &ext),
        }};
        assert_contained_path(&opts.dest_dir, &opts.dest_dir.join(&resolved_filename), false)?;
        let gdl = match &opts.gallerydl { Some(g) => g.clone(), None => ensure_gallery_dl(&mut |_| {}).await? };
        downloaded_path = download_photo_item(&gdl, &item.url, &opts.dest_dir, Some(&resolved_filename), opts.cookie_file.as_deref(), opts.proxy.as_deref(), opts.limit_rate.as_deref(), None).await?;
    } else {
        let escaped_title = item.title.replace('%', "%%");
        let resolved_filename = match &opts.filename { Some(f) => f.clone(), None => match &opts.output_template {
            Some(t) => if Path::new(t).is_absolute() { t.clone() } else { assert_contained_path(&opts.dest_dir, &opts.dest_dir.join(t), false)?.to_string_lossy().into_owned() },
            None => assert_contained_path(&opts.dest_dir, &opts.dest_dir.join(format_track_filename(item.index, total, &escaped_title, "%(ext)s")), false)?.to_string_lossy().into_owned(),
        }};
        let section = opts.time.as_ref().and_then(|t| normalize_to_ytdlp_section(t));
        let dl_opts = crate::ytdlp::DownloadOpts {
            ytdlp: opts.ytdlp.clone(), ffmpeg_location: opts.ffmpeg_location.clone(), has_ffmpeg: None,
            url: item.url.clone(), info_json_path: None, choice: opts.choice.clone(), out_dir: opts.dest_dir.clone(),
            output_template: Some(resolved_filename), subtitles: opts.subtitles.clone(), thumbnail: opts.thumbnail.clone(), metadata: opts.metadata.clone(),
            cookie_file: opts.cookie_file.clone(), section, proxy: opts.proxy.clone(), geo_bypass: opts.geo_bypass, geo_country: opts.geo_country.clone(),
            limit_rate: opts.limit_rate.clone(), sponsorblock: opts.sponsorblock, sponsorblock_remove: opts.sponsorblock_remove.clone(),
        };
        downloaded_path = download(&dl_opts, on_progress, on_processing, cancelled).await?;
    }

    let platform = detect_platform(&item.url).key;
    let platform = if platform.is_empty() || platform == "unknown" { if engine.is_empty() { "ytdlp".to_string() } else { engine.to_string() } } else { platform };
    record_download_with_stat(LedgerEntry {
        media_id: if item.id.is_empty() { Path::new(&downloaded_path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() } else { item.id.clone() },
        platform, url: item.url.clone(), title: item.title.clone(), output_path: downloaded_path.clone(),
        file_size_bytes: None, format: Some(opts.choice.label.clone()), completed_at: String::new(),
    });
    Ok(downloaded_path)
}
