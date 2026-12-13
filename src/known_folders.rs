
use crate::util::home_dir;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const KNOWN_FOLDER_DOWNLOADS_GUID: &str = "{374DE290-123F-4565-9164-39C4925E467B}";
pub const USER_SHELL_FOLDERS_REG_KEY: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders";

pub fn expand_windows_env(s: &str, env: &HashMap<String,String>, home: Option<&Path>) -> String {
    let re = regex::Regex::new(r"%([^%]+)%").unwrap();
    re.replace_all(s, |caps: &regex::Captures| {
        let name = &caps[1];
        if let Some(h) = home { if name.eq_ignore_ascii_case("userprofile") { return h.to_string_lossy().into_owned(); } }
        for (k, v) in env { if k.eq_ignore_ascii_case(name) { return v.clone(); } }
        caps[0].to_string()
    }).into_owned()
}

pub fn parse_windows_registry_output(output: &str, target_key: &str) -> Option<String> {
    let escaped = target_key.replace('{', "\\{").replace('}', "\\}");
    let pattern = format!(r"(?im)^\s*{}\s+REG_\w+\s+(.*)$", escaped);
    let re = regex::Regex::new(&pattern).ok()?;
    for line in output.lines() { if let Some(caps) = re.captures(line) { let v = caps[1].trim(); if !v.is_empty() { return Some(v.to_string()); } } }
    None
}

pub fn parse_linux_user_dirs_output(content: &str) -> Option<String> {
    for line in content.lines() {
        let t = line.trim();
        if t.starts_with('#') { continue; }
        if let Some(rest) = t.strip_prefix("XDG_DOWNLOAD_DIR=") {
            let v = rest.trim().trim_matches('"').trim_matches('\'');
            if !v.is_empty() { return Some(v.to_string()); }
        }
    }
    None
}

pub fn is_path_drive_accessible(path: &Path) -> bool {
    if path.exists() { return true; }
    let s = path.to_string_lossy();
    if cfg!(windows) {
        if s.len() >= 3 && s.as_bytes().get(1) == Some(&b':') { return Path::new(&s[..3]).exists(); }
    }
    let normalized = s.replace('\\', "/");
    for prefix in ["/media/", "/mnt/", "/run/media/"] {
        if let Some(rest) = normalized.strip_prefix(prefix) {
            let first = rest.split('/').next().unwrap_or("");
            if !first.is_empty() { return Path::new(&format!("{}{}", prefix, first)).exists(); }
        }
    }
    let mut cur = Path::new(&normalized).parent().map(|p| p.to_path_buf());
    while let Some(p) = cur { if p.exists() { return true; } if p == Path::new("/") { break; } cur = p.parent().map(|x| x.to_path_buf()); }
    Path::new("/").exists()
}

fn env_map() -> HashMap<String,String> { std::env::vars().collect() }

pub fn resolve_windows_downloads_dir() -> Option<PathBuf> {
    let home = home_dir(); let env = env_map();
    let query = |value: &str| -> String {
        match Command::new("reg").args(["query", USER_SHELL_FOLDERS_REG_KEY, "/v", value]).stdin(Stdio::null()).stderr(Stdio::null()).output() {
            Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(), Err(_) => String::new(),
        }
    };
    let raw = parse_windows_registry_output(&query(KNOWN_FOLDER_DOWNLOADS_GUID), KNOWN_FOLDER_DOWNLOADS_GUID)
        .or_else(|| parse_windows_registry_output(&query("Downloads"), "Downloads"))?;
    let expanded = expand_windows_env(&raw, &env, Some(&home));
    let p = PathBuf::from(&expanded);
    if is_path_drive_accessible(&p) { Some(crate::util::resolve_absolute(&p)) } else { None }
}

pub fn resolve_linux_downloads_dir() -> Option<PathBuf> {
    let home = home_dir();
    let config_home = std::env::var("XDG_CONFIG_HOME").ok().filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let content = std::fs::read_to_string(config_home.join("user-dirs.dirs")).unwrap_or_default();
    let raw = parse_linux_user_dirs_output(&content)?;
    let braced_home = ["$", "{HOME}"].concat();
    let expanded = raw.replace("$HOME", &home.to_string_lossy()).replace(&braced_home, &home.to_string_lossy());
    let p = PathBuf::from(&expanded);
    if is_path_drive_accessible(&p) { Some(crate::util::resolve_absolute(&p)) } else { None }
}

pub fn resolve_platform_downloads_dir() -> PathBuf {
    if cfg!(windows) { if let Some(p) = resolve_windows_downloads_dir() { return p; } }
    else if cfg!(target_os = "linux") { if let Some(p) = resolve_linux_downloads_dir() { return p; } }
    home_dir().join("Downloads")
}
