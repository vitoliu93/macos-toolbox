use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, BufReader, IsTerminal, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use vito_bin::logging;
use vito_bin::qwen_tts::{
    self, BEIJING_URL, DEFAULT_LANG, DEFAULT_MODEL, DEFAULT_SPEED, DEFAULT_VOICE, MAX_TEXT_CHARS,
    StreamEvent, SynthesisInput, WAV_HEADER_BYTES,
};

/// How many segments are in flight at once: the one playing plus one prefetching.
const PREFETCH: usize = 2;
const PLAYER: &str = "ffplay";

fn main() -> std::process::ExitCode {
    logging::run("qwen-tts", execute)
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

    let text = match resolve_text(&cli.text_args) {
        Ok(text) => text,
        Err(message) => return fail("cli.text", &message, 2),
    };

    let segments = match qwen_tts::split_text(&text) {
        Ok(segments) => segments,
        Err(message) => return fail("tts.text", &message, 1),
    };

    let bodies = match request_bodies(&cli, &segments) {
        Ok(bodies) => bodies,
        Err(message) => return fail("tts.request", &message, 1),
    };

    let api_key = match qwen_tts::require_api_key(std::env::var("DASHSCOPE_API_KEY").ok()) {
        Ok(key) => key,
        Err(message) => return fail("tts.auth", &message, 1),
    };

    let stream = logging::operation("tts.stream", format!("segments={}", bodies.len()));
    match play_stream(&api_key, &bodies, cli.output.as_deref()) {
        Ok(()) => {
            stream.success("completed");
            if let Some(path) = cli.output.as_deref() {
                println!("Saved: {path}");
            }
            0
        }
        Err(message) => {
            stream.failure(&message);
            eprintln!("{message}");
            1
        }
    }
}

fn fail(stage: &str, message: &str, code: i32) -> i32 {
    logging::error(stage, message);
    eprintln!("{message}");
    code
}

fn request_bodies(cli: &CliArgs, segments: &[String]) -> Result<Vec<String>, String> {
    segments
        .iter()
        .map(|segment| {
            let request = qwen_tts::build_request(&SynthesisInput {
                text: segment,
                voice: &cli.voice,
                model: &cli.model,
                speed: cli.speed,
                lang: &cli.lang,
            })?;
            serde_json::to_string(&request)
                .map_err(|err| format!("Error: failed to encode request: {err}"))
        })
        .collect()
}

/// Stream every segment straight into the player: audio starts as soon as the first
/// chunk lands, and the next segment is already being synthesized while this one plays.
fn play_stream(api_key: &str, bodies: &[String], output: Option<&str>) -> Result<(), String> {
    let mut sink = Sink::new(output)?;
    let mut pending: VecDeque<Child> = VecDeque::new();
    let mut spawned = 0;

    let result = (|| -> Result<(), String> {
        for _ in 0..bodies.len() {
            while pending.len() < PREFETCH && spawned < bodies.len() {
                pending.push_back(spawn_request(api_key, &bodies[spawned])?);
                spawned += 1;
            }
            let mut child = pending.pop_front().expect("a request is always queued");
            let outcome = read_segment(&mut child, &mut sink);
            let status = wait_for_curl(&mut child);
            outcome?;
            status?;
        }
        Ok(())
    })();

    for mut child in pending {
        let _ = child.kill();
        let _ = child.wait();
    }
    let finished = sink.finish(result.is_ok());
    result?;
    finished
}

fn read_segment(child: &mut Child, sink: &mut Sink) -> Result<(), String> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Error: failed to read the audio stream".to_owned())?;
    for line in BufReader::new(stdout).lines() {
        let line = line.map_err(|err| format!("Error: failed to read the audio stream: {err}"))?;
        match qwen_tts::parse_stream_line(&line)? {
            StreamEvent::Audio(bytes) => sink.write(&bytes)?,
            StreamEvent::Finished => break,
            StreamEvent::Skip => {}
        }
    }
    Ok(())
}

fn wait_for_curl(child: &mut Child) -> Result<(), String> {
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    match child.wait() {
        Ok(status) if status.success() => Ok(()),
        Ok(_) => {
            let detail = stderr.trim();
            let detail = if detail.is_empty() {
                "request failed"
            } else {
                detail
            };
            Err(format!("Error: failed to generate speech: {detail}"))
        }
        Err(err) => Err(format!("Error: failed to call curl: {err}")),
    }
}

fn spawn_request(api_key: &str, body: &str) -> Result<Child, String> {
    Command::new("curl")
        .arg("-sS")
        .arg("-N")
        .arg("--max-time")
        .arg("120")
        .arg("-X")
        .arg("POST")
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("-H")
        .arg("X-DashScope-SSE: enable")
        .arg("-H")
        .arg(format!("Authorization: Bearer {api_key}"))
        .arg("-d")
        .arg(body)
        .arg(BEIJING_URL)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Error: failed to call curl: {err}"))
}

/// Sends audio to the player, and to a file when -o was given. The file is written
/// to a temporary path first so a failed run never truncates an existing output file.
struct Sink {
    player: Option<Child>,
    file: Option<FileSink>,
    started: bool,
}

struct FileSink {
    handle: File,
    temp_path: PathBuf,
    dest_path: String,
    written: u64,
}

impl Sink {
    fn new(output: Option<&str>) -> Result<Self, String> {
        let file = match output {
            Some(dest_path) => {
                let temp_path = temp_output_path(dest_path);
                let handle = File::create(&temp_path)
                    .map_err(|err| format!("Error: failed to save audio: {err}"))?;
                Some(FileSink {
                    handle,
                    temp_path,
                    dest_path: dest_path.to_owned(),
                    written: 0,
                })
            }
            None => None,
        };
        Ok(Self {
            player: None,
            file,
            started: false,
        })
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let bytes = if self.started {
            qwen_tts::strip_wav_header(bytes)
        } else {
            self.started = true;
            self.player = Some(spawn_player()?);
            bytes
        };
        if bytes.is_empty() {
            return Ok(());
        }
        if let Some(player) = self.player.as_mut()
            && let Some(stdin) = player.stdin.as_mut()
        {
            stdin
                .write_all(bytes)
                .map_err(|err| format!("Error: failed to play audio: {err}"))?;
        }
        if let Some(file) = self.file.as_mut() {
            file.handle.write_all(bytes).map_err(|err| {
                format!("Error: failed to save audio to {}: {err}", file.dest_path)
            })?;
            file.written += bytes.len() as u64;
        }
        Ok(())
    }

    /// On success: drain playback, patch the WAV sizes the API left as placeholders,
    /// then move the file into place. On failure: stop playback and drop the partial file.
    fn finish(mut self, succeeded: bool) -> Result<(), String> {
        let playback = match self.player.take() {
            Some(mut player) => {
                if succeeded {
                    drop(player.stdin.take());
                    match player.wait() {
                        Ok(status) if status.success() => Ok(()),
                        Ok(_) => Err("Error: failed to play audio".to_owned()),
                        Err(err) => Err(format!("Error: failed to call {PLAYER}: {err}")),
                    }
                } else {
                    let _ = player.kill();
                    let _ = player.wait();
                    Ok(())
                }
            }
            None => Ok(()),
        };

        if let Some(mut file) = self.file.take() {
            // No audio means no file: never leave a truncated or empty one behind.
            if succeeded && playback.is_ok() && file.written >= WAV_HEADER_BYTES as u64 {
                patch_wav_sizes(&mut file.handle, file.written)
                    .and_then(|()| std::fs::rename(&file.temp_path, &file.dest_path))
                    .map_err(|err| {
                        let _ = std::fs::remove_file(&file.temp_path);
                        format!("Error: failed to save audio to {}: {err}", file.dest_path)
                    })?;
            } else {
                let _ = std::fs::remove_file(&file.temp_path);
            }
        }
        playback
    }
}

fn temp_output_path(dest_path: &str) -> PathBuf {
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
    dir.join(format!(".{name}.part-{}-{unique}", std::process::id()))
}

fn patch_wav_sizes(file: &mut File, written: u64) -> io::Result<()> {
    let total = u32::try_from(written).unwrap_or(u32::MAX);
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&(total - 8).to_le_bytes())?;
    file.seek(SeekFrom::Start(40))?;
    file.write_all(&(total - WAV_HEADER_BYTES as u32).to_le_bytes())?;
    file.flush()
}

fn spawn_player() -> Result<Child, String> {
    Command::new(PLAYER)
        .arg("-nodisp")
        .arg("-autoexit")
        .arg("-loglevel")
        .arg("quiet")
        .arg("-i")
        .arg("-")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Error: failed to call {PLAYER}: {err}"))
}

enum ParseResult {
    Help,
    Args(CliArgs),
}

struct CliArgs {
    output: Option<String>,
    voice: String,
    model: String,
    speed: f64,
    lang: String,
    text_args: Vec<String>,
}

fn parse_cli() -> Result<ParseResult, String> {
    parse_cli_args(vito_bin::logging::args())
}

fn parse_cli_args(args: impl IntoIterator<Item = String>) -> Result<ParseResult, String> {
    let mut output = None;
    let mut voice = DEFAULT_VOICE.to_owned();
    let mut model = DEFAULT_MODEL.to_owned();
    let mut speed = DEFAULT_SPEED;
    let mut lang = DEFAULT_LANG.to_owned();
    let mut text_args = Vec::new();
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(ParseResult::Help),
            "-o" | "--output" => {
                output = Some(require_flag_value("-o/--output", &mut args)?);
            }
            "--voice" => voice = require_flag_value("--voice", &mut args)?,
            "--model" => model = require_flag_value("--model", &mut args)?,
            "--speed" => {
                speed = qwen_tts::parse_speed(&require_flag_value("--speed", &mut args)?)?;
            }
            "--lang" => lang = require_flag_value("--lang", &mut args)?,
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
        model,
        speed,
        lang,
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
qwen-tts - Convert text input to speech with Qwen TTS

Usage:
  qwen-tts [-o FILE] [--voice NAME] [--model NAME] [--speed RATE] [--lang TYPE] [TEXT ...]
  echo TEXT | qwen-tts [-o FILE]

Defaults:
  region  Beijing ({BEIJING_URL})
  model   {DEFAULT_MODEL}
  voice   {DEFAULT_VOICE}
  lang    {DEFAULT_LANG}
  speed   {DEFAULT_SPEED:.1}
  action  play the audio while it is still being generated

Long text is cut into segments of at most {MAX_TEXT_CHARS} characters at sentence ends.
The next segment is requested while the current one plays.

Output:
  -o/--output FILE also writes the spoken audio to a WAV file.

Text input:
  Pass one or more remaining arguments as the text, or pipe text on stdin when no
  text argument is given.

Requires DASHSCOPE_API_KEY and {PLAYER} (from ffmpeg).
"
    )
}

#[cfg(test)]
mod tests {
    use super::{ParseResult, Sink, WAV_HEADER_BYTES, help_text, parse_cli_args};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};
    use vito_bin::qwen_tts::{DEFAULT_MODEL, DEFAULT_VOICE, require_api_key};

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn help_covers_defaults_streaming_text_stdin_and_output() {
        let help = help_text();
        for needle in [
            "Beijing",
            "qwen3-tts-flash",
            "Jennifer",
            "1.0",
            "stdin",
            "-o/--output",
            "while it is still being generated",
            "600",
            "ffplay",
        ] {
            assert!(help.contains(needle), "missing {needle} in help:\n{help}");
        }
    }

    #[test]
    fn parses_options_and_joins_remaining_text_args() {
        let ParseResult::Args(cli) = parse_cli_args(args(&[
            "-o",
            "out.wav",
            "--voice",
            "Cherry",
            "--model",
            "qwen3-tts-flash",
            "--speed",
            "1.0",
            "--lang",
            "English",
            "Hello",
            "from",
            "qwen",
        ]))
        .unwrap() else {
            panic!("expected args");
        };
        assert_eq!(cli.output.as_deref(), Some("out.wav"));
        assert_eq!(cli.voice, "Cherry");
        assert_eq!(cli.model, DEFAULT_MODEL);
        assert_eq!(cli.speed, 1.0);
        assert_eq!(cli.lang, "English");
        assert_eq!(cli.text_args, ["Hello", "from", "qwen"]);
    }

    #[test]
    fn help_flag_and_unknown_option() {
        assert!(matches!(
            parse_cli_args(args(&["--help"])).unwrap(),
            ParseResult::Help
        ));
        assert!(parse_cli_args(args(&["--nope"])).is_err());
        assert!(parse_cli_args(args(&["--output"])).is_err());
    }

    #[test]
    fn defaults_match_work_item() {
        let ParseResult::Args(cli) = parse_cli_args(args(&["hello"])).unwrap() else {
            panic!("expected args");
        };
        assert_eq!(cli.voice, DEFAULT_VOICE);
        assert_eq!(cli.model, DEFAULT_MODEL);
        assert_eq!(cli.speed, 1.0);
        assert_eq!(cli.lang, "Auto");
        assert!(cli.output.is_none());
    }

    #[test]
    fn missing_key_fails_without_secret() {
        let err = require_api_key(None).unwrap_err();
        assert_eq!(err, "Error: DASHSCOPE_API_KEY is not set");
        assert!(!err.contains("sk-"));
        assert!(!err.contains("Bearer"));
    }

    fn test_workspace() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "qwen-tts-sink-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn leftover_parts(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".part-"))
            .collect()
    }

    /// One chunk shaped like the API's first chunk: a 44-byte WAV header plus PCM.
    fn wav_chunk(pcm_bytes: usize) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&0x7fff_ff9bu32.to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24_000u32.to_le_bytes());
        out.extend_from_slice(&48_000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&0x7fff_ff9bu32.to_le_bytes());
        out.extend(std::iter::repeat_n(0u8, pcm_bytes));
        out
    }

    fn riff_headers(bytes: &[u8]) -> usize {
        bytes.windows(4).filter(|window| *window == b"RIFF").count()
    }

    #[test]
    fn failed_run_keeps_the_existing_output_file() {
        let dir = test_workspace();
        let dest = dir.join("keep.wav");
        fs::write(&dest, b"KEEP").unwrap();

        let mut sink = Sink::new(dest.to_str()).unwrap();
        sink.write(&wav_chunk(200)).unwrap();
        sink.finish(false).unwrap();

        assert_eq!(fs::read(&dest).unwrap(), b"KEEP");
        assert!(leftover_parts(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn later_segments_lose_their_wav_header_and_sizes_get_patched() {
        let dir = test_workspace();
        let dest = dir.join("out.wav");

        let mut sink = Sink::new(dest.to_str()).unwrap();
        sink.write(&wav_chunk(200)).unwrap();
        sink.write(&wav_chunk(100)).unwrap();
        sink.finish(true).unwrap();

        let bytes = fs::read(&dest).unwrap();
        assert_eq!(bytes.len(), WAV_HEADER_BYTES + 300);
        assert_eq!(riff_headers(&bytes), 1);
        assert_eq!(
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            (bytes.len() - 8) as u32
        );
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 300);
        assert!(leftover_parts(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_run_writes_no_output_file() {
        let dir = test_workspace();
        let dest = dir.join("never.wav");

        let sink = Sink::new(dest.to_str()).unwrap();
        sink.finish(true).unwrap();

        assert!(!dest.exists());
        assert!(leftover_parts(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
