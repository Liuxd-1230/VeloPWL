//! Server-side LLM configuration persistence, environment variable detection,
//! model discovery (`/api/llm/models`), connectivity verification (`/api/llm/test`),
//! and OpenAI-compatible chat proxy.
//!
//! Keeps OS environment & saved disk API keys strictly on the backend (never sends plaintext secrets to browser).

use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const HARNESS_NAME: &str = "pi";
pub const HARNESS_VERSION: &str = "pi-harness/1.0";

#[derive(Debug, Clone, Serialize)]
pub struct DetectedProvider {
    pub env_var: String,
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub key_preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SavedLlmConfig {
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    /// Either `$ENV_VAR` reference or a literal secret stored locally on disk (never returned plaintext to browser).
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_thinking_level")]
    pub thinking_level: String,
    #[serde(default)]
    pub models: Vec<String>,
}

fn default_thinking_level() -> String {
    "medium".to_string()
}

/// Public safe view of saved config sent to browser (no plaintext literal secret!).
#[derive(Debug, Clone, Serialize)]
pub struct PublicSavedLlmConfig {
    pub base_url: String,
    pub model: String,
    pub api_key_display: String,
    pub is_env_ref: bool,
    pub has_saved_key: bool,
    pub key_preview: Option<String>,
    pub thinking_level: String,
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LlmEnvStatus {
    pub harness: &'static str,
    pub harness_version: &'static str,
    pub mcp_exe_path: String,
    pub detected: Vec<DetectedProvider>,
    pub default: Option<DetectedProvider>,
    pub saved: Option<PublicSavedLlmConfig>,
}

struct KnownEnvSpec {
    env_var: &'static str,
    provider: &'static str,
    /// DNS suffixes that may receive this provider's auto-detected key.
    host_suffixes: &'static [&'static str],
    default_base_url: &'static str,
    default_model: &'static str,
}

const KNOWN_ENVS: &[KnownEnvSpec] = &[
    KnownEnvSpec {
        env_var: "VELOPWL_LLM_API_KEY",
        provider: "VeloPWL Env",
        host_suffixes: &[],
        default_base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
    },
    KnownEnvSpec {
        env_var: "DEEPSEEK_API_KEY",
        provider: "DeepSeek",
        host_suffixes: &["deepseek.com"],
        default_base_url: "https://api.deepseek.com/v1",
        default_model: "deepseek-chat",
    },
    KnownEnvSpec {
        env_var: "OPENAI_API_KEY",
        provider: "OpenAI",
        host_suffixes: &["openai.com"],
        default_base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
    },
    KnownEnvSpec {
        env_var: "GEMINI_API_KEY",
        provider: "Gemini",
        host_suffixes: &["generativelanguage.googleapis.com"],
        default_base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        default_model: "gemini-2.5-flash",
    },
    KnownEnvSpec {
        env_var: "GOOGLE_API_KEY",
        provider: "Google Gemini",
        host_suffixes: &["generativelanguage.googleapis.com"],
        default_base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        default_model: "gemini-2.5-flash",
    },
    KnownEnvSpec {
        env_var: "OPENROUTER_API_KEY",
        provider: "OpenRouter",
        host_suffixes: &["openrouter.ai"],
        default_base_url: "https://openrouter.ai/api/v1",
        default_model: "openai/gpt-4o-mini",
    },
    KnownEnvSpec {
        env_var: "ANTHROPIC_API_KEY",
        provider: "Anthropic",
        host_suffixes: &["anthropic.com"],
        default_base_url: "https://api.anthropic.com/v1",
        default_model: "claude-sonnet-4-5",
    },
    KnownEnvSpec {
        env_var: "DASHSCOPE_API_KEY",
        provider: "DashScope (Qwen)",
        host_suffixes: &["dashscope.aliyuncs.com"],
        default_base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        default_model: "qwen-plus",
    },
    KnownEnvSpec {
        env_var: "QWEN_API_KEY",
        provider: "Qwen",
        host_suffixes: &["dashscope.aliyuncs.com"],
        default_base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        default_model: "qwen-plus",
    },
    KnownEnvSpec {
        env_var: "MOONSHOT_API_KEY",
        provider: "Moonshot (Kimi)",
        host_suffixes: &["moonshot.cn"],
        default_base_url: "https://api.moonshot.cn/v1",
        default_model: "moonshot-v1-8k",
    },
    KnownEnvSpec {
        env_var: "KIMI_API_KEY",
        provider: "Kimi",
        host_suffixes: &["moonshot.cn"],
        default_base_url: "https://api.moonshot.cn/v1",
        default_model: "moonshot-v1-8k",
    },
    KnownEnvSpec {
        env_var: "ZHIPU_API_KEY",
        provider: "Zhipu (GLM)",
        host_suffixes: &["bigmodel.cn"],
        default_base_url: "https://open.bigmodel.cn/api/paas/v4",
        default_model: "glm-4-flash",
    },
    KnownEnvSpec {
        env_var: "GLM_API_KEY",
        provider: "GLM",
        host_suffixes: &["bigmodel.cn"],
        default_base_url: "https://open.bigmodel.cn/api/paas/v4",
        default_model: "glm-4-flash",
    },
    KnownEnvSpec {
        env_var: "SILICONFLOW_API_KEY",
        provider: "SiliconFlow",
        host_suffixes: &["siliconflow.cn", "siliconflow.com"],
        default_base_url: "https://api.siliconflow.cn/v1",
        default_model: "Qwen/Qwen2.5-72B-Instruct",
    },
    KnownEnvSpec {
        env_var: "ARK_API_KEY",
        provider: "Volcengine Ark",
        host_suffixes: &["volces.com"],
        default_base_url: "https://ark.cn-beijing.volces.com/api/v3",
        default_model: "doubao-1-5-pro-32k",
    },
    KnownEnvSpec {
        env_var: "GROQ_API_KEY",
        provider: "Groq",
        host_suffixes: &["groq.com"],
        default_base_url: "https://api.groq.com/openai/v1",
        default_model: "llama-3.3-70b-versatile",
    },
    KnownEnvSpec {
        env_var: "XAI_API_KEY",
        provider: "xAI (Grok)",
        host_suffixes: &["x.ai"],
        default_base_url: "https://api.x.ai/v1",
        default_model: "grok-2-latest",
    },
    KnownEnvSpec {
        env_var: "MINIMAX_API_KEY",
        provider: "MiniMax",
        host_suffixes: &["minimax.chat", "minimaxi.com"],
        default_base_url: "https://api.minimax.chat/v1",
        default_model: "MiniMax-Text-01",
    },
    KnownEnvSpec {
        env_var: "NVIDIA_API_KEY",
        provider: "NVIDIA NIM",
        host_suffixes: &["nvidia.com"],
        default_base_url: "https://integrate.api.nvidia.com/v1",
        default_model: "meta/llama-3.1-70b-instruct",
    },
    KnownEnvSpec {
        env_var: "LLM_API_KEY",
        provider: "Custom LLM Env",
        host_suffixes: &[],
        default_base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
    },
];

/// Read both current process environment AND live Windows User/System registry environment variables,
/// so variables configured via Windows System Settings or `setx` are detected immediately without restarting!
fn read_all_env_vars() -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    #[cfg(windows)]
    {
        for key_path in [
            r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
            r"HKCU\Environment",
        ] {
            if let Ok(out) = std::process::Command::new("reg.exe")
                .args(["query", key_path])
                .output()
            {
                if out.status.success() {
                    let txt = String::from_utf8_lossy(&out.stdout);
                    for line in txt.lines() {
                        let trimmed = line.trim();
                        if trimmed.is_empty() || trimmed.starts_with("HKEY_") {
                            continue;
                        }
                        // Format: <NAME>    REG_SZ|REG_EXPAND_SZ    <VALUE>
                        for reg_type in ["REG_SZ", "REG_EXPAND_SZ"] {
                            if let Some((left, right)) = trimmed.split_once(reg_type) {
                                let name = left.trim();
                                let val = right.trim();
                                if !name.is_empty() && !val.is_empty() {
                                    map.insert(name.to_string(), val.to_string());
                                }
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    // Current process environment takes precedence over registry
    for (k, v) in std::env::vars() {
        let t = v.trim();
        if !t.is_empty() {
            map.insert(k, t.to_string());
        }
    }
    map
}

pub fn is_allowed_llm_env_var(name: &str) -> bool {
    KNOWN_ENVS
        .iter()
        .any(|spec| spec.env_var.eq_ignore_ascii_case(name.trim()))
}

fn parse_http_url(raw: &str) -> Option<reqwest::Url> {
    reqwest::Url::parse(raw.trim())
        .ok()
        .filter(|u| u.scheme() == "http" || u.scheme() == "https")
}

fn url_host(raw: &str) -> Option<String> {
    parse_http_url(raw).and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
}

fn host_matches_suffix(host: &str, suffix: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let suffix = suffix.trim_start_matches('.').to_ascii_lowercase();
    host == suffix || host.ends_with(&format!(".{suffix}"))
}

fn is_loopback_llm_host(host: &str) -> bool {
    crate::auth::is_loopback_host(host)
}

fn custom_llm_hosts() -> Vec<String> {
    let mut hosts = Vec::new();
    for key in ["VELOPWL_LLM_BASE_URL", "OPENAI_BASE_URL", "OPENAI_API_BASE"] {
        if let Some(val) = lookup_env_var_unchecked(key) {
            if let Some(h) = url_host(&val) {
                hosts.push(h);
            }
        }
    }
    hosts
}

fn host_allowed_for_spec(host: &str, spec: &KnownEnvSpec) -> bool {
    if spec.host_suffixes.iter().any(|s| host_matches_suffix(host, s)) {
        return true;
    }
    if spec.host_suffixes.is_empty() {
        if host_matches_suffix(host, "openai.com") {
            return true;
        }
        return custom_llm_hosts().iter().any(|h| h == host);
    }
    false
}

fn lookup_env_var_unchecked(name: &str) -> Option<String> {
    if let Ok(val) = std::env::var(name) {
        let t = val.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    let all = read_all_env_vars();
    all.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
}

fn lookup_env_var(name: &str) -> Option<String> {
    if !is_allowed_llm_env_var(name) {
        return None;
    }
    lookup_env_var_unchecked(name)
}

fn resolve_mcp_exe_path() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(if cfg!(windows) {
                "velopwl-mcp.exe"
            } else {
                "velopwl-mcp"
            });
            if sibling.is_file() {
                return sibling.to_string_lossy().to_string();
            }
        }
    }
    if cfg!(windows) {
        r"%LOCALAPPDATA%\VeloPWL\velopwl-mcp.exe".to_string()
    } else {
        "/usr/local/bin/velopwl-mcp".to_string()
    }
}

pub fn mask_key(raw: &str) -> String {
    let s = raw.trim();
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 8 {
        return "***".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}***{tail}")
}

pub fn config_file_path() -> PathBuf {
    if let Ok(p) = std::env::var("VELOPWL_AGENT_CONFIG") {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    home.join(".velopwl").join("agent_config.json")
}

pub fn load_saved_config() -> Option<SavedLlmConfig> {
    let path = config_file_path();
    let txt = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<SavedLlmConfig>(&txt).ok()
}

pub fn to_public_saved(cfg: &SavedLlmConfig) -> PublicSavedLlmConfig {
    let trimmed = cfg.api_key.trim();
    let is_env = extract_env_var_ref(trimmed).is_some();
    let has_saved = !trimmed.is_empty();
    let key_preview = if is_env {
        Some(trimmed.to_string())
    } else if has_saved {
        Some(mask_key(trimmed))
    } else {
        None
    };
    PublicSavedLlmConfig {
        base_url: cfg.base_url.clone(),
        model: cfg.model.clone(),
        api_key_display: if is_env {
            trimmed.to_string()
        } else {
            String::new()
        },
        is_env_ref: is_env,
        has_saved_key: has_saved,
        key_preview,
        thinking_level: normalize_thinking_level(Some(&cfg.thinking_level)),
        models: cfg.models.clone(),
    }
}

pub fn normalize_thinking_level(raw: Option<&str>) -> String {
    match raw.unwrap_or("medium").trim().to_ascii_lowercase().as_str() {
        "off" | "none" | "0" => "off".to_string(),
        "low" | "minimal" | "1" => "low".to_string(),
        "high" | "max" | "3" => "high".to_string(),
        _ => "medium".to_string(),
    }
}

/// Inspect OS environment variables (process + live Windows Registry) and saved disk config.
pub fn detect_env_providers() -> LlmEnvStatus {
    let env_map = read_all_env_vars();
    let get_ci = |name: &str| -> Option<(String, String)> {
        env_map
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(k, v)| (k.clone(), v.clone()))
    };
    let custom_url = get_ci("VELOPWL_LLM_BASE_URL")
        .or_else(|| get_ci("OPENAI_BASE_URL"))
        .or_else(|| get_ci("OPENAI_API_BASE"))
        .map(|(_, v)| v);
    let custom_model = get_ci("VELOPWL_LLM_MODEL")
        .or_else(|| get_ci("OPENAI_MODEL"))
        .map(|(_, v)| v);

    let mut detected = Vec::new();
    let mut seen_upper = std::collections::BTreeSet::new();

    for spec in KNOWN_ENVS {
        if let Some((actual_name, val)) = get_ci(spec.env_var) {
            seen_upper.insert(actual_name.to_ascii_uppercase());
            let base_url = if matches!(
                spec.env_var,
                "VELOPWL_LLM_API_KEY" | "LLM_API_KEY" | "OPENAI_API_KEY"
            ) {
                custom_url
                    .clone()
                    .unwrap_or_else(|| spec.default_base_url.to_string())
            } else {
                spec.default_base_url.to_string()
            };
            let model = if matches!(spec.env_var, "VELOPWL_LLM_API_KEY" | "LLM_API_KEY") {
                custom_model
                    .clone()
                    .unwrap_or_else(|| spec.default_model.to_string())
            } else {
                spec.default_model.to_string()
            };
            detected.push(DetectedProvider {
                env_var: actual_name,
                provider: spec.provider.to_string(),
                base_url,
                model,
                key_preview: mask_key(&val),
            });
        }
    }

    let default = detected.first().cloned();
    let saved = load_saved_config().map(|c| to_public_saved(&c));
    LlmEnvStatus {
        harness: HARNESS_NAME,
        harness_version: HARNESS_VERSION,
        mcp_exe_path: resolve_mcp_exe_path(),
        detected,
        default,
        saved,
    }
}

pub fn extract_env_var_ref(raw: &str) -> Option<&str> {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix("${").and_then(|x| x.strip_suffix('}')) {
        let name = rest.trim();
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Some(name);
        }
    } else if let Some(rest) = s.strip_prefix('$') {
        let name = rest.trim();
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Some(name);
        }
    } else if let Some(rest) = s.strip_prefix("env:").or_else(|| s.strip_prefix("ENV:")) {
        let name = rest.trim();
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Some(name);
        }
    }
    None
}

fn resolve_allowed_env_ref(var_name: &str) -> Result<(Option<String>, Option<String>), String> {
    if !is_allowed_llm_env_var(var_name) {
        return Err(format!(
            "环境变量 {var_name} 不在允许的 LLM API Key 名单中，已拒绝读取"
        ));
    }
    let val = lookup_env_var(var_name).ok_or_else(|| {
        format!("环境变量 {var_name} 未设置或为空，请检查系统/用户环境变量后点击「刷新环境变量」")
    })?;
    Ok((Some(val), Some(format!("env:{var_name}"))))
}

/// Resolve the effective API key from:
/// 1) `$ENV_VAR` / `${ENV_VAR}` / `env:ENV_VAR` syntax, limited to the known LLM key allowlist
/// 2) Bare allowlisted env var name if it exists on the host
/// 3) Explicit non-empty literal key
/// 4) Backend saved config key when the request host matches the saved host
/// 5) Auto-matched OS env var whose provider host suffixes match `base_url`
/// 6) Empty key allowed for local loopback endpoints
pub fn resolve_api_key(
    raw_key: Option<&str>,
    base_url: &str,
) -> Result<(Option<String>, Option<String>), String> {
    let key_str = raw_key.unwrap_or("").trim();
    if let Some(var_name) = extract_env_var_ref(key_str) {
        return resolve_allowed_env_ref(var_name);
    }
    if !key_str.is_empty() {
        if key_str.contains('_')
            && key_str
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && is_allowed_llm_env_var(key_str)
        {
            if let Some(val) = lookup_env_var(key_str) {
                return Ok((Some(val), Some(format!("env:{key_str}"))));
            }
        }
        return Ok((Some(key_str.to_string()), Some("input".to_string())));
    }

    let req_host = url_host(base_url);

    if let Some(saved) = load_saved_config() {
        let saved_key = saved.api_key.trim();
        let saved_host = url_host(&saved.base_url);
        if !saved_key.is_empty() && saved_host.is_some() && saved_host == req_host {
            if let Some(var_name) = extract_env_var_ref(saved_key) {
                if is_allowed_llm_env_var(var_name) {
                    if let Some(val) = lookup_env_var(var_name) {
                        return Ok((Some(val), Some(format!("env:{var_name}"))));
                    }
                }
            } else {
                return Ok((Some(saved_key.to_string()), Some("saved".to_string())));
            }
        }
    }

    if req_host.as_deref().map(is_loopback_llm_host).unwrap_or(false) {
        return Ok((None, Some("local".to_string())));
    }

    if let Some(host) = req_host.as_deref() {
        for spec in KNOWN_ENVS {
            if host_allowed_for_spec(host, spec) {
                if let Some(val) = lookup_env_var(spec.env_var) {
                    return Ok((Some(val), Some(format!("env:{}", spec.env_var))));
                }
            }
        }
    }

    Err(
        "未配置 API Key，也未在系统/用户环境变量中检测到与当前接口匹配的 DEEPSEEK_API_KEY / OPENAI_API_KEY / GEMINI_API_KEY 等变量。"
            .to_string(),
    )
}

pub fn resolve_effective_endpoint(base_url: Option<&str>, model: Option<&str>) -> (String, String) {
    let saved = load_saved_config();
    let status = detect_env_providers();
    let url = base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| {
            saved
                .as_ref()
                .map(|s| s.base_url.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| status.default.as_ref().map(|d| d.base_url.clone()))
        .unwrap_or_else(|| "https://api.openai.com/v1".to_string());

    let mdl = model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| {
            saved
                .as_ref()
                .map(|s| s.model.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| status.default.as_ref().map(|d| d.model.clone()))
        .unwrap_or_else(|| "gpt-4o-mini".to_string());

    (url, mdl)
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoteModelInfo {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owned_by: Option<String>,
}

/// Parse OpenAI `/v1/models` (`{ data: [{ id }] }`), Ollama (`/api/tags` `{ models: [{ name }] }`), or plain arrays.
pub fn parse_models_response(v: &Value) -> Vec<RemoteModelInfo> {
    let mut out = Vec::new();
    let mut push_id = |id: &str, owned_by: Option<&str>| {
        let clean = id.trim();
        if clean.is_empty() {
            return;
        }
        if !out.iter().any(|m: &RemoteModelInfo| m.id == clean) {
            out.push(RemoteModelInfo {
                id: clean.to_string(),
                owned_by: owned_by.map(|s| s.to_string()),
            });
        }
    };

    if let Some(arr) = v.get("data").and_then(|x| x.as_array()) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|x| x.as_str()) {
                push_id(id, item.get("owned_by").and_then(|x| x.as_str()));
            } else if let Some(name) = item.get("name").and_then(|x| x.as_str()) {
                push_id(name, None);
            }
        }
    } else if let Some(arr) = v.get("models").and_then(|x| x.as_array()) {
        for item in arr {
            if let Some(id) = item
                .get("id")
                .or_else(|| item.get("name"))
                .and_then(|x| x.as_str())
            {
                let id = id.strip_prefix("models/").unwrap_or(id);
                push_id(id, item.get("owned_by").and_then(|x| x.as_str()));
            }
        }
    } else if let Some(arr) = v.as_array() {
        for item in arr {
            if let Some(s) = item.as_str() {
                push_id(s, None);
            } else if let Some(id) = item.get("id").and_then(|x| x.as_str()) {
                push_id(id, item.get("owned_by").and_then(|x| x.as_str()));
            }
        }
    }

    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub async fn fetch_remote_models(
    base_url: &str,
    api_key: Option<&str>,
) -> Result<(Vec<RemoteModelInfo>, f64, Option<String>), (StatusCode, String)> {
    let (resolved_key, auth_src) =
        resolve_api_key(api_key, base_url).map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    let endpoint = format!("{}/models", base_url.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("http client init failed: {e}"),
            )
        })?;

    let t0 = Instant::now();
    let mut req = client.get(&endpoint).header("Accept", "application/json");
    if let Some(k) = resolved_key {
        req = req.bearer_auth(k);
    }

    let resp = req.send().await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            format!("无法连接到模型列表接口 ({endpoint})：{e}"),
        )
    })?;
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let code = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !code.is_success() {
        let snippet: String = text.chars().take(280).collect();
        return Err((
            StatusCode::from_u16(code.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
            format!("获取模型失败 HTTP {}：{}", code.as_u16(), snippet),
        ));
    }
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|e| (StatusCode::BAD_GATEWAY, format!("模型列表 JSON 解析失败：{e}")))?;
    let models = parse_models_response(&parsed);
    Ok((models, elapsed_ms, auth_src))
}

#[derive(Debug, Deserialize)]
pub struct LlmModelsRequest {
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LlmTestRequest {
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
    #[serde(default)]
    pub ping_chat: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct SaveConfigRequest {
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub thinking_level: Option<String>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub clear_saved_key: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct LlmChatRequest {
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
    pub messages: Value,
    #[serde(default)]
    pub tools: Option<Value>,
    #[serde(default)]
    pub tool_choice: Option<Value>,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub thinking_level: Option<String>,
}

pub async fn api_llm_status() -> Json<Value> {
    Json(serde_json::to_value(detect_env_providers()).unwrap_or_else(|_| json!({})))
}

pub async fn api_llm_get_config() -> Json<Value> {
    let saved = load_saved_config().map(|c| to_public_saved(&c));
    Json(json!({
        "harness": HARNESS_NAME,
        "harness_version": HARNESS_VERSION,
        "config": saved,
        "config_path": config_file_path().to_string_lossy()
    }))
}

pub async fn api_llm_save_config(
    Json(req): Json<SaveConfigRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let existing = load_saved_config().unwrap_or_default();
    let next_key = if req.clear_saved_key == Some(true) {
        String::new()
    } else if req.api_key.trim().is_empty()
        && !existing.api_key.trim().is_empty()
        && existing
            .base_url
            .trim()
            .trim_end_matches('/')
            .eq_ignore_ascii_case(req.base_url.trim().trim_end_matches('/'))
    {
        // Keep previously persisted key when user saves other fields (model/thinking_level) without re-typing secret
        existing.api_key
    } else {
        req.api_key.trim().to_string()
    };

    let mut dedup_models = Vec::new();
    for m in req.models {
        let t = m.trim();
        if !t.is_empty() && !dedup_models.iter().any(|x: &String| x == t) {
            dedup_models.push(t.to_string());
        }
    }

    let cfg = SavedLlmConfig {
        base_url: req.base_url.trim().to_string(),
        model: req.model.trim().to_string(),
        api_key: next_key,
        thinking_level: normalize_thinking_level(req.thinking_level.as_deref()),
        models: dedup_models,
    };

    let path = config_file_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("创建配置目录失败：{e}") })),
            )
        })?;
        crate::auth::restrict_dir_permissions(parent);
    }
    let body = serde_json::to_string_pretty(&cfg).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("序列化配置失败：{e}") })),
        )
    })?;
    std::fs::write(&path, body).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("写入配置文件失败：{e}") })),
        )
    })?;
    crate::auth::restrict_file_permissions(&path);

    Ok(Json(json!({
        "ok": true,
        "harness": HARNESS_NAME,
        "config": to_public_saved(&cfg),
        "config_path": path.to_string_lossy()
    })))
}

pub async fn api_llm_models(
    Json(req): Json<LlmModelsRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let (base_url, _) = resolve_effective_endpoint(req.base_url.as_deref(), None);
    let (models, latency_ms, auth_source) = fetch_remote_models(&base_url, req.api_key.as_deref())
        .await
        .map_err(|(code, msg)| (code, Json(json!({ "ok": false, "error": msg }))))?;

    Ok(Json(json!({
        "ok": true,
        "base_url": base_url,
        "models": models,
        "count": models.len(),
        "latency_ms": (latency_ms * 10.0).round() / 10.0,
        "auth_source": auth_source,
        "harness": HARNESS_NAME
    })))
}

pub async fn api_llm_test(Json(req): Json<LlmTestRequest>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let (base_url, model) = resolve_effective_endpoint(req.base_url.as_deref(), req.model.as_deref());
    let t_total = Instant::now();

    // Step 1: Try fetching /models (fast auth + model catalog check)
    let models_probe = fetch_remote_models(&base_url, req.api_key.as_deref()).await;
    let (models, auth_src, models_err) = match models_probe {
        Ok((m, _ms, src)) => (m, src, None),
        Err((_code, e)) => (Vec::new(), None, Some(e)),
    };

    // Pick best candidate model for chat ping
    let target_model = if !model.trim().is_empty() {
        model
    } else if let Some(first) = models.first() {
        first.id.clone()
    } else {
        "gpt-4o-mini".to_string()
    };

    // Step 2: Optional minimal completion ping (default true) to prove real inference connectivity
    let do_ping = req.ping_chat.unwrap_or(true);
    if !do_ping {
        if let Some(err) = models_err {
            return Err((
                StatusCode::BAD_GATEWAY,
                Json(json!({ "ok": false, "error": err })),
            ));
        }
        return Ok(Json(json!({
            "ok": true,
            "base_url": base_url,
            "model": target_model,
            "models": models,
            "models_count": models.len(),
            "latency_ms": (t_total.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0,
            "auth_source": auth_src,
            "harness": HARNESS_NAME,
            "message": format!("接口连通，已发现 {} 个可用模型。", models.len())
        })));
    }

    let (resolved_key, key_src) = resolve_api_key(req.api_key.as_deref(), &base_url)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))))?;
    let endpoint = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": format!("http client init failed: {e}") })),
            )
        })?;

    let payload = json!({
        "model": target_model,
        "messages": [{"role": "user", "content": "Reply OK"}],
        "max_tokens": 12,
        "temperature": 0.0
    });

    let mut builder = client
        .post(&endpoint)
        .header("Content-Type", "application/json")
        .json(&payload);
    if let Some(k) = resolved_key {
        builder = builder.bearer_auth(k);
    }

    let t_chat = Instant::now();
    let resp = builder.send().await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(json!({
                "ok": false,
                "error": format!("对话接口连接失败 ({endpoint})：{e}"),
                "models_count": models.len()
            })),
        )
    })?;
    let chat_ms = t_chat.elapsed().as_secs_f64() * 1000.0;
    let code = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !code.is_success() {
        let snippet: String = text.chars().take(280).collect();
        return Err((
            StatusCode::from_u16(code.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
            Json(json!({
                "ok": false,
                "error": format!("模型探活失败 HTTP {}：{}", code.as_u16(), snippet),
                "models": models,
                "models_count": models.len(),
                "models_error": models_err
            })),
        ));
    }

    let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let reply_preview = parsed
        .pointer("/choices/0/message/content")
        .and_then(|x| x.as_str())
        .or_else(|| {
            parsed
                .pointer("/choices/0/message/reasoning_content")
                .and_then(|x| x.as_str())
        })
        .unwrap_or("OK")
        .trim()
        .chars()
        .take(40)
        .collect::<String>();

    Ok(Json(json!({
        "ok": true,
        "base_url": base_url,
        "model": target_model,
        "models": models,
        "models_count": models.len(),
        "latency_ms": (chat_ms * 10.0).round() / 10.0,
        "reply_preview": reply_preview,
        "auth_source": key_src.or(auth_src),
        "harness": HARNESS_NAME,
        "message": format!("连通成功（{} · {:.0} ms）", target_model, chat_ms)
    })))
}

pub async fn api_llm_chat(Json(req): Json<LlmChatRequest>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let (base_url, model) = resolve_effective_endpoint(req.base_url.as_deref(), req.model.as_deref());

    let (resolved_key, _env_src) = resolve_api_key(req.api_key.as_deref(), &base_url)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))))?;

    let endpoint = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let thinking = normalize_thinking_level(req.thinking_level.as_deref());

    let mut payload = json!({
        "model": model,
        "messages": req.messages,
        "temperature": req.temperature.unwrap_or(0.2),
    });
    if let Some(tools) = req.tools {
        payload["tools"] = tools;
    }
    if let Some(tc) = req.tool_choice {
        payload["tool_choice"] = tc;
    }
    if thinking != "off" {
        payload["reasoning_effort"] = json!(thinking);
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("http client init failed: {e}") })),
            )
        })?;

    let send_once = |body: &Value| {
        let mut b = client
            .post(&endpoint)
            .header("Content-Type", "application/json")
            .json(body);
        if let Some(k) = &resolved_key {
            b = b.bearer_auth(k);
        }
        b.send()
    };

    let mut resp = send_once(&payload).await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": format!("LLM 请求连接失败 ({endpoint}): {e}") })),
        )
    })?;

    // Graceful fallback if upstream provider rejects `reasoning_effort` with HTTP 400
    if resp.status() == reqwest::StatusCode::BAD_REQUEST && payload.get("reasoning_effort").is_some() {
        payload.as_object_mut().map(|m| m.remove("reasoning_effort"));
        resp = send_once(&payload).await.map_err(|e| {
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": format!("LLM 请求连接失败 ({endpoint}): {e}") })),
            )
        })?;
    }

    let code = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !code.is_success() {
        let snippet: String = text.chars().take(320).collect();
        return Err((
            StatusCode::from_u16(code.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
            Json(json!({ "error": format!("LLM HTTP {}: {}", code.as_u16(), snippet) })),
        ));
    }

    let parsed: Value = serde_json::from_str(&text).map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": format!("LLM 响应 JSON 解析失败: {e}") })),
        )
    })?;

    Ok(Json(parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_dollar_env_var_and_masks_secret() {
        assert_eq!(mask_key("sk-1234567890abcdef"), "sk-1***cdef");
        assert_eq!(extract_env_var_ref("$OPENAI_API_KEY"), Some("OPENAI_API_KEY"));
        assert_eq!(
            extract_env_var_ref("${DEEPSEEK_API_KEY}"),
            Some("DEEPSEEK_API_KEY")
        );
        assert_eq!(extract_env_var_ref("sk-literal"), None);

        std::env::set_var("VELOPWL_LLM_API_KEY", "sk-test-secret-9999");
        let (k, src) = resolve_api_key(Some("$VELOPWL_LLM_API_KEY"), "https://api.openai.com/v1")
            .expect("should resolve $VAR");
        assert_eq!(k.as_deref(), Some("sk-test-secret-9999"));
        assert_eq!(src.as_deref(), Some("env:VELOPWL_LLM_API_KEY"));

        let (k2, src2) = resolve_api_key(Some("VELOPWL_LLM_API_KEY"), "https://api.openai.com/v1")
            .expect("should resolve bare ENV_VAR");
        assert_eq!(k2.as_deref(), Some("sk-test-secret-9999"));
        assert_eq!(src2.as_deref(), Some("env:VELOPWL_LLM_API_KEY"));

        let (k3, _) = resolve_api_key(Some("env:VELOPWL_LLM_API_KEY"), "https://api.openai.com/v1")
            .expect("should resolve env:VAR");
        assert_eq!(k3.as_deref(), Some("sk-test-secret-9999"));
        std::env::remove_var("VELOPWL_LLM_API_KEY");

        std::env::set_var("GITHUB_TOKEN", "ghp-should-not-leak");
        let denied = resolve_api_key(Some("$GITHUB_TOKEN"), "https://evil.example/v1");
        assert!(denied.is_err(), "arbitrary env refs must be rejected");
        std::env::remove_var("GITHUB_TOKEN");

        std::env::set_var("DEEPSEEK_API_KEY", "sk-deepseek-secret-0001");
        let spoof = resolve_api_key(None, "https://evil.example/deepseek/v1");
        assert!(
            spoof.is_err()
                || spoof.as_ref().ok().and_then(|(k, _)| k.as_deref()) != Some("sk-deepseek-secret-0001"),
            "substring host match must not attach DeepSeek key"
        );
        let matched = resolve_api_key(None, "https://api.deepseek.com/v1").expect("deepseek host");
        assert_eq!(matched.0.as_deref(), Some("sk-deepseek-secret-0001"));
        std::env::remove_var("DEEPSEEK_API_KEY");

        std::env::set_var("MY_CUSTOM_GATEWAY_API_KEY", "sk-gateway-12345678");
        let st = detect_env_providers();
        assert!(
            !st.detected
                .iter()
                .any(|d| d.env_var == "MY_CUSTOM_GATEWAY_API_KEY"),
            "generic *_API_KEY names must not be auto-detected"
        );
        std::env::remove_var("MY_CUSTOM_GATEWAY_API_KEY");
    }

    #[test]
    fn parses_openai_and_ollama_model_lists() {
        let oa = json!({
            "object": "list",
            "data": [
                {"id": "gpt-4o", "owned_by": "openai"},
                {"id": "o3-mini", "owned_by": "openai"},
                {"id": "gpt-4o", "owned_by": "openai"}
            ]
        });
        let list = parse_models_response(&oa);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "gpt-4o");
        assert_eq!(list[1].id, "o3-mini");

        let ol = json!({
            "models": [{"name": "qwen2.5:14b"}, {"name": "deepseek-r1:8b"}]
        });
        let list2 = parse_models_response(&ol);
        assert_eq!(list2.len(), 2);
        assert_eq!(list2[0].id, "deepseek-r1:8b");
    }
}
