use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_DETAIL_CHARS: usize = 500;
const API_KEY_ENV_VARS: &[&str] = &[
    "CEREBRAS_API_KEY",
    "DASHSCOPE_API_KEY",
    "DEEPSEEK_API_KEY",
    "GEMINI_API_KEY",
    "JINA_API_KEY",
    "MOONSHOT_API_KEY",
    "OPENROUTER_API_KEY",
    "X_API_KEY",
];
const STDOUT_ENV_VAR: &str = "VITO_LOG_STDOUT";
const LOG_FLAGS: &[&str] = &["--verbose", "--log"];

static LOGGER: OnceLock<Logger> = OnceLock::new();

struct Logger {
    run_id: String,
    started: Instant,
    file: Option<Mutex<File>>,
    write_warning_emitted: AtomicBool,
}

pub struct Operation {
    stage: &'static str,
    started: Instant,
    finished: bool,
}

impl Operation {
    pub fn success(mut self, detail: impl AsRef<str>) {
        let elapsed = self.started.elapsed().as_millis();
        info(
            self.stage,
            &format!("success elapsed_ms={elapsed} {}", detail.as_ref()),
        );
        self.finished = true;
    }

    pub fn failure(mut self, detail: impl AsRef<str>) {
        let elapsed = self.started.elapsed().as_millis();
        error(
            self.stage,
            &format!("failure elapsed_ms={elapsed} {}", detail.as_ref()),
        );
        self.finished = true;
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        if !self.finished {
            warn(
                self.stage,
                &format!(
                    "unfinished elapsed_ms={}",
                    self.started.elapsed().as_millis()
                ),
            );
        }
    }
}

/// CLI args (argv[1..]) with the logging flags stripped, so every command can
/// accept `--verbose`/`--log` without teaching its own parser about them.
pub fn args() -> impl Iterator<Item = String> {
    strip_log_flags(std::env::args().skip(1))
}

fn strip_log_flags(args: impl Iterator<Item = String>) -> impl Iterator<Item = String> {
    args.filter(|arg| !LOG_FLAGS.contains(&arg.as_str()))
}

pub fn run(command: &str, execute: impl FnOnce() -> i32) -> ExitCode {
    init(command);
    let exit_code = execute();
    let elapsed = LOGGER
        .get()
        .map(|logger| logger.started.elapsed().as_millis())
        .unwrap_or(0);
    if LOGGER.get().is_some() {
        eprintln!();
    }
    write_line(&format!("=== exit={exit_code} elapsed_ms={elapsed} ==="));
    ExitCode::from(exit_code.clamp(0, 255) as u8)
}

pub fn operation(stage: &'static str, detail: impl AsRef<str>) -> Operation {
    info(stage, &format!("start {}", detail.as_ref()));
    Operation {
        stage,
        started: Instant::now(),
        finished: false,
    }
}

pub fn info(stage: &str, detail: &str) {
    event("INFO", stage, detail);
}

pub fn warn(stage: &str, detail: &str) {
    event("WARN", stage, detail);
}

pub fn error(stage: &str, detail: &str) {
    event("ERROR", stage, detail);
}

fn init(command: &str) {
    if LOGGER.get().is_some() {
        return;
    }
    // logging is entirely opt-in: no --verbose/--log means no logs/ dir, no output
    let requested = std::env::args().any(|arg| LOG_FLAGS.contains(&arg.as_str()))
        || env_flag_enabled(STDOUT_ENV_VAR);
    if !requested {
        return;
    }

    let started = Instant::now();
    let run_id = format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO)
            .as_nanos()
    );
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let log_dir = cwd.join("logs");
    let file = std::fs::create_dir_all(&log_dir)
        .and_then(|()| {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_dir.join("commands.log"))
        })
        .map(Mutex::new);

    if let Err(err) = &file {
        eprintln!("warn: failed to initialize command log: {err}");
    }

    let logger = Logger {
        run_id,
        started,
        file: file.ok(),
        write_warning_emitted: AtomicBool::new(false),
    };
    let _ = LOGGER.set(logger);

    let timestamp = local_timestamp();
    write_line(&format!(
        "=== command={} started_at={} cwd={} ===",
        sanitize(command),
        sanitize(&timestamp),
        sanitize(&cwd.display().to_string())
    ));
}

fn event(level: &str, stage: &str, detail: &str) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    let elapsed = logger.started.elapsed().as_millis();
    write_line(&format!(
        "[+{elapsed}ms {level}] {} {}",
        sanitize(stage),
        sanitize(detail)
    ));
}

fn write_line(message: &str) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    let line = format!("[run={}] {message}\n", logger.run_id);

    eprint!("{line}");
    let _ = io::stderr().flush();

    if let Some(file) = &logger.file {
        if let Ok(mut file) = file.lock() {
            if let Err(err) = file.write_all(line.as_bytes()).and_then(|()| file.flush()) {
                if !logger.write_warning_emitted.swap(true, Ordering::Relaxed) {
                    eprintln!("warn: failed to write command log: {err}");
                }
            }
        }
    }
}

fn local_timestamp() -> String {
    Command::new("date")
        .arg("+%Y-%m-%d %H:%M:%S %z")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn env_flag_enabled(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| {
        let value = value.trim();
        !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
    })
}

fn sanitize(value: &str) -> String {
    let single_line = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut redacted = redact_bearer_tokens(&single_line);

    for name in API_KEY_ENV_VARS {
        if let Ok(secret) = std::env::var(name) {
            if !secret.is_empty() {
                redacted = redacted.replace(&secret, "[REDACTED]");
            }
        }
    }

    let mut chars = redacted.chars();
    let truncated: String = chars.by_ref().take(MAX_DETAIL_CHARS).collect();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else {
        truncated
    }
}

fn redact_bearer_tokens(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut remainder = value;

    while let Some(index) = remainder.find("Bearer ") {
        let token_start = index + "Bearer ".len();
        output.push_str(&remainder[..token_start]);
        output.push_str("[REDACTED]");
        let token_end = remainder[token_start..]
            .find(char::is_whitespace)
            .map(|offset| token_start + offset)
            .unwrap_or(remainder.len());
        remainder = &remainder[token_end..];
    }
    output.push_str(remainder);
    output
}

#[cfg(test)]
mod tests {
    use super::{MAX_DETAIL_CHARS, redact_bearer_tokens, sanitize, strip_log_flags};

    #[test]
    fn strips_log_flags_from_args() {
        let args = ["--log", "https://example.com", "--raw", "--verbose", "name"]
            .map(str::to_owned)
            .into_iter();
        assert_eq!(
            strip_log_flags(args).collect::<Vec<_>>(),
            ["https://example.com", "--raw", "name"]
        );
    }

    #[test]
    fn redacts_bearer_tokens() {
        assert_eq!(
            redact_bearer_tokens("Authorization: Bearer secret-token next"),
            "Authorization: Bearer [REDACTED] next"
        );
    }

    #[test]
    fn sanitizes_multiline_and_truncates_details() {
        assert_eq!(sanitize("one\n two\tthree"), "one two three");
        let long = "x".repeat(MAX_DETAIL_CHARS + 20);
        let sanitized = sanitize(&long);
        assert_eq!(sanitized.chars().count(), MAX_DETAIL_CHARS + 3);
        assert!(sanitized.ends_with("..."));
    }
}
