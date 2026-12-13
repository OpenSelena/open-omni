
use crate::util::{resolve_absolute, Result};
use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

fn proxy_re() -> &'static Regex { static R: OnceLock<Regex> = OnceLock::new(); R.get_or_init(|| Regex::new(r"([a-zA-Z][a-zA-Z0-9+.-]*://)([^/\s]+)@").unwrap()) }
fn sensitive_re() -> &'static Regex { static R: OnceLock<Regex> = OnceLock::new(); R.get_or_init(|| Regex::new(r"(?i)([?&](?:access_token|api_key|apikey|auth|client_secret|key|password|refresh_token|secret|session|sig|signature|token|x-amz-security-token|x-amz-signature)=)[^&\s]+").unwrap()) }
fn auth_re() -> &'static Regex { static R: OnceLock<Regex> = OnceLock::new(); R.get_or_init(|| Regex::new(r#"(?i)((?:\bAuthorization|["']Authorization["']):\s*["']?(?:Bearer|Basic)\s+)[^\r\n\s"']+"#).unwrap()) }
fn cookie_re() -> &'static Regex { static R: OnceLock<Regex> = OnceLock::new(); R.get_or_init(|| Regex::new(r#"(?i)((?:\b(?:Cookie|Set-Cookie)|["'](?:Cookie|Set-Cookie)["']):\s*["']?)[^\r\n"']+"#).unwrap()) }
fn ephemeral_re() -> &'static Regex { static R: OnceLock<Regex> = OnceLock::new(); R.get_or_init(|| Regex::new(r"(?i)open-omni-cookies-[\w-]+\.txt").unwrap()) }

pub fn strip_terminal_controls(text: &str, allow_newlines: bool) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\x1b' {
            if i + 1 >= chars.len() { break; }
            match chars[i+1] {
                '[' => { i += 2; while i < chars.len() && !('@'..='~').contains(&chars[i]) { i += 1; } i += 1; }
                ']' => { i += 2; while i < chars.len() && chars[i] != '\x07' && !(chars[i] == '\x1b' && i+1 < chars.len() && chars[i+1] == '\\') { i += 1; } if i < chars.len() && chars[i] == '\x07' { i += 1; } else if i+1 < chars.len() { i += 2; } }
                'P' | 'X' | '^' | '_' => { i += 2; while i < chars.len() && !(chars[i] == '\x1b' && i+1 < chars.len() && chars[i+1] == '\\') { i += 1; } if i+1 < chars.len() { i += 2; } else { i = chars.len(); } }
                _ => { i += 2; }
            }
            continue;
        }
        if c == '\u{9b}' { i += 1; while i < chars.len() && !('@'..='~').contains(&chars[i]) { i += 1; } i += 1; continue; }
        let cp = c as u32;
        if cp < 0x20 || (0x7f..=0x9f).contains(&cp) {
            if allow_newlines && c == '\n' { out.push(c); }
            i += 1; continue;
        }
        out.push(c); i += 1;
    }
    out
}

pub fn assert_contained_path(base_dir: &Path, target: &Path, allow_base: bool) -> Result<std::path::PathBuf> {
    let base = resolve_absolute(base_dir);
    let tgt = resolve_absolute(target);
    if !allow_base && tgt == base { return Err(format!("Refusing path equal to destination root: {}", tgt.display())); }
    if tgt != base && !tgt.starts_with(&base) { return Err(format!("Blocked path outside destination directory: {}", tgt.display())); }
    Ok(tgt)
}

pub fn sanitize_error_message(text: &str) -> String {
    if text.is_empty() { return String::new(); }
    let mut s = proxy_re().replace_all(text, |caps: &regex::Captures| {
        let proto = &caps[1]; let userinfo = &caps[2];
        if userinfo.contains(':') { format!("{}***:***@", proto) } else { format!("{}***@", proto) }
    }).into_owned();
    s = sensitive_re().replace_all(&s, "$1***REDACTED***").into_owned();
    s = auth_re().replace_all(&s, "$1***REDACTED***").into_owned();
    s = cookie_re().replace_all(&s, "$1***REDACTED***").into_owned();
    s = ephemeral_re().replace_all(&s, "open-omni-cookies-[REDACTED].txt").into_owned();
    strip_terminal_controls(&s, true)
}
