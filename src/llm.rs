use serde_json::{Value, json};
use std::io::{self, IsTerminal, Read};
use std::process::Command;
use crate::logging;

pub struct PromptInput {
    pub user_prompt: String,
    pub system_prompt: String,
}

pub struct ProviderConfig {
    pub api_key: String,
    pub model: String,
    pub url: String,
    pub extra: Value,
}

pub fn normalize_provider(provider: &str) -> Result<&str, String> {
    match provider {
        "kimi" | "cerebras" | "gemini" | "openrouter" | "llm" | "deepseek" => Ok(provider),
        _ => Err(format!("Unknown provider: {provider}")),
    }
}

pub fn read_prompt_input(
    user_arg: Option<&str>,
    system_arg: Option<&str>,
    missing_message: &str,
    empty_message: &str,
    default_system_prompt: &str,
) -> Result<PromptInput, String> {
    let user_prompt = if let Some(value) = user_arg {
        value.to_owned()
    } else if io::stdin().is_terminal() {
        return Err(missing_message.to_owned());
    } else {
        let mut buffer = String::new();
        io::stdin()
            .read_to_string(&mut buffer)
            .map_err(|err| format!("Error: failed to read stdin: {err}"))?;
        buffer
    };

    if user_prompt.is_empty() {
        return Err(empty_message.to_owned());
    }

    Ok(PromptInput {
        user_prompt,
        system_prompt: system_arg.unwrap_or(default_system_prompt).to_owned(),
    })
}

#[derive(Debug)]
pub struct ModelRoute {
    pub provider: &'static str,
    pub model_id: &'static str,
    pub fallback_model_id: &'static str,
    pub extra: Value,
}

pub fn model_route(model: &str) -> Result<ModelRoute, String> {
    match model {
        "deepseek-v4-flash" => Ok(ModelRoute {
            provider: "deepseek",
            model_id: "deepseek-v4-flash",
            fallback_model_id: "deepseek/deepseek-v4-flash",
            extra: json!({}),
        }),
        "deepseek-v4-pro" => Ok(ModelRoute {
            provider: "deepseek",
            model_id: "deepseek-v4-pro",
            fallback_model_id: "deepseek/deepseek-v4-pro",
            extra: json!({}),
        }),
        "gemini-3.5-flash-lite" => Ok(ModelRoute {
            provider: "gemini",
            model_id: "gemini-3.5-flash-lite",
            fallback_model_id: "google/gemini-3.5-flash-lite",
            extra: json!({}),
        }),
        "gpt-5.6-luna" => Ok(ModelRoute {
            provider: "openrouter",
            model_id: "openai/gpt-5.6-luna",
            fallback_model_id: "openai/gpt-5.6-luna",
            extra: json!({ "provider": { "only": ["OpenAI"] } }),
        }),
        _ => Err(format!(
            "Unknown model: {model}. Available models: deepseek-v4-flash, deepseek-v4-pro, gemini-3.5-flash-lite, gpt-5.6-luna"
        )),
    }
}

pub fn invoke_model(model: &str, user_prompt: &str, system_prompt: &str) -> Result<String, String> {
    let route = model_route(model)?;
    let mut config = provider_config(route.provider)?;
    config.model = route.model_id.to_owned();
    config.extra = route.extra;

    match call_provider(config, user_prompt, system_prompt) {
        Ok(content) => Ok(content),
        Err(err) if route.provider != "openrouter" => {
            logging::warn(
                "llm.model",
                &format!(
                    "{model} via {} failed ({err}); falling back to openrouter",
                    route.provider
                ),
            );
            let mut fallback = provider_config("openrouter")?;
            fallback.model = route.fallback_model_id.to_owned();
            fallback.extra = json!({});
            call_provider(fallback, user_prompt, system_prompt)
        }
        Err(err) => Err(err),
    }
}

pub fn invoke_provider(provider: &str, user_prompt: &str, system_prompt: &str) -> Result<String, String> {
    let config = provider_config(provider)?;
    call_provider(config, user_prompt, system_prompt)
}

pub fn invoke_with_model(provider: &str, model: &str, user_prompt: &str, system_prompt: &str) -> Result<String, String> {
    let mut config = provider_config(provider)?;
    config.model = model.to_owned();
    call_provider(config, user_prompt, system_prompt)
}

fn call_provider(config: ProviderConfig, user_prompt: &str, system_prompt: &str) -> Result<String, String> {
    let payload = payload_json(&config.model, system_prompt, user_prompt, &config.extra).to_string();
    let request = logging::operation(
        "llm.http",
        format!("model={} request_bytes={}", config.model, payload.len()),
    );

    let output = match Command::new("curl")
        .arg("-sS")
        .arg("-X").arg("POST")
        .arg(&config.url)
        .arg("-H").arg("Content-Type: application/json")
        .arg("-H").arg(format!("Authorization: Bearer {}", config.api_key))
        .arg("-d").arg(payload)
        .output()
    {
        Ok(output) => output,
        Err(err) => {
            let message = format!("Error: failed to call provider: {err}");
            request.failure(&message);
            return Err(message);
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let message = if !stderr.is_empty() {
            stderr
        } else {
            "Error: provider request failed".to_owned()
        };
        request.failure(format!(
            "status={} {message}",
            output.status.code().unwrap_or(-1)
        ));
        return Err(message);
    }

    let body = String::from_utf8_lossy(&output.stdout).to_string();
    match extract_content(&body) {
        Ok(content) => {
            request.success(format!(
                "status={} response_bytes={} content_bytes={}",
                output.status.code().unwrap_or(-1),
                body.len(),
                content.len()
            ));
            Ok(content)
        }
        Err(message) => {
            request.failure("response_parse_failed");
            Err(message)
        }
    }
}

pub fn provider_config(provider: &str) -> Result<ProviderConfig, String> {
    match provider {
        "kimi" => Ok(ProviderConfig {
            api_key: std::env::var("MOONSHOT_API_KEY").unwrap_or_default(),
            model: std::env::var("MOONSHOT_MODEL_ID").unwrap_or_else(|_| "kimi-k2.5".to_owned()),
            url: format!(
                "{}/chat/completions",
                std::env::var("MOONSHOT_BASE_URL").unwrap_or_else(|_| "https://api.moonshot.cn/v1".to_owned())
            ),
            extra: json!({ "thinking": { "type": "disabled" } }),
        }),
        "cerebras" => Ok(ProviderConfig {
            api_key: std::env::var("CEREBRAS_API_KEY").unwrap_or_default(),
            model: std::env::var("CEREBRAS_MODEL_ID").unwrap_or_else(|_| "llama3.1-8b".to_owned()),
            url: format!(
                "{}/chat/completions",
                std::env::var("CEREBRAS_BASE_URL")
                    .unwrap_or_else(|_| "https://api.cerebras.ai/v1".to_owned())
            ),
            extra: json!({}),
        }),
        "gemini" | "llm" => Ok(ProviderConfig {
            api_key: std::env::var("GEMINI_API_KEY").unwrap_or_default(),
            model: std::env::var("GEMINI_MODEL_ID")
                .unwrap_or_else(|_| "gemini-3.5-flash-lite".to_owned()),
            url: format!(
                "{}/chat/completions",
                std::env::var("GEMINI_BASE_URL").unwrap_or_else(|_| {
                    "https://generativelanguage.googleapis.com/v1beta/openai".to_owned()
                })
            ),
            extra: json!({}),
        }),
        "openrouter" => Ok(ProviderConfig {
            api_key: std::env::var("OPENROUTER_API_KEY").unwrap_or_default(),
            model: std::env::var("OPENROUTER_MODEL_ID")
                .unwrap_or_else(|_| "openai/gpt-5.6-luna".to_owned()),
            url: format!(
                "{}/chat/completions",
                std::env::var("OPENROUTER_BASE_URL")
                    .unwrap_or_else(|_| "https://openrouter.ai/api/v1".to_owned())
            ),
            extra: json!({ "provider": { "only": ["OpenAI"] } }),
        }),
        "deepseek" => Ok(ProviderConfig {
            api_key: std::env::var("DEEPSEEK_API_KEY").unwrap_or_default(),
            model: std::env::var("DEEPSEEK_MODEL_ID")
                .unwrap_or_else(|_| "deepseek-v4-flash".to_owned()),
            url: format!(
                "{}/chat/completions",
                std::env::var("DEEPSEEK_BASE_URL")
                    .unwrap_or_else(|_| "https://api.deepseek.com/v1".to_owned())
            ),
            extra: json!({}),
        }),
        _ => Err(format!("Unknown provider: {provider}")),
    }
}

fn payload_json(model: &str, system_prompt: &str, user_prompt: &str, extra: &Value) -> Value {
    let mut payload = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ]
    });

    if let (Some(target), Some(extra_map)) = (payload.as_object_mut(), extra.as_object()) {
        for (key, value) in extra_map {
            target.insert(key.clone(), value.clone());
        }
    }

    payload
}

fn extract_content(body: &str) -> Result<String, String> {
    let value: Value = serde_json::from_str(body)
        .map_err(|_| format!("Error: invalid JSON response: {body}"))?;

    value
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("Error: unexpected response: {body}"))
}

#[cfg(test)]
mod tests {
    use super::{extract_content, model_route, normalize_provider, payload_json};
    use serde_json::json;

    #[test]
    fn normalizes_provider_name() {
        assert_eq!(normalize_provider("kimi").unwrap(), "kimi");
        assert_eq!(normalize_provider("llm").unwrap(), "llm");
    }

    #[test]
    fn routes_registered_models() {
        let flash = model_route("deepseek-v4-flash").unwrap();
        assert_eq!(flash.provider, "deepseek");
        assert_eq!(flash.model_id, "deepseek-v4-flash");
        assert_eq!(flash.fallback_model_id, "deepseek/deepseek-v4-flash");
        assert_eq!(flash.extra, json!({}));

        let pro = model_route("deepseek-v4-pro").unwrap();
        assert_eq!(pro.provider, "deepseek");
        assert_eq!(pro.model_id, "deepseek-v4-pro");
        assert_eq!(pro.fallback_model_id, "deepseek/deepseek-v4-pro");

        let gemini = model_route("gemini-3.5-flash-lite").unwrap();
        assert_eq!(gemini.provider, "gemini");
        assert_eq!(gemini.model_id, "gemini-3.5-flash-lite");
        assert_eq!(gemini.fallback_model_id, "google/gemini-3.5-flash-lite");

        let gpt = model_route("gpt-5.6-luna").unwrap();
        assert_eq!(gpt.provider, "openrouter");
        assert_eq!(gpt.model_id, "openai/gpt-5.6-luna");
        assert_eq!(gpt.extra["provider"]["only"][0], "OpenAI");
    }

    #[test]
    fn rejects_unknown_model() {
        let err = model_route("no-such-model").unwrap_err();
        assert!(err.contains("Unknown model: no-such-model"));
    }

    #[test]
    fn merges_extra_payload_fields() {
        let payload = payload_json("m", "sys", "user", &json!({"thinking": {"type": "disabled"}}));
        assert_eq!(payload["thinking"]["type"], "disabled");
    }

    #[test]
    fn extracts_chat_content() {
        let body = r#"{"choices":[{"message":{"content":"hello"}}]}"#;
        assert_eq!(extract_content(body).unwrap(), "hello");
    }

    #[test]
    fn errors_on_api_error_response() {
        let body = r#"{"error":{"code":404,"message":"model not found"}}"#;
        assert!(extract_content(body).is_err());
    }
}
