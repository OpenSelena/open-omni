
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedTimeRange { pub start_seconds: i64, pub end_seconds: i64, pub start_formatted: String, pub end_formatted: String }
fn parse_part(part: &str) -> Option<i64> {
    let t = part.trim();
    if t.is_empty() { return None; }
    if t.chars().all(|c| c.is_ascii_digit()) { return t.parse().ok(); }
    let segs: Vec<i64> = t.split(':').map(|s| s.trim().parse::<i64>()).collect::<std::result::Result<Vec<_>,_>>().ok()?;
    match segs.len() {
        2 => { let (m,s)=(segs[0],segs[1]); if s<0||s>=60||m<0 {None} else {Some(m*60+s)} }
        3 => { let (h,m,s)=(segs[0],segs[1],segs[2]); if s<0||s>=60||m<0||m>=60||h<0 {None} else {Some(h*3600+m*60+s)} }
        _ => None,
    }
}
fn fmt_hms(total: i64) -> String { format!("{:02}:{:02}:{:02}", total/3600, (total%3600)/60, total%60) }
pub fn parse_time_range(input: &str) -> Option<ParsedTimeRange> {
    if input.is_empty() { return None; }
    let parts: Vec<&str> = input.split('-').collect();
    if parts.len() != 2 { return None; }
    let start = parse_part(parts[0])?; let end = parse_part(parts[1])?;
    if start >= end { return None; }
    Some(ParsedTimeRange { start_seconds: start, end_seconds: end, start_formatted: fmt_hms(start), end_formatted: fmt_hms(end) })
}
pub fn normalize_to_ytdlp_section(input: &str) -> Option<String> { let p = parse_time_range(input)?; Some(format!("*{}-{}", p.start_formatted, p.end_formatted)) }
