
use crate::completion::{normalize_shell, CompletionTarget};
use crate::known_folders::resolve_platform_downloads_dir;
use crate::theme::ThemeMode;
use crate::time::parse_time_range;
use crate::util::{expand_path, resolve_absolute};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AudioFormat { Best, Aac, Flac, Mp3, M4a, Opus, Vorbis, Wav, Alac }
impl AudioFormat {
    pub fn as_str(&self) -> &'static str { match self { Self::Best=>"best", Self::Aac=>"aac", Self::Flac=>"flac", Self::Mp3=>"mp3", Self::M4a=>"m4a", Self::Opus=>"opus", Self::Vorbis=>"vorbis", Self::Wav=>"wav", Self::Alac=>"alac" } }
    pub fn parse(v: &str) -> Option<Self> { match v.trim().to_lowercase().as_str() { "best"=>Some(Self::Best),"aac"=>Some(Self::Aac),"flac"=>Some(Self::Flac),"mp3"=>Some(Self::Mp3),"m4a"=>Some(Self::M4a),"opus"=>Some(Self::Opus),"vorbis"=>Some(Self::Vorbis),"wav"=>Some(Self::Wav),"alac"=>Some(Self::Alac),_=>None } }
    pub fn all_str() -> &'static str { "best, aac, flac, mp3, m4a, opus, vorbis, wav, or alac" }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VideoFormat { Mp4, Mkv, Webm }
impl VideoFormat {
    pub fn as_str(&self) -> &'static str { match self { Self::Mp4=>"mp4", Self::Mkv=>"mkv", Self::Webm=>"webm" } }
    pub fn parse(v: &str) -> Option<Self> { match v.trim().to_lowercase().as_str() { "mp4"=>Some(Self::Mp4),"mkv"=>Some(Self::Mkv),"webm"=>Some(Self::Webm),_=>None } }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FormatMode { Best, Mp3 }
impl FormatMode { pub fn as_str(&self) -> &'static str { match self { Self::Best=>"best", Self::Mp3=>"mp3" } } }

pub const SUPPORTED_AUDIO_FORMATS: &[&str] = &["best","aac","flac","mp3","m4a","opus","vorbis","wav","alac"];
pub const SUPPORTED_VIDEO_FORMATS: &[&str] = &["mp4","mkv","webm"];

#[derive(Clone, Debug, Default)]
pub struct SubtitleOptions { pub enabled: bool, pub languages: Option<String>, pub embed: Option<bool> }
#[derive(Clone, Debug, Default)]
pub struct ThumbnailOptions { pub enabled: bool, pub write: Option<bool>, pub embed: Option<bool> }
#[derive(Clone, Debug, Default)]
pub struct MetadataOptions { pub enabled: Option<bool>, pub embed_chapters: Option<bool> }

#[derive(Clone, Debug, Default)]
pub struct CliArgs {
    pub help: bool, pub version: bool, pub initial_url: Option<String>,
    pub theme_mode: Option<ThemeMode>, pub format: Option<FormatMode>,
    pub audio_format: Option<AudioFormat>, pub video_format: Option<VideoFormat>,
    pub output_dir: Option<String>, pub update_ytdlp: bool, pub update_gallerydl: bool,
    pub force: bool, pub subtitles: Option<SubtitleValue>, pub embed_subs: bool,
    pub thumb: bool, pub embed_thumb: bool, pub metadata: bool, pub embed_chapters: bool,
    pub photos_only: bool, pub videos_only: bool, pub cookies: Option<String>,
    pub cookies_from_browser: Option<String>, pub completion: Option<CompletionTarget>,
    pub skip_existing: bool, pub time: Option<String>, pub proxy: Option<String>,
    pub geo_bypass: bool, pub geo_country: Option<String>, pub limit_rate: Option<String>,
    pub sponsorblock: bool, pub sponsorblock_remove: Option<String>,
    pub output_template: Option<String>, pub concurrency: Option<u64>, pub watch: bool,
    pub error: Option<String>,
    pub geo_bypass_set: bool, pub sponsorblock_set: bool,
}

#[derive(Clone, Debug)]
pub enum SubtitleValue { Flag, Langs(String) }

pub fn to_subtitle_options(args: &CliArgs) -> Option<SubtitleOptions> {
    if args.subtitles.is_none() && !args.embed_subs { return None; }
    Some(SubtitleOptions { enabled: true, languages: match &args.subtitles { Some(SubtitleValue::Langs(s)) => Some(s.clone()), _ => None }, embed: Some(args.embed_subs) })
}
pub fn to_thumbnail_options(args: &CliArgs) -> Option<ThumbnailOptions> {
    if !args.thumb && !args.embed_thumb { return None; }
    Some(ThumbnailOptions { enabled: true, write: Some(args.thumb), embed: Some(args.embed_thumb) })
}
pub fn to_metadata_options(args: &CliArgs) -> Option<MetadataOptions> {
    if !args.metadata && !args.embed_chapters { return None; }
    Some(MetadataOptions { enabled: if args.metadata { Some(true) } else { None }, embed_chapters: if args.embed_chapters { Some(true) } else { None } })
}

fn err(result: CliArgs, msg: String) -> CliArgs { let mut r = result; r.error = Some(msg); r }

pub fn parse_args(args: &[String]) -> CliArgs {
    let mut result = CliArgs::default();
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].clone();
        macro_rules! next_val { () => {{ i += 1; if i < args.len() { Some(args[i].clone()) } else { None } }} }
        if arg == "-h" || arg == "--help" { result.help = true; }
        else if arg == "-v" || arg == "--version" { result.version = true; }
        else if arg == "-U" || arg == "--update" { result.update_ytdlp = true; result.update_gallerydl = true; }
        else if arg == "--update-ytdlp" { result.update_ytdlp = true; }
        else if arg == "--update-gallerydl" { result.update_gallerydl = true; }
        else if arg == "--force" { result.force = true; }
        else if arg == "--embed-subs" { result.embed_subs = true; }
        else if arg == "--thumb" { result.thumb = true; }
        else if arg == "--embed-thumb" { result.embed_thumb = true; }
        else if arg == "--metadata" || arg == "--add-metadata" { result.metadata = true; }
        else if arg == "--embed-chapters" { result.embed_chapters = true; }
        else if let Some(v) = arg.strip_prefix("--subs=") { result.subtitles = Some(if v.is_empty() { SubtitleValue::Flag } else { SubtitleValue::Langs(v.to_string()) }); }
        else if arg == "--subs" {
            let next = args.get(i+1).cloned();
            if let Some(n) = next { if !n.starts_with('-') && !n.contains('/') && !n.contains('.') { result.subtitles = Some(SubtitleValue::Langs(n)); i += 1; } else { result.subtitles = Some(SubtitleValue::Flag); } } else { result.subtitles = Some(SubtitleValue::Flag); }
        }
        else if arg == "--best" {
            if result.format == Some(FormatMode::Mp3) { return err(result, "cannot use both --best and --mp3".into()); }
            if result.audio_format.is_some() { return err(result, "cannot use both --best and --audio-format".into()); }
            result.format = Some(FormatMode::Best);
        }
        else if arg == "--mp3" {
            if result.format == Some(FormatMode::Best) { return err(result, "cannot use both --best and --mp3".into()); }
            result.format = Some(FormatMode::Mp3);
        }
        else if arg == "--audio-format" || arg.starts_with("--audio-format=") {
            if result.format == Some(FormatMode::Best) { return err(result, "cannot use both --best and --audio-format".into()); }
            let value = if arg == "--audio-format" { next_val!() } else { Some(arg.strip_prefix("--audio-format=").unwrap().to_string()) };
            let value = match value { Some(v) if !v.is_empty() => v, _ => return err(result, "--audio-format needs a format: best, aac, flac, mp3, m4a, opus, vorbis, wav, or alac".into()) };
            match AudioFormat::parse(&value) { Some(f) => result.audio_format = Some(f), None => return err(result, format!("unknown audio format \u{201c}{}\u{201d} \u{2014} use best, aac, flac, mp3, m4a, opus, vorbis, wav, or alac", value)) }
        }
        else if arg == "--video-format" || arg.starts_with("--video-format=") {
            let value = if arg == "--video-format" { next_val!() } else { Some(arg.strip_prefix("--video-format=").unwrap().to_string()) };
            let value = match value { Some(v) if !v.is_empty() => v, _ => return err(result, "--video-format needs a format: mp4, mkv, or webm".into()) };
            match VideoFormat::parse(&value) { Some(f) => result.video_format = Some(f), None => return err(result, format!("unknown video format \u{201c}{}\u{201d} \u{2014} use mp4, mkv, or webm", value)) }
        }
        else if arg == "-o" || arg == "--output" {
            match next_val!() { Some(v) => result.output_dir = Some(v), None => return err(result, format!("{} needs a directory path", arg)) }
        }
        else if let Some(v) = arg.strip_prefix("--output=") {
            if v.is_empty() { return err(result, "--output needs a directory path".into()); } result.output_dir = Some(v.to_string());
        }
        else if arg == "--output-template" || arg == "--template" {
            let value = next_val!();
            match value { Some(v) if !(v.starts_with('-') && v.len() > 1) => result.output_template = Some(v), _ => return err(result, format!("{} needs a template string", arg)) }
        }
        else if arg.starts_with("--output-template=") || arg.starts_with("--template=") {
            let (prefix, v) = if let Some(v) = arg.strip_prefix("--output-template=") { ("--output-template", v) } else { ("--template", arg.strip_prefix("--template=").unwrap()) };
            if v.is_empty() { return err(result, format!("{} needs a template string", prefix)); } result.output_template = Some(v.to_string());
        }
        else if arg == "--concurrency" || arg == "-c" {
            let value = next_val!();
            let value = match value { Some(v) if !(v.starts_with('-') && !is_int_like(&v)) => v, _ => return err(result, format!("{} needs a number", arg)) };
            match value.parse::<i64>() { Ok(n) if n >= 1 => result.concurrency = Some(n as u64), Ok(_) => return err(result, format!("{} must be at least 1", arg)), Err(_) => return err(result, format!("{} must be a positive integer", arg)) }
        }
        else if arg.starts_with("--concurrency=") || arg.starts_with("-c=") {
            let prefix = if arg.starts_with("--concurrency=") { "--concurrency=" } else { "-c=" };
            let v = arg.strip_prefix(prefix).unwrap();
            if v.is_empty() { return err(result, format!("{} needs a number", prefix.trim_end_matches('='))); }
            match v.parse::<i64>() { Ok(n) if n >= 1 => result.concurrency = Some(n as u64), Ok(_) => return err(result, format!("{} must be at least 1", prefix.trim_end_matches('='))), Err(_) => return err(result, format!("{} must be a positive integer", prefix.trim_end_matches('='))) }
        }
        else if arg == "-w" || arg == "--watch" { result.watch = true; }
        else if arg == "--theme" {
            match next_val!() { Some(v) => match ThemeMode::parse(&v) { Some(t) => result.theme_mode = Some(t), None => return err(result, format!("unknown theme \u{201c}{}\u{201d} \u{2014} use auto, light, or dark", v)) }, None => return err(result, "--theme needs a value: auto, light, or dark".into()) }
        }
        else if let Some(v) = arg.strip_prefix("--theme=") {
            match ThemeMode::parse(v) { Some(t) => result.theme_mode = Some(t), None => return err(result, format!("unknown theme \u{201c}{}\u{201d} \u{2014} use auto, light, or dark", v)) }
        }
        else if arg == "--photos-only" { result.photos_only = true; }
        else if arg == "--videos-only" { result.videos_only = true; }
        else if arg == "--cookies" { match next_val!() { Some(v) => result.cookies = Some(v), None => return err(result, "--cookies needs a file path".into()) } }
        else if let Some(v) = arg.strip_prefix("--cookies=") { if v.is_empty() { return err(result, "--cookies needs a file path".into()); } result.cookies = Some(v.to_string()); }
        else if arg == "--cookies-from-browser" { match next_val!() { Some(v) => result.cookies_from_browser = Some(v), None => return err(result, "--cookies-from-browser needs a browser name or spec".into()) } }
        else if let Some(v) = arg.strip_prefix("--cookies-from-browser=") { if v.is_empty() { return err(result, "--cookies-from-browser needs a browser name or spec".into()); } result.cookies_from_browser = Some(v.to_string()); }
        else if arg == "--completion" || arg.starts_with("--completion=") {
            let value = if arg == "--completion" { next_val!() } else { Some(arg.strip_prefix("--completion=").unwrap().to_string()) };
            let value = match value { Some(v) if !v.is_empty() => v, _ => return err(result, "--completion needs a shell: bash, zsh, fish, or powershell".into()) };
            match normalize_shell(&value) { Some(t) => result.completion = Some(t), None => return err(result, format!("unknown shell \u{201c}{}\u{201d} \u{2014} use bash, zsh, fish, or powershell", value)) }
        }
        else if arg == "--skip-existing" { result.skip_existing = true; }
        else if arg == "--time" || arg == "--section" {
            match next_val!() { Some(v) => { if parse_time_range(&v).is_none() { return err(result, format!("invalid time range \"{}\" \u{2014} use MM:SS-MM:SS, HH:MM:SS-HH:MM:SS, or start-end seconds", v)); } result.time = Some(v); }, None => return err(result, format!("{} needs a time range (e.g. 01:30-03:45 or 90-180)", arg)) }
        }
        else if arg.starts_with("--time=") || arg.starts_with("--section=") {
            let prefix = if arg.starts_with("--time=") { "--time=" } else { "--section=" };
            let v = arg.strip_prefix(prefix).unwrap();
            if v.is_empty() { return err(result, format!("{} needs a time range (e.g. 01:30-03:45 or 90-180)", prefix.trim_end_matches('='))); }
            if parse_time_range(v).is_none() { return err(result, format!("invalid time range \"{}\" \u{2014} use MM:SS-MM:SS, HH:MM:SS-HH:MM:SS, or start-end seconds", v)); }
            result.time = Some(v.to_string());
        }
        else if arg == "--proxy" {
            match next_val!() { Some(v) if !v.starts_with('-') => result.proxy = Some(v), _ => return err(result, "--proxy needs a proxy URL".into()) }
        }
        else if let Some(v) = arg.strip_prefix("--proxy=") { if v.is_empty() { return err(result, "--proxy needs a proxy URL".into()); } result.proxy = Some(v.to_string()); }
        else if arg == "--geo-bypass" { result.geo_bypass = true; result.geo_bypass_set = true; }
        else if arg == "--geo-country" || arg == "--geo-bypass-country" {
            match next_val!() { Some(v) => { if !valid_country(&v) { return err(result, format!("{} needs a 2-letter country code (e.g. US, GB)", arg)); } result.geo_country = Some(v.to_uppercase()); }, None => return err(result, format!("{} needs a 2-letter country code", arg)) }
        }
        else if arg.starts_with("--geo-country=") || arg.starts_with("--geo-bypass-country=") {
            let prefix = if arg.starts_with("--geo-country=") { "--geo-country=" } else { "--geo-bypass-country=" };
            let v = arg.strip_prefix(prefix).unwrap();
            if !valid_country(v) { return err(result, format!("{} needs a 2-letter country code (e.g. US, GB)", prefix.trim_end_matches('='))); }
            result.geo_country = Some(v.to_uppercase());
        }
        else if arg == "--limit-rate" || arg == "--rate-limit" {
            match next_val!() { Some(v) => { if !valid_rate(&v) { return err(result, format!("invalid rate limit \u{201c}{}\u{201d} \u{2014} use format like 50K, 1.5M, 2G, or bytes", v)); } result.limit_rate = Some(v); }, None => return err(result, format!("{} needs a rate limit (e.g. 50K, 1.5M, 2G)", arg)) }
        }
        else if arg.starts_with("--limit-rate=") || arg.starts_with("--rate-limit=") {
            let v = arg.splitn(2, '=').nth(1).unwrap_or("").to_string();
            if !valid_rate(&v) { return err(result, format!("invalid rate limit \u{201c}{}\u{201d} \u{2014} use format like 50K, 1.5M, 2G, or bytes", v)); }
            result.limit_rate = Some(v);
        }
        else if arg == "--sponsorblock" { result.sponsorblock = true; result.sponsorblock_set = true; }
        else if arg == "--sponsorblock-remove" {
            match next_val!() { Some(v) if !v.starts_with('-') => { result.sponsorblock = true; result.sponsorblock_set = true; result.sponsorblock_remove = Some(v); }, _ => return err(result, "--sponsorblock-remove needs category names (e.g. all, default, sponsor, intro)".into()) }
        }
        else if let Some(v) = arg.strip_prefix("--sponsorblock-remove=") { if v.is_empty() { return err(result, "--sponsorblock-remove needs category names (e.g. all, default, sponsor, intro)".into()); } result.sponsorblock = true; result.sponsorblock_set = true; result.sponsorblock_remove = Some(v.to_string()); }
        else if arg.starts_with('-') { return err(result, format!("unknown option \u{201c}{}\u{201d}", arg)); }
        else { positional.push(arg); }
        i += 1;
    }
    if positional.len() > 1 { return err(result, "expected a single url".into()); }
    if positional.len() == 1 { result.initial_url = Some(positional[0].clone()); }
    if result.watch && result.initial_url.is_some() { return err(result, "cannot combine --watch with a direct URL".into()); }
    if result.photos_only && result.videos_only { return err(result, "cannot use both --photos-only and --videos-only".into()); }
    if result.format.is_some() && result.initial_url.is_none() && !result.help && !result.version && result.completion.is_none() && !result.watch {
        let f = result.format.unwrap().as_str().to_string(); return err(result, format!("--{} requires a url", f));
    }
    result
}

fn is_int_like(v: &str) -> bool { let s = v.strip_prefix('-').unwrap_or(v); !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) }
fn valid_country(v: &str) -> bool { v.len() == 2 && v.chars().all(|c| c.is_ascii_alphabetic()) }
fn valid_rate(v: &str) -> bool {
    let t = v.trim_end_matches(['k','K','m','M','g','G','b','B']);
    !t.is_empty() && t.parse::<f64>().map(|n| n >= 0.0).unwrap_or(false) && t.chars().all(|c| c.is_ascii_digit() || c == '.')
}

pub fn resolve_output_dir(cli: Option<&str>, env_dir: Option<&str>, config_dir: Option<&str>) -> PathBuf {
    if let Some(d) = cli { return resolve_absolute(&expand_path(d)); }
    if let Some(d) = env_dir { return resolve_absolute(&expand_path(d)); }
    if let Some(d) = config_dir { return resolve_absolute(&expand_path(d)); }
    resolve_platform_downloads_dir()
}
