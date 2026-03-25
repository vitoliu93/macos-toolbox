use std::process::ExitCode;

fn main() -> ExitCode {
    let cli = match parse_cli() {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };

    if cli.has_positional {
        eprintln!("Error: list_apps does not accept positional arguments");
        return ExitCode::from(2);
    }

    match vito_bin::apps::list_apps() {
        Ok(apps) => {
            for app in apps {
                println!("{}", app.name);
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}

struct CliArgs {
    has_positional: bool,
}

fn parse_cli() -> Result<CliArgs, String> {
    let mut has_positional = false;

    for arg in std::env::args().skip(1) {
        if arg.starts_with('-') {
            return Err(format!("Error: unknown option: {arg}"));
        }
        has_positional = true;
    }

    Ok(CliArgs { has_positional })
}
