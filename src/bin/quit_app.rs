fn main() -> std::process::ExitCode {
    vito_bin::logging::run("quit_app", execute)
}

fn execute() -> i32 {
    let args = match parse_cli() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };

    let targets = match vito_bin::apps::read_targets(&args.targets) {
        Ok(targets) => targets,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };

    vito_bin::logging::info(
        "apps.quit",
        &format!("start target_count={}", targets.len()),
    );
    match vito_bin::apps::quit_apps(&targets) {
        Ok(()) => {
            vito_bin::logging::info("apps.quit", "success");
            0
        }
        Err(message) => {
            vito_bin::logging::error("apps.quit", "failed; see stderr");
            eprintln!("{message}");
            1
        }
    }
}

struct CliArgs {
    targets: Vec<String>,
}

fn parse_cli() -> Result<CliArgs, String> {
    let mut targets = Vec::new();

    for arg in vito_bin::logging::args() {
        if arg.starts_with('-') {
            return Err(format!("Error: unknown option: {arg}"));
        }
        targets.push(arg);
    }

    Ok(CliArgs { targets })
}
