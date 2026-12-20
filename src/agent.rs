//! The only module that knows pi exists. Everything above it speaks friendly
//! model names and gets back text.
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::logging;

pub struct Request<'a> {
    /// Friendly name from the registry below, not a provider model id.
    pub model: &'a str,
    pub system: &'a str,
    pub user: &'a str,
    /// Absolute path; pi infers the MIME type from the extension.
    pub image: Option<&'a Path>,
}

/// Every model falls back here when its own provider fails.
pub const FALLBACK_MODEL: &str = "gpt-5.6-luna";
const FALLBACK_PROVIDER: &str = "openrouter";

#[derive(Debug)]
pub struct Route {
    pub provider: &'static str,
    pub model_id: &'static str,
    /// None leaves pi at the provider default.
    pub thinking: Option<&'static str>,
}

pub fn model_route(model: &str) -> Result<Route, String> {
    let route = |provider, model_id, thinking| {
        Ok(Route {
            provider,
            model_id,
            thinking,
        })
    };
    match model {
        "deepseek-v4-flash" => route("deepseek", "deepseek-v4-flash", None),
        "gemini-3.1-flash-lite-preview" => route("google", "gemini-3.1-flash-lite-preview", None),
        "glm-5.3-flash" => route("zhipu", "glm-5.3-flash", None),
        "gpt-5.6-luna" => route("openrouter", "openai/gpt-5.6-luna", None),
        "kimi-k3" => route("moonshotai-cn", "kimi-k3", Some("off")),
        _ => Err(format!(
            "Unknown model: {model}. Available models: deepseek-v4-flash, gemini-3.1-flash-lite-preview, glm-5.3-flash, gpt-5.6-luna, kimi-k3"
        )),
    }
}

/// Runs the request, retrying once on the fallback model when the primary provider fails.
pub fn run(req: &Request) -> Result<String, String> {
    let route = model_route(req.model)?;

    match spawn_pi(&route, req) {
        Ok(text) => Ok(text),
        Err(err) if route.provider != FALLBACK_PROVIDER => {
            logging::warn(
                "agent.model",
                &format!(
                    "{} via {} failed ({err}); falling back to {FALLBACK_MODEL}",
                    req.model, route.provider
                ),
            );
            spawn_pi(&model_route(FALLBACK_MODEL)?, req)
        }
        Err(err) => Err(err),
    }
}

fn spawn_pi(route: &Route, req: &Request) -> Result<String, String> {
    let operation = logging::operation(
        "agent.pi",
        format!(
            "provider={} model={} prompt_bytes={} image={}",
            route.provider,
            route.model_id,
            req.user.len(),
            req.image.is_some()
        ),
    );

    let mut command = Command::new("pi");
    command
        .env("PI_OFFLINE", "1")
        .arg("-p")
        .arg("--provider")
        .arg(route.provider)
        .arg("--model")
        .arg(route.model_id)
        .arg("--system-prompt")
        .arg(req.system)
        // No tools, no session, and no ambient context: without these pi injects
        // the cwd's CLAUDE.md/AGENTS.md, extensions and skills into the prompt.
        .args(["--no-tools", "--no-session", "-nc", "-ne", "-ns", "-np"]);

    if let Some(level) = route.thinking {
        command.arg("--thinking").arg(level);
    }
    if let Some(path) = req.image {
        command.arg(format!("@{}", path.display()));
    }

    let mut child = match command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            let message = format!("Error: failed to spawn pi: {err}");
            operation.failure(&message);
            return Err(message);
        }
    };

    // The prompt goes over stdin to dodge argv limits. Dropping the handle closes
    // the pipe; pi blocks forever on an open stdin.
    if let Some(mut stdin) = child.stdin.take() {
        if let Err(err) = stdin.write_all(req.user.as_bytes()) {
            let message = format!("Error: failed to write pi stdin: {err}");
            operation.failure(&message);
            return Err(message);
        }
    }

    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(err) => {
            let message = format!("Error: pi failed: {err}");
            operation.failure(&message);
            return Err(message);
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let message = if stderr.is_empty() {
            "Error: pi request failed".to_owned()
        } else {
            stderr
        };
        operation.failure(format!(
            "status={} {message}",
            output.status.code().unwrap_or(-1)
        ));
        return Err(message);
    }

    let text = String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_owned();
    if text.is_empty() {
        let message = "Error: pi returned no output".to_owned();
        operation.failure("empty_response");
        return Err(message);
    }

    operation.success(format!("response_bytes={}", text.len()));
    Ok(text)
}

pub struct PromptInput {
    pub user_prompt: String,
    pub system_prompt: String,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_registered_models() {
        let flash = model_route("deepseek-v4-flash").unwrap();
        assert_eq!(flash.provider, "deepseek");
        assert_eq!(flash.model_id, "deepseek-v4-flash");
        assert_eq!(flash.thinking, None);

        let glm = model_route("glm-5.3-flash").unwrap();
        assert_eq!(glm.provider, "zhipu");
        assert_eq!(glm.model_id, "glm-5.3-flash");
        assert_eq!(glm.thinking, None);

        let kimi = model_route("kimi-k3").unwrap();
        assert_eq!(kimi.provider, "moonshotai-cn");
        assert_eq!(kimi.thinking, Some("off"));

        // The fallback is luna; every other model retries here when its provider fails.
        assert_eq!(FALLBACK_MODEL, "gpt-5.6-luna");
        let fallback = model_route(FALLBACK_MODEL).unwrap();
        assert_eq!(fallback.provider, FALLBACK_PROVIDER);
        assert_eq!(fallback.provider, "openrouter");
        assert_eq!(fallback.model_id, "openai/gpt-5.6-luna");
        assert_eq!(fallback.thinking, None);
    }

    #[test]
    fn rejects_unknown_model() {
        let err = model_route("no-such-model").unwrap_err();
        assert!(err.contains("Unknown model: no-such-model"));
    }

    /// Needs a working pi and network. `cargo test -- --ignored` after touching spawn_pi.
    #[test]
    #[ignore]
    fn pi_smoke_test() {
        let text = run(&Request {
            model: "deepseek-v4-flash",
            system: "Reply with exactly one word: banana",
            user: "go",
            image: None,
        })
        .unwrap();
        assert!(text.to_lowercase().contains("banana"), "got: {text}");
    }
}
