const DEFAULT_SYSTEM_PROMPT: &str = "You are a helpful AI assistant. Provide clear, concise responses.";
const DEFAULT_PROVIDER: &str = "gemini";

fn main() -> std::process::ExitCode {
    vito_bin::logging::run("call_llm", execute)
}

fn execute() -> i32 {
    let cli = match parse_cli() {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };

    let provider = match vito_bin::llm::normalize_provider(&cli.provider) {
        Ok(provider) => provider,
        Err(message) => {
            eprintln!("{message}");
            return 1;
        }
    };

    let input = match vito_bin::llm::read_prompt_input(
        cli.user_prompt.as_deref(),
        cli.system_prompt.as_deref(),
        "Error: no user prompt. Provide an argument or pipe data.",
        "Error: user prompt is empty",
        DEFAULT_SYSTEM_PROMPT,
    ) {
        Ok(input) => input,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };

    vito_bin::logging::info(
        "llm.request",
        &format!(
            "provider={provider} prompt_bytes={} system_bytes={}",
            input.user_prompt.len(),
            input.system_prompt.len()
        ),
    );
    match vito_bin::llm::invoke_provider(provider, &input.user_prompt, &input.system_prompt) {
        Ok(response) => {
            vito_bin::logging::info(
                "llm.response",
                &format!("success bytes={}", response.len()),
            );
            print!("{response}");
            0
        }
        Err(message) => {
            vito_bin::logging::error("llm.response", "failed; see stderr");
            eprintln!("{message}");
            1
        }
    }
}

struct CliArgs {
    provider: String,
    user_prompt: Option<String>,
    system_prompt: Option<String>,
}

fn parse_cli() -> Result<CliArgs, String> {
    let mut provider = DEFAULT_PROVIDER.to_owned();
    let mut positional = Vec::new();
    let mut args = vito_bin::logging::args();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--provider" => {
                let Some(value) = args.next() else {
                    return Err("Error: --provider requires a value".to_owned());
                };
                provider = value;
            }
            value if value.starts_with("--provider=") => {
                provider = value.trim_start_matches("--provider=").to_owned();
            }
            value if value.starts_with('-') => {
                return Err(format!("Error: unknown option: {value}"));
            }
            value => positional.push(value.to_owned()),
        }
    }

    Ok(CliArgs {
        provider,
        user_prompt: positional.first().cloned(),
        system_prompt: positional.get(1).cloned(),
    })
}
