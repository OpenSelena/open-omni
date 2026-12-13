
use crate::util::Result;

#[derive(Clone, Debug)]
pub struct WingetManifestOptions {
    pub package_identifier: String, pub package_version: String, pub package_locale: Option<String>,
    pub publisher: String, pub publisher_url: String, pub package_url: String,
    pub license: String, pub license_url: String, pub short_description: String,
    pub installer_url: String, pub installer_sha256: String, pub commands: Vec<String>, pub tags: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct WingetManifests { pub version_manifest: String, pub installer_manifest: String, pub locale_manifest: String }
#[derive(Clone, Debug)]
pub struct ValidationResult { pub valid: bool, pub errors: Vec<String>, pub version: Option<String>, pub sha256: Option<String>, pub url: Option<String> }

fn sanitize_single_line(v: &str, field: &str) -> Result<String> {
    if v.chars().any(|c| c == '\n' || c == '\r' || (c as u32) < 0x20) { return Err(format!("Invalid {}: contains newline or control characters", field)); }
    Ok(v.trim().to_string())
}
pub fn is_valid_semver(v: &str) -> bool {
    if v.contains("..") { return false; }
    let re = regex::Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$").unwrap();
    re.is_match(v)
}
fn validate_safe_url(raw: &str, field: &str) -> Result<String> {
    let clean = sanitize_single_line(raw, field)?;
    let parsed = url::Url::parse(&clean).map_err(|_| format!("Invalid {}: malformed URL", field))?;
    if parsed.scheme() != "https" { return Err(format!("Invalid {}: https URL required", field)); }
    Ok(clean)
}

pub fn validate_homebrew_formula(content: &str, expected_version: &str) -> ValidationResult {
    let mut errors = Vec::new();
    if !content.contains("class OpenOmni < Formula") { errors.push("Formula does not declare class OpenOmni < Formula".into()); }
    let url = regex::Regex::new(r#"url\s+"([^"]+)""#).unwrap().captures(content).map(|c| c[1].to_string());
    let sha256 = regex::Regex::new(r#"sha256\s+"([a-fA-F0-9]{64})""#).unwrap().captures(content).map(|c| c[1].to_string());
    match &url {
        None => errors.push("Missing or invalid url in formula".into()),
        Some(u) if !u.contains(expected_version) => errors.push(format!("Formula url does not match expected version {}: {}", expected_version, u)),
        _ => {}
    }
    if sha256.as_ref().map(|s| s.len() != 64).unwrap_or(true) { errors.push("Missing or invalid 64-character sha256 checksum in formula".into()); }
    if !content.contains("bin.install") { errors.push("Formula missing bin.install for the Rust binary".into()); }
    ValidationResult { valid: errors.is_empty(), errors, version: Some(expected_version.to_string()), sha256, url }
}

pub fn generate_winget_manifests(options: &WingetManifestOptions) -> Result<WingetManifests> {
    let pkg_id = sanitize_single_line(&options.package_identifier, "packageIdentifier")?;
    if !regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9.-]*\.[A-Za-z0-9][A-Za-z0-9.-]*$").unwrap().is_match(&pkg_id) { return Err(format!("Invalid packageIdentifier: {}", pkg_id)); }
    let pkg_ver = sanitize_single_line(&options.package_version, "packageVersion")?;
    if !is_valid_semver(&pkg_ver) { return Err(format!("Invalid packageVersion: {}", pkg_ver)); }
    let locale = sanitize_single_line(options.package_locale.as_deref().unwrap_or("en-US"), "packageLocale")?;
    if !regex::Regex::new(r"^[A-Za-z0-9-]+$").unwrap().is_match(&locale) { return Err(format!("Invalid packageLocale: {}", locale)); }
    let sha_upper = sanitize_single_line(&options.installer_sha256, "installerSha256")?.to_uppercase();
    if !regex::Regex::new(r"^[A-F0-9]{64}$").unwrap().is_match(&sha_upper) { return Err("Invalid installerSha256: expected 64 hex characters".into()); }
    let installer_url = validate_safe_url(&options.installer_url, "installerUrl")?;
    let publisher_url = validate_safe_url(&options.publisher_url, "publisherUrl")?;
    let package_url = validate_safe_url(&options.package_url, "packageUrl")?;
    let license_url = validate_safe_url(&options.license_url, "licenseUrl")?;
    let publisher = sanitize_single_line(&options.publisher, "publisher")?;
    let license = sanitize_single_line(&options.license, "license")?;
    let short_description = sanitize_single_line(&options.short_description, "shortDescription")?;

    let version_manifest = format!("# Created using Open Omni Distribution Generator\n# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.1.6.0.schema.json\n\nPackageIdentifier: {}\nPackageVersion: {}\nDefaultLocale: {}\nManifestType: version\nManifestVersion: 1.6.0\n", pkg_id, pkg_ver, locale);
    let raw_commands = if options.commands.is_empty() { vec!["open-omni".to_string()] } else { options.commands.clone() };
    let mut commands = Vec::new();
    for cmd in &raw_commands {
        let clean = sanitize_single_line(cmd, "commands")?;
        if !regex::Regex::new(r"^[A-Za-z0-9._-]+$").unwrap().is_match(&clean) { return Err(format!("Invalid command alias: {}", clean)); }
        commands.push(clean);
    }
    let nested_files = commands.iter().map(|c| format!("  - RelativeFilePath: {}.exe\n    PortableCommandAlias: {}", c, c)).collect::<Vec<_>>().join("\n");
    let formatted_commands = commands.iter().map(|c| format!("  - {}", c)).collect::<Vec<_>>().join("\n");
    let installer_manifest = format!("# Created using Open Omni Distribution Generator\n# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.1.6.0.schema.json\n\nPackageIdentifier: {}\nPackageVersion: {}\nInstallerLocale: {}\nInstallerType: zip\nNestedInstallerType: portable\nNestedInstallerFiles:\n{}\nCommands:\n{}\nInstallers:\n  - Architecture: x64\n    InstallerUrl: {}\n    InstallerSha256: {}\nManifestType: installer\nManifestVersion: 1.6.0\n", pkg_id, pkg_ver, locale, nested_files, formatted_commands, installer_url, sha_upper);
    let mut formatted_tags = Vec::new();
    for tag in &options.tags {
        let clean = sanitize_single_line(tag, "tags")?;
        if !regex::Regex::new(r"^[A-Za-z0-9._-]+$").unwrap().is_match(&clean) { return Err(format!("Invalid tag: {}", clean)); }
        formatted_tags.push(format!("  - {}", clean));
    }
    let locale_manifest = format!("# Created using Open Omni Distribution Generator\n# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultLocale.1.6.0.schema.json\n\nPackageIdentifier: {}\nPackageVersion: {}\nPackageLocale: {}\nPublisher: {}\nPublisherUrl: {}\nPublisherSupportUrl: {}/issues\nPackageName: Open Omni\nPackageUrl: {}\nLicense: {}\nLicenseUrl: {}\nCopyright: Copyright (c) 2026 OpenSelena\nShortDescription: {}\nDescription: Open Omni is a fast terminal-first media downloader and TUI for 1,800+ sites powered by yt-dlp and gallery-dl.\nTags:\n{}\nManifestType: defaultLocale\nManifestVersion: 1.6.0\n", pkg_id, pkg_ver, locale, publisher, publisher_url, package_url, package_url, license, license_url, short_description, formatted_tags.join("\n"));
    Ok(WingetManifests { version_manifest, installer_manifest, locale_manifest })
}

fn field_values(yaml: &str, field: &str) -> Vec<String> {
    let prefix = format!("{}:", field);
    yaml.lines().filter(|l| l.starts_with(&prefix)).map(|l| l[prefix.len()..].trim().to_string()).collect()
}
fn unique_prop(yaml: &str, field: &str, errors: &mut Vec<String>, label: &str) -> Vec<String> {
    let re = regex::Regex::new(&format!(r"^\s*-?\s*{}:\s*([^#\r\n]+)$", field)).unwrap();
    let mut vals = Vec::new();
    for line in yaml.lines() {
        if line.trim_start().starts_with('#') { continue; }
        if let Some(c) = re.captures(line) { vals.push(c[1].trim().to_string()); }
    }
    if vals.len() > 1 { errors.push(format!("Duplicate YAML key '{}' in {} manifest", field, label)); }
    vals
}
fn single_value(yaml: &str, field: &str, label: &str, errors: &mut Vec<String>) -> Option<String> {
    let vals = field_values(yaml, field);
    if vals.len() > 1 { errors.push(format!("Duplicate YAML key '{}' in {} manifest", field, label)); }
    vals.into_iter().next()
}

pub fn validate_winget_manifests(m: &WingetManifests) -> ValidationResult {
    let mut errors = Vec::new();
    let v_id = single_value(&m.version_manifest, "PackageIdentifier", "version", &mut errors);
    let v_ver = single_value(&m.version_manifest, "PackageVersion", "version", &mut errors);
    let i_id = single_value(&m.installer_manifest, "PackageIdentifier", "installer", &mut errors);
    let i_ver = single_value(&m.installer_manifest, "PackageVersion", "installer", &mut errors);
    let i_type = single_value(&m.installer_manifest, "InstallerType", "installer", &mut errors);
    let l_id = single_value(&m.locale_manifest, "PackageIdentifier", "locale", &mut errors);
    let l_ver = single_value(&m.locale_manifest, "PackageVersion", "locale", &mut errors);
    if v_id.is_none() || i_id.is_none() || l_id.is_none() || v_id != i_id || v_id != l_id {
        errors.push(format!("PackageIdentifier mismatch across manifests: version={:?}, installer={:?}, locale={:?}", v_id.as_deref().unwrap_or("undefined"), i_id.as_deref().unwrap_or("undefined"), l_id.as_deref().unwrap_or("undefined")));
    }
    let ver_ok = v_ver.is_some() && v_ver == i_ver && v_ver == l_ver && v_ver.as_deref().map(is_valid_semver).unwrap_or(false);
    if !ver_ok {
        errors.push(format!("Version mismatch across manifests: version={:?}, installer={:?}, locale={:?}", v_ver.as_deref().unwrap_or("undefined"), i_ver.as_deref().unwrap_or("undefined"), l_ver.as_deref().unwrap_or("undefined")));
    }
    match i_type.as_deref() {
        Some("zip") => {
            if single_value(&m.installer_manifest, "NestedInstallerType", "installer", &mut errors).as_deref() != Some("portable") {
                errors.push("Invalid NestedInstallerType: expected 'portable', got 'undefined'".into());
            }
            if !m.installer_manifest.contains("NestedInstallerFiles:") { errors.push("Zip installer manifest missing NestedInstallerFiles".into()); }
        }
        Some("portable") => {
            if let Some(cap) = regex::Regex::new(r"(?s)Commands:\s*\n((\s+-\s+[^\n]+\n?)+)").unwrap().captures(&m.installer_manifest) {
                let lines: Vec<&str> = cap[1].trim().lines().filter(|l| l.trim().starts_with('-')).collect();
                if lines.len() > 1 { errors.push("Only zero or one value for Commands may be specified for InstallerType portable".into()); }
            }
        }
        other => errors.push(format!("Invalid InstallerType: expected 'zip' or 'portable', got '{}'", other.unwrap_or("undefined"))),
    }
    let sha_vals = unique_prop(&m.installer_manifest, "InstallerSha256", &mut errors, "installer");
    if sha_vals.len() != 1 || !regex::Regex::new(r"^[A-Fa-f0-9]{64}$").unwrap().is_match(&sha_vals[0]) { errors.push("Installer manifest missing valid 64-character SHA256".into()); }
    let url_vals = unique_prop(&m.installer_manifest, "InstallerUrl", &mut errors, "installer");
    if url_vals.len() != 1 || !regex::Regex::new(r"^https://github\.com/OpenSelena/open-omni/releases/[^\s#]+$").unwrap().is_match(&url_vals[0]) { errors.push("Installer manifest missing valid HTTPS installer URL".into()); }
    ValidationResult { valid: errors.is_empty(), errors, version: v_ver, sha256: None, url: None }
}
