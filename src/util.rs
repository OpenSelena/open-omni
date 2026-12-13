
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub type Result<T> = std::result::Result<T, String>;

pub fn home_dir() -> PathBuf {
    if let Ok(h) = std::env::var("HOME") { if !h.is_empty() { return PathBuf::from(h); } }
    if let Ok(h) = std::env::var("USERPROFILE") { if !h.is_empty() { return PathBuf::from(h); } }
    PathBuf::from(".")
}

pub fn expand_path(dir: &str) -> PathBuf {
    if dir == "~" { return home_dir(); }
    if let Some(rest) = dir.strip_prefix("~/").or_else(|| dir.strip_prefix("~\\")) {
        return home_dir().join(rest);
    }
    PathBuf::from(dir)
}

pub fn resolve_absolute(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() { p.to_path_buf() } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(p)
    };
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => { out.pop(); }
            Component::RootDir => { out.push(Path::new("/")); }
            Component::Prefix(pr) => { out.push(pr.as_os_str()); }
            Component::Normal(s) => out.push(s),
        }
    }
    if out.as_os_str().is_empty() { out.push("."); }
    out
}

pub fn command_works(cmd: &str, args: &[&str]) -> bool {
    match Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
        Ok(s) => s.success(),
        Err(_) => false,
    }
}

pub async fn command_works_async(cmd: &str, args: &[&str]) -> bool {
    let fut = tokio::process::Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    match tokio::time::timeout(Duration::from_secs(10), fut).await {
        Ok(Ok(s)) => s.success(),
        _ => false,
    }
}

pub fn get_version_output(exe: &str) -> Option<String> {
    let out = Command::new(exe).arg("--version").stdin(Stdio::null()).output().ok()?;
    if out.status.success() {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() { return Some(s); }
    }
    None
}

pub async fn run_capture(cmd: &str, args: &[String], envs: &[(String,String)]) -> (Option<i32>, String, String) {
    let mut c = tokio::process::Command::new(cmd);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).env("PYTHONIOENCODING", "utf-8");
    for (k,v) in envs { c.env(k,v); }
    match c.output().await {
        Ok(o) => (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned()),
        Err(e) => (None, String::new(), e.to_string()),
    }
}

pub fn now_iso() -> String { chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string() }

#[cfg(unix)]
pub fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}
#[cfg(not(unix))]
pub fn set_mode(_path: &Path, _mode: u32) {}

pub fn ensure_dir_private(dir: &Path) { let _ = std::fs::create_dir_all(dir); set_mode(dir, 0o700); }

pub fn write_private(path: &Path, content: &str) {
    if let Some(parent) = path.parent() { ensure_dir_private(parent); }
    let _ = std::fs::write(path, content);
    set_mode(path, 0o600);
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn make_temp_dir(prefix: &str) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    std::env::temp_dir().join(format!("{}-{}-{}-{}", prefix, std::process::id(), nanos, n))
}

pub fn env_var(name: &str) -> Option<String> { std::env::var(name).ok().filter(|v| !v.trim().is_empty()) }

pub fn config_dir() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") { if !x.is_empty() { return PathBuf::from(x).join("open-omni"); } }
    if cfg!(windows) {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let win_path = PathBuf::from(&appdata).join("open-omni");
            let std_path = home_dir().join(".config").join("open-omni");
            if win_path.join("config.json").exists() && !std_path.join("config.json").exists() { return win_path; }
        }
    }
    home_dir().join(".config").join("open-omni")
}
