const DEFAULT_SYSTEM_PROMPT: &str = "You are a helpful AI assistant. Provide clear, concise responses.";
const DEFAULT_MODEL: &str = "gemini-3.5-flash-lite";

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

    let model = match vito_bin::llm::model_route(&cli.model) {
        Ok(_) => cli.model.as_str(),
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
            "model={model} prompt_bytes={} system_bytes={}",
            input.user_prompt.len(),
            input.system_prompt.len()
        ),
    );
    match vito_bin::llm::invoke_model(model, &input.user_prompt, &input.system_prompt) {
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
    model: String,
    user_prompt: Option<String>,
    system_prompt: Option<String>,
}

fn parse_cli() -> Result<CliArgs, String> {
    let mut model = DEFAULT_MODEL.to_owned();
    let mut positional = Vec::new();
    let mut args = vito_bin::logging::args();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model" => {
                let Some(value) = args.next() else {
                    return Err("Error: --model requires a value".to_owned());
                };
                model = value;
            }
            value if value.starts_with("--model=") => {
                model = value.trim_start_matches("--model=").to_owned();
            }
            value if value.starts_with('-') => {
                return Err(format!("Error: unknown option: {value}"));
            }
            value => positional.push(value.to_owned()),
        }
    }

    Ok(CliArgs {
        model,
        user_prompt: positional.first().cloned(),
        system_prompt: positional.get(1).cloned(),
    })
}
