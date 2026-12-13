
use crate::args::{AudioFormat, FormatMode, MetadataOptions, SubtitleOptions, ThumbnailOptions, VideoFormat};
use crate::clipboard::read_clipboard;
use crate::dispatcher::{download_unified_item, probe_unified, DownloadItemOpts, ProbeUnifiedOpts, UnifiedProbeResult};
use crate::format::{format_bytes, format_duration, format_eta, format_speed, shorten_path, truncate, wrap_text};
use crate::format_cycle::{get_next_audio_format, get_next_video_format};
use crate::history::{add_to_history, load_history};
use crate::ledger::{get_completed_download, record_download_with_stat, LedgerEntry};
use crate::platforms::{detect_platform, is_probably_url, open_browser, reveal_in_file_manager};
use crate::playlist::{build_quality_tier_args, resolve_playlist_dir, sanitize_extension, sanitize_filename, PlaylistEntry, PlaylistMetadata, QualityTier};
use crate::sanitizer::sanitize_error_message;
use crate::theme::{theme_for, Theme, ThemeMode, BRAND_COLOR};
use crate::time::normalize_to_ytdlp_section;
use crate::util::{home_dir, Result};
use crate::ytdlp::{build_choices, cleanup_info_json, download, ensure_yt_dlp, find_ffmpeg, DownloadChoice, DownloadOpts, DownloadProgress, VideoInfo};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::ExecutableCommand;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Alignment, Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Gauge, Paragraph};
use ratatui::Terminal;
use std::io::{stdout, Stdout};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct AppConfig {
    pub initial_url: Option<String>, pub clipboard_url: Option<String>, pub theme_mode: ThemeMode,
    pub auto_select: Option<FormatMode>, pub out_dir: PathBuf, pub version: String,
    pub subtitles: Option<SubtitleOptions>, pub thumbnail: Option<ThumbnailOptions>, pub metadata: Option<MetadataOptions>,
    pub audio_format: Option<AudioFormat>, pub video_format: Option<VideoFormat>, pub media_filter: String,
    pub cookie_file: Option<String>, pub cookie_header: Option<String>, pub skip_existing: bool, pub force: bool,
    pub time: Option<String>, pub proxy: Option<String>, pub geo_bypass: bool, pub geo_country: Option<String>,
    pub limit_rate: Option<String>, pub sponsorblock: bool, pub sponsorblock_remove: Option<String>,
    pub output_template: Option<String>, pub concurrency: Option<u64>,
}

enum Phase {
    Input, Probing { status: String }, Picking,
    ConfirmOverwrite { existing_path: String, choice: DownloadChoice },
    Downloading { label: String, kind: String, title: String, progress: Option<DownloadProgress>, processing: bool, refreshing: bool },
    PlaylistScope { playlist: PlaylistMetadata, single_video_url: Option<String>, highlight: usize },
    PlaylistItems { playlist: PlaylistMetadata, selected: Vec<bool>, cursor: usize, single_video_url: Option<String> },
    PlaylistQuality { playlist: PlaylistMetadata, selected_entries: Vec<PlaylistEntry>, highlight: usize, single_video_url: Option<String> },
    PlaylistDownloading { title: String, total: usize, current: usize, succeeded: u32, skipped: u32, current_title: String, progress: Option<DownloadProgress>, processing: bool, warning: Option<String>, has_photos: bool },
    PlaylistDone { title: String, count: u32, skipped: u32, dir: String, has_photos: bool },
    Done { filepath: String },
    Error { message: String },
}

enum ProbeOutcome {
    SinglePhoto { item: crate::dispatcher::UnifiedMediaItem, post_title: String },
    SingleVideo { info: VideoInfo, info_json_path: PathBuf },
    Batch { playlist: PlaylistMetadata, mixed: bool, single_video_url: Option<String> },
}

enum AppEvent {
    ProbeStatus(String),
    ProbeDone(crate::util::Result<ProbeOutcome>),
    Progress(DownloadProgress),
    Processing,
    Refreshing,
    DownloadDone(crate::util::Result<String>, Option<String>),
    BatchProgress(DownloadProgress),
    BatchProcessing,
    BatchItemStart(usize, String),
    BatchItemDone(usize, bool, Option<String>),
    BatchFinished(u32, u32, String, String),
}

fn hex_color(hex: &str) -> Color {
    let h = hex.trim_start_matches('#');
    if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(0);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(0);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(0);
        Color::Rgb(r, g, b)
    } else { Color::Reset }
}

#[derive(Clone)]
enum ClickAction { SubmitInput, OpenRelease, OpenIgect, PasteClipboard, PickChoice(usize), Hint(String), DoneAnother, RevealDone, CancelArea }
#[derive(Clone)]
struct ClickZone { row: u16, x0: u16, x1: u16, action: ClickAction }

struct App {
    cfg: AppConfig,
    theme_mode: ThemeMode,
    phase: Phase,
    input: String,
    cursor: usize,
    history: Vec<String>,
    history_idx: Option<usize>,
    warning: Option<String>,
    current_url: String,
    platform_label: String,
    info: Option<VideoInfo>,
    info_json_path: Option<PathBuf>,
    choices: Vec<DownloadChoice>,
    highlight: usize,
    subtitles: Option<SubtitleOptions>,
    thumbnail: Option<ThumbnailOptions>,
    audio_format: AudioFormat,
    video_format: VideoFormat,
    ytdlp: String,
    tx: mpsc::UnboundedSender<AppEvent>,
    task: Option<tokio::task::JoinHandle<()>>,
    cancelled: Arc<AtomicBool>,
    outcome: Option<String>,
    input_anchor: Option<usize>,
    input_offset: usize,
    input_draft: String,
    started_at: Instant,
    click_zones: Vec<ClickZone>,
    should_quit: bool,
}

const QUALITY_TIERS: [QualityTier; 4] = [QualityTier::Best, QualityTier::H1080p, QualityTier::H720p, QualityTier::Mp3];

impl App {
    fn theme(&self) -> Theme { theme_for(self.theme_mode) }
    fn reset_to_input(&mut self) {
        self.phase = Phase::Input;
        self.input.clear(); self.cursor = 0; self.info = None; self.choices.clear(); self.info_json_path = None; self.warning = None; self.input_anchor = None; self.history_idx = None; self.input_draft.clear();
    }
    fn cancel_run(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(t) = self.task.take() { t.abort(); }
        self.cancelled = Arc::new(AtomicBool::new(false));
        self.reset_to_input();
        self.input = self.current_url.clone();
        self.cursor = self.input.chars().count();
    }
    fn start_probe(&mut self, url: String) {
        self.current_url = url.clone();
        self.platform_label = detect_platform(&url).label;
        self.cancelled = Arc::new(AtomicBool::new(false));
        self.phase = Phase::Probing { status: "warming up\u{2026}".into() };
        let tx = self.tx.clone();
        let cfg = self.cfg.clone();
        let existing_tx = tx.clone();
        self.task = Some(tokio::spawn(async move {
            let ytdlp_res = ensure_yt_dlp(&mut |s| { let _ = existing_tx.send(AppEvent::ProbeStatus(s.to_string())); }).await;
            let ytdlp = match ytdlp_res { Ok(y) => y, Err(e) => { let _ = tx.send(AppEvent::ProbeDone(Err(e))); return; } };
            let _ = tx.send(AppEvent::ProbeStatus("fetching media info\u{2026}".into()));
            let probe_opts = ProbeUnifiedOpts { url: url.clone(), ytdlp: ytdlp.clone(), gallerydl: None, media_filter: cfg.media_filter.clone(), cookie_file: cfg.cookie_file.clone(), cookie_header: cfg.cookie_header.clone(), proxy: cfg.proxy.clone(), geo_bypass: cfg.geo_bypass, geo_country: cfg.geo_country.clone(), limit_rate: cfg.limit_rate.clone() };
            let tx2 = tx.clone();
            let result = probe_unified(&probe_opts, &mut |s| { let _ = tx2.send(AppEvent::ProbeStatus(s.to_string())); }).await;
            let outcome = result.map(|r| match r {
                UnifiedProbeResult::SinglePhoto { item, post_title, .. } => ProbeOutcome::SinglePhoto { item, post_title },
                UnifiedProbeResult::SingleVideo { info, info_json_path } => ProbeOutcome::SingleVideo { info, info_json_path },
                UnifiedProbeResult::Playlist { playlist, single_video_url } => ProbeOutcome::Batch { playlist, mixed: false, single_video_url },
                UnifiedProbeResult::MixedPost { playlist, .. } => ProbeOutcome::Batch { playlist, mixed: true, single_video_url: None },
            }).map_err(|e| sanitize_error_message(&e));
            let _ = tx.send(AppEvent::ProbeDone(outcome));
        }));
    }
    fn rebuild_choices(&mut self) {
        if let Some(info) = self.info.clone() {
            self.choices = build_choices(&info, Some(self.audio_format), Some(self.video_format));
            if self.highlight >= self.choices.len() { self.highlight = 0; }
        }
    }
    fn start_single_download(&mut self, choice: DownloadChoice, url: String, info_json: Option<PathBuf>, force_override: bool) {
        self.cancelled = Arc::new(AtomicBool::new(false));
        let cancelled = self.cancelled.clone();
        let title = self.info.as_ref().map(|i| i.title.clone()).unwrap_or_default();
        self.phase = Phase::Downloading { label: choice.label.clone(), kind: choice.kind.clone(), title: title.clone(), progress: None, processing: false, refreshing: false };
        let tx = self.tx.clone();
        let cfg = self.cfg.clone();
        let info_clone = self.info.clone();
        let subs = self.subtitles.clone(); let thumb = self.thumbnail.clone(); let meta = self.cfg.metadata.clone();
        self.task = Some(tokio::spawn(async move {
            let result: crate::util::Result<String> = async {
                if cfg.skip_existing && !(force_override || cfg.force) {
                    if let Some(existing) = get_completed_download(Some(&url), info_clone.as_ref().and_then(|i| i.id.as_deref())) {
                        return Ok(existing.output_path);
                    }
                }
                let _ = tokio::fs::create_dir_all(&cfg.out_dir).await;
                let ytdlp = ensure_yt_dlp(&mut |_| {}).await?;
                let ffmpeg_location = find_ffmpeg().await;
                let section = cfg.time.as_ref().and_then(|t| normalize_to_ytdlp_section(t));
                let template = cfg.output_template.as_ref().map(|t| if PathBuf::from(t).is_absolute() { t.clone() } else { cfg.out_dir.join(t).to_string_lossy().into_owned() });
                let dl = DownloadOpts { ytdlp, ffmpeg_location, has_ffmpeg: None, url: url.clone(), info_json_path: info_json.clone(), choice: choice.clone(), out_dir: cfg.out_dir.clone(), output_template: template, subtitles: subs, thumbnail: thumb, metadata: meta, cookie_file: cfg.cookie_file.clone(), section, proxy: cfg.proxy.clone(), geo_bypass: cfg.geo_bypass, geo_country: cfg.geo_country.clone(), limit_rate: cfg.limit_rate.clone(), sponsorblock: cfg.sponsorblock, sponsorblock_remove: cfg.sponsorblock_remove.clone() };
                let txp = tx.clone(); let txproc = tx.clone();
                let first = download(&dl, &mut |p| { let _ = txp.send(AppEvent::Progress(p)); }, &mut || { let _ = txproc.send(AppEvent::Processing); }, Some(cancelled.clone())).await;
                let filepath = match first {
                    Ok(f) => f,
                    Err(e) => {
                        if cancelled.load(Ordering::SeqCst) || info_json.is_none() { return Err(e); }
                        let _ = tx.send(AppEvent::Refreshing);
                        let mut dl2 = dl.clone();
                        dl2.info_json_path = None;
                        download(&dl2, &mut |p| { let _ = txp.send(AppEvent::Progress(p)); }, &mut || { let _ = txproc.send(AppEvent::Processing); }, Some(cancelled.clone())).await?
                    }
                };
                if let Some(info) = &info_clone {
                    let platform = detect_platform(&url).key;
                    record_download_with_stat(LedgerEntry { media_id: info.id.clone().unwrap_or_else(|| PathBuf::from(&filepath).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()), platform: if platform.is_empty() { info.extractor.clone().unwrap_or_else(|| "yt-dlp".into()) } else { platform }, url: url.clone(), title: if info.title.is_empty() { filepath.clone() } else { info.title.clone() }, output_path: filepath.clone(), file_size_bytes: None, format: Some(choice.label.clone()), completed_at: String::new() });
                }
                Ok(filepath)
            }.await;
            if let Some(p) = &info_json { cleanup_info_json(Some(p)).await; }
            let _ = tx.send(AppEvent::DownloadDone(result, Some(url)));
        }));
    }
    fn start_photo_download(&mut self, item: crate::dispatcher::UnifiedMediaItem, post_title: String) {
        self.cancelled = Arc::new(AtomicBool::new(false));
        let ext = sanitize_extension(&item.ext, "jpg");
        let filename = format!("{}.{}", sanitize_filename(&post_title), ext);
        self.phase = Phase::Downloading { label: "original photo".into(), kind: "photo".into(), title: post_title.clone(), progress: None, processing: false, refreshing: false };
        let tx = self.tx.clone(); let cfg = self.cfg.clone();
        let entry = PlaylistEntry { id: item.id.clone(), title: post_title.clone(), url: item.url.clone(), duration: None, index: 1, kind: Some("photo".into()), ext: Some(ext), engine: Some(item.engine.clone()), completed: false };
        self.task = Some(tokio::spawn(async move {
            let ytdlp = ensure_yt_dlp(&mut |_| {}).await.unwrap_or_else(|_| "yt-dlp".into());
            let txp = tx.clone();
            let result = download_unified_item(&DownloadItemOpts { item: entry, dest_dir: cfg.out_dir.clone(), filename: Some(filename), total_count: None, ytdlp, gallerydl: None, ffmpeg_location: None, choice: DownloadChoice { label: "original photo".into(), kind: "photo".into(), args: vec![] }, subtitles: None, thumbnail: None, metadata: None, cookie_file: cfg.cookie_file.clone(), cookie_header: cfg.cookie_header.clone(), skip_existing: cfg.skip_existing, force: cfg.force, time: cfg.time.clone(), proxy: cfg.proxy.clone(), geo_bypass: cfg.geo_bypass, geo_country: cfg.geo_country.clone(), limit_rate: cfg.limit_rate.clone(), sponsorblock: cfg.sponsorblock, sponsorblock_remove: cfg.sponsorblock_remove.clone(), output_template: cfg.output_template.clone() }, &mut |p| { let _ = txp.send(AppEvent::Progress(p)); }, &mut || {}, None).await;
            let _ = tx.send(AppEvent::DownloadDone(result.map_err(|e| e), None));
        }));
    }
    fn start_batch(&mut self, playlist: PlaylistMetadata, queue: Vec<PlaylistEntry>, tier: QualityTier) {
        self.cancelled = Arc::new(AtomicBool::new(false));
        let cancelled = self.cancelled.clone();
        self.phase = Phase::PlaylistDownloading { title: playlist.title.clone(), total: queue.len(), current: 0, succeeded: 0, skipped: 0, current_title: String::new(), progress: None, processing: false, warning: None, has_photos: queue.iter().any(|e| e.kind.as_deref() == Some("photo")) };
        let tx = self.tx.clone(); let cfg = self.cfg.clone();
        let subs = self.subtitles.clone(); let thumb = self.thumbnail.clone();
        self.task = Some(tokio::spawn(async move {
            let dir = match resolve_playlist_dir(&cfg.out_dir, &playlist.title) { Ok(d) => d, Err(e) => { let _ = tx.send(AppEvent::BatchFinished(0, queue.len() as u32, String::new(), e)); return; } };
            let _ = tokio::fs::create_dir_all(&dir).await;
            let ytdlp = match ensure_yt_dlp(&mut |_| {}).await { Ok(y) => y, Err(e) => { let _ = tx.send(AppEvent::BatchFinished(0, queue.len() as u32, String::new(), e)); return; } };
            let ffmpeg_location = find_ffmpeg().await;
            let choice = DownloadChoice { label: if tier == QualityTier::Mp3 { format!("audio ({})", cfg.audio_format.map(|f| f.as_str()).unwrap_or("mp3")) } else { tier.as_str().to_string() }, kind: if tier == QualityTier::Mp3 { "audio".into() } else { "video".into() }, args: build_quality_tier_args(tier, cfg.audio_format.map(|f| f.as_str()), cfg.video_format.map(|f| f.as_str())) };
            let mut succeeded = 0u32; let mut skipped = 0u32;
            for (i, entry) in queue.iter().cloned().enumerate() {
                if cancelled.load(Ordering::SeqCst) { break; }
                let _ = tx.send(AppEvent::BatchItemStart(i, entry.title.clone()));
                let txp = tx.clone(); let txproc = tx.clone();
                let dl = DownloadItemOpts { item: entry.clone(), dest_dir: dir.clone(), filename: None, total_count: Some(queue.len() as u32), ytdlp: ytdlp.clone(), gallerydl: None, ffmpeg_location: ffmpeg_location.clone(), choice: choice.clone(), subtitles: if subs.as_ref().map(|s| s.enabled).unwrap_or(false) { subs.clone() } else { None }, thumbnail: if thumb.as_ref().map(|t| t.enabled).unwrap_or(false) { thumb.clone() } else { None }, metadata: cfg.metadata.clone(), cookie_file: cfg.cookie_file.clone(), cookie_header: cfg.cookie_header.clone(), skip_existing: cfg.skip_existing, force: cfg.force, time: cfg.time.clone(), proxy: cfg.proxy.clone(), geo_bypass: cfg.geo_bypass, geo_country: cfg.geo_country.clone(), limit_rate: cfg.limit_rate.clone(), sponsorblock: cfg.sponsorblock, sponsorblock_remove: cfg.sponsorblock_remove.clone(), output_template: cfg.output_template.clone() };
                match download_unified_item(&dl, &mut |p| { let _ = txp.send(AppEvent::BatchProgress(p)); }, &mut || { let _ = txproc.send(AppEvent::BatchProcessing); }, Some(cancelled.clone())).await {
                    Ok(_) => { succeeded += 1; let _ = tx.send(AppEvent::BatchItemDone(i, true, None)); }
                    Err(e) => { skipped += 1; let _ = tx.send(AppEvent::BatchItemDone(i, false, Some(format!("{}: {}", entry.title, sanitize_error_message(&e))))); }
                }
            }
            let _ = tx.send(AppEvent::BatchFinished(succeeded, skipped, playlist.title.clone(), dir.to_string_lossy().into_owned()));
        }));
    }
    fn handle_probe_done(&mut self, result: crate::util::Result<ProbeOutcome>) {
        match result {
            Err(e) => {
                self.phase = if self.cfg.auto_select.is_some() { Phase::Error { message: e } } else { Phase::Error { message: e } };
            }
            Ok(ProbeOutcome::SinglePhoto { item, post_title }) => { self.start_photo_download(item, post_title); }
            Ok(ProbeOutcome::SingleVideo { info, info_json_path }) => {
                self.info = Some(info);
                self.info_json_path = Some(info_json_path);
                self.rebuild_choices();
                self.highlight = 0;
                if let Some(auto) = self.cfg.auto_select {
                    let picked = if auto == FormatMode::Mp3 { self.choices.iter().find(|c| c.kind == "audio").cloned().or_else(|| self.choices.last().cloned()) } else { self.choices.iter().find(|c| c.kind == "video").cloned().or_else(|| self.choices.first().cloned()) };
                    if let Some(choice) = picked {
                        let url = self.current_url.clone(); let ij = self.info_json_path.clone();
                        self.start_single_download(choice, url, ij, false);
                        return;
                    }
                }
                self.phase = Phase::Picking;
            }
            Ok(ProbeOutcome::Batch { playlist, mixed, single_video_url }) => {
                if mixed {
                    if self.cfg.auto_select.is_some() {
                        let entries = playlist.valid_entries.clone();
                        self.start_batch(playlist, entries, QualityTier::Best);
                    } else {
                        let selected: Vec<bool> = playlist.valid_entries.iter().map(|e| !e.completed).collect();
                        self.phase = Phase::PlaylistItems { playlist, selected, cursor: 0, single_video_url: None };
                    }
                } else if self.cfg.auto_select.is_some() {
                    let tier = match self.cfg.auto_select.unwrap() { FormatMode::Best => QualityTier::Best, FormatMode::Mp3 => QualityTier::Mp3 };
                    let entries = playlist.valid_entries.clone();
                    self.start_batch(playlist, entries, tier);
                } else {
                    self.phase = Phase::PlaylistScope { playlist, single_video_url, highlight: 0 };
                }
            }
        }
    }
    fn handle_download_done(&mut self, result: crate::util::Result<String>, url: Option<String>) {
        match result {
            Ok(fp) => {
                self.outcome = Some(fp.clone());
                if let Some(u) = url { self.history = add_to_history(&u); }
                self.phase = Phase::Done { filepath: fp };
            }
            Err(e) => {
                if self.cancelled.load(Ordering::SeqCst) { return; }
                self.phase = Phase::Error { message: sanitize_error_message(&e) };
            }
        }
    }
    fn submit_input(&mut self) {
        let trimmed = self.input.trim().to_string();
        if !is_probably_url(&trimmed) {
            self.warning = Some("that doesn\u{2019}t look like a link \u{2014} paste a full url".into());
            return;
        }
        self.warning = None;
        self.start_probe(trimmed);
    }
    fn pick_choice(&mut self, idx: usize) {
        let choice = match self.choices.get(idx) { Some(c) => c.clone(), None => return };
        if !self.cfg.force && !self.cfg.skip_existing {
            if let Some(existing) = get_completed_download(Some(&self.current_url), self.info.as_ref().and_then(|i| i.id.as_deref())) {
                self.phase = Phase::ConfirmOverwrite { existing_path: existing.output_path, choice };
                return;
            }
        }
        let url = self.current_url.clone(); let ij = self.info_json_path.clone();
        self.start_single_download(choice, url, ij, false);
    }
}

fn brand_style(theme: &Theme) -> Style {
    match &theme.primary { Some(p) => Style::default().fg(hex_color(p)).add_modifier(Modifier::BOLD), None => Style::default().fg(hex_color(BRAND_COLOR)).add_modifier(Modifier::BOLD) }
}
fn primary_style(theme: &Theme) -> Style { match &theme.primary { Some(p) => Style::default().fg(hex_color(p)), None => Style::default() } }
fn gray_style(theme: &Theme) -> Style { match &theme.gray { Some(g) => Style::default().fg(hex_color(g)), None => Style::default().add_modifier(Modifier::DIM) } }


const LOGO_ART: [&str; 3] = [
    "█▀█ █▀█ █▀▀ █▀▄█  █▀█ █▀▄▀█ █▀▄█ ▀█▀",
    "█ ▓ █▀▓ █▀▓ █  ▓  █ ▓ █ ▓ █ █  ▓  ▓ ",
    "▀▀▀ ▀   ▀▀▀ ▀  ▀  ▀▀▀ ▀   ▀ ▀  ▀ ▀▀▀",
];
const TAGLINE: &str = "grab any video. paste. download. done.";
const DOWNLOAD_BUTTON: &str = "download";
const SPINNER_FRAMES: [char; 10] = ['⠋','⠙','⠹','⠸','⠼','⠴','⠦','⠧','⠇','⠏'];

fn spinner_char(app: &App) -> char {
    let idx = (app.started_at.elapsed().as_millis() / 80) as usize % SPINNER_FRAMES.len();
    SPINNER_FRAMES[idx]
}

fn logo_lines(app: &App, theme: &Theme) -> Vec<Line<'static>> {
    let elapsed = app.started_at.elapsed().as_millis() as i64;
    let brand = Style::default().fg(hex_color(BRAND_COLOR));
    let gray = gray_style(theme);
    let mut out = Vec::new();
    for row in LOGO_ART.iter() {
        let mut spans: Vec<Span<'static>> = Vec::new();
        for (col, ch) in row.chars().enumerate() {
            let delay = col as i64 * 22;
            let dt = elapsed - delay;
            let (out_ch, style) = if ch == ' ' || elapsed >= 900 {
                (ch.to_string(), brand)
            } else if dt < 0 {
                (" ".to_string(), brand)
            } else if dt < 110 {
                (if ch == '▀' || ch == '▄' { ch.to_string() } else { "░".to_string() }, gray)
            } else if dt < 220 {
                (if ch == '▀' || ch == '▄' { ch.to_string() } else { "▒".to_string() }, gray)
            } else {
                (ch.to_string(), brand)
            };
            spans.push(Span::styled(out_ch, style));
        }
        out.push(Line::from(spans));
    }
    out
}

fn choice_label(choice: &DownloadChoice) -> String {
    if choice.kind == "audio" { format!("♪ {}", choice.label) }
    else if choice.kind == "photo" { format!("📷 {}", choice.label) }
    else { format!("▶ {}", choice.label) }
}

fn progress_bar_line(ratio: f64, width: usize, show_percent: bool, theme: &Theme) -> Line<'static> {
    let clamped = ratio.clamp(0.0, 1.0);
    let pct = (clamped * 100.0).round() as i64;
    let label = if show_percent { format!(" {:>3}%", pct) } else { String::new() };
    let bar_width = if show_percent { width.saturating_sub(label.chars().count()).max(1) } else { width.max(1) };
    let filled = ((clamped * bar_width as f64).round() as usize).min(bar_width);
    let mut spans = vec![
        Span::styled("█".repeat(filled), primary_style(theme)),
        Span::styled("░".repeat(bar_width - filled), gray_style(theme)),
    ];
    if show_percent { spans.push(Span::styled(label, primary_style(theme))); }
    Line::from(spans)
}

fn pad_line_to(line: Line<'static>, target: usize) -> Line<'static> {
    let w = line.width();
    if w >= target { return line; }
    let mut spans = line.spans;
    spans.push(Span::raw(" ".repeat(target - w)));
    Line::from(spans)
}

fn panel_lines(title: &str, width: usize, content: Vec<Line<'static>>, theme: &Theme) -> Vec<Line<'static>> {
    let width = width.max(10);
    let inner = width - 2;
    let tail = inner.saturating_sub(title.chars().count() + 3);
    let mut out = Vec::new();
    out.push(Line::from(vec![
        Span::styled("╭─ ", gray_style(theme)),
        Span::styled(title.to_string(), primary_style(theme)),
        Span::styled(format!(" {}{}", "─".repeat(tail), "╮"), gray_style(theme)),
    ]));
    let content_w = width.saturating_sub(6);
    for line in content {
        let mut spans = vec![Span::styled("│", gray_style(theme)), Span::raw("  ")];
        spans.extend(line.spans);
        let mid = pad_line_to(Line::from(spans), 3 + content_w);
        let mut spans2 = mid.spans;
        spans2.push(Span::raw("  "));
        spans2.push(Span::styled("│", gray_style(theme)));
        out.push(Line::from(spans2));
    }
    out.push(Line::from(Span::styled(format!("╰{}╯", "─".repeat(inner)), gray_style(theme))));
    out
}

fn framed_lines(title: &str, width: usize, button: Option<&str>, dim: bool, middle: Vec<Span<'static>>, theme: &Theme) -> Vec<Line<'static>> {
    let width = width.max(10);
    let inner = width - 2;
    let tail = inner.saturating_sub(title.chars().count() + 3);
    let button_w = button.map(|b| b.chars().count() + 4).unwrap_or(0);
    let fill_style = (if dim { gray_style(theme) } else { primary_style(theme) }).add_modifier(Modifier::BOLD);
    let top = Line::from(vec![
        Span::styled("╭─ ", gray_style(theme)),
        Span::styled(title.to_string(), primary_style(theme)),
        Span::styled(format!(" {}{}", "─".repeat(tail), if button.is_some() { "─" } else { "╮" }), gray_style(theme)),
    ]);
    let content_target = width.saturating_sub(4);
    let mut mid_spans: Vec<Span<'static>> = vec![Span::styled("│ ", gray_style(theme)), Span::styled("❯ ", primary_style(theme))];
    let content_w: usize = middle.iter().map(|s| s.width()).sum();
    mid_spans.extend(middle);
    if content_w < content_target { mid_spans.push(Span::raw(" ".repeat(content_target - content_w))); }
    let mut mid_line = Line::from(mid_spans);
    if button.is_none() { mid_line.spans.push(Span::styled(" │", gray_style(theme))); }
    let bottom = Line::from(Span::styled(format!("╰{}{}", "─".repeat(inner), if button.is_some() { "─" } else { "╯" }), gray_style(theme)));
    match button {
        None => vec![top, mid_line, bottom],
        Some(label) => {
            let label_style = if dim {
                let mut s = gray_style(theme).add_modifier(Modifier::BOLD);
                if theme.dim_secondary { s = s.add_modifier(Modifier::DIM); }
                s
            } else if theme.inverse_button {
                Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                let bg = theme.primary.as_deref().map(hex_color).unwrap_or(Color::Reset);
                let fg = theme.dark.as_deref().map(hex_color).unwrap_or(Color::White);
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            };
            let mut top_spans = top.spans;
            top_spans.push(Span::styled("▄".repeat(button_w), fill_style));
            let mut mid_spans = mid_line.spans;
            mid_spans.push(Span::styled(format!("  {}  ", label), label_style));
            let mut bot_spans = bottom.spans;
            bot_spans.push(Span::styled("▀".repeat(button_w), fill_style));
            vec![Line::from(top_spans), Line::from(mid_spans), Line::from(bot_spans)]
        }
    }
}

fn text_input_spans(app: &mut App, span_width: usize, theme: &Theme) -> Vec<Span<'static>> {
    let span = span_width.max(8);
    let chars: Vec<char> = app.input.chars().collect();
    let cursor = app.cursor.min(chars.len());
    let selection: Option<(usize, usize)> = match app.input_anchor {
        Some(a) if a != cursor => Some((a.min(cursor), a.max(cursor))),
        _ => None,
    };
    let mut offset = app.input_offset.min((chars.len() + 1).saturating_sub(span));
    if cursor < offset { offset = cursor; }
    if cursor > offset + span - 1 { offset = cursor + 1 - span; }
    app.input_offset = offset;
    if chars.is_empty() {
        let placeholder: String = "https://youtube.com/watch?v=…".chars().take(span - 1).collect();
        return vec![
            Span::styled(" ", Style::default().add_modifier(Modifier::REVERSED)),
            Span::styled(placeholder, gray_style(theme)),
        ];
    }
    let count = span.min(chars.len() - offset + 1);
    let mut spans = Vec::new();
    for i in 0..count {
        let idx = offset + i;
        let ch = chars.get(idx).copied().unwrap_or(' ');
        let selected = selection.map(|(s, e)| idx >= s && idx < e).unwrap_or(false);
        let at_cursor = selection.is_none() && idx == cursor;
        let mut style = primary_style(theme);
        if selected || at_cursor { style = style.add_modifier(Modifier::REVERSED); }
        spans.push(Span::styled(ch.to_string(), style));
    }
    spans
}

fn reg_zone(zones: &mut Vec<ClickZone>, row_rel: u16, line_width: usize, seg_start: usize, seg_len: usize, cols: u16, action: ClickAction) {
    let pad = (cols as usize).saturating_sub(line_width) / 2;
    let x0 = (pad + seg_start).min(cols.saturating_sub(1) as usize) as u16;
    let x1 = ((pad + seg_start + seg_len).saturating_sub(1)).min(cols.saturating_sub(1) as usize) as u16;
    zones.push(ClickZone { row: row_rel, x0, x1: x1.max(x0), action });
}

fn hints_for(app: &App) -> Vec<(&'static str, String)> {
    let theme_label = app.theme_mode.as_str();
    let mut hints: Vec<(&'static str, String)> = match &app.phase {
        Phase::Input => {
            let mut h: Vec<(&'static str, String)> = vec![("↵", "download".into()), ("^c", "quit".into())];
            if !app.history.is_empty() { h.insert(1, ("↑", "history".into())); }
            h
        }
        Phase::Probing { .. } => vec![("esc", "cancel".into()), ("^c", "quit".into())],
        Phase::Picking => vec![("↑↓", "choose".into()), ("↵", "download".into()), ("esc", "back".into()), ("^c", "quit".into())],
        Phase::ConfirmOverwrite { .. } => vec![("y", "redownload".into()), ("n", "cancel".into()), ("^c", "quit".into())],
        Phase::Downloading { .. } => vec![("esc", "cancel".into()), ("^c", "quit".into())],
        Phase::PlaylistScope { .. } => vec![("↑↓", "choose".into()), ("↵", "select".into()), ("esc", "back".into()), ("^c", "quit".into())],
        Phase::PlaylistItems { .. } => vec![("↑↓", "move".into()), ("space", "toggle".into()), ("a", "all".into()), ("↵", "confirm".into()), ("esc", "back".into()), ("^c", "quit".into())],
        Phase::PlaylistQuality { .. } => vec![("↑↓", "choose".into()), ("↵", "download".into()), ("esc", "back".into()), ("^c", "quit".into())],
        Phase::PlaylistDownloading { .. } => vec![("esc", "cancel".into()), ("^c", "quit".into())],
        Phase::PlaylistDone { .. } | Phase::Done { .. } => vec![("o", "reveal".into()), ("^c", "quit".into())],
        Phase::Error { .. } => vec![("↵", "try again".into()), ("^c", "quit".into())],
    };
    if matches!(app.phase, Phase::Picking | Phase::PlaylistQuality { .. }) {
        let extra: Vec<(&'static str, String)> = vec![
            ("a", format!("audio:{}", app.audio_format.as_str())),
            ("v", format!("video:{}", app.video_format.as_str())),
            ("s", if app.subtitles.as_ref().map(|s| s.enabled).unwrap_or(false) { "subs:on".into() } else { "subs:off".into() }),
            ("t", if app.thumbnail.as_ref().map(|t| t.enabled).unwrap_or(false) { "thumb:on".into() } else { "thumb:off".into() }),
        ];
        for (i, e) in extra.into_iter().enumerate() { hints.insert(1 + i, e); }
    }
    hints.push(("^t", format!("theme:{}", theme_label)));
    hints
}

fn shortcuts_line(app: &mut App, theme: &Theme, cols: u16, row_rel: u16) -> Line<'static> {
    let hints = hints_for(app);
    let probing_status: Option<String> = match &app.phase { Phase::Probing { status } => Some(status.clone()), _ => None };
    let leading_w = probing_status.as_ref().map(|s| 1 + 1 + s.chars().count() + 5).unwrap_or(0);
    let hints_w: usize = hints.iter().map(|(k, l)| k.chars().count() + 1 + l.chars().count()).sum::<usize>() + hints.len().saturating_sub(1) * 5;
    let total_w = leading_w + hints_w;
    let start_x = (cols as usize).saturating_sub(total_w) / 2;
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut x = start_x;
    if let Some(status) = &probing_status {
        spans.push(Span::styled(spinner_char(app).to_string(), primary_style(theme)));
        spans.push(Span::styled(format!(" {}", status), gray_style(theme)));
        spans.push(Span::styled("  ·  ", gray_style(theme)));
        x += leading_w;
    }
    for (i, (key, label)) in hints.iter().enumerate() {
        if i > 0 { spans.push(Span::styled("  ·  ", gray_style(theme))); x += 5; }
        let seg = format!("{} {}", key, label);
        let seg_len = seg.chars().count();
        app.click_zones.push(ClickZone { row: row_rel, x0: x as u16, x1: (x + seg_len.saturating_sub(1)) as u16, action: ClickAction::Hint(key.to_string()) });
        spans.push(Span::styled(key.to_string(), primary_style(theme)));
        spans.push(Span::styled(format!(" {}", label), gray_style(theme)));
        x += seg_len;
    }
    Line::from(spans)
}

fn progress_percent(p: &DownloadProgress) -> u16 {
    match p.total_bytes { Some(t) if t > 0.0 => ((p.downloaded_bytes / t * 100.0).clamp(0.0, 100.0)) as u16, _ => 0 }
}

fn done_button_lines(label: &str, theme: &Theme) -> Vec<Line<'static>> {
    let inner = label.chars().count() + 6;
    let border = gray_style(theme);
    vec![
        Line::from(Span::styled(format!("╭{}╮", "─".repeat(inner)), border)),
        Line::from(vec![Span::styled("│", border), Span::raw("   "), Span::styled(label.to_string(), primary_style(theme).add_modifier(Modifier::BOLD)), Span::raw("   "), Span::styled("│", border)]),
        Line::from(Span::styled(format!("╰{}╯", "─".repeat(inner)), border)),
    ]
}

fn draw(frame: &mut ratatui::Frame, app: &mut App) {
    let theme = app.theme();
    let area = frame.area();
    let cols = if area.width == 0 { 80 } else { area.width };
    let rows = area.height.saturating_sub(1).max(1);
    let box_width = (cols as usize).saturating_sub(6).clamp(14, 64);
    let content_width = (cols as usize).saturating_sub(4).clamp(10, 78);
    app.click_zones.clear();
    let mut zones: Vec<ClickZone> = Vec::new();

    let mut lines: Vec<Line<'static>> = Vec::new();
    for r in 0..6u16 { zones.push(ClickZone { row: r, x0: 0, x1: cols.saturating_sub(1), action: ClickAction::CancelArea }); }
    lines.extend(logo_lines(app, &theme));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(TAGLINE.to_string(), primary_style(&theme))));
    lines.push(Line::from(Span::styled("youtube · x · instagram · threads · tiktok · +1800 more", gray_style(&theme))));
    lines.push(Line::from(""));
    let view_start = lines.len() as u16;

    let mut view: Vec<Line<'static>> = Vec::new();
    let input_middle: Vec<Span<'static>> = if matches!(app.phase, Phase::Input) { let span_w = box_width.saturating_sub(6); text_input_spans(app, span_w, &theme) } else { Vec::new() };
    match &app.phase {
        Phase::Input => {
            let middle = input_middle;
            let framed = framed_lines("Paste a link", box_width, Some(DOWNLOAD_BUTTON), false, middle, &theme);
            let total_w = framed.first().map(|l| l.width()).unwrap_or(box_width);
            let button_w = DOWNLOAD_BUTTON.chars().count() + 4;
            for r in 0..3u16 {
                reg_zone(&mut zones, view_start + r, total_w, total_w - button_w, button_w + 2, cols, ClickAction::SubmitInput);
            }
            view.extend(framed);
            let clipboard_offered = app.cfg.clipboard_url.is_some() && app.input.is_empty();
            let clipboard_accepted = app.cfg.clipboard_url.as_deref().map(|c| !c.is_empty() && app.input == c).unwrap_or(false);
            if let Some(w) = &app.warning {
                view.push(Line::from(Span::styled(format!("✗ {}", w), gray_style(&theme))));
            } else if clipboard_offered {
                let text = "link in your clipboard — Tab to paste it";
                view.push(Line::from(Span::styled(text, gray_style(&theme))));
                reg_zone(&mut zones, view_start + 3, text.chars().count(), 0, text.chars().count(), cols, ClickAction::PasteClipboard);
            } else if clipboard_accepted {
                let text = "from your clipboard — ↵ to download it";
                view.push(Line::from(Span::styled(text, gray_style(&theme))));
                reg_zone(&mut zones, view_start + 3, text.chars().count(), 0, text.chars().count(), cols, ClickAction::SubmitInput);
            }
            view.push(Line::from(""));
            let version_text = format!("v{}", app.cfg.version);
            let version_line = Line::from(vec![
                Span::styled(version_text.clone(), Style::default().fg(hex_color(BRAND_COLOR)).add_modifier(Modifier::UNDERLINED)),
                Span::styled(" · by ", gray_style(&theme)),
                Span::styled("Igect", Style::default().fg(hex_color(BRAND_COLOR)).add_modifier(Modifier::UNDERLINED)),
            ]);
            let vlw = version_line.width();
            let vlen = version_text.chars().count();
            reg_zone(&mut zones, view_start + 5, vlw, vlen.saturating_sub(1), vlen + 2, cols, ClickAction::OpenRelease);
            reg_zone(&mut zones, view_start + 5, vlw, vlen + 6, 7, cols, ClickAction::OpenIgect);
            view.push(version_line);
        }
        Phase::Probing { .. } => {
            let title = if app.platform_label.is_empty() { "Paste a link".to_string() } else { app.platform_label.clone() };
            let url = app.current_url.clone();
            let display = if url.chars().count() > box_width.saturating_sub(8) {
                format!("{}…", url.chars().take(box_width.saturating_sub(9)).collect::<String>())
            } else { url };
            view = framed_lines(&title, box_width, Some(DOWNLOAD_BUTTON), true, vec![Span::styled(display, gray_style(&theme))], &theme);
        }
        Phase::Picking => {
            let panel_w = 38usize.min(content_width.saturating_sub(11).max(12));
            let left_w = content_width.saturating_sub(panel_w).max(10);
            let mut left: Vec<Line<'static>> = Vec::new();
            if let Some(info) = &app.info {
                for l in wrap_text(&info.title, left_w) { left.push(Line::from(Span::styled(l, primary_style(&theme).add_modifier(Modifier::BOLD)))); }
                left.push(Line::from(""));
                let mut meta = format!("▸ {}", app.platform_label);
                if let Some(d) = info.duration { meta.push_str(&format!(" · {}", format_duration(d))); }
                if let Some(u) = &info.uploader { if !u.is_empty() { meta.push_str(&format!(" · {}", crate::sanitizer::strip_terminal_controls(u, false))); } }
                for l in wrap_text(&meta, left_w) { left.push(Line::from(Span::styled(l, gray_style(&theme)))); }
            }
            let mut panel_content: Vec<Line<'static>> = Vec::new();
            for (i, c) in app.choices.iter().enumerate() {
                let selected = i == app.highlight;
                let mut st = primary_style(&theme);
                if selected { st = st.add_modifier(Modifier::BOLD); }
                panel_content.push(Line::from(vec![
                    Span::styled(if selected { "❯ " } else { "  " }, primary_style(&theme)),
                    Span::styled(choice_label(c), st),
                ]));
                let total_line_w = left_w + panel_w;
                reg_zone(&mut zones, view_start + 1 + i as u16, total_line_w, left_w, panel_w, cols, ClickAction::PickChoice(i));
            }
            let panel = panel_lines("Download", panel_w, panel_content, &theme);
            let rows_n = left.len().max(panel.len());
            for i in 0..rows_n {
                let mut spans: Vec<Span<'static>> = Vec::new();
                let lw = left.get(i).map(|l| l.width()).unwrap_or(0);
                if let Some(l) = left.get(i) { spans.extend(l.spans.iter().cloned()); }
                if lw < left_w { spans.push(Span::raw(" ".repeat(left_w - lw))); }
                if let Some(p) = panel.get(i) { spans.extend(p.spans.iter().cloned()); }
                view.push(Line::from(spans));
            }
        }
        Phase::ConfirmOverwrite { existing_path, .. } => {
            view.push(Line::from(Span::styled("File already exists at:", primary_style(&theme).add_modifier(Modifier::BOLD))));
            view.push(Line::from(Span::styled(shorten_path(existing_path, &home_dir().to_string_lossy(), 60), gray_style(&theme))));
            view.push(Line::from(""));
            view.push(Line::from(vec![
                Span::styled("Redownload? ", primary_style(&theme)),
                Span::styled("[y/N]", primary_style(&theme).add_modifier(Modifier::BOLD)),
            ]));
        }
        Phase::Downloading { label, kind, title, progress, processing, refreshing } => {
            let display_title = if !title.is_empty() { title.clone() } else { app.info.as_ref().map(|i| i.title.clone()).unwrap_or_default() };
            let mut header = String::new();
            if !display_title.is_empty() { header.push_str(&format!("{} · ", crate::format::truncate(&display_title, 42))); }
            header.push_str(&choice_label(&DownloadChoice { label: label.clone(), kind: kind.clone(), args: vec![] }));
            view.push(Line::from(Span::styled(header, gray_style(&theme))));
            view.push(Line::from(""));
            if *processing {
                view.push(progress_bar_line(1.0, 30, true, &theme));
                view.push(Line::from(""));
                view.push(Line::from(vec![Span::styled(spinner_char(app).to_string(), primary_style(&theme)), Span::styled(" processing…", gray_style(&theme))]));
            } else if let Some(p) = progress {
                if let Some(t) = p.total_bytes.filter(|t| *t > 0.0) {
                    view.push(progress_bar_line(p.downloaded_bytes / t, 30, true, &theme));
                    view.push(Line::from(""));
                    let part_label = if p.total_parts > 1 { format!("part {}/{}  ", p.part + 1, p.total_parts) } else { String::new() };
                    let speed = p.speed.map(format_speed).unwrap_or_default();
                    let eta = p.eta.map(|e| format!("{} left", format_eta(e))).unwrap_or_default();
                    view.push(Line::from(Span::styled(format!("{}{}  {}", part_label, format!("{:>10}", speed), format!("{:<12}", eta)), gray_style(&theme))));
                } else {
                    view.push(Line::from(vec![Span::styled(spinner_char(app).to_string(), primary_style(&theme)), Span::styled(" downloading…", gray_style(&theme))]));
                    view.push(Line::from(""));
                    let part_label = if p.total_parts > 1 { format!("part {}/{}  ", p.part + 1, p.total_parts) } else { String::new() };
                    let speed = p.speed.map(format_speed).unwrap_or_default();
                    view.push(Line::from(Span::styled(format!("{}{}  {}", part_label, format!("{:>8}", format_bytes(p.downloaded_bytes)), format!("{:<10}", speed)), gray_style(&theme))));
                }
            } else {
                view.push(progress_bar_line(0.0, 30, true, &theme));
                view.push(Line::from(""));
                let msg = if *refreshing { " link expired — grabbing a fresh one…" } else { " starting download…" };
                view.push(Line::from(vec![Span::styled(spinner_char(app).to_string(), primary_style(&theme)), Span::styled(msg, gray_style(&theme))]));
            }
        }
        Phase::PlaylistScope { playlist, single_video_url, highlight } => {
            let has_photos = playlist.valid_entries.iter().any(|e| e.kind.as_deref() == Some("photo"));
            let title = if has_photos { "Post Detected" } else { "Playlist Detected" };
            let mut items: Vec<String> = vec![
                if has_photos { format!("▶ Download all ({} items)", playlist.valid_entries.len()) } else { format!("▶ Download full playlist ({} videos)", playlist.valid_entries.len()) },
                "✓ Select specific items".to_string(),
            ];
            if single_video_url.is_some() { items.push("• Download this video only".into()); }
            let display_title = if playlist.title.chars().count() > 46 { format!("{}...", playlist.title.chars().take(43).collect::<String>()) } else { playlist.title.clone() };
            let mut content: Vec<Line<'static>> = vec![Line::from("")];
            content.push(Line::from(Span::styled(display_title, primary_style(&theme).add_modifier(Modifier::BOLD))));
            for (i, label) in items.iter().enumerate() {
                let selected = i == *highlight;
                let mut st = primary_style(&theme);
                if selected { st = st.add_modifier(Modifier::BOLD); }
                content.push(Line::from(vec![Span::styled(if selected { "❯ " } else { "  " }, primary_style(&theme)), Span::styled(label.clone(), st)]));
            }
            view = panel_lines(title, box_width, content, &theme);
        }
        Phase::PlaylistItems { playlist, selected, cursor, .. } => {
            let page_size = 8usize;
            let page = if playlist.valid_entries.is_empty() { 0 } else { cursor / page_size };
            let total_pages = if playlist.valid_entries.is_empty() { 1 } else { (playlist.valid_entries.len() + page_size - 1) / page_size };
            let sel_count = selected.iter().filter(|s| **s).count();
            let has_photos = playlist.valid_entries.iter().any(|e| e.kind.as_deref() == Some("photo"));
            let title = if has_photos { format!("Select Media ({}/{})", sel_count, playlist.valid_entries.len()) } else { format!("Select Videos ({}/{})", sel_count, playlist.valid_entries.len()) };
            let mut content: Vec<Line<'static>> = vec![Line::from("")];
            let start = page * page_size;
            for (vi, entry) in playlist.valid_entries.iter().skip(start).take(page_size).enumerate() {
                let idx = start + vi;
                let is_cursor = idx == *cursor;
                let checked = selected.get(idx).copied().unwrap_or(false);
                let max_len = if entry.kind.is_some() { 36 } else { 44 };
                let t = if entry.title.chars().count() > max_len { format!("{}...", entry.title.chars().take(max_len - 3).collect::<String>()) } else { entry.title.clone() };
                let mut spans: Vec<Span<'static>> = vec![
                    Span::styled(if is_cursor { "❯ " } else { "  " }, primary_style(&theme)),
                    Span::styled(if checked { "[✓] " } else { "[ ] " }, if checked { primary_style(&theme) } else { gray_style(&theme) }),
                    Span::styled(format!("{:02}. ", entry.index), gray_style(&theme)),
                ];
                if entry.kind.as_deref() == Some("photo") { spans.push(Span::styled("[PHOTO] ", Style::default().fg(Color::Magenta).add_modifier(Modifier::BOLD))); }
                else if entry.kind.as_deref() == Some("video") { spans.push(Span::styled("[VIDEO] ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))); }
                if entry.completed { spans.push(Span::styled("[DONE] ", Style::default().fg(Color::Green).add_modifier(Modifier::BOLD))); }
                let mut tst = primary_style(&theme);
                if is_cursor { tst = tst.add_modifier(Modifier::BOLD); }
                spans.push(Span::styled(t, tst));
                content.push(Line::from(spans));
            }
            if total_pages > 1 {
                content.push(Line::from(""));
                content.push(Line::from(Span::styled(format!("── page {} of {} (↑↓ to scroll) ──", page + 1, total_pages), gray_style(&theme))));
            }
            view = panel_lines(&title, content_width.min(68), content, &theme);
        }
        Phase::PlaylistQuality { selected_entries, highlight, .. } => {
            let has_photos = selected_entries.iter().any(|e| e.kind.as_deref() == Some("photo"));
            let title = if has_photos { format!("Select Video Quality ({} items)", selected_entries.len()) } else { format!("Select Quality ({} videos)", selected_entries.len()) };
            let vfmt = app.video_format.as_str().to_uppercase();
            let afmt = app.audio_format.as_str().to_uppercase();
            let labels = [
                format!("▶ Best video ({})", vfmt),
                format!("▶ 1080p ({})", vfmt),
                format!("▶ 720p ({})", vfmt),
                format!("♪ Audio only ({})", afmt),
            ];
            let mut content: Vec<Line<'static>> = vec![Line::from("")];
            for (i, label) in labels.iter().enumerate() {
                let selected = i == *highlight;
                let mut st = primary_style(&theme);
                if selected { st = st.add_modifier(Modifier::BOLD); }
                content.push(Line::from(vec![Span::styled(if selected { "❯ " } else { "  " }, primary_style(&theme)), Span::styled(label.clone(), st)]));
            }
            view = panel_lines(&title, box_width, content, &theme);
        }
        Phase::PlaylistDownloading { title, total, current, succeeded: _, skipped, current_title, progress, processing, warning, has_photos: _ } => {
            let width = content_width.min(68);
            let mut item_ratio = 0.0f64;
            if *processing { item_ratio = 1.0; }
            else if let Some(p) = progress { if let Some(t) = p.total_bytes.filter(|t| *t > 0.0) { item_ratio = (p.downloaded_bytes / t).clamp(0.0, 1.0); } }
            let item_pct = (item_ratio * 100.0).round() as i64;
            let batch_ratio = if *total > 0 { ((*current as f64 + item_ratio) / *total as f64).min(1.0) } else { 0.0 };
            let batch_pct = (batch_ratio * 100.0).round() as i64;
            let clean_title = crate::format::truncate(current_title, 44);
            let inner_w = width.saturating_sub(6);
            let right = |left: String, right_text: String, style_l: Style, style_r: Style| -> Line<'static> {
                let lw = left.chars().count();
                let rw = right_text.chars().count();
                let gap = inner_w.saturating_sub(lw + rw);
                Line::from(vec![Span::styled(left, style_l), Span::raw(" ".repeat(gap)), Span::styled(right_text, style_r)])
            };
            let mut content: Vec<Line<'static>> = vec![Line::from("")];
            content.push(right("Overall Batch:".into(), format!("{}% ({}/{})", batch_pct, current, total), gray_style(&theme), gray_style(&theme)));
            content.push(progress_bar_line(batch_ratio, inner_w, false, &theme));
            content.push(Line::from(""));
            content.push(right(format!("[{}/{}] {}", current + 1, total, clean_title), format!("{}%", item_pct), primary_style(&theme).add_modifier(Modifier::BOLD), primary_style(&theme)));
            content.push(progress_bar_line(item_ratio, inner_w, false, &theme));
            content.push(Line::from(""));
            if *processing {
                content.push(Line::from(vec![Span::styled(spinner_char(app).to_string(), primary_style(&theme)), Span::styled(" processing…", gray_style(&theme))]));
            } else {
                let bytes_str = progress.as_ref().filter(|p| p.downloaded_bytes > 0.0).map(|p| format_bytes(p.downloaded_bytes)).unwrap_or_default();
                let speed_str = progress.as_ref().and_then(|p| p.speed).map(format_speed).filter(|s| !s.is_empty()).unwrap_or_default();
                let eta_str = progress.as_ref().and_then(|p| p.eta).map(|e| format!("{} left", format_eta(e))).unwrap_or_default();
                let left_text = if speed_str.is_empty() { format!("{} ", bytes_str) } else { format!("{} ({})", bytes_str, speed_str) };
                content.push(right(left_text, eta_str, gray_style(&theme), gray_style(&theme)));
            }
            if *skipped > 0 {
                content.push(Line::from(""));
                content.push(Line::from(Span::styled(format!("⚠ {} item{} skipped", skipped, if *skipped == 1 { "" } else { "s" }), gray_style(&theme))));
                if let Some(w) = warning {
                    let wt = crate::format::truncate(w, 55);
                    content.push(Line::from(Span::styled(format!("  └─ {}", wt), gray_style(&theme))));
                }
            }
            view = panel_lines(&format!("Playlist: {}", crate::format::truncate(title, 30)), width, content, &theme);
        }
        Phase::PlaylistDone { title, count, skipped, dir, has_photos } => {
            let item_type = if *has_photos { "item" } else { "video" };
            let plural = if *count == 1 { "" } else { "s" };
            let heading = if *has_photos { "✓ post downloaded! " } else { "✓ playlist downloaded! " };
            view.push(Line::from(vec![Span::styled(heading, primary_style(&theme).add_modifier(Modifier::BOLD)), Span::styled("saved to:", primary_style(&theme))]));
            view.push(Line::from(Span::styled(shorten_path(dir, &home_dir().to_string_lossy(), 60), gray_style(&theme))));
            view.push(Line::from(Span::styled(format!("{} {}{} downloaded{}", count, item_type, plural, if *skipped > 0 { format!(" ({} skipped)", skipped) } else { String::new() }), gray_style(&theme))));
            view.push(Line::from(""));
            let reveal = "[o] reveal in folder";
            let reveal_row = view_start + view.len() as u16;
            view.push(Line::from(vec![Span::styled("[o]", primary_style(&theme).add_modifier(Modifier::BOLD)), Span::styled(" reveal in folder", gray_style(&theme))]));
            reg_zone(&mut zones, reveal_row, reveal.chars().count(), 0, reveal.chars().count() + 1, cols, ClickAction::RevealDone);
            view.push(Line::from(""));
            let btn_row = view_start + view.len() as u16;
            let btn_label = "↵ download another";
            view.extend(done_button_lines(btn_label, &theme));
            for r in 0..3u16 { reg_zone(&mut zones, btn_row + r, btn_label.chars().count() + 8, 0, btn_label.chars().count() + 10, cols, ClickAction::DoneAnother); }
            let _ = title;
        }
        Phase::Done { filepath } => {
            view.push(Line::from(vec![Span::styled("✓ downloaded! ", primary_style(&theme).add_modifier(Modifier::BOLD)), Span::styled("find your file in:", primary_style(&theme))]));
            view.push(Line::from(Span::styled(shorten_path(filepath, &home_dir().to_string_lossy(), 60), gray_style(&theme))));
            view.push(Line::from(""));
            let reveal = "[o] reveal in folder";
            let reveal_row = view_start + view.len() as u16;
            view.push(Line::from(vec![Span::styled("[o]", primary_style(&theme).add_modifier(Modifier::BOLD)), Span::styled(" reveal in folder", gray_style(&theme))]));
            reg_zone(&mut zones, reveal_row, reveal.chars().count(), 0, reveal.chars().count() + 1, cols, ClickAction::RevealDone);
            view.push(Line::from(""));
            let btn_row = view_start + view.len() as u16;
            let btn_label = "↵ download another";
            view.extend(done_button_lines(btn_label, &theme));
            for r in 0..3u16 { reg_zone(&mut zones, btn_row + r, btn_label.chars().count() + 8, 0, btn_label.chars().count() + 10, cols, ClickAction::DoneAnother); }
        }
        Phase::Error { message } => {
            let w = (cols as usize).saturating_sub(6).clamp(10, 72);
            for l in wrap_text(&format!("✗ {}", message), w) {
                view.push(Line::from(Span::styled(l, primary_style(&theme).add_modifier(Modifier::BOLD))));
            }
            if crate::ytdlp::is_extractor_error(message) {
                view.push(Line::from(""));
                for l in wrap_text("Hint: Try running 'open-omni -U' to update the video extractor.", w) {
                    view.push(Line::from(Span::styled(l, gray_style(&theme))));
                }
            }
        }
    }
    lines.extend(view);
    lines.push(Line::from(""));
    lines.push(Line::from(""));
    let hints_row = lines.len() as u16;
    let hints_line = shortcuts_line(app, &theme, cols, hints_row);
    lines.push(hints_line);

    let total = lines.len() as u16;
    let top = rows.saturating_sub(total) / 2;
    app.click_zones.extend(zones);
    for z in &mut app.click_zones { z.row += top; }
    let centered: Vec<Line<'static>> = lines.into_iter().map(|l| {
        let w = l.width();
        let pad = (cols as usize).saturating_sub(w) / 2;
        if pad == 0 { l } else {
            let mut spans = vec![Span::raw(" ".repeat(pad))];
            spans.extend(l.spans);
            Line::from(spans)
        }
    }).collect();
    frame.render_widget(Paragraph::new(centered), ratatui::layout::Rect { x: 0, y: top, width: cols, height: total });
}

pub async fn run_app(cfg: AppConfig) -> Result<Option<String>> {
    let (tx, mut rx) = mpsc::unbounded_channel::<AppEvent>();
    let initial_phase_input = cfg.initial_url.is_none();
    let mut app = App {
        cfg: cfg.clone(), theme_mode: cfg.theme_mode,
        phase: if initial_phase_input { Phase::Input } else { Phase::Probing { status: "warming up\u{2026}".into() } },
        input: String::new(), cursor: 0, history: load_history(), history_idx: None, warning: None,
        current_url: cfg.initial_url.clone().unwrap_or_default(), platform_label: String::new(),
        info: None, info_json_path: None, choices: vec![], highlight: 0,
        subtitles: cfg.subtitles.clone(), thumbnail: cfg.thumbnail.clone(),
        audio_format: cfg.audio_format.unwrap_or(AudioFormat::Mp3), video_format: cfg.video_format.unwrap_or(VideoFormat::Mp4),
        ytdlp: String::new(), tx, task: None, cancelled: Arc::new(AtomicBool::new(false)), outcome: None, input_anchor: None, input_offset: 0, input_draft: String::new(), started_at: Instant::now(), click_zones: vec![], should_quit: false,
    };
    if !initial_phase_input {
        let url = app.cfg.initial_url.clone().unwrap();
        app.start_probe(url);
    }
    enable_raw_mode().map_err(|e| e.to_string())?;
    let mut stdout_handle: Stdout = stdout();
    stdout_handle.execute(EnterAlternateScreen).map_err(|e| e.to_string())?;
    stdout_handle.execute(crossterm::event::EnableMouseCapture).map_err(|e| e.to_string())?;
    stdout_handle.execute(crossterm::event::EnableBracketedPaste).map_err(|e| e.to_string())?;
    let backend = CrosstermBackend::new(stdout_handle);
    let mut terminal = Terminal::new(backend).map_err(|e| e.to_string())?;
    let mut result: Result<Option<String>> = Ok(None);
    let mut should_quit = false;
    loop {
        if let Err(e) = terminal.draw(|f| draw(f, &mut app)) { result = Err(e.to_string()); break; }
        if app.cfg.auto_select.is_some() {
            match &app.phase {
                Phase::Done { filepath } => { result = Ok(Some(filepath.clone())); break; }
                Phase::PlaylistDone { dir, .. } => { result = Ok(Some(dir.clone())); break; }
                Phase::Error { message } => { result = Err(message.clone()); break; }
                _ => {}
            }
        }
        while let Ok(ev) = rx.try_recv() {
            match ev {
                AppEvent::ProbeStatus(s) => { if matches!(app.phase, Phase::Probing { .. }) { app.phase = Phase::Probing { status: s }; } }
                AppEvent::ProbeDone(r) => app.handle_probe_done(r),
                AppEvent::Progress(p) => { if let Phase::Downloading { progress, processing, .. } = &mut app.phase { *progress = Some(p); *processing = false; } }
                AppEvent::Processing => { if let Phase::Downloading { processing, .. } = &mut app.phase { *processing = true; } }
                AppEvent::Refreshing => { if let Phase::Downloading { progress, processing, refreshing, .. } = &mut app.phase { *progress = None; *processing = false; *refreshing = true; } }
                AppEvent::DownloadDone(r, url) => app.handle_download_done(r, url),
                AppEvent::BatchProgress(p) => { if let Phase::PlaylistDownloading { progress, processing, .. } = &mut app.phase { *progress = Some(p); *processing = false; } }
                AppEvent::BatchProcessing => { if let Phase::PlaylistDownloading { processing, .. } = &mut app.phase { *processing = true; } }
                AppEvent::BatchItemStart(i, title) => { if let Phase::PlaylistDownloading { current, current_title, progress, processing, .. } = &mut app.phase { *current = i; *current_title = title; *progress = None; *processing = false; } }
                AppEvent::BatchItemDone(_, ok, warning) => { if let Phase::PlaylistDownloading { succeeded, skipped, warning: w, .. } = &mut app.phase { if ok { *succeeded += 1; } else { *skipped += 1; *w = warning; } } }
                AppEvent::BatchFinished(succeeded, skipped, title, dir) => {
                    let has_photos = matches!(&app.phase, Phase::PlaylistDownloading { has_photos: true, .. });
                    app.outcome = Some(dir.clone());
                    app.phase = Phase::PlaylistDone { title, count: succeeded, skipped, dir, has_photos };
                }
            }
        }
        if should_quit || app.should_quit { break; }
        if !event::poll(Duration::from_millis(100)).unwrap_or(false) { continue; }
        let ev = match event::read() { Ok(e) => e, Err(_) => continue };
        match ev {
            Event::Key(key) => {
                if key.kind == KeyEventKind::Release { continue; }
                let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                if ctrl && key.code == KeyCode::Char('c') { should_quit = true; break; }
                if ctrl && key.code == KeyCode::Char('t') { app.theme_mode = app.theme_mode.next(); continue; }
                handle_key(&mut app, key.code, key.modifiers);
                if matches!(app.phase, Phase::Input) && app.cfg.auto_select.is_some() && !app.input.is_empty() { /* keep running */ }
            }
            Event::Paste(text) => handle_paste(&mut app, &text),
            Event::Mouse(mouse) => {
                if mouse.kind == MouseEventKind::Down(MouseButton::Left) { handle_click(&mut app, mouse.column, mouse.row); }
            }
            _ => {}
        }
    }
    app.cancelled.store(true, Ordering::SeqCst);
    if let Some(t) = app.task.take() { t.abort(); }
    let _ = disable_raw_mode();
    let _ = terminal.backend_mut().execute(LeaveAlternateScreen);
    let _ = terminal.backend_mut().execute(crossterm::event::DisableBracketedPaste);
    let _ = terminal.backend_mut().execute(crossterm::event::DisableMouseCapture);
    let _ = terminal.show_cursor();
    if app.outcome.is_some() && result.is_ok() { return Ok(app.outcome.clone()); }
    result
}


fn handle_click(app: &mut App, col: u16, row: u16) {
    let zone = app.click_zones.iter().find(|z| z.row == row && col >= z.x0 && col <= z.x1).cloned();
    let zone = match zone { Some(z) => z, None => return };
    match zone.action {
        ClickAction::SubmitInput => app.submit_input(),
        ClickAction::OpenRelease => {
            let url = format!("https://github.com/OpenSelena/open-omni/releases/tag/v{}", app.cfg.version);
            open_browser(&url);
        }
        ClickAction::OpenIgect => open_browser("https://igect.link/"),
        ClickAction::PasteClipboard => {
            if let Some(clip) = app.cfg.clipboard_url.clone() {
                recall_input(app, clip);
            }
        }
        ClickAction::PickChoice(i) => app.pick_choice(i),
        ClickAction::Hint(key) => apply_hint(app, &key),
        ClickAction::DoneAnother => app.reset_to_input(),
        ClickAction::RevealDone => {
            match &app.phase {
                Phase::Done { filepath } => { let p = PathBuf::from(filepath.clone()); reveal_in_file_manager(&p); }
                Phase::PlaylistDone { dir, .. } => { let p = PathBuf::from(dir.clone()); reveal_in_file_manager(&p); }
                _ => {}
            }
        }
        ClickAction::CancelArea => {
            if matches!(app.phase, Phase::Probing { .. } | Phase::Downloading { .. } | Phase::PlaylistDownloading { .. }) {
                app.cancel_run();
            } else if !matches!(app.phase, Phase::Input) {
                app.reset_to_input();
            }
        }
    }
}

fn apply_hint(app: &mut App, key: &str) {
    match key {
        "^c" => { app.should_quit = true; }
        "^t" => { app.theme_mode = app.theme_mode.next(); }
        "a" => { if matches!(app.phase, Phase::Picking | Phase::PlaylistQuality { .. }) { cycle_audio(app); } }
        "v" => { if matches!(app.phase, Phase::Picking | Phase::PlaylistQuality { .. }) { cycle_video(app); } }
        "s" => { if matches!(app.phase, Phase::Picking | Phase::PlaylistQuality { .. }) { toggle_subs(app); } }
        "t" => { if matches!(app.phase, Phase::Picking | Phase::PlaylistQuality { .. }) { toggle_thumb(app); } }
        "esc" => {
            if matches!(app.phase, Phase::Probing { .. } | Phase::Downloading { .. } | Phase::PlaylistDownloading { .. }) {
                app.cancel_run();
            } else if let Phase::PlaylistQuality { playlist, single_video_url, .. } = &app.phase {
                let pl = playlist.clone();
                let single = single_video_url.clone();
                if pl.valid_entries.iter().any(|e| e.kind.as_deref() == Some("photo")) {
                    let selected: Vec<bool> = pl.valid_entries.iter().map(|e| !e.completed).collect();
                    app.phase = Phase::PlaylistItems { playlist: pl, selected, cursor: 0, single_video_url: single };
                } else {
                    app.phase = Phase::PlaylistScope { playlist: pl, single_video_url: single, highlight: 0 };
                }
            } else {
                app.reset_to_input();
            }
        }
        "↵" => {
            match &app.phase {
                Phase::Input => app.submit_input(),
                Phase::Picking => { let i = app.highlight; app.pick_choice(i); }
                Phase::Error { .. } | Phase::Done { .. } | Phase::PlaylistDone { .. } => app.reset_to_input(),
                _ => {}
            }
        }
        "o" => {
            match &app.phase {
                Phase::Done { filepath } => { let p = PathBuf::from(filepath.clone()); reveal_in_file_manager(&p); }
                Phase::PlaylistDone { dir, .. } => { let p = PathBuf::from(dir.clone()); reveal_in_file_manager(&p); }
                _ => {}
            }
        }
        _ => {}
    }
}

fn cycle_audio(app: &mut App) {
    app.audio_format = get_next_audio_format(app.audio_format);
    app.rebuild_choices();
}
fn cycle_video(app: &mut App) {
    app.video_format = get_next_video_format(app.video_format);
    app.rebuild_choices();
}
fn toggle_subs(app: &mut App) {
    let cur = app.subtitles.as_ref().map(|s| s.enabled).unwrap_or(false);
    let prev = app.subtitles.clone();
    app.subtitles = Some(SubtitleOptions { enabled: !cur, languages: prev.as_ref().and_then(|p| p.languages.clone()), embed: prev.as_ref().and_then(|p| p.embed) });
}
fn toggle_thumb(app: &mut App) {
    let cur = app.thumbnail.as_ref().map(|t| t.enabled).unwrap_or(false);
    let prev = app.thumbnail.clone();
    app.thumbnail = Some(ThumbnailOptions { enabled: !cur, write: Some(true), embed: prev.as_ref().and_then(|p| p.embed) });
}

fn is_word_char(c: char) -> bool { c.is_alphanumeric() || c == '_' }
fn word_left(chars: &[char], from: usize) -> usize {
    let mut i = from.min(chars.len());
    while i > 0 && !is_word_char(chars[i - 1]) { i -= 1; }
    while i > 0 && is_word_char(chars[i - 1]) { i -= 1; }
    i
}
fn word_right(chars: &[char], from: usize) -> usize {
    let mut i = from.min(chars.len());
    while i < chars.len() && !is_word_char(chars[i]) { i += 1; }
    while i < chars.len() && is_word_char(chars[i]) { i += 1; }
    i
}
fn selection_range(app: &App) -> Option<(usize, usize)> {
    match app.input_anchor {
        Some(a) if a != app.cursor => Some((a.min(app.cursor), a.max(app.cursor))),
        _ => None,
    }
}
fn place_cursor(app: &mut App, pos: usize, selecting: bool) {
    let len = app.input.chars().count();
    if selecting {
        if app.input_anchor.is_none() { app.input_anchor = Some(app.cursor.min(len)); }
    } else {
        app.input_anchor = None;
    }
    app.cursor = pos.min(len);
}
fn edit_input(app: &mut App, next: String, pos: usize) {
    app.input_anchor = None;
    app.cursor = pos.min(next.chars().count());
    app.history_idx = None;
    app.input = next;
}
fn remove_range(app: &mut App, start: usize, end: usize) {
    let mut chars: Vec<char> = app.input.chars().collect();
    let s = start.min(chars.len());
    let e = end.min(chars.len()).max(s);
    chars.drain(s..e);
    edit_input(app, chars.into_iter().collect(), s);
}
fn recall_input(app: &mut App, text: String) {
    app.input_anchor = None;
    app.cursor = text.chars().count();
    app.input = text;
}
fn insert_clean(app: &mut App, clean: &str) {
    let (start, end) = selection_range(app).unwrap_or((app.cursor, app.cursor));
    let mut chars: Vec<char> = app.input.chars().collect();
    let clean_chars: Vec<char> = clean.chars().collect();
    let new_pos = start + clean_chars.len();
    chars.splice(start..end, clean_chars);
    edit_input(app, chars.into_iter().collect(), new_pos);
}
fn move_cursor(app: &mut App, dir: i32, by_word: bool, selecting: bool) {
    let chars: Vec<char> = app.input.chars().collect();
    if !selecting {
        if let Some((s, e)) = selection_range(app) {
            place_cursor(app, if dir < 0 { s } else { e }, false);
            return;
        }
    }
    let target = if by_word {
        if dir < 0 { word_left(&chars, app.cursor) } else { word_right(&chars, app.cursor) }
    } else if dir < 0 {
        app.cursor.saturating_sub(1)
    } else {
        (app.cursor + 1).min(chars.len())
    };
    place_cursor(app, target, selecting);
}

fn handle_paste(app: &mut App, text: &str) {
    if !matches!(app.phase, Phase::Input) { return; }
    let re = regex::Regex::new(r"\x1b?\[?<\d+;\d+;\d+[Mm]").unwrap();
    let stripped = re.replace_all(text, "");
    let clean: String = stripped.chars().filter(|c| { let cp = *c as u32; cp > 0x1f && !(0x7f..=0x9f).contains(&cp) }).collect();
    if clean.is_empty() { return; }
    let was_empty = app.input.is_empty();
    let clean_len = clean.chars().count();
    insert_clean(app, &clean);
    if clean_len > 1 && was_empty && is_probably_url(app.input.trim()) {
        app.submit_input();
    }
}

fn handle_key(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let alt = modifiers.contains(KeyModifiers::ALT);
    let shift = modifiers.contains(KeyModifiers::SHIFT);
    match &mut app.phase {
        Phase::Input => {
            match code {
                KeyCode::Enter => app.submit_input(),
                KeyCode::Tab => {
                    if app.cfg.clipboard_url.is_some() && app.input.is_empty() {
                        let clip = app.cfg.clipboard_url.clone().unwrap();
                        recall_input(app, clip);
                    }
                }
                KeyCode::Esc => { app.input_anchor = None; }
                KeyCode::PageUp | KeyCode::PageDown => {}
                KeyCode::Up => {
                    if app.history.is_empty() { return; }
                    if app.history_idx.is_none() { app.input_draft = app.input.clone(); }
                    let next = match app.history_idx { None => 0, Some(p) => (p + 1).min(app.history.len() - 1) };
                    if app.history_idx == Some(next) { return; }
                    app.history_idx = Some(next);
                    let text = app.history[next].clone();
                    recall_input(app, text);
                }
                KeyCode::Down => {
                    if let Some(p) = app.history_idx {
                        if p == 0 {
                            app.history_idx = None;
                            let draft = app.input_draft.clone();
                            recall_input(app, draft);
                        } else {
                            app.history_idx = Some(p - 1);
                            let text = app.history[p - 1].clone();
                            recall_input(app, text);
                        }
                    }
                }
                KeyCode::Home => place_cursor(app, 0, false),
                KeyCode::End => { let len = app.input.chars().count(); place_cursor(app, len, false); }
                KeyCode::Left => move_cursor(app, -1, alt || ctrl, shift),
                KeyCode::Right => move_cursor(app, 1, alt || ctrl, shift),
                KeyCode::Backspace => {
                    if let Some((s, e)) = selection_range(app) {
                        remove_range(app, s, e);
                    } else {
                        let chars: Vec<char> = app.input.chars().collect();
                        let start = if alt { word_left(&chars, app.cursor) } else { app.cursor.saturating_sub(1) };
                        let cur = app.cursor;
                        remove_range(app, start, cur);
                    }
                }
                KeyCode::Delete => {
                    if let Some((s, e)) = selection_range(app) {
                        remove_range(app, s, e);
                    } else {
                        let chars: Vec<char> = app.input.chars().collect();
                        let end = if alt { word_right(&chars, app.cursor) } else { (app.cursor + 1).min(chars.len()) };
                        let cur = app.cursor;
                        remove_range(app, cur, end);
                    }
                }
                KeyCode::Char(c) => {
                    if ctrl {
                        match c {
                            'a' => place_cursor(app, 0, false),
                            'e' => { let len = app.input.chars().count(); place_cursor(app, len, false); }
                            'u' => {
                                let end = selection_range(app).map(|(_, e)| e).unwrap_or(app.cursor);
                                remove_range(app, 0, end);
                            }
                            'k' => {
                                let start = selection_range(app).map(|(s, _)| s).unwrap_or(app.cursor);
                                let len = app.input.chars().count();
                                remove_range(app, start, len);
                            }
                            'w' => {
                                let chars: Vec<char> = app.input.chars().collect();
                                let sel = selection_range(app);
                                let end = sel.map(|(_, e)| e).unwrap_or(app.cursor);
                                let from = sel.map(|(s, _)| s).unwrap_or(app.cursor);
                                let start = word_left(&chars, from);
                                remove_range(app, start, end);
                            }
                            _ => {}
                        }
                    } else if alt {
                        match c {
                            'b' => { let chars: Vec<char> = app.input.chars().collect(); let t = word_left(&chars, app.cursor); place_cursor(app, t, false); }
                            'f' => { let chars: Vec<char> = app.input.chars().collect(); let t = word_right(&chars, app.cursor); place_cursor(app, t, false); }
                            _ => {}
                        }
                    } else {
                        insert_clean(app, &c.to_string());
                    }
                }
                _ => {}
            }
        }
        Phase::Probing { .. } => { if code == KeyCode::Esc { app.cancel_run(); } }
        Phase::Downloading { .. } | Phase::PlaylistDownloading { .. } => { if code == KeyCode::Esc { app.cancel_run(); } }
        Phase::Picking => {
            match code {
                KeyCode::Up => { if app.highlight > 0 { app.highlight -= 1; } }
                KeyCode::Down => { if app.highlight + 1 < app.choices.len() { app.highlight += 1; } }
                KeyCode::Char('k') if !ctrl => { if app.highlight > 0 { app.highlight -= 1; } }
                KeyCode::Char('j') if !ctrl => { if app.highlight + 1 < app.choices.len() { app.highlight += 1; } }
                KeyCode::Enter => { let i = app.highlight; app.pick_choice(i); }
                KeyCode::Esc => app.reset_to_input(),
                KeyCode::Char('a') | KeyCode::Char('A') => { if !ctrl { cycle_audio(app); } }
                KeyCode::Char('v') | KeyCode::Char('V') => { if !ctrl { cycle_video(app); } }
                KeyCode::Char('s') | KeyCode::Char('S') => { if !ctrl { toggle_subs(app); } }
                KeyCode::Char('t') | KeyCode::Char('T') => { if !ctrl { toggle_thumb(app); } }
                _ => {}
            }
        }
        Phase::ConfirmOverwrite { choice, .. } => {
            match code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    let c = choice.clone();
                    let url = app.current_url.clone();
                    let ij = app.info_json_path.clone();
                    app.start_single_download(c, url, ij, true);
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => { app.phase = Phase::Picking; }
                _ => {}
            }
        }
        Phase::PlaylistScope { playlist, single_video_url, highlight } => {
            let count = 2 + if single_video_url.is_some() { 1 } else { 0 };
            match code {
                KeyCode::Up => { if *highlight > 0 { *highlight -= 1; } }
                KeyCode::Down => { if *highlight + 1 < count { *highlight += 1; } }
                KeyCode::Char('k') if !ctrl => { if *highlight > 0 { *highlight -= 1; } }
                KeyCode::Char('j') if !ctrl => { if *highlight + 1 < count { *highlight += 1; } }
                KeyCode::Esc => app.reset_to_input(),
                KeyCode::Enter => {
                    let hl = *highlight;
                    let pl = playlist.clone();
                    let single = single_video_url.clone();
                    match hl {
                        0 => {
                            let all_photos = pl.valid_entries.iter().all(|e| e.kind.as_deref() == Some("photo"));
                            if all_photos {
                                let entries = pl.valid_entries.clone();
                                app.start_batch(pl, entries, QualityTier::Best);
                            } else {
                                let entries = pl.valid_entries.clone();
                                app.phase = Phase::PlaylistQuality { playlist: pl, selected_entries: entries, highlight: 0, single_video_url: single };
                            }
                        }
                        1 => {
                            let selected: Vec<bool> = pl.valid_entries.iter().map(|e| !e.completed).collect();
                            app.phase = Phase::PlaylistItems { playlist: pl, selected, cursor: 0, single_video_url: single };
                        }
                        _ => { if let Some(u) = single { app.start_probe(u); } }
                    }
                }
                _ => {}
            }
        }
        Phase::PlaylistItems { playlist, selected, cursor, single_video_url } => {
            let total = playlist.valid_entries.len();
            match code {
                KeyCode::Up => { if *cursor > 0 { *cursor -= 1; } }
                KeyCode::Down => { if *cursor + 1 < total { *cursor += 1; } }
                KeyCode::Char('k') if !ctrl => { if *cursor > 0 { *cursor -= 1; } }
                KeyCode::Char('j') if !ctrl => { if *cursor + 1 < total { *cursor += 1; } }
                KeyCode::Char(' ') => { if let Some(s) = selected.get_mut(*cursor) { *s = !*s; } }
                KeyCode::Char('a') | KeyCode::Char('A') => {
                    let all = !selected.is_empty() && selected.iter().all(|s| *s);
                    for s in selected.iter_mut() { *s = !all; }
                }
                KeyCode::Esc => {
                    let pl = playlist.clone();
                    let single = single_video_url.clone();
                    if pl.valid_entries.iter().any(|e| e.kind.as_deref() == Some("photo")) {
                        app.reset_to_input();
                    } else {
                        app.phase = Phase::PlaylistScope { playlist: pl, single_video_url: single, highlight: 0 };
                    }
                }
                KeyCode::Enter => {
                    let pl = playlist.clone();
                    let single = single_video_url.clone();
                    let chosen: Vec<PlaylistEntry> = pl.valid_entries.iter().zip(selected.iter()).filter(|(_, s)| **s).map(|(e, _)| e.clone()).collect();
                    if chosen.is_empty() { return; }
                    let all_photos = chosen.iter().all(|e| e.kind.as_deref() == Some("photo"));
                    if all_photos {
                        app.start_batch(pl, chosen, QualityTier::Best);
                    } else {
                        app.phase = Phase::PlaylistQuality { playlist: pl, selected_entries: chosen, highlight: 0, single_video_url: single };
                    }
                }
                _ => {}
            }
        }
        Phase::PlaylistQuality { playlist, selected_entries, highlight, single_video_url } => {
            match code {
                KeyCode::Up => { if *highlight > 0 { *highlight -= 1; } }
                KeyCode::Down => { if *highlight + 1 < QUALITY_TIERS.len() { *highlight += 1; } }
                KeyCode::Char('k') if !ctrl => { if *highlight > 0 { *highlight -= 1; } }
                KeyCode::Char('j') if !ctrl => { if *highlight + 1 < QUALITY_TIERS.len() { *highlight += 1; } }
                KeyCode::Char('a') | KeyCode::Char('A') => { if !ctrl { cycle_audio(app); } }
                KeyCode::Char('v') | KeyCode::Char('V') => { if !ctrl { cycle_video(app); } }
                KeyCode::Esc => {
                    let pl = playlist.clone();
                    let single = single_video_url.clone();
                    if pl.valid_entries.iter().any(|e| e.kind.as_deref() == Some("photo")) {
                        let selected: Vec<bool> = pl.valid_entries.iter().map(|e| !e.completed).collect();
                        app.phase = Phase::PlaylistItems { playlist: pl, selected, cursor: 0, single_video_url: single };
                    } else {
                        app.phase = Phase::PlaylistScope { playlist: pl, single_video_url: single, highlight: 0 };
                    }
                }
                KeyCode::Enter => { let tier = QUALITY_TIERS[*highlight]; let pl = playlist.clone(); let entries = selected_entries.clone(); app.start_batch(pl, entries, tier); }
                _ => {}
            }
        }
        Phase::PlaylistDone { dir, .. } => {
            match code {
                KeyCode::Char('o') | KeyCode::Char('O') => { let p = PathBuf::from(dir.clone()); reveal_in_file_manager(&p); }
                KeyCode::Enter | KeyCode::Esc => app.reset_to_input(),
                _ => {}
            }
        }
        Phase::Done { filepath } => {
            match code {
                KeyCode::Char('o') | KeyCode::Char('O') => { let p = PathBuf::from(filepath.clone()); reveal_in_file_manager(&p); }
                KeyCode::Enter | KeyCode::Esc => app.reset_to_input(),
                _ => {}
            }
        }
        Phase::Error { .. } => { if code == KeyCode::Enter || code == KeyCode::Esc { app.reset_to_input(); } }
    }
}

fn char_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices().nth(char_idx).map(|(i, _)| i).unwrap_or(s.len())
}
