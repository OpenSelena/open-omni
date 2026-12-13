
use std::process::{Command, Stdio};
fn commands() -> Vec<(String, Vec<String>)> {
    if cfg!(target_os = "macos") { vec![("pbpaste".into(), vec![])] }
    else if cfg!(windows) { vec![("powershell".into(), vec!["-NoProfile".into(), "-Command".into(), "Get-Clipboard".into()])] }
    else { vec![
        ("wl-paste".into(), vec!["--no-newline".into()]),
        ("xclip".into(), vec!["-selection".into(), "clipboard".into(), "-o".into()]),
        ("xsel".into(), vec!["--clipboard".into(), "--output".into()]),
    ] }
}
pub fn read_clipboard() -> String {
    for (cmd, args) in commands() {
        if let Ok(out) = Command::new(&cmd).args(&args).stdin(Stdio::null()).stderr(Stdio::null()).output() {
            if out.status.success() { return String::from_utf8_lossy(&out.stdout).into_owned(); }
        }
    }
    String::new()
}
pub async fn read_clipboard_async() -> String {
    for (cmd, args) in commands() {
        let fut = tokio::process::Command::new(&cmd).args(&args).stdin(Stdio::null()).stderr(Stdio::null()).output();
        if let Ok(Ok(out)) = tokio::time::timeout(std::time::Duration::from_millis(1500), fut).await {
            if out.status.success() { let s = String::from_utf8_lossy(&out.stdout).into_owned(); if !s.is_empty() { return s; } }
        }
    }
    String::new()
}
