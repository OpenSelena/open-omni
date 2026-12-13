
use crate::sanitizer::strip_terminal_controls;
pub fn format_bytes(bytes: f64) -> String {
    if !bytes.is_finite() || bytes <= 0.0 { return String::new(); }
    let units = ["B", "KB", "MB", "GB"];
    let mut value = bytes; let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 { value /= 1024.0; unit += 1; }
    if value >= 10.0 || unit == 0 { format!("{} {}", value.round() as i64, units[unit]) } else { format!("{:.1} {}", value, units[unit]) }
}
pub fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 { return String::new(); }
    let s = seconds.round() as i64;
    let h = s / 3600; let m = (s % 3600) / 60; let sec = s % 60;
    if h > 0 { format!("{}:{:02}:{:02}", h, m, sec) } else { format!("{}:{:02}", m, sec) }
}
pub fn truncate(text: &str, max: usize) -> String {
    let clean = strip_terminal_controls(text, false);
    if clean.chars().count() > max && max > 0 { format!("{}\u{2026}", clean.chars().take(max - 1).collect::<String>()) } else { clean }
}
pub fn shorten_path(filepath: &str, homedir: &str, max: usize) -> String {
    let clean = strip_terminal_controls(filepath, false);
    let pretty = if let Some(rest) = clean.strip_prefix(homedir) { format!("~{}", rest) } else { clean };
    if pretty.chars().count() <= max { return pretty; }
    let ext = regex::Regex::new(r"\.\w{1,5}$").unwrap().find(&pretty).map(|m| m.as_str().to_string()).unwrap_or_default();
    let keep = max.saturating_sub(ext.chars().count()).saturating_sub(1);
    format!("{}\u{2026}{}", pretty.chars().take(keep).collect::<String>(), ext)
}
pub fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let clean = strip_terminal_controls(text, false);
    let mut lines = Vec::new(); let mut line = String::new();
    for word in clean.split_whitespace() {
        if line.is_empty() { line = word.to_string(); }
        else if line.chars().count() + 1 + word.chars().count() <= width { line.push(' '); line.push_str(word); }
        else { lines.push(line); line = word.to_string(); }
    }
    if !line.is_empty() { lines.push(line); }
    lines
}
pub fn format_speed(bps: f64) -> String { if !bps.is_finite() || bps <= 0.0 { String::new() } else { format!("{}/s", format_bytes(bps)) } }
pub fn format_eta(seconds: f64) -> String { if !seconds.is_finite() || seconds <= 0.0 { String::new() } else { format_duration(seconds) } }
pub fn terminal_link(text: &str, url: &str) -> String { format!("\u{1b}]8;;{}\u{07}{}\u{1b}]8;;\u{07}", strip_terminal_controls(url, false), strip_terminal_controls(text, false)) }
