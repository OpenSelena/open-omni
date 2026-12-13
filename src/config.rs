
use crate::args::{AudioFormat, CliArgs, FormatMode, MetadataOptions, SubtitleOptions, SubtitleValue, ThumbnailOptions, VideoFormat, SUPPORTED_AUDIO_FORMATS, SUPPORTED_VIDEO_FORMATS, resolve_output_dir};
use crate::theme::ThemeMode;
use crate::util::{config_dir, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleConfig { #[serde(skip_serializing_if = "Option::is_none")] pub enabled: Option<bool>, #[serde(skip_serializing_if = "Option::is_none")] pub languages: Option<String>, #[serde(skip_serializing_if = "Option::is_none")] pub embed: Option<bool> }
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailConfig { #[serde(skip_serializing_if = "Option::is_none")] pub enabled: Option<bool>, #[serde(skip_serializing_if = "Option::is_none")] pub write: Option<bool>, #[serde(skip_serializing_if = "Option::is_none")] pub embed: Option<bool> }
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataConfig { #[serde(skip_serializing_if = "Option::is_none")] pub enabled: Option<bool>, #[serde(skip_serializing_if = "Option::is_none")] pub embed_chapters: Option<bool> }

#[derive(Clone, Debug)]
pub enum BoolOr<T> { Bool(bool), Obj(T) }

#[derive(Clone, Debug, Default)]
pub struct UserConfig {
    pub output_dir: Option<String>, pub theme: Option<ThemeMode>, pub format: Option<FormatMode>,
    pub audio_format: Option<AudioFormat>, pub video_format: Option<VideoFormat>,
    pub subtitles: Option<BoolOr<SubtitleConfig>>, pub thumbnail: Option<BoolOr<ThumbnailConfig>>, pub metadata: Option<BoolOr<MetadataConfig>>,
    pub cookies: Option<String>, pub cookies_from_browser: Option<String>, pub proxy: Option<String>,
    pub geo_bypass: Option<bool>, pub geo_country: Option<String>, pub limit_rate: Option<String>,
    pub sponsorblock: Option<bool>, pub sponsorblock_remove: Option<String>, pub output_template: Option<String>, pub concurrency: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct CookieOptions { pub file: Option<String>, pub browser: Option<String> }

#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub out_dir: PathBuf, pub theme_mode: ThemeMode, pub format: Option<FormatMode>,
    pub audio_format: Option<AudioFormat>, pub video_format: Option<VideoFormat>, pub auto_select: Option<FormatMode>,
    pub subtitles: Option<SubtitleOptions>, pub thumbnail: Option<ThumbnailOptions>, pub metadata: Option<MetadataOptions>,
    pub cookies: Option<CookieOptions>, pub proxy: Option<String>, pub geo_bypass: Option<bool>, pub geo_country: Option<String>,
    pub limit_rate: Option<String>, pub sponsorblock: Option<bool>, pub sponsorblock_remove: Option<String>,
    pub output_template: Option<String>, pub concurrency: Option<u64>,
}

pub fn resolve_config_path() -> PathBuf { config_dir().join("config.json") }

fn valid_country(v: &str) -> bool { v.len() == 2 && v.chars().all(|c| c.is_ascii_alphabetic()) }
fn valid_rate(v: &str) -> bool {
    let t = v.trim_end_matches(['k','K','m','M','g','G','b','B']);
    !t.is_empty() && t.parse::<f64>().map(|n| n >= 0.0).unwrap_or(false) && t.chars().all(|c| c.is_ascii_digit() || c == '.')
}

pub fn load_config_from(path: &Path, on_warning: &mut dyn FnMut(String)) -> UserConfig {
    let content = match std::fs::read_to_string(path) { Ok(c) => c, Err(_) => return UserConfig::default() };
    let parsed: Value = match serde_json::from_str(&content) { Ok(v) => v, Err(e) => { on_warning(format!("[open-omni] warning: failed to parse config at {}: {}", path.display(), e)); return UserConfig::default(); } };
    let obj = match parsed.as_object() { Some(o) => o.clone(), None => { on_warning(format!("[open-omni] warning: config at {} must be a JSON object", path.display())); return UserConfig::default(); } };
    let mut r = UserConfig::default();
    let get_str = |k: &str| obj.get(k);
    if let Some(v) = get_str("outputDir").or_else(|| get_str("outDir")) {
        match v.as_str() { Some(s) if !s.trim().is_empty() => r.output_dir = Some(s.trim().to_string()), _ => on_warning(format!("[open-omni] warning: invalid outputDir in {} (expected string)", path.display())) }
    }
    if let Some(v) = get_str("theme") { match v.as_str().and_then(ThemeMode::parse) { Some(t) => r.theme = Some(t), None => on_warning(format!("[open-omni] warning: invalid theme in {} (expected auto, light, or dark)", path.display())) } }
    if let Some(v) = get_str("format") { match v.as_str() { Some("best") => r.format = Some(FormatMode::Best), Some("mp3") => r.format = Some(FormatMode::Mp3), _ => on_warning(format!("[open-omni] warning: invalid format in {} (expected best or mp3)", path.display())) } }
    if let Some(v) = get_str("audioFormat") { match v.as_str().and_then(AudioFormat::parse) { Some(f) => r.audio_format = Some(f), None => on_warning(format!("[open-omni] warning: invalid audioFormat in {}", path.display())) } }
    if let Some(v) = get_str("videoFormat") { match v.as_str().and_then(VideoFormat::parse) { Some(f) => r.video_format = Some(f), None => on_warning(format!("[open-omni] warning: invalid videoFormat in {}", path.display())) } }
    if let Some(v) = get_str("subtitles") {
        if let Some(b) = v.as_bool() { r.subtitles = Some(BoolOr::Bool(b)); }
        else if let Ok(c) = serde_json::from_value::<SubtitleConfig>(v.clone()) { r.subtitles = Some(BoolOr::Obj(c)); }
        else { on_warning(format!("[open-omni] warning: invalid subtitles setting in {}", path.display())); }
    }
    if let Some(v) = get_str("thumbnail") {
        if let Some(b) = v.as_bool() { r.thumbnail = Some(BoolOr::Bool(b)); }
        else if let Ok(c) = serde_json::from_value::<ThumbnailConfig>(v.clone()) { r.thumbnail = Some(BoolOr::Obj(c)); }
        else { on_warning(format!("[open-omni] warning: invalid thumbnail setting in {}", path.display())); }
    }
    if let Some(v) = get_str("metadata") {
        if let Some(b) = v.as_bool() { r.metadata = Some(BoolOr::Bool(b)); }
        else if let Ok(c) = serde_json::from_value::<MetadataConfig>(v.clone()) { r.metadata = Some(BoolOr::Obj(c)); }
        else { on_warning(format!("[open-omni] warning: invalid metadata setting in {}", path.display())); }
    }
    macro_rules! str_field { ($key:expr, $field:ident, $label:expr) => { if let Some(v) = get_str($key) { match v.as_str() { Some(s) if !s.trim().is_empty() => r.$field = Some(s.trim().to_string()), _ => on_warning(format!("[open-omni] warning: invalid {} in {} (expected string)", $label, path.display())) } } } }
    str_field!("cookies", cookies, "cookies setting");
    str_field!("cookiesFromBrowser", cookies_from_browser, "cookiesFromBrowser setting");
    str_field!("proxy", proxy, "proxy");
    str_field!("sponsorblockRemove", sponsorblock_remove, "sponsorblockRemove setting");
    str_field!("outputTemplate", output_template, "outputTemplate setting");
    if let Some(v) = get_str("geoBypass") { match v.as_bool() { Some(b) => r.geo_bypass = Some(b), None => on_warning(format!("[open-omni] warning: invalid geoBypass setting in {} (expected boolean)", path.display())) } }
    if let Some(v) = get_str("geoCountry") { match v.as_str() { Some(s) if valid_country(s.trim()) => r.geo_country = Some(s.trim().to_uppercase()), _ => on_warning(format!("[open-omni] warning: invalid geoCountry in {} (expected 2-letter country code)", path.display())) } }
    if let Some(v) = get_str("limitRate") { match v.as_str() { Some(s) if valid_rate(s.trim()) => r.limit_rate = Some(s.trim().to_string()), _ => on_warning(format!("[open-omni] warning: invalid limitRate in {} (expected format like 50K, 1.5M, 2G)", path.display())) } }
    if let Some(v) = get_str("sponsorblock") { match v.as_bool() { Some(b) => r.sponsorblock = Some(b), None => on_warning(format!("[open-omni] warning: invalid sponsorblock setting in {} (expected boolean)", path.display())) } }
    if let Some(v) = get_str("concurrency") {
        let n = v.as_u64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && *f >= 1.0).map(|f| f as u64));
        match n { Some(c) if c >= 1 => r.concurrency = Some(c), _ => on_warning(format!("[open-omni] warning: invalid concurrency in {} (expected positive integer)", path.display())) }
    }
    r
}

pub fn load_config() -> UserConfig { load_config_from(&resolve_config_path(), &mut |m| eprintln!("{}", m)) }

pub fn user_config_to_value(c: &UserConfig) -> Value {
    let mut m = serde_json::Map::new();
    let mut ins = |k: &str, v: Value| { m.insert(k.to_string(), v); };
    if let Some(v) = &c.output_dir { ins("outputDir", Value::String(v.clone())); }
    if let Some(v) = &c.theme { ins("theme", Value::String(v.as_str().into())); }
    if let Some(v) = &c.format { ins("format", Value::String(v.as_str().into())); }
    if let Some(v) = &c.audio_format { ins("audioFormat", Value::String(v.as_str().into())); }
    if let Some(v) = &c.video_format { ins("videoFormat", Value::String(v.as_str().into())); }
    if let Some(v) = &c.subtitles { ins("subtitles", match v { BoolOr::Bool(b) => Value::Bool(*b), BoolOr::Obj(o) => serde_json::to_value(o).unwrap_or(Value::Null) }); }
    if let Some(v) = &c.thumbnail { ins("thumbnail", match v { BoolOr::Bool(b) => Value::Bool(*b), BoolOr::Obj(o) => serde_json::to_value(o).unwrap_or(Value::Null) }); }
    if let Some(v) = &c.metadata { ins("metadata", match v { BoolOr::Bool(b) => Value::Bool(*b), BoolOr::Obj(o) => serde_json::to_value(o).unwrap_or(Value::Null) }); }
    if let Some(v) = &c.cookies { ins("cookies", Value::String(v.clone())); }
    if let Some(v) = &c.cookies_from_browser { ins("cookiesFromBrowser", Value::String(v.clone())); }
    if let Some(v) = &c.proxy { ins("proxy", Value::String(v.clone())); }
    if let Some(v) = &c.geo_bypass { ins("geoBypass", Value::Bool(*v)); }
    if let Some(v) = &c.geo_country { ins("geoCountry", Value::String(v.clone())); }
    if let Some(v) = &c.limit_rate { ins("limitRate", Value::String(v.clone())); }
    if let Some(v) = &c.sponsorblock { ins("sponsorblock", Value::Bool(*v)); }
    if let Some(v) = &c.sponsorblock_remove { ins("sponsorblockRemove", Value::String(v.clone())); }
    if let Some(v) = &c.output_template { ins("outputTemplate", Value::String(v.clone())); }
    if let Some(v) = &c.concurrency { ins("concurrency", Value::Number((*v).into())); }
    Value::Object(m)
}

pub fn save_config_to(c: &UserConfig, path: &Path) {
    crate::util::ensure_dir_private(path.parent().unwrap_or(Path::new(".")));
    let text = serde_json::to_string_pretty(&user_config_to_value(c)).unwrap_or_else(|_| "{}".into()) + "\n";
    let _ = std::fs::write(path, text);
    crate::util::set_mode(path, 0o600);
}
pub fn save_config(c: &UserConfig) { save_config_to(c, &resolve_config_path()); }

pub fn resolve_effective_theme(cli: Option<ThemeMode>, cfg: Option<ThemeMode>) -> ThemeMode { cli.or(cfg).unwrap_or(ThemeMode::Auto) }

pub fn resolve_effective_subtitles(cli: Option<SubtitleOptions>, cfg_sub: &Option<BoolOr<SubtitleConfig>>) -> Option<SubtitleOptions> {
    let norm: Option<SubtitleConfig> = match cfg_sub { Some(BoolOr::Bool(b)) => Some(SubtitleConfig { enabled: Some(*b), languages: None, embed: None }), Some(BoolOr::Obj(o)) => Some(o.clone()), None => None };
    if let Some(cli_s) = cli {
        return Some(SubtitleOptions { enabled: cli_s.enabled, languages: cli_s.languages.or_else(|| norm.as_ref().and_then(|n| n.languages.clone())), embed: cli_s.embed.or_else(|| norm.as_ref().and_then(|n| n.embed)) });
    }
    if let Some(n) = norm { if n.enabled.unwrap_or(false) { return Some(SubtitleOptions { enabled: true, languages: n.languages, embed: n.embed }); } }
    None
}
pub fn resolve_effective_thumbnail(cli: Option<ThumbnailOptions>, cfg_t: &Option<BoolOr<ThumbnailConfig>>) -> Option<ThumbnailOptions> {
    let norm: Option<ThumbnailConfig> = match cfg_t { Some(BoolOr::Bool(b)) => Some(ThumbnailConfig { enabled: Some(*b), write: Some(*b), embed: None }), Some(BoolOr::Obj(o)) => Some(o.clone()), None => None };
    if let Some(cli_t) = cli {
        let write_default = norm.as_ref().and_then(|n| n.write).map(|w| w != false).unwrap_or(true);
        return Some(ThumbnailOptions { enabled: cli_t.enabled, write: Some(cli_t.write.unwrap_or(write_default)), embed: cli_t.embed.or_else(|| norm.as_ref().and_then(|n| n.embed)) });
    }
    if let Some(n) = norm { if n.enabled.unwrap_or(false) { return Some(ThumbnailOptions { enabled: true, write: Some(n.write.unwrap_or(true)), embed: n.embed }); } }
    None
}
pub fn resolve_effective_metadata(cli: Option<MetadataOptions>, cfg_m: &Option<BoolOr<MetadataConfig>>) -> Option<MetadataOptions> {
    let norm: Option<MetadataConfig> = match cfg_m { Some(BoolOr::Bool(b)) => Some(MetadataConfig { enabled: Some(*b), embed_chapters: None }), Some(BoolOr::Obj(o)) => Some(o.clone()), None => None };
    if let Some(cli_m) = cli {
        let enabled = cli_m.enabled.or_else(|| norm.as_ref().and_then(|n| n.enabled));
        let chapters = cli_m.embed_chapters.or_else(|| norm.as_ref().and_then(|n| n.embed_chapters));
        if enabled.unwrap_or(false) || chapters.unwrap_or(false) { return Some(MetadataOptions { enabled: Some(enabled.unwrap_or(false)), embed_chapters: Some(chapters.unwrap_or(false)) }); }
        return None;
    }
    if let Some(n) = norm { if n.enabled.unwrap_or(false) || n.embed_chapters.unwrap_or(false) { return Some(MetadataOptions { enabled: Some(n.enabled.unwrap_or(false)), embed_chapters: Some(n.embed_chapters.unwrap_or(false)) }); } }
    None
}

pub fn resolve_effective_proxy(cli: Option<&str>, env: &HashMap<String,String>, cfg_proxy: Option<&str>) -> Option<String> {
    if let Some(p) = cli { if !p.trim().is_empty() { return Some(p.trim().to_string()); } }
    for key in ["ALL_PROXY","all_proxy","HTTPS_PROXY","https_proxy","HTTP_PROXY","http_proxy"] {
        if let Some(v) = env.get(key) { if !v.trim().is_empty() { return Some(v.trim().to_string()); } }
    }
    if let Some(p) = cfg_proxy { if !p.trim().is_empty() { return Some(p.trim().to_string()); } }
    None
}

pub fn resolve_runtime_config(args: &CliArgs, user: &UserConfig) -> RuntimeConfig {
    let env_map: HashMap<String,String> = std::env::vars().collect();
    let env_dir = std::env::var("OPEN_OMNI_DIR").ok();
    RuntimeConfig {
        out_dir: resolve_output_dir(args.output_dir.as_deref(), env_dir.as_deref(), user.output_dir.as_deref()),
        theme_mode: resolve_effective_theme(args.theme_mode, user.theme),
        format: args.format.or(user.format),
        audio_format: args.audio_format.or(user.audio_format),
        video_format: args.video_format.or(user.video_format),
        auto_select: args.format.or(if args.audio_format.is_some() { Some(FormatMode::Mp3) } else { None }),
        subtitles: resolve_effective_subtitles(crate::args::to_subtitle_options(args), &user.subtitles),
        thumbnail: resolve_effective_thumbnail(crate::args::to_thumbnail_options(args), &user.thumbnail),
        metadata: resolve_effective_metadata(crate::args::to_metadata_options(args), &user.metadata),
        cookies: match (&args.cookies, &args.cookies_from_browser, &user.cookies, &user.cookies_from_browser) {
            (None, None, None, None) => None,
            (c, b, uc, ub) => Some(CookieOptions { file: c.clone().or_else(|| uc.clone()), browser: b.clone().or_else(|| ub.clone()) }),
        },
        proxy: resolve_effective_proxy(args.proxy.as_deref(), &env_map, user.proxy.as_deref()),
        geo_bypass: if args.geo_bypass_set { Some(args.geo_bypass) } else { user.geo_bypass },
        geo_country: args.geo_country.clone().or_else(|| user.geo_country.clone()),
        limit_rate: args.limit_rate.clone().or_else(|| user.limit_rate.clone()),
        sponsorblock: if args.sponsorblock_set { Some(true) } else { user.sponsorblock.or(if user.sponsorblock_remove.is_some() { Some(true) } else { None }) },
        sponsorblock_remove: args.sponsorblock_remove.clone().or_else(|| user.sponsorblock_remove.clone()),
        output_template: args.output_template.clone().or_else(|| user.output_template.clone()),
        concurrency: args.concurrency.or(user.concurrency),
    }
}

pub const VALID_CONFIG_KEYS: &[&str] = &["outputDir","theme","format","audioFormat","videoFormat","subtitles","thumbnail","metadata","cookies","cookiesFromBrowser","proxy","geoBypass","geoCountry","limitRate","sponsorblock","sponsorblockRemove","outputTemplate","concurrency"];
pub fn is_valid_config_key(k: &str) -> bool { VALID_CONFIG_KEYS.contains(&k) }

pub fn set_config_value_at(key: &str, raw: &str, path: &Path) -> Result<UserConfig> {
    if !is_valid_config_key(key) { return Err(format!("Unknown config key: \"{}\". Supported keys: {}", key, VALID_CONFIG_KEYS.join(", "))); }
    let trimmed = raw.trim();
    let mut existing = load_config_from(path, &mut |_| {});
    match key {
        "theme" => { existing.theme = Some(ThemeMode::parse(trimmed).ok_or_else(|| format!("Invalid theme: \"{}\". Expected auto, dark, or light.", trimmed))?); }
        "audioFormat" => { if !SUPPORTED_AUDIO_FORMATS.contains(&trimmed) { return Err(format!("Invalid audioFormat: \"{}\". Expected one of: {}", trimmed, SUPPORTED_AUDIO_FORMATS.join(", "))); } existing.audio_format = AudioFormat::parse(trimmed); }
        "videoFormat" => { if !SUPPORTED_VIDEO_FORMATS.contains(&trimmed) { return Err(format!("Invalid videoFormat: \"{}\". Expected one of: {}", trimmed, SUPPORTED_VIDEO_FORMATS.join(", "))); } existing.video_format = VideoFormat::parse(trimmed); }
        "format" => { existing.format = Some(match trimmed { "best" => FormatMode::Best, "mp3" => FormatMode::Mp3, _ => return Err(format!("Invalid format: \"{}\". Expected \"best\" or \"mp3\".", trimmed)) }); }
        "geoBypass" | "sponsorblock" => {
            let b = match trimmed { "true"|"1" => true, "false"|"0" => false, _ => return Err(format!("Invalid boolean value for {}: \"{}\". Expected true or false.", key, trimmed)) };
            if key == "geoBypass" { existing.geo_bypass = Some(b); } else { existing.sponsorblock = Some(b); }
        }
        "concurrency" => { match trimmed.parse::<u64>() { Ok(n) if n >= 1 => existing.concurrency = Some(n), _ => return Err(format!("Invalid concurrency: \"{}\". Expected positive integer >= 1.", trimmed)) } }
        "outputTemplate" => existing.output_template = Some(trimmed.to_string()),
        "outputDir" => existing.output_dir = Some(trimmed.to_string()),
        "cookies" => existing.cookies = Some(trimmed.to_string()),
        "cookiesFromBrowser" => existing.cookies_from_browser = Some(trimmed.to_string()),
        "proxy" => existing.proxy = Some(trimmed.to_string()),
        "geoCountry" => existing.geo_country = Some(trimmed.to_string()),
        "limitRate" => existing.limit_rate = Some(trimmed.to_string()),
        "sponsorblockRemove" => existing.sponsorblock_remove = Some(trimmed.to_string()),
        _ => return Err(format!("Config key \"{}\" cannot be set directly via CLI", key)),
    }
    save_config_to(&existing, path);
    Ok(existing)
}
pub fn set_config_value(key: &str, raw: &str) -> Result<UserConfig> { set_config_value_at(key, raw, &resolve_config_path()) }

pub fn config_get_value(c: &UserConfig, key: &str) -> Option<String> {
    let v = user_config_to_value(c);
    match v.get(key) { Some(Value::String(s)) => Some(s.clone()), Some(Value::Bool(b)) => Some(b.to_string()), Some(Value::Number(n)) => Some(n.to_string()), Some(other) => Some(serde_json::to_string_pretty(other).unwrap_or_default()), None => None }
}

#[allow(dead_code)]
fn _unused(_s: SubtitleValue) {}
