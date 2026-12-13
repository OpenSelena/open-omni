
use crate::config::CookieOptions;
use crate::sanitizer::sanitize_error_message;
use crate::util::{ensure_dir_private, home_dir, make_temp_dir, set_mode, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct CookieJar { pub file_path: PathBuf, pub is_ephemeral: bool }

fn cookie_domain_matches(req: &str, cookie_domain: &str, include_sub: bool) -> bool {
    let req = req.strip_prefix('.').unwrap_or(req).to_lowercase();
    let cook = cookie_domain.strip_prefix('.').unwrap_or(cookie_domain).to_lowercase();
    if include_sub { req == cook || req.ends_with(&format!(".{}", cook)) } else { req == cook }
}

pub fn parse_netscape_cookie_content(content: &str, target_domain: Option<&str>) -> String {
    parse_netscape_cookie_content_opts(content, target_domain, "/", true, now_seconds())
}
pub fn parse_netscape_cookie_content_opts(content: &str, target_domain: Option<&str>, req_path: &str, is_https: bool, now_seconds: i64) -> String {
    let req_domain = match target_domain { Some(d) => d.strip_prefix('.').unwrap_or(d).to_lowercase(), None => return String::new() };
    let req_domain = req_domain.trim().to_string();
    if req_domain.is_empty() { return String::new(); }
    let mut cookies = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() { continue; }
        let effective = line.strip_prefix("#HttpOnly_").unwrap_or(line);
        if effective.starts_with('#') { continue; }
        let parts: Vec<&str> = effective.split('\t').collect();
        if parts.len() < 7 { continue; }
        let include_sub = parts[1].eq_ignore_ascii_case("TRUE");
        let cookie_path = if parts[2].is_empty() { "/" } else { parts[2] };
        let secure_only = parts[3].eq_ignore_ascii_case("TRUE");
        let expiry: i64 = parts[4].trim().parse().unwrap_or(0);
        if !cookie_domain_matches(&req_domain, parts[0], include_sub) { continue; }
        if secure_only && !is_https { continue; }
        if cookie_path != "/" && !req_path.starts_with(cookie_path) { continue; }
        if expiry > 0 && expiry < now_seconds { continue; }
        cookies.push(format!("{}={}", parts[5], parts[6]));
    }
    cookies.join("; ")
}

pub fn parse_netscape_cookie_file(path: &Path, target_domain: Option<&str>) -> String {
    match std::fs::read_to_string(path) { Ok(c) => parse_netscape_cookie_content(&c, target_domain), Err(_) => String::new() }
}

fn now_seconds() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }
fn mtime_secs(p: &Path) -> i64 { std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0) }

fn gecko_base_dirs(browser: &str) -> Vec<PathBuf> {
    let home = home_dir();
    let norm = browser.to_lowercase();
    let mut dirs: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        let appdata = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| home.join("AppData").join("Roaming"));
        dirs.push(appdata.join(browser).join("Profiles"));
        dirs.push(appdata.join(browser));
        return dirs;
    }
    if cfg!(target_os = "macos") {
        let support = home.join("Library").join("Application Support");
        dirs.push(support.join(browser).join("Profiles"));
        dirs.push(support.join(browser));
        return dirs;
    }
    let config_home = std::env::var("XDG_CONFIG_HOME").ok().filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let default_config = home.join(".config");
    let var_app = home.join(".var").join("app");
    let snap = home.join("snap");
    if norm.contains("firefox") {
        dirs.push(config_home.join("mozilla/firefox")); dirs.push(default_config.join("mozilla/firefox")); dirs.push(home.join(".mozilla/firefox"));
        dirs.push(var_app.join("org.mozilla.firefox/.mozilla/firefox")); dirs.push(var_app.join("org.mozilla.firefox/.config/mozilla/firefox")); dirs.push(snap.join("firefox/common/.mozilla/firefox"));
    } else if norm.contains("zen") {
        dirs.push(var_app.join("app.zen_browser.zen/.zen")); dirs.push(var_app.join("app.zen_browser.zen/.config/zen")); dirs.push(home.join(".zen")); dirs.push(config_home.join("zen")); dirs.push(default_config.join("zen"));
    } else if norm.contains("floorp") {
        dirs.push(var_app.join("one.ablaze.floorp/.floorp")); dirs.push(home.join(".floorp")); dirs.push(config_home.join("floorp")); dirs.push(default_config.join("floorp"));
    } else if norm.contains("waterfox") {
        dirs.push(var_app.join("net.waterfox.waterfox/.waterfox")); dirs.push(home.join(".waterfox")); dirs.push(config_home.join("waterfox")); dirs.push(default_config.join("waterfox"));
    } else if norm.contains("librewolf") {
        dirs.push(var_app.join("io.gitlab.librewolf-community/.librewolf")); dirs.push(home.join(".librewolf")); dirs.push(config_home.join("librewolf")); dirs.push(default_config.join("librewolf"));
    }
    if browser.starts_with('.') { dirs.push(home.join(browser)); } else { dirs.push(home.join(format!(".{}", browser.to_lowercase()))); }
    dirs
}

pub fn find_gecko_profile_path(browser: &str) -> Option<PathBuf> {
    let mut candidates: Vec<(PathBuf, i64)> = Vec::new();
    for base in gecko_base_dirs(browser) {
        let direct = base.join("cookies.sqlite");
        if direct.exists() { candidates.push((base.clone(), mtime_secs(&direct))); }
        if let Ok(entries) = std::fs::read_dir(&base) {
            for e in entries.flatten() {
                let p = e.path(); let db = p.join("cookies.sqlite");
                if db.exists() { candidates.push((p, mtime_secs(&db))); }
            }
        }
    }
    candidates.sort_by(|a, b| b.1.cmp(&a.1));
    candidates.into_iter().next().map(|c| c.0)
}

fn chromium_mtime(dir: &Path) -> i64 {
    let a = dir.join("Default/Network/Cookies"); let b = dir.join("Default/Cookies");
    if a.exists() { mtime_secs(&a) } else if b.exists() { mtime_secs(&b) } else { mtime_secs(dir) }
}

pub fn detect_installed_browser_spec() -> Option<String> {
    let home = home_dir();
    let mut candidates: Vec<(String, i64)> = Vec::new();
    for name in ["zen", "Mozilla/Firefox", "floorp", "waterfox", "librewolf"] {
        if let Some(profile) = find_gecko_profile_path(name) {
            let db = profile.join("cookies.sqlite");
            candidates.push((format!("firefox:{}", profile.display()), mtime_secs(&db)));
        }
    }
    let check = |spec: &str, dirs: Vec<PathBuf>, cands: &mut Vec<(String,i64)>| {
        for d in dirs { if d.exists() { cands.push((spec.to_string(), chromium_mtime(&d))); break; } }
    };
    if cfg!(windows) {
        let local = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| home.join("AppData/Local"));
        check("brave", vec![local.join("BraveSoftware/Brave-Browser/User Data")], &mut candidates);
        check("chrome", vec![local.join("Google/Chrome/User Data")], &mut candidates);
        check("edge", vec![local.join("Microsoft/Edge/User Data")], &mut candidates);
        check("chromium", vec![local.join("Helium/User Data")], &mut candidates);
    } else if cfg!(target_os = "macos") {
        let support = home.join("Library/Application Support");
        check("brave", vec![support.join("BraveSoftware/Brave-Browser")], &mut candidates);
        check("chrome", vec![support.join("Google/Chrome")], &mut candidates);
        check("edge", vec![support.join("Microsoft Edge")], &mut candidates);
        let cookies_dir = home.join("Library/Cookies");
        if cookies_dir.exists() { candidates.push(("safari".into(), mtime_secs(&cookies_dir))); }
    } else {
        let config_home = std::env::var("XDG_CONFIG_HOME").ok().filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
        let default_config = home.join(".config");
        let var_app = home.join(".var/app"); let snap = home.join("snap");
        check("brave", vec![config_home.join("BraveSoftware/Brave-Browser"), default_config.join("BraveSoftware/Brave-Browser"), var_app.join("com.brave.Browser/config/BraveSoftware/Brave-Browser"), snap.join("brave/current/.config/BraveSoftware/Brave-Browser")], &mut candidates);
        check("chrome", vec![config_home.join("google-chrome"), default_config.join("google-chrome"), var_app.join("com.google.Chrome/config/google-chrome")], &mut candidates);
        check("chromium", vec![config_home.join("chromium"), default_config.join("chromium"), var_app.join("org.chromium.Chromium/config/chromium"), snap.join("chromium/current/.config/chromium")], &mut candidates);
        check("edge", vec![config_home.join("microsoft-edge"), default_config.join("microsoft-edge"), var_app.join("com.microsoft.Edge/config/microsoft-edge")], &mut candidates);
    }
    candidates.sort_by(|a, b| b.1.cmp(&a.1));
    candidates.into_iter().next().map(|c| c.0)
}

pub fn normalize_browser_spec(spec: &str) -> Option<String> {
    let lower = spec.trim().to_lowercase();
    if lower == "auto" { return detect_installed_browser_spec(); }
    if lower == "zen" { if let Some(p) = find_gecko_profile_path("zen") { return Some(format!("firefox:{}", p.display())); } return Some(spec.to_string()); }
    if lower == "floorp" { if let Some(p) = find_gecko_profile_path("floorp") { return Some(format!("firefox:{}", p.display())); } return Some(spec.to_string()); }
    if lower == "waterfox" { if let Some(p) = find_gecko_profile_path("Waterfox").or_else(|| find_gecko_profile_path("waterfox")) { return Some(format!("firefox:{}", p.display())); } return Some(spec.to_string()); }
    Some(spec.to_string())
}

pub fn resolve_cookie_jar(opts: &CookieOptions, ytdlp_path: Option<&str>, proxy: Option<&str>) -> Result<Option<CookieJar>> {
    if let Some(file) = &opts.file {
        let resolved = crate::util::resolve_absolute(Path::new(file));
        if !resolved.exists() { return Err(format!("cookie file \u{201c}{}\u{201d} does not exist", file)); }
        return Ok(Some(CookieJar { file_path: resolved, is_ephemeral: false }));
    }
    if let Some(browser) = &opts.browser {
        let is_auto = browser.trim().eq_ignore_ascii_case("auto");
        let normalized = normalize_browser_spec(browser);
        let normalized = match normalized { Some(n) => n, None => { if is_auto { return Ok(None); } return Err(format!("could not locate browser profile for \u{201c}{}\u{201d}", browser)); } };
        let temp_dir = make_temp_dir("open-omni-cookies");
        ensure_dir_private(&temp_dir);
        let temp_path = temp_dir.join("cookies.txt");
        let _ = std::fs::write(&temp_path, "");
        set_mode(&temp_path, 0o600);
        let exe = ytdlp_path.unwrap_or("yt-dlp");
        let mut cmd = Command::new(exe);
        cmd.args(["--cookies-from-browser", &normalized, "--cookies"]).arg(&temp_path).args(["--ignore-config"]).stdin(Stdio::null());
        if let Some(p) = proxy { for k in ["ALL_PROXY","HTTPS_PROXY","HTTP_PROXY","all_proxy","https_proxy","http_proxy"] { cmd.env(k, p); } }
        let output = cmd.output();
        let (status_ok, stderr) = match &output { Ok(o) => (o.status.success(), String::from_utf8_lossy(&o.stderr).into_owned()), Err(e) => (false, e.to_string()) };
        set_mode(&temp_path, 0o600);
        let has_output = std::fs::metadata(&temp_path).map(|m| m.len() > 0).unwrap_or(false);
        if !has_output && !status_ok {
            let _ = std::fs::remove_dir_all(&temp_dir);
            if is_auto { return Ok(None); }
            let detail = sanitize_error_message(stderr.trim());
            return Err(format!("could not extract cookies from browser \u{201c}{}\u{201d}: {}", browser, if detail.is_empty() { "process failed".to_string() } else { detail }));
        }
        return Ok(Some(CookieJar { file_path: temp_path, is_ephemeral: true }));
    }
    Err("No cookie file or browser specified in options".into())
}

pub fn cleanup_cookie_jar(jar: &Option<CookieJar>) {
    if let Some(j) = jar {
        if !j.is_ephemeral { return; }
        let _ = std::fs::remove_file(&j.file_path);
        if let Some(parent) = j.file_path.parent() {
            if parent.file_name().map(|n| n.to_string_lossy().starts_with("open-omni-cookies-")).unwrap_or(false) {
                let _ = std::fs::remove_dir_all(parent);
            }
        }
    }
}
