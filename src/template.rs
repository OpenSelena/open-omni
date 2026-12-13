
use crate::playlist::sanitize_extension;
use crate::sanitizer::strip_terminal_controls;
use std::collections::HashMap;

pub fn sanitize_template_tokens(val: &str) -> String {
    let s = strip_terminal_controls(val, false);
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if "/\\:*?\"<>|".contains(c) { out.push('_'); }
        else if c == '.' && chars.peek() == Some(&'.') { chars.next(); out.push('_'); }
        else if c.is_whitespace() { if !out.ends_with(' ') && !out.is_empty() { out.push(' '); } }
        else { out.push(c); }
    }
    out.trim().to_string()
}

pub fn render_output_template(template: &str, vars: &HashMap<String,String>, index: u32) -> String {
    let get = |k: &str| vars.get(k).cloned().unwrap_or_default();
    let uploader_src = { let u = get("uploader"); if !u.is_empty() { u } else { get("artist") } };
    let uploader = sanitize_template_tokens(&uploader_src);
    let title_raw = get("title");
    let title = sanitize_template_tokens(if title_raw.is_empty() { "Untitled" } else { &title_raw });
    let id = sanitize_template_tokens(&get("id"));
    let ext_raw = get("ext");
    let ext = if ext_raw.is_empty() { String::new() } else { sanitize_extension(&ext_raw, "") };
    let date_src = { let d = get("upload_date"); if !d.is_empty() { d } else { get("date") } };
    let upload_date = sanitize_template_tokens(&date_src);
    let padded = format!("{:02}", index);
    let plain = format!("{}", index);
    let mut map: HashMap<String,String> = HashMap::new();
    map.insert("uploader".into(), uploader.clone()); map.insert("artist".into(), uploader);
    map.insert("title".into(), title.clone()); map.insert("id".into(), id);
    map.insert("ext".into(), ext); map.insert("upload_date".into(), upload_date.clone()); map.insert("date".into(), upload_date);
    map.insert("index".into(), plain.clone()); map.insert("playlist_index".into(), plain.clone());

    let re_title_len = regex::Regex::new(r"%\(title\)\.(\d+)s").unwrap();
    let mut result = re_title_len.replace_all(template, |caps: &regex::Captures| {
        let n: usize = caps[1].parse().unwrap_or(0);
        title.chars().take(n).collect::<String>()
    }).into_owned();
    let re_idx02 = regex::Regex::new(r"%\((?:playlist_index|index)\)02d").unwrap();
    result = re_idx02.replace_all(&result, "%%IDX02%%").into_owned();
    let re_idx = regex::Regex::new(r"%\((?:playlist_index|index)\)s").unwrap();
    result = re_idx.replace_all(&result, "%%IDX%%").into_owned();
    let re_tok = regex::Regex::new(r"%\((\w+)\)s").unwrap();
    result = re_tok.replace_all(&result, |caps: &regex::Captures| map.get(&caps[1]).cloned().unwrap_or_default()).into_owned();
    let re_brace = regex::Regex::new(r"\{(\w+)\}").unwrap();
    result = re_brace.replace_all(&result, |caps: &regex::Captures| map.get(&caps[1]).cloned().unwrap_or_default()).into_owned();
    result = result.replace("%%IDX02%%", &padded).replace("%%IDX%%", &plain);
    strip_terminal_controls(&result.replace("..", "_"), false)
}
