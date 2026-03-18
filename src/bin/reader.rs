use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let cli = match parse_cli() {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };

    let (filename, content) = match fetch_content(&cli.url, cli.output_filename.as_deref()) {
        Ok(result) => result,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(1);
        }
    };

    let output_path = PathBuf::from(&filename);
    if let Err(err) = fs::write(&output_path, &content) {
        eprintln!("Error: failed to write file: {err}");
        return ExitCode::from(1);
    }

    println!("Saved: {}", output_path.display());
    ExitCode::SUCCESS
}

struct CliArgs {
    url: String,
    output_filename: Option<String>,
}

fn parse_cli() -> Result<CliArgs, String> {
    let mut positional = Vec::new();
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        if arg.starts_with('-') {
            return Err(format!("Error: unknown option: {arg}"));
        }
        positional.push(arg);
    }

    let url = positional
        .first()
        .ok_or_else(|| "Error: URL is required. Usage: reader <url> [output_filename]".to_owned())?;

    Ok(CliArgs {
        url: url.clone(),
        output_filename: positional.get(1).cloned(),
    })
}

fn fetch_content(url: &str, output_filename: Option<&str>) -> Result<(String, String), String> {
    match output_filename {
        Some(name) => fetch_markdown(url, name),
        None => fetch_json_and_derive_filename(url),
    }
}

fn fetch_markdown(url: &str, filename: &str) -> Result<(String, String), String> {
    let output = std::process::Command::new("curl")
        .arg("-sS")
        .arg(format!("https://r.jina.ai/{}", url))
        .output()
        .map_err(|err| format!("Error: failed to call curl: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if !stderr.is_empty() {
            return Err(stderr);
        }
        return Err("Error: request failed".to_owned());
    }

    let content = String::from_utf8_lossy(&output.stdout).to_string();
    let full_filename = format!("{}.md", filename);
    Ok((full_filename, content))
}

fn fetch_json_and_derive_filename(url: &str) -> Result<(String, String), String> {
    let output = std::process::Command::new("curl")
        .arg("-sS")
        .arg("-H")
        .arg("Accept: application/json")
        .arg(format!("https://r.jina.ai/{}", url))
        .output()
        .map_err(|err| format!("Error: failed to call curl: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if !stderr.is_empty() {
            return Err(stderr);
        }
        return Err("Error: request failed".to_owned());
    }

    let body = String::from_utf8_lossy(&output.stdout).to_string();
    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|err| format!("Error: failed to parse JSON: {err}"))?;

    let data = json.get("data").unwrap_or(&json);

    let title = data
        .get("title")
        .and_then(|t| t.as_str())
        .unwrap_or("untitled");

    let content = data
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or(&body);

    let filename = title_to_filename(title);
    Ok((filename, content.to_string()))
}

fn title_to_filename(title: &str) -> String {
    let sanitized: String = title
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c
            } else if c.is_whitespace() {
                '-'
            } else {
                '-'
            }
        })
        .collect();

    let filename: String = sanitized
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");

    format!("{}.md", filename)
}
