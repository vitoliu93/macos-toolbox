use std::process::ExitCode;

fn main() -> ExitCode {
    let args = match parse_cli() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };

    let targets = match vito_bin::apps::read_targets(&args.targets) {
        Ok(targets) => targets,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };

    match vito_bin::apps::quit_apps(&targets) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}

struct CliArgs {
    targets: Vec<String>,
}

fn parse_cli() -> Result<CliArgs, String> {
    let mut targets = Vec::new();

    for arg in std::env::args().skip(1) {
        if arg.starts_with('-') {
            return Err(format!("Error: unknown option: {arg}"));
        }
        targets.push(arg);
    }

    Ok(CliArgs { targets })
}
