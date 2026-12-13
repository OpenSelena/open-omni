
use crate::args::{parse_args, AudioFormat, FormatMode, SubtitleValue, VideoFormat};
use crate::completion::{generate_completion, CompletionTarget};
use crate::config::{load_config_from, set_config_value_at, user_config_to_value};
use crate::cookies::parse_netscape_cookie_content;
use crate::distribution::{generate_winget_manifests, validate_winget_manifests, WingetManifestOptions};
use crate::format::{format_bytes, format_duration, truncate, wrap_text};
use crate::format_cycle::{get_next_audio_format, get_next_video_format};
use crate::gallerydl::parse_gallery_dl_output;
use crate::history::add_to_history_at;
use crate::instagram::{extract_instagram_post_id, is_instagram_url};
use crate::ledger::{load_ledger_from, record_download_at, LedgerEntry};
use crate::platforms::{detect_platform, is_private_or_loopback_host, is_probably_url};
use crate::playlist::{build_quality_tier_args, parse_playlist_output, sanitize_filename, QualityTier};
use crate::sanitizer::{assert_contained_path, sanitize_error_message, strip_terminal_controls};
use crate::template::render_output_template;
use crate::time::{normalize_to_ytdlp_section, parse_time_range};
use crate::watcher::extract_url_from_text;
use crate::ytdlp::{build_choices, clean_yt_dlp_error, VideoInfo, RawFormat};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn strs(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }
fn tmp(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("omni-rust-test-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&p);
    let _ = std::fs::create_dir_all(&p);
    p
}

#[test]
fn args_url_and_best() {
    let a = parse_args(&strs(&["https://youtu.be/x", "--best"]));
    assert!(a.error.is_none());
    assert_eq!(a.initial_url.as_deref(), Some("https://youtu.be/x"));
    assert_eq!(a.format, Some(FormatMode::Best));
}
#[test]
fn args_conflicts() {
    assert_eq!(parse_args(&strs(&["--best", "--mp3"])).error.as_deref(), Some("cannot use both --best and --mp3"));
    assert_eq!(parse_args(&strs(&["--audio-format", "flac", "--best"])).error.as_deref(), Some("cannot use both --best and --audio-format"));
    assert_eq!(parse_args(&strs(&["--photos-only", "--videos-only"])).error.as_deref(), Some("cannot use both --photos-only and --videos-only"));
    assert_eq!(parse_args(&strs(&["--watch", "https://x.com/y"])).error.as_deref(), Some("cannot combine --watch with a direct URL"));
    assert!(parse_args(&strs(&["https://a.com", "https://b.com"])).error.is_some());
    assert!(parse_args(&strs(&["--unknown"])).error.unwrap().contains("unknown option"));
    assert!(parse_args(&strs(&["--mp3"])).error.unwrap().contains("requires a url"));
}
#[test]
fn args_values() {
    let a = parse_args(&strs(&["--audio-format=FLAC", "--video-format", "mkv", "-o", "~/Music", "--subs=es,en", "--time", "01:00-02:30", "--concurrency", "4", "--geo-country", "de", "--limit-rate", "1.5M", "--completion", "pwsh"]));
    assert!(a.error.is_none(), "{:?}", a.error);
    assert_eq!(a.audio_format, Some(AudioFormat::Flac));
    assert!(matches!(a.subtitles, Some(SubtitleValue::Langs(ref s)) if s == "es,en"));
    assert_eq!(a.time.as_deref(), Some("01:00-02:30"));
    assert_eq!(a.concurrency, Some(4));
    assert_eq!(a.geo_country.as_deref(), Some("DE"));
    assert_eq!(a.completion.map(|c| c.as_str()), Some("powershell"));
    assert!(parse_args(&strs(&["--audio-format", "bogus"])).error.is_some());
    assert!(parse_args(&strs(&["--time", "bad"])).error.is_some());
    assert!(parse_args(&strs(&["--concurrency", "0"])).error.is_some());
}
#[test]
fn time_parsing() {
    let r = parse_time_range("01:30-03:45").unwrap();
    assert_eq!(r.start_seconds, 90); assert_eq!(r.end_seconds, 225);
    assert_eq!(normalize_to_ytdlp_section("90-180").as_deref(), Some("*00:01:30-00:03:00"));
    assert!(parse_time_range("03:00-01:00").is_none());
    assert!(parse_time_range("1:99-2:00").is_none());
}
#[test]
fn format_helpers() {
    assert_eq!(format_bytes(1024.0), "1.0 KB");
    assert_eq!(format_bytes(512.0), "512 B");
    assert_eq!(format_duration(3661.0), "1:01:01");
    assert_eq!(format_duration(65.0), "1:05");
    assert_eq!(truncate("hello world", 8).chars().count(), 8);
    assert_eq!(wrap_text("one two three four", 9), vec!["one two".to_string(), "three".to_string(), "four".to_string()]);
}
#[test]
fn sanitizer_strips_and_redacts() {
    assert_eq!(strip_terminal_controls("a\x1b[31mRED\x1b[0mb", false), "aREDb");
    let msg = sanitize_error_message("GET https://user:pass@host/x?token=SECRET done Authorization: Bearer abc123");
    assert!(!msg.contains("pass"), "{}", msg);
    assert!(!msg.contains("SECRET"), "{}", msg);
    assert!(!msg.contains("abc123"), "{}", msg);
    assert!(sanitize_error_message("https://user@host/").contains("***@"));
}
#[test]
fn contained_path_blocks_escape() {
    let base = Path::new("/tmp/omni-base");
    assert!(assert_contained_path(base, Path::new("/tmp/omni-base/sub/f.txt"), false).is_ok());
    assert!(assert_contained_path(base, Path::new("/tmp/evil.txt"), false).is_err());
    assert!(assert_contained_path(base, Path::new("/tmp/omni-base/../evil.txt"), false).is_err());
}
#[test]
fn template_rendering() {
    let mut vars: HashMap<String, String> = HashMap::new();
    vars.insert("title".into(), "My Video: Part/1".into());
    vars.insert("uploader".into(), "Alice".into());
    vars.insert("ext".into(), "MP4".into());
    let out = render_output_template("%(uploader)s/%(title)s [%(index)02d].%(ext)s", &vars, 3);
    assert_eq!(out, "Alice/My Video_ Part_1 [03].mp4");
    let out2 = render_output_template("{title}-%(playlist_index)s", &vars, 12);
    assert_eq!(out2, "My Video_ Part_1-12");
}
#[test]
fn playlist_sanitize_and_parse() {
    assert_eq!(sanitize_filename("a/b:c*\"d\""), "abcd");
    let json = r#"{"id":"PL1","title":"My List","entries":[{"id":"v1","title":"First","url":"https://youtube.com/watch?v=v1","duration":61},{"id":"v2","title":"[Deleted video]"}]}"#;
    let pl = parse_playlist_output(json).unwrap();
    assert_eq!(pl.title, "My List");
    assert_eq!(pl.valid_entries.len(), 1);
    assert_eq!(pl.valid_entries[0].title, "First");
    assert_eq!(build_quality_tier_args(QualityTier::H720p, None, Some("mkv")), vec!["-f", "bv*[height<=720]+ba/b[height<=720]/best[height<=720]", "--merge-output-format", "mkv"]);
}
#[test]
fn gallerydl_parse_output() {
    let json = r#"[[1,{"dir":"x"}], [3,"https://img.example/a.jpg",{"extension":"jpg","filename":"a.jpg","title":"Hi","width":800}], [3,"https://vid.example/b.mp4",{"extension":"mp4"}]]"#;
    let items = parse_gallery_dl_output(json).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].kind, "photo"); assert_eq!(items[0].width, Some(800));
    assert_eq!(items[1].kind, "video");
    assert!(parse_gallery_dl_output("[]").is_err());
}
#[test]
fn cookies_netscape_filtering() {
    let content = ".instagram.com\tTRUE\t/\tTRUE\t9999999999\tsessionid\tabc\n.example.com\tFALSE\t/\tFALSE\t9999999999\tx\ty\n.instagram.com\tTRUE\t/\tTRUE\t1\texpired\tno\n";
    let header = parse_netscape_cookie_content(content, Some("instagram.com"));
    assert_eq!(header, "sessionid=abc");
    assert_eq!(parse_netscape_cookie_content(content, None), "");
}
#[test]
fn platforms_detection() {
    assert_eq!(detect_platform("https://youtu.be/abc").key, "youtube");
    assert_eq!(detect_platform("https://www.instagram.com/p/x/").key, "instagram");
    assert!(is_private_or_loopback_host("192.168.1.5"));
    assert!(is_private_or_loopback_host("::1"));
    assert!(!is_private_or_loopback_host("example.com"));
    assert!(is_probably_url("https://example.com/a?b=c"));
    assert!(!is_probably_url("not a url with spaces"));
}
#[test]
fn instagram_helpers() {
    assert!(is_instagram_url("https://www.instagram.com/reel/ABC123/"));
    assert_eq!(extract_instagram_post_id("https://www.instagram.com/p/ABC123/?igsh=zz").as_deref(), Some("ABC123"));
    assert_eq!(extract_instagram_post_id("https://www.instagram.com/someuser/"), None);
}
#[test]
fn bluesky_parse_thread() {
    let data: serde_json::Value = serde_json::from_str(r#"{"thread":{"post":{"author":{"handle":"alice.test","displayName":"Alice"},"record":{"text":"hello"},"embed":{"$type":"app.bsky.embed.images","images":[{"fullsize":"https://cdn.bsky.app/img/fullsize/x@jpeg","aspectRatio":{"width":100,"height":50}}]}}}}"#).unwrap();
    let r = crate::bluesky::parse_bluesky_thread(&data, "rk1").unwrap();
    assert_eq!(r.handle, "alice.test");
    assert_eq!(r.items.len(), 1);
    assert_eq!(r.items[0].kind, "photo"); assert_eq!(r.items[0].ext, "jpg");
}
#[test]
fn format_cycle_order() {
    assert_eq!(get_next_audio_format(AudioFormat::Mp3), AudioFormat::Flac);
    assert_eq!(get_next_audio_format(AudioFormat::Vorbis), AudioFormat::Mp3);
    assert_eq!(get_next_video_format(VideoFormat::Webm), VideoFormat::Mp4);
}
#[test]
fn build_choices_picks_heights() {
    let mk = |id: &str, ext: &str, vcodec: &str, acodec: &str, height: u32, abr: f64| RawFormat { format_id: id.into(), ext: Some(ext.into()), vcodec: Some(vcodec.into()), acodec: Some(acodec.into()), height: Some(height), width: None, abr: Some(abr), tbr: None, filesize: None, filesize_approx: None };
    let info = VideoInfo { id: Some("v".into()), title: "T".into(), uploader: None, duration: None, webpage_url: None, extractor: None, extractor_key: None,
        formats: Some(vec![mk("137","mp4","avc1","none",1080,0.0), mk("140","m4a","none","mp4a",0,128.0)]) };
    let choices = build_choices(&info, None, None);
    assert!(choices[0].label.starts_with("1080p"));
    assert_eq!(choices.last().unwrap().kind, "audio");
}
#[test]
fn clean_error_last_line() {
    let e = clean_yt_dlp_error("WARN x\nERROR: [youtube] v: Video unavailable");
    assert_eq!(e, "v: Video unavailable");
}
#[test]
fn watcher_url_extraction() {
    assert_eq!(extract_url_from_text("check this https://youtu.be/abc out").as_deref(), Some("https://youtu.be/abc"));
    assert_eq!(extract_url_from_text("http://192.168.1.10/x"), None);
    assert_eq!(extract_url_from_text("line1\nhttps://youtu.be/abc"), None);
}
#[test]
fn config_roundtrip_and_set() {
    let dir = tmp("config");
    let path = dir.join("config.json");
    std::fs::write(&path, r#"{"theme":"dark","audioFormat":"flac","concurrency":3,"bogus":true}"#).unwrap();
    let cfg = load_config_from(&path, &mut |m| panic!("unexpected warning: {}", m));
    assert_eq!(cfg.theme.map(|t| t.as_str()), Some("dark"));
    assert_eq!(cfg.audio_format, Some(AudioFormat::Flac));
    assert_eq!(cfg.concurrency, Some(3));
    let updated = set_config_value_at("theme", "light", &path).unwrap();
    assert_eq!(updated.theme.map(|t| t.as_str()), Some("light"));
    assert!(set_config_value_at("theme", "purple", &path).is_err());
    assert!(set_config_value_at("nope", "x", &path).is_err());
    let v = user_config_to_value(&updated);
    assert_eq!(v["theme"], "light");
}
#[test]
fn ledger_and_history_files() {
    let dir = tmp("ledger");
    let lpath = dir.join("ledger.json");
    let e = LedgerEntry { media_id: "m1".into(), platform: "youtube".into(), url: "https://youtu.be/1".into(), title: "T".into(), output_path: dir.join("f.mp4").to_string_lossy().into_owned(), file_size_bytes: None, format: Some("best".into()), completed_at: String::new() };
    record_download_at(e, &lpath);
    let loaded = load_ledger_from(&lpath);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].media_id, "m1");
    let hpath = dir.join("history.json");
    add_to_history_at("https://a.com/1", &hpath);
    let h = add_to_history_at("https://a.com/2", &hpath);
    assert_eq!(h.len(), 2); assert_eq!(h[0], "https://a.com/2");
}
#[test]
fn completion_scripts_cover_flags() {
    for t in [CompletionTarget::Bash, CompletionTarget::Zsh, CompletionTarget::Fish, CompletionTarget::Powershell] {
        let s = generate_completion(t);
        assert!(s.contains("best"), "{:?}", t);
        assert!(s.contains("cookies-from-browser"), "{:?}", t);
        assert!(s.contains("open-omni"), "{:?}", t);
    }
}
#[test]
fn winget_roundtrip() {
    let opts = WingetManifestOptions {
        package_identifier: "OpenSelena.OpenOmni".into(), package_version: "1.5.2".into(), package_locale: None,
        publisher: "OpenSelena".into(), publisher_url: "https://openselena.org".into(), package_url: "https://github.com/OpenSelena/open-omni".into(),
        license: "MIT".into(), license_url: "https://github.com/OpenSelena/open-omni/blob/main/LICENSE".into(),
        short_description: "Terminal media downloader".into(),
        installer_url: "https://github.com/OpenSelena/open-omni/releases/download/v1.5.2/open-omni-windows.zip".into(),
        installer_sha256: "A".repeat(64), commands: vec!["open-omni".into()], tags: vec!["video".into()],
    };
    let manifests = generate_winget_manifests(&opts).unwrap();
    let v = validate_winget_manifests(&manifests);
    assert!(v.valid, "{:?}", v.errors);
}
