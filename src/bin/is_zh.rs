use std::process::ExitCode;

fn main() -> ExitCode {
    let mut quiet = false;
    let mut input_arg = None;
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-q" | "--quiet" => quiet = true,
            "--" => {
                input_arg = args.next();
                break;
            }
            value if value.starts_with('-') => {
                eprintln!("Error: unknown option: {value}");
                return ExitCode::from(2);
            }
            value => {
                input_arg = Some(value.to_owned());
                break;
            }
        }
    }

    let Ok(input) = vito_bin::is_zh::read_input(input_arg.as_deref()) else {
        eprintln!("Error: no input. Provide an argument or pipe data.");
        return ExitCode::from(2);
    };

    let label = vito_bin::is_zh::classify(&input);

    if !quiet {
        print!("{label}");
    }

    if label == "zh" {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
