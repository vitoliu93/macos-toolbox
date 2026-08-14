const SYSTEM_PROMPT: &str = "You are an expert Chinese-to-English translator. Restate the user's Chinese text in natural, idiomatic English that conveys the same intent. Provide only the translation without additional commentary.";

fn main() -> std::process::ExitCode {
    vito_bin::logging::run("translate_en", execute)
}

fn execute() -> i32 {
    let input = match vito_bin::agent::read_prompt_input(
        vito_bin::logging::args().next().as_deref(),
        None,
        "Error: no input. Provide an argument or pipe data.",
        "Error: input text is empty",
        SYSTEM_PROMPT,
    ) {
        Ok(input) => input,
        Err(message) => {
            eprintln!("{message}");
            return 1;
        }
    };

    vito_bin::logging::info(
        "translate.request",
        &format!("input_bytes={}", input.user_prompt.len()),
    );
    match vito_bin::agent::run(&vito_bin::agent::Request {
        model: "deepseek-v4-flash",
        system: SYSTEM_PROMPT,
        user: &input.user_prompt,
        image: None,
    }) {
        Ok(response) => {
            vito_bin::logging::info(
                "translate.response",
                &format!("success bytes={}", response.len()),
            );
            print!("{response}");
            0
        }
        Err(message) => {
            vito_bin::logging::error("translate.response", "failed; see stderr");
            eprintln!("{message}");
            1
        }
    }
}
