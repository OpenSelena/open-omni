
use crate::platforms::is_private_or_loopback_host;
use crate::util::Result;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub fn validate_remote_http_url(raw: &str, require_https: bool, allow_private: bool) -> Result<url::Url> {
    let trimmed = raw.trim();
    if trimmed.chars().any(|c| { let cp = c as u32; cp <= 0x20 || (0x7f..=0x9f).contains(&cp) }) {
        return Err("Invalid URL: contains whitespace or control characters".into());
    }
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("Invalid URL: {}", e))?;
    if require_https && parsed.scheme() != "https" { return Err("Insecure URL protocol blocked (https required): ".to_string() + parsed.scheme()); }
    if parsed.scheme() != "http" && parsed.scheme() != "https" { return Err(format!("Unsupported URL protocol blocked: {}:", parsed.scheme())); }
    if !allow_private {
        if let Some(host) = parsed.host_str() { if is_private_or_loopback_host(host) { return Err(format!("Blocked request to private or loopback host: {}", host)); } }
    }
    Ok(parsed)
}

pub fn is_supported_native_proxy(proxy: &str) -> bool {
    match url::Url::parse(proxy) { Ok(u) => u.scheme() == "http" || u.scheme() == "https", Err(_) => false }
}

pub fn build_client(proxy: Option<&str>) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(30)).redirect(reqwest::redirect::Policy::limited(10));
    if let Some(p) = proxy {
        if !p.trim().is_empty() {
            let prox = reqwest::Proxy::all(p.trim()).map_err(|e| format!("invalid proxy: {}", crate::sanitizer::sanitize_error_message(&e.to_string())))?;
            builder = builder.proxy(prox);
        }
    }
    builder.build().map_err(|e| e.to_string())
}

pub async fn fetch_text(url: &str, headers: &[(&str, &str)], proxy: Option<&str>) -> Result<(u16, String, String)> {
    let client = build_client(proxy)?;
    let mut req = client.get(url);
    for (k, v) in headers { req = req.header(*k, *v); }
    let resp = req.send().await.map_err(|e| crate::sanitizer::sanitize_error_message(&e.to_string()))?;
    let status = resp.status().as_u16();
    let final_url = resp.url().to_string();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    Ok((status, text, final_url))
}

pub async fn fetch_json(url: &str, headers: &[(&str, &str)], proxy: Option<&str>) -> Result<(u16, serde_json::Value, String)> {
    let client = build_client(proxy)?;
    let mut req = client.get(url);
    for (k, v) in headers { req = req.header(*k, *v); }
    let resp = req.send().await.map_err(|e| crate::sanitizer::sanitize_error_message(&e.to_string()))?;
    let status = resp.status().as_u16();
    let final_url = resp.url().to_string();
    let json = resp.json::<serde_json::Value>().await.map_err(|e| e.to_string())?;
    Ok((status, json, final_url))
}

pub async fn download_to_file(url: &str, out_path: &Path, headers: &[(&str, &str)], proxy: Option<&str>, retry_transient: bool, on_progress: &mut (dyn FnMut(u64, Option<u64>) + Send)) -> Result<()> {
    let client = build_client(proxy)?;
    let mut attempt = 0;
    loop {
        attempt += 1;
        let mut req = client.get(url);
        for (k, v) in headers { req = req.header(*k, *v); }
        let mut resp = req.send().await.map_err(|e| crate::sanitizer::sanitize_error_message(&e.to_string()))?;
        let status = resp.status().as_u16();
        if retry_transient && attempt == 1 && (status == 429 || status >= 500) {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            continue;
        }
        if !resp.status().is_success() { return Err(format!("HTTP {}", status)); }
        let total = resp.content_length();
        if let Some(parent) = out_path.parent() { let _ = tokio::fs::create_dir_all(parent).await; }
        let mut file = tokio::fs::File::create(out_path).await.map_err(|e| e.to_string())?;
        let mut received: u64 = 0;
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
            received += chunk.len() as u64;
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
            on_progress(received, total);
        }
        file.flush().await.map_err(|e| e.to_string())?;
        return Ok(());
    }
}
