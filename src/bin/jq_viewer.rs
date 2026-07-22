use serde_json::Value;
use std::io::{self, IsTerminal, Read};

fn read_input(arg: Option<&str>) -> Result<String, String> {
    if let Some(value) = arg {
        return Ok(value.to_owned());
    }

    if io::stdin().is_terminal() {
        return Err("Error: no input. Provide JSON as argument or pipe data.".to_owned());
    }

    let mut buffer = String::new();
    io::stdin()
        .read_to_string(&mut buffer)
        .map_err(|err| format!("Error: failed to read stdin: {err}"))?;
    Ok(buffer)
}

fn main() -> std::process::ExitCode {
    vito_bin::logging::run("jq_viewer", execute)
}

fn execute() -> i32 {
    let mut input_arg = None;
    let mut args = vito_bin::logging::args();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("jq_viewer - Simple JSON formatter");
                println!("Usage: jq_viewer [JSON_STRING]");
                println!("Or pipe JSON input: cat file.json | jq_viewer");
                return 0;
            }
            value if value.starts_with('-') => {
                eprintln!("Error: unknown option: {value}");
                eprintln!("Use --help for usage information");
                return 2;
            }
            value => {
                input_arg = Some(value.to_owned());
                break;
            }
        }
    }

    let input = match read_input(input_arg.as_deref()) {
        Ok(input) => input,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };

    if input.trim().is_empty() {
        eprintln!("Error: empty input. Provide valid JSON data.");
        return 2;
    }

    vito_bin::logging::info("json.parse", &format!("start bytes={}", input.len()));
    let json: Value = match serde_json::from_str(&input) {
        Ok(json) => json,
        Err(err) => {
            vito_bin::logging::error("json.parse", &err.to_string());
            eprintln!("Error: invalid JSON: {err}");
            return 1;
        }
    };

    match serde_json::to_string_pretty(&json) {
        Ok(formatted) => {
            vito_bin::logging::info(
                "json.format",
                &format!("success bytes={}", formatted.len()),
            );
            println!("{formatted}")
        }
        Err(err) => {
            vito_bin::logging::error("json.format", &err.to_string());
            eprintln!("Error: failed to format JSON: {err}");
            return 1;
        }
    }

    0
}
