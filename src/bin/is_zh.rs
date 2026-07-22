fn main() -> std::process::ExitCode {
    vito_bin::logging::run("is_zh", execute)
}

fn execute() -> i32 {
    let mut quiet = false;
    let mut input_arg = None;
    let mut args = vito_bin::logging::args();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-q" | "--quiet" => quiet = true,
            "--" => {
                input_arg = args.next();
                break;
            }
            value if value.starts_with('-') => {
                eprintln!("Error: unknown option: {value}");
                return 2;
            }
            value => {
                input_arg = Some(value.to_owned());
                break;
            }
        }
    }

    let Ok(input) = vito_bin::is_zh::read_input(input_arg.as_deref()) else {
        eprintln!("Error: no input. Provide an argument or pipe data.");
        return 2;
    };

    vito_bin::logging::info("input.read", &format!("success bytes={}", input.len()));
    let label = vito_bin::is_zh::classify(&input);
    vito_bin::logging::info("classify", &format!("success label={label}"));

    if !quiet {
        print!("{label}");
    }

    if label == "zh" {
        0
    } else {
        1
    }
}
