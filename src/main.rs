
mod app;
mod args;
mod bluesky;
mod cli;
mod clipboard;
mod completion;
mod config;
mod cookies;
mod dispatcher;
mod distribution;
#[allow(dead_code)]
mod format;
mod format_cycle;
mod gallerydl;
mod history;
mod instagram;
mod known_folders;
mod ledger;
mod platforms;
mod playlist;
mod pool;
mod proxy_fetch;
mod sanitizer;
mod template;
mod theme;
mod time;
mod util;
mod watcher;
mod ytdlp;
#[cfg(test)]
mod tests;

use args::parse_args;
use config::{load_config, resolve_config_path, resolve_runtime_config, set_config_value, config_get_value};
use cookies::{cleanup_cookie_jar, parse_netscape_cookie_file, resolve_cookie_jar, CookieJar};
use sanitizer::{sanitize_error_message, strip_terminal_controls};
use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;
use watcher::{run_clipboard_watcher, WatchEvent, WatchOpts};

const HELP: &str = r#"
  Open Omni — grab any video. paste. download. done.

  Usage
    $ open-omni [url] [options]
    $ open-omni config <path|get|set>

  Commands
    config path                 print active config file path
    config get [key]            view saved configuration or specific key
    config set <key> <value>    permanently save preference (proxy, theme, format, etc.)

  Examples
    $ open-omni https://youtu.be/dQw4w9WgXcQ
    $ open-omni https://youtu.be/dQw4w9WgXcQ --best
    $ open-omni https://youtu.be/dQw4w9WgXcQ --mp3 -o ~/Music
    $ open-omni --watch --best  (monitors clipboard and auto-downloads copied links)
    $ open-omni config set proxy http://127.0.0.1:8080
    $ open-omni config set audioFormat flac
    $ open-omni -U              (updates bundled download engines)
    $ open-omni                 (prompts for a url)

  Options
    --best          skip picker and download highest video resolution
    --mp3           skip picker and extract audio as mp3
    --audio-format <f> extract audio with format (best, aac, flac, mp3, m4a, opus, etc.)
    --video-format <f> merge video into container format (mp4, mkv, webm)
    -w, --watch     watch system clipboard and automatically download copied links
    --metadata      embed metadata (artist, title, date) into container
    --embed-chapters embed chapter markers into media container
    --subs [langs]  download subtitles (default: English, or e.g. --subs es,en)
    --embed-subs    embed subtitles into video container file
    --thumb         download thumbnail image
    --embed-thumb   embed thumbnail into audio/video container file
    --photos-only   download only photos from post or carousel
    --videos-only   download only videos from post or carousel
    --skip-existing skip download if recorded in ledger and present on disk
    --time <range>  download time range (e.g. 01:00-02:30 or 60-150)
    --section <sec> alias for --time
    --cookies <path> load cookies from a Netscape format file
    --cookies-from-browser <b[+k][:p]> load cookies from browser (firefox, chrome, edge, zen, etc.)
    --proxy <url>   use HTTP/HTTPS/SOCKS proxy (e.g. http://127.0.0.1:8080 or socks5://...)
    --geo-bypass    bypass geographic restriction via fake X-Forwarded-For HTTP header
    --geo-country <code> bypass geographic restriction with 2-letter country code (e.g. US, DE)
    --limit-rate <rate> limit download speed (e.g. 50K, 1.5M, 2G)
    --sponsorblock   remove sponsored segments using SponsorBlock
    --sponsorblock-remove <cats> SponsorBlock categories to remove (default: all)
    --output-template <t> custom output template pattern
    -o, --output    output directory (default: ~/Downloads, or $OPEN_OMNI_DIR)
    -U, --update    update bundled engines (yt-dlp and gallery-dl) to latest version
    --update-ytdlp  update only bundled yt-dlp binary
    --update-gallerydl update only bundled gallery-dl binary
    --force         force overwrite existing downloads or re-fetch binaries
    --completion <sh> generate shell autocompletion (bash, zsh, fish, powershell)
    --theme <mode>  use auto, light, or dark for this run
    -h, --help      show this help
    -v, --version   show version

  Downloads are saved to ~/Downloads (or custom output directory).
  Powered by yt-dlp & gallery-dl — YouTube, X, Instagram, Threads, TikTok & 1800+ sites.
"#;

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.first().map(|s| s == "config").unwrap_or(false) {
        let code = handle_config(&raw);
        std::process::exit(code);
    }
    let args = parse_args(&raw);
    if let Some(err) = &args.error {
        eprintln!("open-omni: {}\nTry \u{201c}open-omni --help\u{201d} for usage.", err);
        std::process::exit(1);
    }
    if args.help { println!("{}", HELP); return; }
    if args.version { println!("{}", cli::VERSION); return; }
    if let Some(shell) = args.completion {
        let script = completion::generate_completion(shell);
        println!("{}", script);
        return;
    }
    if args.update_ytdlp || args.update_gallerydl {
        let mut has_failure = false;
        if args.update_ytdlp {
            match ytdlp::update_yt_dlp(args.force, &mut |s| eprintln!("[open-omni] {}", s)).await {
                Ok(r) => {
                    if r.updated {
                        match &r.previous_version {
                            Some(prev) if prev != &r.current_version => println!("\u{2713} yt-dlp updated: {} \u{2192} {}", prev, r.current_version),
                            _ => println!("\u{2713} yt-dlp updated to version {}", r.current_version),
                        }
                    } else { println!("\u{2713} yt-dlp is already up to date (version {})", r.current_version); }
                }
                Err(e) => { eprintln!("open-omni: yt-dlp update failed: {}", sanitize_error_message(&e)); has_failure = true; }
            }
        }
        if args.update_gallerydl {
            match gallerydl::update_gallery_dl(args.force, &mut |s| eprintln!("[open-omni] {}", s)).await {
                Ok(r) => {
                    if r.updated {
                        match &r.previous_version {
                            Some(prev) if prev != &r.current_version => println!("\u{2713} gallery-dl updated: {} \u{2192} {}", prev, r.current_version),
                            _ => println!("\u{2713} gallery-dl updated to version {}", r.current_version),
                        }
                    } else { println!("\u{2713} gallery-dl is already up to date (version {})", r.current_version); }
                }
                Err(e) => { eprintln!("open-omni: gallery-dl update failed: {}", sanitize_error_message(&e)); has_failure = true; }
            }
        }
        std::process::exit(if has_failure { 1 } else { 0 });
    }

    let user_config = load_config();
    let runtime = resolve_runtime_config(&args, &user_config);
    let is_tty = std::io::stdout().is_terminal();

    // Resolve cookies upfront only when explicitly configured (auto-recovery stays lazy).
    let mut cookie_jar: Option<CookieJar> = None;
    let mut cookie_file: Option<String> = None;
    let mut cookie_header: Option<String> = None;
    if let Some(opts) = &runtime.cookies {
        let mut ytdlp_path: Option<String> = None;
        if opts.browser.is_some() {
            match ytdlp::ensure_yt_dlp(&mut |s| eprintln!("[open-omni] {}", strip_terminal_controls(s, false))).await {
                Ok(p) => ytdlp_path = Some(p),
                Err(e) => { eprintln!("open-omni: {}", sanitize_error_message(&e)); std::process::exit(1); }
            }
        }
        match resolve_cookie_jar(opts, ytdlp_path.as_deref(), runtime.proxy.as_deref()) {
            Ok(Some(jar)) => {
                cookie_header = Some(parse_netscape_cookie_file(&jar.file_path, Some("instagram.com")));
                cookie_file = Some(jar.file_path.to_string_lossy().into_owned());
                cookie_jar = Some(jar);
            }
            Ok(None) => {}
            Err(e) => { eprintln!("open-omni: {}", sanitize_error_message(&e)); std::process::exit(1); }
        }
    }

    if args.watch {
        let format_label = runtime.format.map(|f| f.as_str().to_string()).unwrap_or_else(|| runtime.audio_format.map(|f| format!("audio ({})", f.as_str())).unwrap_or_else(|| "best".into()));
        println!("\x1b[36mOpen Omni Clipboard Watcher\x1b[0m (v{})", cli::VERSION);
        println!("  Watching clipboard for copied media links...");
        println!("  Destination: {}", runtime.out_dir.display());
        println!("  Format:      {}", format_label);
        println!("  Press \x1b[1mCtrl+C\x1b[0m to stop.\n");
        let cancelled = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = mpsc::channel::<WatchEvent>(64);
        let watch_opts = WatchOpts {
            out_dir: runtime.out_dir.clone(), format: runtime.format, audio_format: runtime.audio_format, video_format: runtime.video_format,
            subtitles: runtime.subtitles.clone(), thumbnail: runtime.thumbnail.clone(), metadata: runtime.metadata.clone(),
            photos_only: args.photos_only, videos_only: args.videos_only, proxy: runtime.proxy.clone(), geo_bypass: runtime.geo_bypass.unwrap_or(false),
            geo_country: runtime.geo_country.clone(), limit_rate: runtime.limit_rate.clone(), sponsorblock: runtime.sponsorblock.unwrap_or(false),
            sponsorblock_remove: runtime.sponsorblock_remove.clone(), output_template: runtime.output_template.clone(), concurrency: runtime.concurrency,
            skip_existing: true, force: args.force, time: args.time.clone(), cookie_file: cookie_file.clone(), cookie_header: cookie_header.clone(),
            allow_generic_urls: false, poll_interval_ms: 1500,
        };
        let cancelled2 = cancelled.clone();
        let handle = tokio::spawn(async move { run_clipboard_watcher(watch_opts, tx, cancelled2).await; });
        loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {
                    println!("\n[watch] stopping clipboard watcher\u{2026}");
                    cancelled.store(true, Ordering::SeqCst);
                    break;
                }
                ev = rx.recv() => {
                    match ev {
                        Some(WatchEvent::Detected(u)) => {
                            let now = chrono::Local::now().format("%H:%M:%S").to_string();
                            println!("\x1b[90m[{}]\x1b[0m \x1b[33mDetected link:\x1b[0m {}", now, strip_terminal_controls(&u, false));
                        }
                        Some(WatchEvent::Started(_)) => println!("  \u{2192} downloading\u{2026}"),
                        Some(WatchEvent::Complete(_, fp)) => { print!("\x07"); println!("  \x1b[32m\u{2713} Downloaded\x1b[0m \u{2192} {}\n", strip_terminal_controls(&fp, false)); }
                        Some(WatchEvent::Error(_, e)) => eprintln!("  \x1b[31m\u{2717} Download failed:\x1b[0m {}\n", strip_terminal_controls(&e, true)),
                        Some(WatchEvent::Skip(_, reason)) => println!("  \x1b[90m\u{2192} Skipped ({})\x1b[0m\n", strip_terminal_controls(&reason, false)),
                        Some(WatchEvent::Log(m)) => eprintln!("  {}", strip_terminal_controls(&m, true)),
                        None => break,
                    }
                }
            }
        }
        let _ = handle.await;
        cleanup_cookie_jar(&cookie_jar);
        return;
    }

    let direct_candidate = args.initial_url.is_some() && (runtime.format.is_some() || args.photos_only || args.videos_only || runtime.audio_format.is_some() || runtime.video_format.is_some());

    if !is_tty && direct_candidate {
        match cli::run_direct(&args, &runtime, cookie_file.clone(), cookie_header.clone()).await {
            Ok(_) => { cleanup_cookie_jar(&cookie_jar); return; }
            Err(e) => { eprintln!("\u{2717} {}", sanitize_error_message(&e)); cleanup_cookie_jar(&cookie_jar); std::process::exit(1); }
        }
    }
    if !is_tty {
        if args.initial_url.is_some() {
            match cli::run_direct(&args, &runtime, cookie_file.clone(), cookie_header.clone()).await {
                Ok(_) => { cleanup_cookie_jar(&cookie_jar); return; }
                Err(e) => { eprintln!("\u{2717} {}", sanitize_error_message(&e)); cleanup_cookie_jar(&cookie_jar); std::process::exit(1); }
            }
        }
        eprintln!("open-omni: no URL given and stdout is not a terminal. Pass a URL, e.g. open-omni <url> --best, or run in a terminal for the interactive UI.");
        cleanup_cookie_jar(&cookie_jar);
        std::process::exit(1);
    }

    let clipboard_url = if args.initial_url.is_none() {
        let clipped = clipboard::read_clipboard().trim().to_string();
        if !clipped.is_empty() && !clipped.chars().any(|c| c.is_whitespace()) && platforms::is_probably_url(&clipped) {
            Some(strip_terminal_controls(&clipped, false))
        } else { None }
    } else { None };

    let app_cfg = app::AppConfig {
        initial_url: args.initial_url.clone(), clipboard_url, theme_mode: runtime.theme_mode, auto_select: runtime.auto_select,
        out_dir: runtime.out_dir.clone(), version: cli::VERSION.to_string(), subtitles: runtime.subtitles.clone(), thumbnail: runtime.thumbnail.clone(),
        metadata: runtime.metadata.clone(), audio_format: runtime.audio_format, video_format: runtime.video_format,
        media_filter: if args.photos_only { "photos" } else if args.videos_only { "videos" } else { "all" }.to_string(),
        cookie_file: cookie_file.clone(), cookie_header: cookie_header.clone(), skip_existing: args.skip_existing, force: args.force,
        time: args.time.clone(), proxy: runtime.proxy.clone(), geo_bypass: runtime.geo_bypass.unwrap_or(false), geo_country: runtime.geo_country.clone(),
        limit_rate: runtime.limit_rate.clone(), sponsorblock: runtime.sponsorblock.unwrap_or(false), sponsorblock_remove: runtime.sponsorblock_remove.clone(),
        output_template: runtime.output_template.clone(), concurrency: runtime.concurrency,
    };
    match app::run_app(app_cfg).await {
        Ok(Some(fp)) => println!("\u{2713} downloaded \u{2192} {}", strip_terminal_controls(&fp, false)),
        Ok(None) => {}
        Err(e) => { eprintln!("open-omni: {}", sanitize_error_message(&e)); cleanup_cookie_jar(&cookie_jar); std::process::exit(1); }
    }
    cleanup_cookie_jar(&cookie_jar);
}

fn handle_config(raw: &[String]) -> i32 {
    match raw.get(1).map(|s| s.as_str()) {
        Some("path") => { println!("{}", resolve_config_path().display()); 0 }
        Some("get") => {
            let cfg = load_config();
            match raw.get(2) {
                None => println!("{}", serde_json::to_string_pretty(&config::user_config_to_value(&cfg)).unwrap_or_default()),
                Some(key) => { if let Some(v) = config_get_value(&cfg, key) { println!("{}", v); } }
            }
            0
        }
        Some("set") => {
            let (key, val) = match (raw.get(2), raw.get(3)) { (Some(k), Some(v)) => (k.clone(), v.clone()), _ => { eprintln!("Usage: open-omni config set <key> <value>"); return 1; } };
            match set_config_value(&key, &val) {
                Ok(_) => { println!("\u{2713} Config set: {} = {}", key, val); 0 }
                Err(e) => { eprintln!("open-omni: {}", e); 1 }
            }
        }
        _ => { println!("Usage:\n  open-omni config path\n  open-omni config get [key]\n  open-omni config set <key> <value>"); 0 }
    }
}
