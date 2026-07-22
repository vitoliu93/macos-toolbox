fn main() -> std::process::ExitCode {
    vito_bin::logging::run("list_apps", execute)
}

fn execute() -> i32 {
    let cli = match parse_cli() {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };

    if cli.has_positional {
        eprintln!("Error: list_apps does not accept positional arguments");
        return 2;
    }

    match vito_bin::apps::list_apps() {
        Ok(apps) => {
            vito_bin::logging::info("apps.list", &format!("success count={}", apps.len()));
            for app in apps {
                println!("{}", app.name);
            }
            0
        }
        Err(message) => {
            vito_bin::logging::error("apps.list", &message);
            eprintln!("{message}");
            1
        }
    }
}

struct CliArgs {
    has_positional: bool,
}

fn parse_cli() -> Result<CliArgs, String> {
    let mut has_positional = false;

    for arg in vito_bin::logging::args() {
        if arg.starts_with('-') {
            return Err(format!("Error: unknown option: {arg}"));
        }
        has_positional = true;
    }

    Ok(CliArgs { has_positional })
}
