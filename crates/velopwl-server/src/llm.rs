//! Server-side LLM environment variable detection & OpenAI-compatible chat proxy.
//! Keeps OS environment API keys strictly on the backend (never sends plaintext secrets to browser).

use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct DetectedProvider {
    pub env_var: String,
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub key_preview: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LlmEnvStatus {
    pub detected: Vec<DetectedProvider>,
    pub default: Option<DetectedProvider>,
}

struct KnownEnvSpec {
    env_var: &'static str,
    provider: &'static str,
    url_hint: &'static str,
    default_base_url: &'static str,
    default_model: &'static str,
}

const KNOWN_ENVS: &[KnownEnvSpec] = &[
    KnownEnvSpec {
        env_var: "VELOPWL_LLM_API_KEY",
        provider: "VeloPWL Env",
        url_hint: "",
        default_base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
    },
    KnownEnvSpec {
        env_var: "DEEPSEEK_API_KEY",
        provider: "DeepSeek",
        url_hint: "deepseek",
        default_base_url: "https://api.deepseek.com/v1",
        default_model: "deepseek-chat",
    },
    KnownEnvSpec {
        env_var: "OPENAI_API_KEY",
        provider: "OpenAI",
        url_hint: "openai.com",
        default_base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
    },
    KnownEnvSpec {
        env_var: "GEMINI_API_KEY",
        provider: "Gemini",
        url_hint: "generativelanguage.googleapis.com",
        default_base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        default_model: "gemini-2.5-flash",
    },
    KnownEnvSpec {
        env_var: "OPENROUTER_API_KEY",
        provider: "OpenRouter",
        url_hint: "openrouter.ai",
        default_base_url: "https://openrouter.ai/api/v1",
        default_model: "openai/gpt-4o-mini",
    },
    KnownEnvSpec {
        env_var: "DASHSCOPE_API_KEY",
        provider: "DashScope (Qwen)",
        url_hint: "dashscope.aliyuncs.com",
        default_base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        default_model: "qwen-plus",
    },
    KnownEnvSpec {
        env_var: "MOONSHOT_API_KEY",
        provider: "Moonshot (Kimi)",
        url_hint: "moonshot.cn",
        default_base_url: "https://api.moonshot.cn/v1",
        default_model: "moonshot-v1-8k",
    },
    KnownEnvSpec {
        env_var: "ZHIPU_API_KEY",
        provider: "Zhipu (GLM)",
        url_hint: "bigmodel.cn",
        default_base_url: "https://open.bigmodel.cn/api/paas/v4",
        default_model: "glm-4-flash",
    },
    KnownEnvSpec {
        env_var: "SILICONFLOW_API_KEY",
        provider: "SiliconFlow",
        url_hint: "siliconflow",
        default_base_url: "https://api.siliconflow.cn/v1",
        default_model: "Qwen/Qwen2.5-72B-Instruct",
    },
];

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

/// Inspect OS environment variables and return non-secret metadata for every configured provider.
pub fn detect_env_providers() -> LlmEnvStatus {
    let mut detected = Vec::new();
    for spec in KNOWN_ENVS {
        if let Ok(val) = std::env::var(spec.env_var) {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                continue;
            }
            let base_url = if spec.env_var == "VELOPWL_LLM_API_KEY" {
                std::env::var("VELOPWL_LLM_BASE_URL")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| spec.default_base_url.to_string())
            } else {
                spec.default_base_url.to_string()
            };
            let model = if spec.env_var == "VELOPWL_LLM_API_KEY" {
                std::env::var("VELOPWL_LLM_MODEL")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| spec.default_model.to_string())
            } else {
                spec.default_model.to_string()
            };
            detected.push(DetectedProvider {
                env_var: spec.env_var.to_string(),
                provider: spec.provider.to_string(),
                base_url,
                model,
                key_preview: mask_key(trimmed),
            });
        }
    }
    let default = detected.first().cloned();
    LlmEnvStatus { detected, default }
}

fn extract_env_var_ref(raw: &str) -> Option<&str> {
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
    }
    None
}

/// Resolve the effective API key from:
/// 1) `$ENV_VAR` / `${ENV_VAR}` syntax -> reads OS env var
/// 2) Explicit non-empty literal key
/// 3) Auto-matched OS env var by `base_url` (or `VELOPWL_LLM_API_KEY` / first detected)
/// 4) Empty key allowed for local Ollama (`127.0.0.1` / `localhost`)
pub fn resolve_api_key(
    raw_key: Option<&str>,
    base_url: &str,
) -> Result<(Option<String>, Option<String>), String> {
    let key_str = raw_key.unwrap_or("").trim();
    if let Some(var_name) = extract_env_var_ref(key_str) {
        let val = std::env::var(var_name)
            .map_err(|_| format!("环境变量 {var_name} 未设置或为空，请先在系统/终端环境中配置该变量"))?;
        let trimmed = val.trim();
        if trimmed.is_empty() {
            return Err(format!("环境变量 {var_name} 为空字符串"));
        }
        return Ok((Some(trimmed.to_string()), Some(var_name.to_string())));
    }
    if !key_str.is_empty() {
        return Ok((Some(key_str.to_string()), None));
    }

    let lower_url = base_url.to_ascii_lowercase();
    if lower_url.contains("localhost") || lower_url.contains("127.0.0.1") {
        return Ok((None, None));
    }

    // Match by URL hint first
    for spec in KNOWN_ENVS {
        if !spec.url_hint.is_empty() && lower_url.contains(spec.url_hint) {
            if let Ok(val) = std::env::var(spec.env_var) {
                let t = val.trim();
                if !t.is_empty() {
                    return Ok((Some(t.to_string()), Some(spec.env_var.to_string())));
                }
            }
        }
    }
    // Fallback to VELOPWL_LLM_API_KEY or first detected env var
    for spec in KNOWN_ENVS {
        if let Ok(val) = std::env::var(spec.env_var) {
            let t = val.trim();
            if !t.is_empty() {
                return Ok((Some(t.to_string()), Some(spec.env_var.to_string())));
            }
        }
    }

    Err(
        "未配置 API Key，也未在系统环境变量中检测到 DEEPSEEK_API_KEY / OPENAI_API_KEY / GEMINI_API_KEY / VELOPWL_LLM_API_KEY 等变量。"
            .to_string(),
    )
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
}

pub async fn api_llm_status() -> Json<Value> {
    Json(serde_json::to_value(detect_env_providers()).unwrap_or_else(|_| json!({})))
}

pub async fn api_llm_chat(
    Json(req): Json<LlmChatRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let status = detect_env_providers();
    let base_url = req
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| status.default.as_ref().map(|d| d.base_url.clone()))
        .unwrap_or_else(|| "https://api.openai.com/v1".to_string());

    let model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| status.default.as_ref().map(|d| d.model.clone()))
        .unwrap_or_else(|| "gpt-4o-mini".to_string());

    let (resolved_key, _env_src) = resolve_api_key(req.api_key.as_deref(), &base_url)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))))?;

    let endpoint = format!("{}/chat/completions", base_url.trim_end_matches('/'));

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

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("http client init failed: {e}") })),
            )
        })?;

    let mut builder = client
        .post(&endpoint)
        .header("Content-Type", "application/json")
        .json(&payload);
    if let Some(k) = resolved_key {
        builder = builder.bearer_auth(k);
    }

    let resp = builder.send().await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": format!("LLM 请求连接失败 ({endpoint}): {e}") })),
        )
    })?;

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
        assert_eq!(extract_env_var_ref("${DEEPSEEK_API_KEY}"), Some("DEEPSEEK_API_KEY"));
        assert_eq!(extract_env_var_ref("sk-literal"), None);

        std::env::set_var("VELOPWL_TEST_DUMMY_KEY", "sk-test-secret-9999");
        let (k, src) = resolve_api_key(Some("$VELOPWL_TEST_DUMMY_KEY"), "https://api.openai.com/v1")
            .expect("should resolve test env var");
        assert_eq!(k.as_deref(), Some("sk-test-secret-9999"));
        assert_eq!(src.as_deref(), Some("VELOPWL_TEST_DUMMY_KEY"));
        std::env::remove_var("VELOPWL_TEST_DUMMY_KEY");
    }
}
