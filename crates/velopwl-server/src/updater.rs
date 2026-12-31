//! Remote auto-updater backed by GitHub Releases + SHA-256 manifest verification.
//!
//! Endpoints:
//! - `GET  /api/update/check`  -> checks latest GitHub Release (or `VELOPWL_UPDATE_URL`)
//! - `POST /api/update/apply`  -> downloads release ZIP, verifies SHA-256, stages payload,
//!                                and launches an atomic swap + auto-relaunch helper.

use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_UPDATE_REPO: &str = "Liuxd-1230/VeloPWL";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub repo: String,
    pub release_url: String,
    pub release_notes: Option<String>,
    pub published_at: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub can_self_update: bool,
    pub install_dir: String,
    pub message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    published_at: Option<String>,
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct UpdateManifest {
    version: String,
    #[serde(default)]
    release_url: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    windows_x86_64: Option<ManifestArtifact>,
}

#[derive(Debug, Deserialize)]
struct ManifestArtifact {
    name: String,
    url: String,
    sha256: String,
    #[serde(default)]
    signature: Option<String>,
    #[serde(default)]
    size: Option<u64>,
}

// The public key is pinned at build time. A mirror must never supply the
// verification key. Bind the version and target to prevent relabelled bundles.
fn verified_release(key: &str, version: &str, digest: &str, signature: &str) -> bool {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use ring::signature::{UnparsedPublicKey, ED25519};
    let (Ok(key), Ok(sig)) = (STANDARD.decode(key), STANDARD.decode(signature)) else {
        return false;
    };
    if !is_valid_sha256(digest) || key.len() != 32 || sig.len() != 64 {
        return false;
    }
    let message = format!("VeloPWL/windows-x86_64\n{version}\n{digest}");
    UnparsedPublicKey::new(&ED25519, key)
        .verify(message.as_bytes(), &sig)
        .is_ok()
}

fn trusted_artifact(version: &str, artifact: &ManifestArtifact) -> bool {
    let key = option_env!("VELOPWL_UPDATE_PUBLIC_KEY").unwrap_or_default();
    let hash = artifact.sha256.trim().to_ascii_lowercase();
    verified_release(
        key,
        version,
        &hash,
        artifact.signature.as_deref().unwrap_or_default(),
    )
}

/// Parse a SemVer string like `"v0.2.1"` or `"0.2.0-beta.1"` into `(major, minor, patch, is_prerelease)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, is_pre) = match trimmed.split_once('-') {
        Some((c, _)) => (c, true),
        None => (trimmed, false),
    };
    let core = core.split('+').next().unwrap_or(core);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, is_pre))
}

/// Returns `true` if `latest` is strictly newer than `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some(c), Some(l)) = (parse_semver(current), parse_semver(latest)) else {
        return false;
    };
    match (l.0, l.1, l.2).cmp(&(c.0, c.1, c.2)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        // Stable release (is_pre = false) is newer than prerelease (is_pre = true) of same core version
        std::cmp::Ordering::Equal => c.3 && !l.3,
    }
}

pub fn update_repo() -> String {
    std::env::var("VELOPWL_UPDATE_REPO")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_UPDATE_REPO.to_string())
}

pub fn install_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

/// Determine whether the current executable lives in a writable installed bundle (not inside Cargo `target/`).
pub fn can_self_update_in(dir: &Path) -> bool {
    if !cfg!(windows) {
        return false;
    }
    if std::env::var("VELOPWL_FORCE_SELF_UPDATE").ok().as_deref() == Some("1") {
        return true;
    }
    // Check write permission by probing a tiny temp sentinel file
    let probe = dir.join(".velopwl-write-test");
    if std::fs::write(&probe, b"ok").is_ok() {
        let _ = std::fs::remove_file(&probe);
        true
    } else {
        false
    }
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("VeloPWL/{CURRENT_VERSION}"))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("http client init failed: {e}"))
}

pub fn is_valid_sha256(raw: &str) -> bool {
    let s = raw.trim();
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Enforce strict download origin allowlist so a compromised/redirected manifest cannot serve arbitrary URLs.
pub fn is_trusted_download_url(url: &str, repo: &str, custom_manifest_url: Option<&str>) -> bool {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    let gh_prefix = format!(
        "https://github.com/{}/releases/download/",
        repo.to_ascii_lowercase()
    );
    if lower.starts_with(&gh_prefix)
        || lower.starts_with("https://objects.githubusercontent.com/")
        || lower.starts_with("https://release-assets.githubusercontent.com/")
    {
        return true;
    }
    if let Some(cm) = custom_manifest_url {
        if let (Some(u_origin), Some(c_origin)) = (url_origin(u), url_origin(cm)) {
            return u_origin.eq_ignore_ascii_case(&c_origin);
        }
    }
    false
}

fn url_origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let host_port = rest.split('/').next()?;
    if host_port.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{host_port}"))
}

fn parse_sha256_sums(text: &str, target_filename: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let fname = parts.next()?.trim_start_matches('*');
        if fname.eq_ignore_ascii_case(target_filename)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Extract a ZIP archive into `dest_dir` with strict zip-slip path traversal protection.
pub fn extract_zip_safely(zip_bytes: &[u8], dest_dir: &Path) -> Result<usize, String> {
    if dest_dir.exists() {
        std::fs::remove_dir_all(dest_dir)
            .map_err(|e| format!("failed to clear staging dir {}: {e}", dest_dir.display()))?;
    }
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("failed to create staging dir {}: {e}", dest_dir.display()))?;

    let cursor = Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(cursor).map_err(|e| format!("invalid zip archive: {e}"))?;
    let mut extracted = 0usize;

    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| format!("zip entry {i} read failed: {e}"))?;
        let Some(rel_path) = file.enclosed_name().map(|p| p.to_path_buf()) else {
            return Err(format!(
                "unsafe path traversal entry in update archive: {}",
                file.name()
            ));
        };
        let out_path = dest_dir.join(&rel_path);
        if file.is_dir() {
            std::fs::create_dir_all(&out_path)
                .map_err(|e| format!("mkdir {} failed: {e}", out_path.display()))?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("mkdir {} failed: {e}", parent.display()))?;
            }
            let mut buf = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut buf)
                .map_err(|e| format!("extract {} failed: {e}", file.name()))?;
            std::fs::write(&out_path, &buf)
                .map_err(|e| format!("write {} failed: {e}", out_path.display()))?;
            extracted += 1;
        }
    }
    Ok(extracted)
}

/// Locate the root inside `staging_dir` that contains `velopwl-server.exe` (handles either flat zip or single top-level folder).
fn find_payload_root(staging_dir: &Path) -> Option<PathBuf> {
    if staging_dir.join("velopwl-server.exe").exists() {
        return Some(staging_dir.to_path_buf());
    }
    if let Ok(entries) = std::fs::read_dir(staging_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && p.join("velopwl-server.exe").exists() {
                return Some(p);
            }
        }
    }
    None
}

/// Query remote release endpoint (custom manifest URL via `VELOPWL_UPDATE_URL` or GitHub Releases API).
pub async fn check_for_updates() -> UpdateCheckResult {
    let repo = update_repo();
    let dir = install_dir();
    let dir_str = dir.to_string_lossy().to_string();
    let writable = can_self_update_in(&dir);
    let default_release_url = format!("https://github.com/{repo}/releases");

    let client = match http_client() {
        Ok(c) => c,
        Err(e) => {
            return UpdateCheckResult {
                current_version: CURRENT_VERSION.to_string(),
                latest_version: None,
                update_available: false,
                repo,
                release_url: default_release_url,
                release_notes: None,
                published_at: None,
                asset_name: None,
                asset_size: None,
                download_url: None,
                sha256: None,
                can_self_update: false,
                install_dir: dir_str,
                message: Some(e),
            };
        }
    };

    // 1. Optional custom manifest URL (for mirror / enterprise / automated testing)
    if let Ok(custom_url) = std::env::var("VELOPWL_UPDATE_URL") {
        let custom_url = custom_url.trim().to_string();
        if !custom_url.is_empty() {
            return check_from_manifest_url(&client, &custom_url, repo, dir_str, writable).await;
        }
    }

    // 2. Standard GitHub Releases API
    let api_url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let mut req = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json");
    if let Ok(tok) = std::env::var("GITHUB_TOKEN").or_else(|_| std::env::var("GH_TOKEN")) {
        let tok = tok.trim();
        if !tok.is_empty() {
            req = req.bearer_auth(tok);
        }
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return UpdateCheckResult {
                current_version: CURRENT_VERSION.to_string(),
                latest_version: None,
                update_available: false,
                repo,
                release_url: default_release_url,
                release_notes: None,
                published_at: None,
                asset_name: None,
                asset_size: None,
                download_url: None,
                sha256: None,
                can_self_update: false,
                install_dir: dir_str,
                message: Some(format!("无法连接远程更新源：{e}")),
            };
        }
    };

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return UpdateCheckResult {
            current_version: CURRENT_VERSION.to_string(),
            latest_version: Some(CURRENT_VERSION.to_string()),
            update_available: false,
            repo,
            release_url: default_release_url,
            release_notes: None,
            published_at: None,
            asset_name: None,
            asset_size: None,
            download_url: None,
            sha256: None,
            can_self_update: false,
            install_dir: dir_str,
            message: Some("远端仓库尚未发布正式 Release 版本。".to_string()),
        };
    }

    if !resp.status().is_success() {
        let code = resp.status();
        return UpdateCheckResult {
            current_version: CURRENT_VERSION.to_string(),
            latest_version: None,
            update_available: false,
            repo,
            release_url: default_release_url,
            release_notes: None,
            published_at: None,
            asset_name: None,
            asset_size: None,
            download_url: None,
            sha256: None,
            can_self_update: false,
            install_dir: dir_str,
            message: Some(format!("GitHub Releases API 返回 HTTP {code}")),
        };
    }

    let release: GhRelease = match resp.json().await {
        Ok(r) => r,
        Err(e) => {
            return UpdateCheckResult {
                current_version: CURRENT_VERSION.to_string(),
                latest_version: None,
                update_available: false,
                repo,
                release_url: default_release_url,
                release_notes: None,
                published_at: None,
                asset_name: None,
                asset_size: None,
                download_url: None,
                sha256: None,
                can_self_update: false,
                install_dir: dir_str,
                message: Some(format!("解析远端 Release 信息失败：{e}")),
            };
        }
    };

    let latest_ver = release.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let update_available = is_newer_version(CURRENT_VERSION, &latest_ver);

    // Prefer portable zip payload for seamless atomic self-update
    let zip_asset = release.assets.iter().find(|a| {
        let low = a.name.to_ascii_lowercase();
        low.contains("windows") && low.contains("x86_64") && low.ends_with(".zip")
    });

    // Read BOTH manifest.json and SHA256SUMS.txt when present, and cross-verify their SHA-256 digests!
    let mut signed = false;
    let mut manifest_sha: Option<String> = None;
    let mut sums_sha: Option<String> = None;
    let mut integrity_error: Option<String> = None;

    if let Some(asset) = zip_asset {
        if let Some(m_asset) = release
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("manifest.json"))
        {
            if let Ok(r) = client.get(&m_asset.browser_download_url).send().await {
                if let Ok(m) = r.json::<UpdateManifest>().await {
                    if let Some(win) = m.windows_x86_64 {
                        if is_valid_sha256(&win.sha256) {
                            signed = trusted_artifact(&latest_ver, &win);
                            manifest_sha = Some(win.sha256.trim().to_ascii_lowercase());
                        }
                    }
                }
            }
        }
        if let Some(s_asset) = release
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
        {
            if let Ok(r) = client.get(&s_asset.browser_download_url).send().await {
                if let Ok(txt) = r.text().await {
                    sums_sha = parse_sha256_sums(&txt, &asset.name);
                }
            }
        }
    }

    let sha256: Option<String> = match (manifest_sha, sums_sha) {
        (Some(m), Some(s)) if m != s => {
            integrity_error = Some(
                "安全校验失败：manifest.json 与 SHA256SUMS.txt 中的 SHA-256 摘要不一致，已禁止自动升级。"
                    .to_string(),
            );
            None
        }
        (Some(m), _) => Some(m),
        (None, Some(s)) => Some(s),
        (None, None) => None,
    };

    let download_url = zip_asset.map(|a| a.browser_download_url.clone());
    let trusted_url = download_url
        .as_deref()
        .map(|u| is_trusted_download_url(u, &repo, None))
        .unwrap_or(false);
    // Fail-closed: self-update is ONLY enabled when a valid 64-hex SHA-256 digest AND trusted origin exist!
    let can_self_update = writable && signed && zip_asset.is_some() && sha256.is_some() && trusted_url;

    let status_msg = if let Some(err) = integrity_error {
        Some(err)
    } else if update_available && sha256.is_none() {
        Some(format!(
            "发现新版本 v{latest_ver}，但远端 Release 缺少 SHA-256 校验清单（manifest.json / SHA256SUMS.txt），已出于安全策略禁止自动升级。"
        ))
    } else if update_available && !signed {
        Some("未配置发布公钥或 Ed25519 签名验证失败，已禁用自动安装。".into())
    } else if update_available && !writable {
        Some("安装目录不可写，请手动更新。".into())
    } else if update_available {
        Some(format!("发现新版本 v{latest_ver}，发布签名已验证。"))
    } else {
        Some(format!("当前已是最新版本 v{CURRENT_VERSION}。"))
    };

    UpdateCheckResult {
        current_version: CURRENT_VERSION.to_string(),
        latest_version: Some(latest_ver.clone()),
        update_available,
        repo,
        release_url: release.html_url,
        release_notes: release.body,
        published_at: release.published_at,
        asset_name: zip_asset.map(|a| a.name.clone()),
        asset_size: zip_asset.map(|a| a.size),
        download_url,
        sha256,
        can_self_update,
        install_dir: dir_str,
        message: status_msg,
    }
}

async fn check_from_manifest_url(
    client: &reqwest::Client,
    url: &str,
    repo: String,
    dir_str: String,
    writable: bool,
) -> UpdateCheckResult {
    let default_release_url = format!("https://github.com/{repo}/releases");
    let resp = match client.get(url).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            return UpdateCheckResult {
                current_version: CURRENT_VERSION.to_string(),
                latest_version: None,
                update_available: false,
                repo,
                release_url: default_release_url,
                release_notes: None,
                published_at: None,
                asset_name: None,
                asset_size: None,
                download_url: None,
                sha256: None,
                can_self_update: false,
                install_dir: dir_str,
                message: Some(format!("更新清单返回 HTTP {}", r.status())),
            };
        }
        Err(e) => {
            return UpdateCheckResult {
                current_version: CURRENT_VERSION.to_string(),
                latest_version: None,
                update_available: false,
                repo,
                release_url: default_release_url,
                release_notes: None,
                published_at: None,
                asset_name: None,
                asset_size: None,
                download_url: None,
                sha256: None,
                can_self_update: false,
                install_dir: dir_str,
                message: Some(format!("无法拉取更新清单：{e}")),
            };
        }
    };

    let manifest: UpdateManifest = match resp.json().await {
        Ok(m) => m,
        Err(e) => {
            return UpdateCheckResult {
                current_version: CURRENT_VERSION.to_string(),
                latest_version: None,
                update_available: false,
                repo,
                release_url: default_release_url,
                release_notes: None,
                published_at: None,
                asset_name: None,
                asset_size: None,
                download_url: None,
                sha256: None,
                can_self_update: false,
                install_dir: dir_str,
                message: Some(format!("更新清单 JSON 格式错误：{e}")),
            };
        }
    };

    let latest_ver = manifest.version.trim().trim_start_matches(['v', 'V']).to_string();
    let update_available = is_newer_version(CURRENT_VERSION, &latest_ver);
    let win = manifest.windows_x86_64;
    let valid_sha = win
        .as_ref()
        .map(|a| a.sha256.trim().to_ascii_lowercase())
        .filter(|s| is_valid_sha256(s));
    let trusted_url = win
        .as_ref()
        .map(|a| is_trusted_download_url(&a.url, &repo, Some(url)))
        .unwrap_or(false);
    let signed = win.as_ref().is_some_and(|a| trusted_artifact(&latest_ver, a));
    let can_self_update = writable && signed && win.is_some() && valid_sha.is_some() && trusted_url;

    let msg = if update_available && valid_sha.is_none() {
        Some(format!(
            "发现新版本 v{latest_ver}，但更新清单缺少合法 SHA-256 摘要，已强制禁止自动升级。"
        ))
    } else if update_available && !trusted_url {
        Some(format!(
            "发现新版本 v{latest_ver}，但下载地址不在受信任发布源列表中，已强制禁止自动升级。"
        ))
    } else if update_available && !signed {
        Some("未配置发布公钥或 Ed25519 签名验证失败，已禁用自动安装。".into())
    } else if update_available && !writable {
        Some("安装目录不可写，请手动更新。".into())
    } else if update_available {
        Some(format!("发现新版本 v{latest_ver}，发布签名已验证。"))
    } else {
        Some(format!("当前已是最新版本 v{CURRENT_VERSION}。"))
    };

    UpdateCheckResult {
        current_version: CURRENT_VERSION.to_string(),
        latest_version: Some(latest_ver.clone()),
        update_available,
        repo,
        release_url: manifest.release_url.unwrap_or(default_release_url),
        release_notes: manifest.notes,
        published_at: manifest.published_at,
        asset_name: win.as_ref().map(|a| a.name.clone()),
        asset_size: win.as_ref().and_then(|a| a.size),
        download_url: win.as_ref().map(|a| a.url.clone()),
        sha256: valid_sha,
        can_self_update,
        install_dir: dir_str,
        message: msg,
    }
}

/// Spawn detached Windows atomic swap script that waits for `pid` to exit, replaces files,
/// restores `.bak` on failure, and relaunches `velopwl-server.exe` with original arguments.
#[cfg(windows)]
fn spawn_windows_swap_script(
    install_dir: &Path,
    payload_root: &Path,
    staging_root: &Path,
) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    let pid = std::process::id();
    let exe_path = std::env::current_exe().unwrap_or_else(|_| install_dir.join("VeloPWL.exe"));
    let orig_args: Vec<String> = std::env::args().skip(1).collect();
    let ps_args_literal = orig_args
        .iter()
        .map(|a| format!("'{}'", a.replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(", ");

    let script_path = std::env::temp_dir().join(format!("velopwl-update-{pid}.ps1"));
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$targetPid = {pid}
$installDir = '{install_dir}'
$payloadDir = '{payload_dir}'
$stagingDir = '{staging_dir}'
$exePath = '{exe_path}'
$relaunchArgs = @({args})

# 1. Wait for running velopwl-server.exe to exit gracefully
for ($i = 0; $i -lt 60; $i++) {{
    if (-not (Get-Process -Id $targetPid -ErrorAction SilentlyContinue)) {{ break }}
    Start-Sleep -Milliseconds 250
}}
Start-Sleep -Milliseconds 300

# 2. Atomic swap with rollback backup
$bakDir = Join-Path $installDir '.update-backup'
if (Test-Path $bakDir) {{ Remove-Item -Recurse -Force $bakDir }}
New-Item -ItemType Directory -Force -Path $bakDir | Out-Null

$items = @('VeloPWL.exe', 'velopwl-server.exe', 'velopwl-mcp.exe', 'web', 'examples', 'plugins', 'LICENSE', 'README.md')
try {{
    foreach ($item in $items) {{
        $src = Join-Path $payloadDir $item
        if (Test-Path $src) {{
            $dst = Join-Path $installDir $item
            if (Test-Path $dst) {{
                Move-Item -Force -Path $dst -Destination (Join-Path $bakDir $item)
            }}
            Copy-Item -Recurse -Force -Path $src -Destination $dst
        }}
    }}
    Remove-Item -Recurse -Force $bakDir -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $stagingDir -ErrorAction SilentlyContinue
}} catch {{
    # Rollback on any failure
    foreach ($item in $items) {{
        $bak = Join-Path $bakDir $item
        $dst = Join-Path $installDir $item
        if (Test-Path $bak) {{
            if (Test-Path $dst) {{ Remove-Item -Recurse -Force $dst -ErrorAction SilentlyContinue }}
            Move-Item -Force -Path $bak -Destination $dst -ErrorAction SilentlyContinue
        }}
    }}
    throw
}}

# 3. Relaunch updated VeloPWL server
if ($relaunchArgs.Count -gt 0) {{
    Start-Process -FilePath $exePath -ArgumentList $relaunchArgs -WorkingDirectory $installDir -WindowStyle Hidden
}} else {{
    Start-Process -FilePath $exePath -WorkingDirectory $installDir -WindowStyle Hidden
}}
Remove-Item -Force $MyInvocation.MyCommand.Path -ErrorAction SilentlyContinue
"#,
        pid = pid,
        install_dir = install_dir.display().to_string().replace('\'', "''"),
        payload_dir = payload_root.display().to_string().replace('\'', "''"),
        staging_dir = staging_root.display().to_string().replace('\'', "''"),
        exe_path = exe_path.display().to_string().replace('\'', "''"),
        args = ps_args_literal,
    );

    std::fs::write(&script_path, script)
        .map_err(|e| format!("failed to write swap helper {}: {e}", script_path.display()))?;

    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &script_path.to_string_lossy(),
        ])
        .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("failed to launch update swap script: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
fn spawn_windows_swap_script(
    _install_dir: &Path,
    _payload_root: &Path,
    _staging_root: &Path,
) -> Result<(), String> {
    Err("in-place self-update is currently supported on Windows releases".to_string())
}

pub async fn api_update_check() -> Json<Value> {
    let res = check_for_updates().await;
    Json(serde_json::to_value(res).unwrap_or_else(|_| json!({ "error": "serialize failed" })))
}

pub async fn api_update_apply() -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let err = |code: StatusCode, msg: String| (code, Json(json!({ "error": msg })));

    let info = check_for_updates().await;
    if !info.update_available {
        return Err(err(
            StatusCode::BAD_REQUEST,
            info.message
                .unwrap_or_else(|| "当前已是最新版本，无需升级。".to_string()),
        ));
    }
    let Some(download_url) = info.download_url.clone() else {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "远端 Release 未找到 Windows x86_64 更新压缩包。".to_string(),
        ));
    };
    // Fail-closed: NEVER install an update without a verified 64-hex SHA-256 digest and trusted download origin!
    let Some(expected_sha) = info.sha256.clone().filter(|s| is_valid_sha256(s)) else {
        return Err(err(
            StatusCode::BAD_GATEWAY,
            "远端 Release 缺少有效的 SHA-256 校验清单（manifest.json / SHA256SUMS.txt），为保证安全已强制中止升级。"
                .to_string(),
        ));
    };
    let custom_manifest_url = std::env::var("VELOPWL_UPDATE_URL").ok();
    if !is_trusted_download_url(&download_url, &info.repo, custom_manifest_url.as_deref()) {
        return Err(err(
            StatusCode::BAD_GATEWAY,
            format!("下载地址不在受信任发布源列表中，已强制中止升级：{download_url}"),
        ));
    }
    if !info.can_self_update {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "当前安装目录不可写或远端缺少已校验的便携更新包，请从 GitHub Releases 下载安装包手动更新。"
                .to_string(),
        ));
    }

    let client = reqwest::Client::builder()
        .user_agent(format!("VeloPWL/{CURRENT_VERSION}"))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let resp = client
        .get(&download_url)
        .send()
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("下载更新包失败：{e}")))?;
    if !resp.status().is_success() {
        return Err(err(
            StatusCode::BAD_GATEWAY,
            format!("下载更新包返回 HTTP {}", resp.status()),
        ));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("读取更新包数据失败：{e}")))?;

    let actual_sha = sha256_hex(&bytes);
    if !actual_sha.eq_ignore_ascii_case(&expected_sha) {
        return Err(err(
            StatusCode::BAD_GATEWAY,
            format!("更新包 SHA-256 校验失败（期望 {expected_sha}，实际 {actual_sha}），已强制中止升级。"),
        ));
    }
    let sha_verified = true;

    let dir = install_dir();
    let staging = dir.join(".velopwl-update-staging");
    let extracted_count =
        extract_zip_safely(&bytes, &staging).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;

    let Some(payload_root) = find_payload_root(&staging) else {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(err(
            StatusCode::BAD_GATEWAY,
            "更新包中未找到 velopwl-server.exe，已取消替换。".to_string(),
        ));
    };

    spawn_windows_swap_script(&dir, &payload_root, &staging)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;

    // Give the HTTP response a brief moment to flush to the browser before exiting so swap can proceed
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(650)).await;
        std::process::exit(0);
    });

    Ok(Json(json!({
        "status": "restarting",
        "fromVersion": CURRENT_VERSION,
        "toVersion": info.latest_version,
        "extractedFiles": extracted_count,
        "sha256": actual_sha,
        "sha256Verified": sha_verified,
        "message": "更新包校验通过并已就绪，正在原子替换并自动重启 VeloPWL…"
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn semver_ordering_works() {
        assert!(is_newer_version("0.2.0", "0.2.1"));
        assert!(is_newer_version("0.2.0", "v0.3.0"));
        assert!(is_newer_version("0.2.0", "1.0.0"));
        assert!(is_newer_version("0.2.0-rc.1", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.2.1", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.2.0-beta.1"));
    }

    #[test]
    fn parse_sha256_sums_matches_exact_filename() {
        let hash = "a".repeat(64);
        let sums = format!(
            "{hash}  VeloPWL-v0.2.1-windows-x86_64.zip\n{}  other.exe\n",
            "b".repeat(64)
        );
        assert_eq!(
            parse_sha256_sums(&sums, "VeloPWL-v0.2.1-windows-x86_64.zip"),
            Some(hash)
        );
        assert_eq!(parse_sha256_sums(&sums, "missing.zip"), None);
    }

    #[test]
    fn zip_extract_and_sha256_roundtrip() {
        let mut cursor = Cursor::new(Vec::<u8>::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("velopwl-server.exe", opts).unwrap();
            zw.write_all(b"MZ-fake-binary").unwrap();
            zw.start_file("web/index.html", opts).unwrap();
            zw.write_all(b"<html>ok</html>").unwrap();
            zw.finish().unwrap();
        }
        let zip_bytes = cursor.into_inner();
        let digest = sha256_hex(&zip_bytes);
        assert_eq!(digest.len(), 64);

        let tmp = std::env::temp_dir().join(format!("velopwl-updater-test-{}", std::process::id()));
        let count = extract_zip_safely(&zip_bytes, &tmp).unwrap();
        assert_eq!(count, 2);
        assert!(find_payload_root(&tmp).is_some());
        assert_eq!(
            std::fs::read_to_string(tmp.join("web/index.html")).unwrap(),
            "<html>ok</html>"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn download_origin_allowlist_and_sha256_validation() {
        assert!(is_valid_sha256(&"a".repeat(64)));
        assert!(!is_valid_sha256("not-a-hash"));
        assert!(!is_valid_sha256(""));

        assert!(is_trusted_download_url(
            "https://github.com/Liuxd-1230/VeloPWL/releases/download/v0.2.2/VeloPWL-v0.2.2-windows-x86_64.zip",
            "Liuxd-1230/VeloPWL",
            None
        ));
        assert!(is_trusted_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123",
            "Liuxd-1230/VeloPWL",
            None
        ));
        // Must reject arbitrary third-party host or different repo!
        assert!(!is_trusted_download_url(
            "https://evil.example.com/payload.zip",
            "Liuxd-1230/VeloPWL",
            None
        ));
        assert!(!is_trusted_download_url(
            "https://github.com/attacker/VeloPWL/releases/download/v9.9.9/evil.zip",
            "Liuxd-1230/VeloPWL",
            None
        ));
        // Custom mirror allowed ONLY when matching explicit VELOPWL_UPDATE_URL origin
        assert!(is_trusted_download_url(
            "http://127.0.0.1:9999/files/VeloPWL.zip",
            "Liuxd-1230/VeloPWL",
            Some("http://127.0.0.1:9999/manifest.json")
        ));
    }

    #[tokio::test]
    async fn missing_sha256_blocks_self_update_fail_closed() {
        use axum::routing::get;
        use axum::Router;

        let mock_app = Router::new().route(
            "/manifest.json",
            get(|| async {
                Json(json!({
                    "version": "9.9.9",
                    "windows_x86_64": {
                        "name": "VeloPWL-v9.9.9-windows-x86_64.zip",
                        "url": "http://127.0.0.1:1/VeloPWL.zip",
                        "sha256": ""
                    }
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, mock_app).await;
        });

        let client = http_client().unwrap();
        let res = check_from_manifest_url(
            &client,
            &format!("http://{addr}/manifest.json"),
            DEFAULT_UPDATE_REPO.to_string(),
            ".".to_string(),
            true,
        )
        .await;
        assert!(res.update_available);
        assert!(res.sha256.is_none());
        assert!(
            !res.can_self_update,
            "missing sha256 MUST disable self-update (fail closed)"
        );
    }
}

#[test]
fn release_signature_binds_digest_and_version() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let pair = Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap();
    let key = STANDARD.encode(pair.public_key());
    let digest = sha256_hex(b"test payload");
    let message = format!("VeloPWL/windows-x86_64\n1.2.3\n{digest}");
    let sig = STANDARD.encode(pair.sign(message.as_bytes()));
    assert!(verified_release(&key, "1.2.3", &digest, &sig));
    assert!(!verified_release(&key, "1.2.4", &digest, &sig));
    assert!(!verified_release(&key, "1.2.3", &sha256_hex(b"changed"), &sig));
    assert!(!verified_release("", "1.2.3", &digest, &sig));
}
