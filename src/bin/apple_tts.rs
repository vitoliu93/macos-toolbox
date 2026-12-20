use std::io::{self, IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use vito_bin::apple_tts::{self, DEFAULT_LANG, DEFAULT_SPEED, VoiceInfo};
use vito_bin::logging;

fn main() -> std::process::ExitCode {
    logging::run("apple_tts", execute)
}

fn execute() -> i32 {
    let cli = match parse_cli() {
        Ok(ParseResult::Help) => {
            print!("{}", help_text());
            return 0;
        }
        Ok(ParseResult::Args(cli)) => cli,
        Err(message) => return fail("cli.parse", &message, 2),
    };

    let voices = match apple_tts::list_voices() {
        Ok(voices) => voices,
        Err(message) => return fail("tts.voices", &message, 1),
    };

    if cli.list_voices {
        print_voices(&voices, &cli.lang);
        return 0;
    }

    let text = match resolve_text(&cli.text_args) {
        Ok(text) => text,
        Err(message) => return fail("cli.text", &message, 2),
    };

    let segments = match apple_tts::plan_segments(
        &text,
        &voices,
        cli.voice.as_deref(),
        &cli.lang,
    ) {
        Ok(segments) => segments,
        Err(message) => return fail("tts.plan", &message, 1),
    };

    let summary = format!(
        "segments={} speed={:.2} output={}",
        segments.len(),
        cli.speed,
        cli.output.is_some()
    );
    let op = logging::operation("tts.synthesize", summary);

    let result = match cli.output.as_deref() {
        Some(dest_path) => synthesize_to_wav(&segments, cli.speed, dest_path, !cli.no_play),
        None => {
            if cli.no_play {
                Ok(())
            } else {
                apple_tts::speak_segments(&segments, cli.speed)
            }
        }
    };

    match result {
        Ok(()) => {
            op.success("completed");
            if let Some(path) = cli.output.as_deref() {
                println!("Saved: {path}");
            }
            0
        }
        Err(message) => {
            op.failure(&message);
            eprintln!("{message}");
            1
        }
    }
}

fn synthesize_to_wav(
    segments: &[apple_tts::PlannedSegment],
    speed: f64,
    dest_path: &str,
    play: bool,
) -> Result<(), String> {
    let temp_path = temp_wav_path(dest_path);
    let temp_str = temp_path
        .to_str()
        .ok_or_else(|| "Error: invalid output path".to_owned())?;

    if let Err(err) = apple_tts::write_wav_segments(segments, speed, temp_str) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&temp_path, dest_path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!("Error: failed to save audio to {dest_path}: {err}"));
    }

    if play {
        apple_tts::play_wav(dest_path)?;
    }
    Ok(())
}

fn temp_wav_path(dest_path: &str) -> PathBuf {
    let dest = Path::new(dest_path);
    let dir = dest
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = dest
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "audio.wav".to_owned());
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    dir.join(format!(".{name}.part-{}-{unique}.wav", std::process::id()))
}

fn print_voices(voices: &[VoiceInfo], lang_filter: &str) {
    let filter_prefix = apple_tts::normalize_lang(lang_filter).map(|l| {
        let lower = l.to_ascii_lowercase();
        lower.split('-').next().unwrap_or(&lower).to_owned()
    });

    let mut filtered: Vec<&VoiceInfo> = voices
        .iter()
        .filter(|v| match filter_prefix.as_deref() {
            Some(prefix) => {
                let lower = v.language.to_ascii_lowercase();
                lower.split('-').next().unwrap_or(&lower) == prefix
            }
            None => true,
        })
        .collect();

    filtered.sort_by(|a, b| {
        a.language
            .cmp(&b.language)
            .then_with(|| b.is_system_default.cmp(&a.is_system_default))
            .then_with(|| b.is_siri().cmp(&a.is_siri()))
            .then_with(|| b.quality.cmp(&a.quality))
            .then_with(|| a.is_novelty.cmp(&b.is_novelty))
            .then_with(|| a.name.cmp(&b.name))
    });

    for voice in filtered {
        let mut tags = Vec::new();
        if voice.is_system_default {
            tags.push("System");
        }
        if voice.is_siri() {
            tags.push("Siri");
        }
        tags.push(voice.quality_label());
        if voice.is_personal {
            tags.push("Personal");
        }
        if voice.is_novelty {
            tags.push("Novelty");
        }
        println!(
            "{:<10} {:<24} {:<24} {}",
            voice.language,
            voice.name,
            format!("[{}]", tags.join(",")),
            voice.identifier
        );
    }
}

fn fail(stage: &str, message: &str, code: i32) -> i32 {
    logging::error(stage, message);
    eprintln!("{message}");
    code
}

enum ParseResult {
    Help,
    Args(CliArgs),
}

struct CliArgs {
    output: Option<String>,
    voice: Option<String>,
    speed: f64,
    lang: String,
    no_play: bool,
    list_voices: bool,
    text_args: Vec<String>,
}

fn parse_cli() -> Result<ParseResult, String> {
    parse_cli_args(vito_bin::logging::args())
}

fn parse_cli_args(args: impl IntoIterator<Item = String>) -> Result<ParseResult, String> {
    let mut output = None;
    let mut voice = None;
    let mut speed = DEFAULT_SPEED;
    let mut lang = DEFAULT_LANG.to_owned();
    let mut no_play = false;
    let mut list_voices = false;
    let mut text_args = Vec::new();
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(ParseResult::Help),
            "-o" | "--output" => {
                output = Some(require_flag_value("-o/--output", &mut args)?);
            }
            "--voice" => voice = Some(require_flag_value("--voice", &mut args)?),
            "--speed" => {
                speed = apple_tts::parse_speed(&require_flag_value("--speed", &mut args)?)?;
            }
            "--lang" => lang = require_flag_value("--lang", &mut args)?,
            "--no-play" => no_play = true,
            "--list-voices" => list_voices = true,
            value if value.starts_with('-') => {
                return Err(format!("Error: unknown option: {value}"));
            }
            _ => {
                text_args.push(arg);
                text_args.extend(args);
                break;
            }
        }
    }

    Ok(ParseResult::Args(CliArgs {
        output,
        voice,
        speed,
        lang,
        no_play,
        list_voices,
        text_args,
    }))
}

fn require_flag_value(
    flag: &str,
    args: &mut impl Iterator<Item = String>,
) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("Error: {flag} requires a value"))
}

fn resolve_text(text_args: &[String]) -> Result<String, String> {
    if !text_args.is_empty() {
        return Ok(text_args.join(" "));
    }
    read_stdin()
}

fn read_stdin() -> Result<String, String> {
    if io::stdin().is_terminal() {
        return Err("Error: no text. Provide text arguments or pipe input on stdin.".to_owned());
    }
    let mut buffer = String::new();
    io::stdin()
        .read_to_string(&mut buffer)
        .map_err(|err| format!("Error: failed to read stdin: {err}"))?;
    Ok(buffer)
}

fn help_text() -> String {
    format!(
        "\
apple_tts - Convert text input to speech with Apple AVSpeechSynthesizer

Usage:
  apple_tts [-o FILE] [--no-play] [--voice NAME] [--speed RATE] [--lang TYPE] [TEXT ...]
  echo TEXT | apple_tts [-o FILE]
  apple_tts --list-voices [--lang TYPE]

Defaults:
  engine  macOS AVFoundation AVSpeechSynthesizer
  lang    {DEFAULT_LANG} (single Siri zh voice if text has Chinese, Siri en voice for pure English)
  voice   macOS Spoken Content Siri system voice (same as `say`)
  speed   {DEFAULT_SPEED:.1} (range 0.5..=2.0)
  action  play directly via AVSpeechSynthesizer (offline, no API key required)

Output:
  -o/--output FILE synthesizes to a 48kHz 16-bit mono WAV file and plays it.
  --no-play        skip playback when using -o/--output.
  --list-voices    list installed Apple speech voices.

Text input:
  Pass one or more remaining arguments as the text, or pipe text on stdin when no
  text argument is given.
"
    )
}

#[cfg(test)]
mod tests {
    use super::{ParseResult, help_text, parse_cli_args, temp_wav_path};

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn help_mentions_key_flags_and_behavior() {
        let help = help_text();
        for needle in [
            "AVSpeechSynthesizer",
            "Siri",
            "-o/--output",
            "--no-play",
            "--list-voices",
            "--voice",
            "--speed",
            "--lang",
            "stdin",
        ] {
            assert!(help.contains(needle), "missing {needle} in help:\n{help}");
        }
    }

    #[test]
    fn parses_options_and_text_args() {
        let ParseResult::Args(cli) = parse_cli_args(args(&[
            "-o",
            "out.wav",
            "--no-play",
            "--voice",
            "Samantha",
            "--speed",
            "1.25",
            "--lang",
            "en-US",
            "Hello",
            "world",
        ]))
        .unwrap() else {
            panic!("expected args");
        };
        assert_eq!(cli.output.as_deref(), Some("out.wav"));
        assert!(cli.no_play);
        assert_eq!(cli.voice.as_deref(), Some("Samantha"));
        assert_eq!(cli.speed, 1.25);
        assert_eq!(cli.lang, "en-US");
        assert_eq!(cli.text_args, ["Hello", "world"]);
    }

    #[test]
    fn parses_help_list_voices_and_errors() {
        assert!(matches!(
            parse_cli_args(args(&["--help"])).unwrap(),
            ParseResult::Help
        ));
        let ParseResult::Args(cli) = parse_cli_args(args(&["--list-voices", "--lang", "zh"])).unwrap()
        else {
            panic!("expected args");
        };
        assert!(cli.list_voices);
        assert_eq!(cli.lang, "zh");
        assert!(parse_cli_args(args(&["--unknown"])).is_err());
        assert!(parse_cli_args(args(&["--speed", "3.0"])).is_err());
    }

    #[test]
    fn temp_wav_path_keeps_wav_extension() {
        let path = temp_wav_path("/tmp/speech.wav");
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("wav"));
    }
}
