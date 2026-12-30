//! VeloPWL Community Plugin System v1 (`crates/velopwl-server/src/plugins.rs`).
//!
//! Discovers, validates, installs, toggles, and serves community plugins from:
//!   1. Bundled built-in plugins: `<exe_dir>/plugins` or `<repo_root>/plugins`
//!   2. User-installed plugins:   `~/.velopwl/plugins/<plugin-id>/` (or `VELOPWL_PLUGINS_DIR`)
//!
//! Security model:
//! - Server never executes arbitrary native/script code from plugins.
//! - Plugin assets are served with strict path-traversal protection (`..` / absolute paths rejected).
//! - ZIP installs enforce zip-slip protection (`enclosed_name`) and strict `plugin.json` validation.
//! - Plugin UI panels & JS commands execute strictly inside sandboxed browser iframes communicating
//!   over the typed `VeloPWL Plugin Bridge` (`postMessage` v1).

use axum::extract::Path as AxumPath;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const MAX_PLUGIN_ZIP_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginTemplateContrib {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginMacroContrib {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCommandInput {
    pub key: String,
    pub label: String,
    #[serde(default = "default_input_type")]
    pub r#type: String,
    #[serde(default)]
    pub default: Value,
}

fn default_input_type() -> String {
    "number".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCommandContrib {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub inputs: Vec<PluginCommandInput>,
    pub script: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginPanelContrib {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub entry: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginContributes {
    #[serde(default)]
    pub templates: Vec<PluginTemplateContrib>,
    #[serde(default)]
    pub macros: Vec<PluginMacroContrib>,
    #[serde(default)]
    pub commands: Vec<PluginCommandContrib>,
    #[serde(default)]
    pub panels: Vec<PluginPanelContrib>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub contributes: PluginContributes,
}

fn default_category() -> String {
    "community".to_string()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPluginInfo {
    #[serde(flatten)]
    pub manifest: PluginManifest,
    pub enabled: bool,
    pub builtin: bool,
    pub root_dir: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PluginStateStore {
    #[serde(default)]
    disabled: BTreeSet<String>,
}

pub fn user_plugins_dir() -> PathBuf {
    if let Ok(d) = std::env::var("VELOPWL_PLUGINS_DIR") {
        let t = d.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    home.join(".velopwl").join("plugins")
}

fn state_file_path() -> PathBuf {
    user_plugins_dir()
        .parent()
        .map(|p| p.join("plugins_state.json"))
        .unwrap_or_else(|| user_plugins_dir().join("plugins_state.json"))
}

pub fn builtin_plugins_dir() -> Option<PathBuf> {
    if let Ok(d) = std::env::var("VELOPWL_BUILTIN_PLUGINS_DIR") {
        let p = PathBuf::from(d.trim());
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join("plugins");
            if bundled.is_dir() {
                return Some(bundled);
            }
            if let Some(repo_root) = dir.parent().and_then(|p| p.parent()) {
                let dev_dir = repo_root.join("plugins");
                if dev_dir.is_dir() {
                    return Some(dev_dir);
                }
            }
        }
    }
    let cwd_dir = std::env::current_dir().ok()?.join("plugins");
    if cwd_dir.is_dir() {
        return Some(cwd_dir);
    }
    None
}

fn load_state() -> PluginStateStore {
    let p = state_file_path();
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<PluginStateStore>(&s).ok())
        .unwrap_or_default()
}

fn save_state(st: &PluginStateStore) -> Result<(), String> {
    let p = state_file_path();
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create plugin state dir failed: {e}"))?;
    }
    let txt = serde_json::to_string_pretty(st).map_err(|e| e.to_string())?;
    std::fs::write(&p, txt).map_err(|e| format!("write plugin state failed: {e}"))
}

pub fn is_valid_plugin_id(id: &str) -> bool {
    let s = id.trim();
    if s.len() < 3 || s.len() > 80 {
        return false;
    }
    if s.starts_with('.') || s.ends_with('.') || s.contains("..") {
        return false;
    }
    s.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn validate_rel_asset_path(rel: &str) -> Result<PathBuf, String> {
    let p = Path::new(rel.trim());
    if p.is_absolute() {
        return Err(format!("absolute path not allowed: {rel}"));
    }
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            _ => return Err(format!("invalid path segment in '{rel}'")),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("empty asset path".to_string());
    }
    Ok(clean)
}

pub fn validate_manifest(m: &PluginManifest) -> Result<(), String> {
    if !is_valid_plugin_id(&m.id) {
        return Err(format!(
            "invalid plugin id '{}' (use 3-80 chars of a-z, 0-9, '.', '-', '_')",
            m.id
        ));
    }
    if m.name.trim().is_empty() {
        return Err("plugin manifest missing `name`".to_string());
    }
    if m.version.trim().is_empty() {
        return Err("plugin manifest missing `version`".to_string());
    }
    for t in &m.contributes.templates {
        validate_rel_asset_path(&t.file)?;
    }
    for mac in &m.contributes.macros {
        validate_rel_asset_path(&mac.file)?;
    }
    for cmd in &m.contributes.commands {
        validate_rel_asset_path(&cmd.script)?;
    }
    for pan in &m.contributes.panels {
        validate_rel_asset_path(&pan.entry)?;
    }
    Ok(())
}

fn scan_dir(
    dir: &Path,
    builtin: bool,
    disabled: &BTreeSet<String>,
    out: &mut BTreeMap<String, (InstalledPluginInfo, PathBuf)>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let manifest_path = p.join("plugin.json");
        if !manifest_path.is_file() {
            continue;
        }
        let Ok(txt) = std::fs::read_to_string(&manifest_path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<PluginManifest>(&txt) else {
            continue;
        };
        if validate_manifest(&manifest).is_err() {
            continue;
        }
        let enabled = !disabled.contains(&manifest.id);
        let id = manifest.id.clone();
        out.insert(
            id,
            (
                InstalledPluginInfo {
                    manifest,
                    enabled,
                    builtin,
                    root_dir: p.to_string_lossy().to_string(),
                },
                p,
            ),
        );
    }
}

pub fn discover_plugins() -> BTreeMap<String, (InstalledPluginInfo, PathBuf)> {
    let state = load_state();
    let mut map = BTreeMap::new();
    if let Some(bdir) = builtin_plugins_dir() {
        scan_dir(&bdir, true, &state.disabled, &mut map);
    }
    let udir = user_plugins_dir();
    if udir.is_dir() {
        scan_dir(&udir, false, &state.disabled, &mut map);
    }
    map
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return Err("invalid base64 payload".to_string()),
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn find_plugin_root_in_staging(staging: &Path) -> Option<PathBuf> {
    if staging.join("plugin.json").is_file() {
        return Some(staging.to_path_buf());
    }
    if let Ok(rd) = std::fs::read_dir(staging) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && p.join("plugin.json").is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("mkdir {} failed: {e}", dst.display()))?;
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            std::fs::copy(&sp, &dp)
                .map_err(|e| format!("copy {} -> {} failed: {e}", sp.display(), dp.display()))?;
        }
    }
    Ok(())
}

pub fn is_blocked_plugin_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_plugin_ipv4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_plugin_ipv4(mapped);
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || is_ipv6_unicast_link_local(v6)
        }
    }
}

fn is_blocked_plugin_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // CGNAT 100.64.0.0/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] & 0xfe) == 18)
        || o == [169, 254, 169, 254]
}

fn is_ipv6_unicast_link_local(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xffc0) == 0xfe80
}

fn hostname_is_blocked(host: &str) -> bool {
    let h = host
        .trim()
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    h == "localhost"
        || h.ends_with(".localhost")
        || h.ends_with(".local")
        || h == "metadata.google.internal"
        || h == "metadata"
        || crate::auth::is_loopback_host(&h)
}

pub fn validate_plugin_download_url(raw: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| "插件 URL 无效".to_string())?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err("插件 URL 仅允许 http(s)".to_string());
    }
    let host = url.host_str().ok_or_else(|| "插件 URL 缺少主机名".to_string())?;
    if hostname_is_blocked(host) {
        return Err("插件 URL 指向本机或链路本地地址，已拒绝".to_string());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_blocked_plugin_ip(ip) {
            return Err("插件 URL 指向内网/保留地址，已拒绝".to_string());
        }
    }
    if host.chars().all(|c| c.is_ascii_digit()) {
        return Err("插件 URL 主机名无效".to_string());
    }
    Ok(url)
}

async fn resolve_public_plugin_addrs(url: &reqwest::Url) -> Result<Vec<SocketAddr>, String> {
    let host = url.host_str().ok_or_else(|| "插件 URL 缺少主机名".to_string())?;
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| format!("解析插件主机失败：{e}"))?
        .collect();
    if addrs.is_empty() {
        return Err("插件主机没有可用地址".to_string());
    }
    for addr in &addrs {
        if is_blocked_plugin_ip(addr.ip()) {
            return Err("插件 URL 解析到内网/保留地址，已拒绝".to_string());
        }
    }
    Ok(addrs)
}

async fn download_plugin_zip(url: &str) -> Result<Vec<u8>, String> {
    let parsed = validate_plugin_download_url(url)?;
    let _ = resolve_public_plugin_addrs(&parsed).await?;
    let client = reqwest::Client::builder()
        .user_agent(format!("VeloPWL/{}", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(parsed)
        .send()
        .await
        .map_err(|e| format!("下载插件包失败：{e}"))?;
    if resp.status().is_redirection() {
        return Err("插件下载拒绝跟随重定向".to_string());
    }
    if !resp.status().is_success() {
        return Err(format!("下载插件包返回 HTTP {}", resp.status()));
    }
    if let Some(len) = resp.content_length() {
        if len as usize > MAX_PLUGIN_ZIP_BYTES {
            return Err("插件包超过 32 MB 上限".to_string());
        }
    }
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("读取插件包失败：{e}"))?;
        if buf.len().saturating_add(chunk.len()) > MAX_PLUGIN_ZIP_BYTES {
            return Err("插件包超过 32 MB 上限".to_string());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

pub fn install_plugin_from_zip_bytes(zip_bytes: &[u8]) -> Result<InstalledPluginInfo, String> {
    if zip_bytes.len() > MAX_PLUGIN_ZIP_BYTES {
        return Err("插件包超过 32 MB 上限".to_string());
    }
    let tmp = std::env::temp_dir().join(format!(
        "velopwl-plugin-stage-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp).map_err(|e| format!("create staging dir failed: {e}"))?;

    let extract_res = (|| -> Result<InstalledPluginInfo, String> {
        let mut archive =
            zip::ZipArchive::new(Cursor::new(zip_bytes)).map_err(|e| format!("插件 ZIP 格式无效：{e}"))?;
        for i in 0..archive.len() {
            let mut file = archive
                .by_index(i)
                .map_err(|e| format!("读取 ZIP 条目失败：{e}"))?;
            let Some(rel) = file.enclosed_name().map(|p| p.to_path_buf()) else {
                return Err(format!("插件包包含非法路径穿越条目：{}", file.name()));
            };
            let out_path = tmp.join(&rel);
            if file.is_dir() {
                std::fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
            } else {
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                let mut buf = Vec::with_capacity(file.size() as usize);
                file.read_to_end(&mut buf).map_err(|e| e.to_string())?;
                std::fs::write(&out_path, &buf).map_err(|e| e.to_string())?;
            }
        }

        let Some(root) = find_plugin_root_in_staging(&tmp) else {
            return Err("插件包中未找到 plugin.json 清单文件".to_string());
        };
        let manifest_txt = std::fs::read_to_string(root.join("plugin.json"))
            .map_err(|e| format!("读取 plugin.json 失败：{e}"))?;
        let manifest: PluginManifest =
            serde_json::from_str(&manifest_txt).map_err(|e| format!("plugin.json 格式错误：{e}"))?;
        validate_manifest(&manifest)?;

        let dest = user_plugins_dir().join(&manifest.id);
        if dest.exists() {
            std::fs::remove_dir_all(&dest).map_err(|e| format!("替换旧版插件目录失败：{e}"))?;
        }
        copy_dir_recursive(&root, &dest)?;

        // Ensure newly installed plugin is enabled
        let mut st = load_state();
        st.disabled.remove(&manifest.id);
        let _ = save_state(&st);

        Ok(InstalledPluginInfo {
            manifest,
            enabled: true,
            builtin: false,
            root_dir: dest.to_string_lossy().to_string(),
        })
    })();

    let _ = std::fs::remove_dir_all(&tmp);
    extract_res
}

pub fn scaffold_starter_plugin(
    id: &str,
    name: &str,
    author: &str,
    description: &str,
) -> Result<InstalledPluginInfo, String> {
    let clean_id = id.trim();
    if !is_valid_plugin_id(clean_id) {
        return Err("插件 ID 须为 3-80 位字母、数字、点、短横线或下划线（如 community.my-tool）".to_string());
    }
    let clean_name = if name.trim().is_empty() {
        clean_id
    } else {
        name.trim()
    };
    let clean_author = if author.trim().is_empty() {
        "Community"
    } else {
        author.trim()
    };
    let clean_desc = if description.trim().is_empty() {
        "由 VeloPWL 插件脚手架生成的社区扩展模板".to_string()
    } else {
        description.trim().to_string()
    };

    let dest = user_plugins_dir().join(clean_id);
    std::fs::create_dir_all(dest.join("ui")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dest.join("scripts")).map_err(|e| e.to_string())?;

    let manifest = PluginManifest {
        id: clean_id.to_string(),
        name: clean_name.to_string(),
        version: "0.1.0".to_string(),
        author: clean_author.to_string(),
        description: clean_desc,
        category: "community".to_string(),
        homepage: None,
        permissions: vec![
            "read_circuit".to_string(),
            "edit_circuit".to_string(),
            "run_simulation".to_string(),
        ],
        contributes: PluginContributes {
            templates: vec![],
            macros: vec![],
            commands: vec![PluginCommandContrib {
                id: "inspect_summary".to_string(),
                title: "统计当前电路拓扑摘要".to_string(),
                description: "读取当前原理图元件与节点数，生成 Markdown 摘要".to_string(),
                inputs: vec![],
                script: "scripts/inspect.js".to_string(),
            }],
            panels: vec![PluginPanelContrib {
                id: "main_panel".to_string(),
                title: format!("{clean_name} 交互面板"),
                description: "基于 VeloPWL Plugin SDK v1 的沙箱 UI 面板".to_string(),
                entry: "ui/index.html".to_string(),
            }],
        },
    };

    std::fs::write(
        dest.join("plugin.json"),
        serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    let starter_script = r#"// VeloPWL Plugin Command Script (runs inside sandboxed iframe)
window.VeloPWLCommand = async function (inputs, api) {
  const ctx = await api.getContext();
  const c = ctx.circuit;
  if (!c) {
    return { markdown: "当前画布尚未加载电路，请先打开或新建一个原理图。" };
  }
  const byKind = {};
  for (const el of c.elements || []) {
    byKind[el.kind] = (byKind[el.kind] || 0) + 1;
  }
  const rows = Object.entries(byKind)
    .map(([k, v]) => `| \`${k}\` | ${v} |`)
    .join("\n");
  return {
    markdown: `### 电路拓扑统计：${c.meta?.name || "untitled"}\n\n- 元件总数：**${(c.elements || []).length}**\n- 电气节点：**${(c.nodes || []).length}**\n\n| 元件类型 | 数量 |\n|---|---|\n${rows}`
  };
};
"#;
    std::fs::write(dest.join("scripts/inspect.js"), starter_script).map_err(|e| e.to_string())?;

    let starter_html = format!(
        r#"<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <title>{clean_name}</title>
  <script src="/api/plugins/sdk.js"></script>
  <style>
    body {{ font-family: system-ui, -apple-system, sans-serif; margin: 14px; color: #1e293b; background: #f8fafc; font-size: 13px; }}
    .card {{ background: #fff; border: 1px solid #e2e8f0; border-radius: 10px; padding: 14px; margin-bottom: 12px; }}
    button {{ padding: 6px 12px; border-radius: 7px; border: 1px solid #2563eb; background: #2563eb; color: #fff; cursor: pointer; font-weight: 600; }}
    pre {{ background: #0f172a; color: #e2e8f0; padding: 10px; border-radius: 8px; overflow: auto; font-size: 11px; }}
  </style>
</head>
<body>
  <div class="card">
    <h3 style="margin:0 0 6px">{clean_name}</h3>
    <p style="margin:0 0 10px;color:#64748b">VeloPWL 社区插件脚手架 — 可直接编辑 <code>{dir}</code> 中的文件并刷新生效。</p>
    <button id="btn">读取当前画布与稳态指标</button>
  </div>
  <pre id="out">点击上方按钮调用 window.VeloPWL.getContext()…</pre>
  <script>
    document.getElementById("btn").onclick = async () => {{
      const ctx = await window.VeloPWL.getContext();
      document.getElementById("out").textContent = JSON.stringify({{
        name: ctx.circuit?.meta?.name,
        elements: ctx.circuit?.elements?.length ?? 0,
        metrics: ctx.metrics
      }}, null, 2);
    }};
  </script>
</body>
</html>
"#,
        dir = dest.display()
    );
    std::fs::write(dest.join("ui/index.html"), starter_html).map_err(|e| e.to_string())?;

    let mut st = load_state();
    st.disabled.remove(clean_id);
    let _ = save_state(&st);

    Ok(InstalledPluginInfo {
        manifest,
        enabled: true,
        builtin: false,
        root_dir: dest.to_string_lossy().to_string(),
    })
}

/// Official `VeloPWL Plugin SDK v1` served at `GET /api/plugins/sdk.js`.
pub const PLUGIN_SDK_JS: &str = r#"/* VeloPWL Community Plugin SDK v1 */
(function () {
  if (window.VeloPWL) return;
  let seq = 1;
  const pending = new Map();

  window.addEventListener("message", (ev) => {
    const msg = ev.data;
    if (!msg || msg.__velopwl_plugin !== "response") return;
    const h = pending.get(msg.reqId);
    if (!h) return;
    pending.delete(msg.reqId);
    if (msg.error) h.reject(new Error(msg.error));
    else h.resolve(msg.result);
  });

  function call(method, params) {
    return new Promise((resolve, reject) => {
      const reqId = "p_" + (seq++);
      pending.set(reqId, { resolve, reject });
      window.parent.postMessage(
        { __velopwl_plugin: "request", reqId, method, params: params || {} },
        "*"
      );
      setTimeout(() => {
        if (pending.has(reqId)) {
          pending.delete(reqId);
          reject(new Error("VeloPWL plugin bridge timeout: " + method));
        }
      }, 30000);
    });
  }

  window.VeloPWL = {
    sdkVersion: "1.0.0",
    getContext: () => call("getContext"),
    getCircuit: () => call("getCircuit"),
    loadCircuit: (circuit) => call("loadCircuit", { circuit }),
    addElements: (elements, params) => call("addElements", { elements, params }),
    setParameter: (param, value) => call("setParameter", { param, value }),
    runSimulation: (mode) => call("runSimulation", { mode: mode || "all" }),
    notify: (message) => call("notify", { message }),
  };
})();
"#;

pub async fn api_plugins_list() -> Json<Value> {
    let map = discover_plugins();
    let list: Vec<InstalledPluginInfo> = map.into_values().map(|(info, _)| info).collect();
    Json(json!({
        "sdkVersion": "1.0.0",
        "pluginsDir": user_plugins_dir().to_string_lossy(),
        "builtinDir": builtin_plugins_dir().map(|p| p.to_string_lossy().to_string()),
        "plugins": list
    }))
}

#[derive(Debug, Deserialize)]
pub struct TogglePluginRequest {
    pub id: String,
    pub enabled: bool,
}

pub async fn api_plugins_toggle(
    Json(req): Json<TogglePluginRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let map = discover_plugins();
    if !map.contains_key(&req.id) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("未找到插件 '{}'", req.id) })),
        ));
    }
    let mut st = load_state();
    if req.enabled {
        st.disabled.remove(&req.id);
    } else {
        st.disabled.insert(req.id.clone());
    }
    save_state(&st).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e }))))?;
    Ok(Json(json!({ "ok": true, "id": req.id, "enabled": req.enabled })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPluginRequest {
    /// "zip_base64" | "url" | "scaffold"
    pub mode: String,
    #[serde(default)]
    pub zip_base64: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

pub async fn api_plugins_install(
    Json(req): Json<InstallPluginRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let bad = |msg: String| (StatusCode::BAD_REQUEST, Json(json!({ "error": msg })));
    match req.mode.trim().to_ascii_lowercase().as_str() {
        "zip_base64" => {
            let b64 = req
                .zip_base64
                .as_deref()
                .ok_or_else(|| bad("缺少 zipBase64 字段".into()))?;
            let bytes = decode_base64(b64).map_err(bad)?;
            let info = install_plugin_from_zip_bytes(&bytes).map_err(bad)?;
            Ok(Json(json!({ "ok": true, "plugin": info })))
        }
        "url" => {
            let url = req
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| bad("请输入合法的 http(s):// 插件 ZIP 地址".into()))?;
            let bytes = download_plugin_zip(url).await.map_err(bad)?;
            let info = install_plugin_from_zip_bytes(&bytes).map_err(bad)?;
            Ok(Json(json!({ "ok": true, "plugin": info })))
        }
        "scaffold" => {
            let id = req.id.as_deref().ok_or_else(|| bad("请填写插件 ID".into()))?;
            let name = req.name.as_deref().unwrap_or(id);
            let author = req.author.as_deref().unwrap_or("Community");
            let desc = req.description.as_deref().unwrap_or("");
            let info = scaffold_starter_plugin(id, name, author, desc).map_err(bad)?;
            Ok(Json(json!({ "ok": true, "plugin": info })))
        }
        other => Err(bad(format!("不支持的安装模式：{other}"))),
    }
}

pub async fn api_plugins_delete(
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !is_valid_plugin_id(&id) {
        return Err((StatusCode::BAD_REQUEST, Json(json!({ "error": "非法插件 ID" }))));
    }
    let map = discover_plugins();
    let Some((info, dir)) = map.get(&id) else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("未找到插件 '{id}'") })),
        ));
    };
    if info.builtin {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "内置示例插件不可卸载，可通过开关禁用。" })),
        ));
    }
    std::fs::remove_dir_all(dir).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("卸载插件失败：{e}") })),
        )
    })?;
    let mut st = load_state();
    st.disabled.remove(&id);
    let _ = save_state(&st);
    Ok(Json(json!({ "ok": true, "id": id })))
}

pub async fn api_plugins_sdk() -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/javascript; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
        ],
        PLUGIN_SDK_JS,
    )
        .into_response()
}

pub async fn api_plugins_asset(AxumPath((id, rel_path)): AxumPath<(String, String)>) -> Response {
    if !is_valid_plugin_id(&id) {
        return (StatusCode::BAD_REQUEST, "invalid plugin id").into_response();
    }
    let Ok(clean_rel) = validate_rel_asset_path(&rel_path) else {
        return (StatusCode::BAD_REQUEST, "invalid asset path").into_response();
    };
    let map = discover_plugins();
    let Some((_, root)) = map.get(&id) else {
        return (StatusCode::NOT_FOUND, "plugin not found").into_response();
    };
    let full = root.join(&clean_rel);
    let Ok(bytes) = std::fs::read(&full) else {
        return (StatusCode::NOT_FOUND, "asset not found").into_response();
    };
    let mime = match full.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "md" => "text/markdown; charset=utf-8",
        _ => "application/octet-stream",
    };
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
        ],
        bytes,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn validates_plugin_ids_and_blocks_path_traversal() {
        assert!(is_valid_plugin_id("velopwl.cot-toolkit"));
        assert!(is_valid_plugin_id("community.my_plugin-1"));
        assert!(!is_valid_plugin_id("../evil"));
        assert!(!is_valid_plugin_id("a"));
        assert!(!is_valid_plugin_id("bad/slash"));
        assert!(validate_rel_asset_path("ui/index.html").is_ok());
        assert!(validate_rel_asset_path("../secret.txt").is_err());
    }

    #[test]
    fn plugin_url_blocks_ssrf_targets() {
        assert!(validate_plugin_download_url("https://example.com/plugin.zip").is_ok());
        assert!(validate_plugin_download_url("http://127.0.0.1/plugin.zip").is_err());
        assert!(validate_plugin_download_url("http://localhost/plugin.zip").is_err());
        assert!(validate_plugin_download_url("http://192.168.1.9/plugin.zip").is_err());
        assert!(validate_plugin_download_url("http://10.0.0.5/plugin.zip").is_err());
        assert!(validate_plugin_download_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_plugin_download_url("file:///etc/passwd").is_err());
        assert!(validate_plugin_download_url("http://[::1]/plugin.zip").is_err());
        assert!(is_blocked_plugin_ip("127.0.0.1".parse().unwrap()));
        assert!(is_blocked_plugin_ip("10.1.2.3".parse().unwrap()));
        assert!(!is_blocked_plugin_ip("1.1.1.1".parse().unwrap()));
    }

    #[test]
    fn zip_plugin_install_and_scaffold_roundtrip() {
        let tmp_root = std::env::temp_dir().join(format!("velopwl-plug-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_root);
        std::env::set_var("VELOPWL_PLUGINS_DIR", &tmp_root);

        let sc = scaffold_starter_plugin("community.demo", "Demo Plugin", "Tester", "Test desc")
            .expect("scaffold starter plugin");
        assert_eq!(sc.manifest.id, "community.demo");
        assert!(tmp_root.join("community.demo/ui/index.html").is_file());

        // Build a zip plugin archive and install it
        let mut cursor = Cursor::new(Vec::<u8>::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("my-zip/plugin.json", opts).unwrap();
            zw.write_all(
                br#"{
                  "id": "community.zip-demo",
                  "name": "ZIP Demo",
                  "version": "1.0.0",
                  "contributes": { "panels": [{ "id": "p1", "title": "P1", "entry": "ui/index.html" }] }
                }"#,
            )
            .unwrap();
            zw.start_file("my-zip/ui/index.html", opts).unwrap();
            zw.write_all(b"<html>ok</html>").unwrap();
            zw.finish().unwrap();
        }
        let info = install_plugin_from_zip_bytes(&cursor.into_inner()).expect("zip install");
        assert_eq!(info.manifest.id, "community.zip-demo");
        assert!(tmp_root.join("community.zip-demo/ui/index.html").is_file());

        let all = discover_plugins();
        assert!(all.contains_key("community.demo"));
        assert!(all.contains_key("community.zip-demo"));

        std::env::remove_var("VELOPWL_PLUGINS_DIR");
        let _ = std::fs::remove_dir_all(&tmp_root);
    }
}
