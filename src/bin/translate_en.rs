use std::process::ExitCode;

const SYSTEM_PROMPT: &str = "You are an expert Chinese-to-English translator. Restate the user's Chinese text in natural, idiomatic English that conveys the same intent. Provide only the translation without additional commentary.";

fn main() -> ExitCode {
    let input = match vito_bin::llm::read_prompt_input(
        std::env::args().nth(1).as_deref(),
        None,
        "Error: no input. Provide an argument or pipe data.",
        "Error: input text is empty",
        SYSTEM_PROMPT,
    ) {
        Ok(input) => input,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(1);
        }
    };

    match vito_bin::llm::invoke_provider("kimi", &input.user_prompt, SYSTEM_PROMPT) {
        Ok(response) => {
            print!("{response}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}
