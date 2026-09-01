use serde_json::{Map, Value, json};

pub const BEIJING_URL: &str =
    "https://dashscope.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation";
pub const DEFAULT_MODEL: &str = "qwen3-tts-flash";
pub const INSTRUCT_MODEL: &str = "qwen3-tts-instruct-flash";
pub const DEFAULT_VOICE: &str = "Jennifer";
pub const DEFAULT_LANG: &str = "Auto";
pub const DEFAULT_SPEED: f64 = 1.0;
pub const MAX_TEXT_CHARS: usize = 600;
pub const WAV_HEADER_BYTES: usize = 44;
const MISSING_KEY: &str = "Error: DASHSCOPE_API_KEY is not set";

const NON_REALTIME_SUPPORTED_VOICES: &[&str] = &[
    "Cherry",
    "Serena",
    "Ethan",
    "Chelsie",
    "Momo",
    "Vivian",
    "Moon",
    "Maia",
    "Kai",
    "Nofish",
    "Bella",
    "Jennifer",
    "Ryan",
    "Katerina",
    "Aiden",
    "Eldric Sage",
    "Mia",
    "Mochi",
    "Bellona",
    "Vincent",
    "Bunny",
    "Neil",
    "Elias",
    "Arthur",
    "Nini",
    "Seren",
    "Pip",
    "Stella",
    "Bodega",
    "Sonrisa",
    "Alek",
    "Dolce",
    "Sohee",
    "Ono Anna",
    "Lenn",
    "Emilien",
    "Andre",
    "Radio Gol",
    "Jada",
    "Dylan",
    "Li",
    "Marcus",
    "Roy",
    "Peter",
    "Sunny",
    "Eric",
    "Rocky",
    "Kiki",
];

const QWEN_TTS_SUPPORTED_VOICES: &[&str] = &["Cherry", "Serena", "Ethan", "Chelsie"];

const INSTRUCT_SUPPORTED_VOICES: &[&str] = &[
    "Cherry",
    "Serena",
    "Ethan",
    "Chelsie",
    "Momo",
    "Vivian",
    "Moon",
    "Maia",
    "Kai",
    "Nofish",
    "Bella",
    "Eldric Sage",
    "Mia",
    "Mochi",
    "Bellona",
    "Vincent",
    "Bunny",
    "Neil",
    "Elias",
    "Arthur",
    "Nini",
    "Seren",
    "Pip",
    "Stella",
];

pub struct SynthesisInput<'a> {
    pub text: &'a str,
    pub voice: &'a str,
    pub model: &'a str,
    pub speed: f64,
    pub lang: &'a str,
}

struct ResolvedModel {
    model: String,
    speed_instruction: Option<String>,
}

pub fn require_api_key(value: Option<String>) -> Result<String, String> {
    match value {
        Some(key) if !key.trim().is_empty() => Ok(key),
        _ => Err(MISSING_KEY.to_owned()),
    }
}

pub fn parse_speed(value: &str) -> Result<f64, String> {
    let raw = value.trim();
    let valid = raw
        .split_once('.')
        .map(|(whole, frac)| {
            !whole.is_empty()
                && whole.chars().all(|c| c.is_ascii_digit())
                && !frac.is_empty()
                && frac.chars().all(|c| c.is_ascii_digit())
        })
        .unwrap_or_else(|| !raw.is_empty() && raw.chars().all(|c| c.is_ascii_digit()));
    let rate = raw.parse::<f64>().ok().filter(|_| valid);
    match rate {
        Some(rate) if (0.5..=2.0).contains(&rate) => Ok(rate),
        _ => Err("Error: speed must be a number between 0.5 and 2.0".to_owned()),
    }
}

pub fn validate_text(text: &str) -> Result<(), String> {
    let chars = text.chars().count();
    if chars > MAX_TEXT_CHARS {
        return Err(format!(
            "Error: text is too long ({chars} characters); max is {MAX_TEXT_CHARS}"
        ));
    }
    if text.trim().is_empty() {
        return Err("Error: text is empty".to_owned());
    }
    Ok(())
}

pub fn build_request(input: &SynthesisInput<'_>) -> Result<Value, String> {
    validate_text(input.text)?;
    let resolved = resolve_model(input.model, input.voice, input.speed)?;
    let mut input_map = Map::new();
    input_map.insert("text".to_owned(), json!(input.text));
    input_map.insert("voice".to_owned(), json!(input.voice));
    input_map.insert("language_type".to_owned(), json!(input.lang));
    if let Some(instructions) = resolved.speed_instruction {
        input_map.insert("instructions".to_owned(), json!(instructions));
        input_map.insert("optimize_instructions".to_owned(), json!(true));
    }
    Ok(json!({
        "model": resolved.model,
        "input": Value::Object(input_map),
    }))
}

/// One line of the SSE stream. Errors and audio chunks arrive on `data:` lines;
/// auth failures come back as a bare JSON body with no SSE framing at all.
#[derive(Debug)]
pub enum StreamEvent {
    Audio(Vec<u8>),
    Finished,
    Skip,
}

pub fn parse_stream_line(line: &str) -> Result<StreamEvent, String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with("id:") || line.starts_with("event:") {
        return Ok(StreamEvent::Skip);
    }
    let payload = line.strip_prefix("data:").unwrap_or(line).trim();
    if !payload.starts_with('{') {
        return Ok(StreamEvent::Skip);
    }

    let value: Value = serde_json::from_str(payload)
        .map_err(|err| format!("Error: invalid API response: {err}"))?;
    if is_authentication_api_error(&value) {
        return Err(auth_error());
    }
    if is_api_error(&value) {
        return Err(format!("Error: {}", friendly_api_error(&value)));
    }
    if let Some(data) = pointer_nonempty(&value, "/output/audio/data") {
        return Ok(StreamEvent::Audio(decode_base64(&data)?));
    }
    if pointer_nonempty(&value, "/output/finish_reason").as_deref() == Some("stop") {
        return Ok(StreamEvent::Finished);
    }
    Ok(StreamEvent::Skip)
}

// ponytail: 25 lines beats pulling in the base64 crate for one call site.
pub fn decode_base64(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => return Err("Error: invalid audio data".to_owned()),
        };
        acc = (acc << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// Every request opens with its own 44-byte WAV header. Only the first segment's
/// header may reach the player; later ones would be noise in the middle of the stream.
pub fn strip_wav_header(bytes: &[u8]) -> &[u8] {
    if bytes.starts_with(b"RIFF") && bytes.len() >= WAV_HEADER_BYTES {
        &bytes[WAV_HEADER_BYTES..]
    } else {
        bytes
    }
}

/// Cut long text into segments the API will accept, preferring sentence ends.
pub fn split_text(text: &str) -> Result<Vec<String>, String> {
    if text.trim().is_empty() {
        return Err("Error: text is empty".to_owned());
    }

    let mut segments = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;

    for sentence in sentences(text) {
        let mut rest = sentence.as_str();
        while !rest.is_empty() {
            let room = MAX_TEXT_CHARS - current_chars;
            let taken: String = rest.chars().take(room).collect();
            current.push_str(&taken);
            current_chars += taken.chars().count();
            rest = &rest[taken.len()..];
            if current_chars == MAX_TEXT_CHARS || !rest.is_empty() {
                push_segment(&mut segments, &mut current);
                current_chars = 0;
            }
        }
    }
    push_segment(&mut segments, &mut current);

    if segments.is_empty() {
        return Err("Error: text is empty".to_owned());
    }
    Ok(segments)
}

fn push_segment(segments: &mut Vec<String>, current: &mut String) {
    let segment = std::mem::take(current);
    if !segment.trim().is_empty() {
        segments.push(segment);
    }
}

/// Split on sentence ends, keeping the punctuation. A stray break inside "3.5" only
/// moves a segment boundary, it never changes the text that gets spoken.
fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        current.push(ch);
        if matches!(ch, '。' | '！' | '？' | '；' | '\n' | '.' | '!' | '?' | ';') {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn resolve_model(model: &str, voice: &str, speed: f64) -> Result<ResolvedModel, String> {
    if !NON_REALTIME_SUPPORTED_VOICES.contains(&voice) {
        return Err("Error: voice is not supported".to_owned());
    }

    let speed_instruction = speed_instruction(speed);
    if speed_instruction.is_some() && !INSTRUCT_SUPPORTED_VOICES.contains(&voice) {
        return Err("Error: this voice does not support speed other than 1.0".to_owned());
    }

    let mut resolved = if model.is_empty() {
        DEFAULT_MODEL.to_owned()
    } else {
        model.to_owned()
    };

    if resolved == "qwen-tts" && !QWEN_TTS_SUPPORTED_VOICES.contains(&voice) {
        resolved = DEFAULT_MODEL.to_owned();
    }
    if resolved == INSTRUCT_MODEL && !INSTRUCT_SUPPORTED_VOICES.contains(&voice) {
        resolved = DEFAULT_MODEL.to_owned();
    }
    if speed_instruction.is_some() && resolved != INSTRUCT_MODEL {
        resolved = INSTRUCT_MODEL.to_owned();
    }

    Ok(ResolvedModel {
        model: resolved,
        speed_instruction,
    })
}

fn speed_instruction(rate: f64) -> Option<String> {
    if rate == DEFAULT_SPEED {
        return None;
    }
    let text = if rate <= 0.6 {
        "请用很慢的语速朗读，保持自然停顿。"
    } else if rate < 1.0 {
        "请用较慢的语速朗读，保持自然停顿。"
    } else if rate <= 1.3 {
        "请用略快的语速朗读，保持吐字清晰。"
    } else if rate < 1.8 {
        "请用较快的语速朗读，保持吐字清晰。"
    } else {
        "请用很快的语速朗读，但保持吐字清晰、不要吞字。"
    };
    Some(text.to_owned())
}

fn pointer_nonempty(data: &Value, pointer: &str) -> Option<String> {
    data.pointer(pointer)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn json_failed(data: &Value, key: &str) -> bool {
    match data.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::String(value)) => !value.is_empty() && value != "200",
        Some(Value::Number(value)) => value.as_i64() != Some(200) && value.as_u64() != Some(200),
        Some(_) => true,
    }
}

fn is_api_error(data: &Value) -> bool {
    json_failed(data, "code") || json_failed(data, "status_code")
}

fn status_code_is(data: &Value, expected: u64) -> bool {
    match data.get("status_code") {
        Some(Value::String(value)) => value.parse::<u64>().ok() == Some(expected),
        Some(Value::Number(value)) => {
            value.as_u64() == Some(expected) || value.as_i64() == Some(expected as i64)
        }
        _ => false,
    }
}

fn is_authentication_api_error(data: &Value) -> bool {
    data.get("code").and_then(Value::as_str) == Some("InvalidApiKey")
        || status_code_is(data, 401)
        || status_code_is(data, 403)
}

fn friendly_api_error(data: &Value) -> String {
    let message = data
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if message.contains("input.voice") {
        return "current model does not support this voice".to_owned();
    }
    if message.contains("language") || message.contains("language_type") {
        return "current voice does not support this language".to_owned();
    }
    match data.get("code").and_then(Value::as_str) {
        Some("InvalidApiKey") => "API key is invalid or expired".to_owned(),
        Some("Arrearage") => "account balance is insufficient".to_owned(),
        Some("Throttling") => "rate limited, try again later".to_owned(),
        Some("AccessDenied") => "access denied".to_owned(),
        Some("BadRequest") => "bad request".to_owned(),
        Some("InternalError") => "service error".to_owned(),
        Some(code) if !code.is_empty() && !message.is_empty() => format!("{code}: {message}"),
        Some(code) if !code.is_empty() => code.to_owned(),
        _ if !message.is_empty() => message.to_owned(),
        _ => "API request failed".to_owned(),
    }
}

fn auth_error() -> String {
    "Error: API key is invalid or expired".to_owned()
}

#[cfg(test)]
mod tests {
    use super::{
        BEIJING_URL, DEFAULT_LANG, DEFAULT_MODEL, DEFAULT_SPEED, DEFAULT_VOICE, INSTRUCT_MODEL,
        MAX_TEXT_CHARS, StreamEvent, SynthesisInput, WAV_HEADER_BYTES, build_request,
        decode_base64, parse_speed, parse_stream_line, require_api_key, split_text,
        strip_wav_header, validate_text,
    };

    fn default_input<'a>(text: &'a str) -> SynthesisInput<'a> {
        SynthesisInput {
            text,
            voice: DEFAULT_VOICE,
            model: DEFAULT_MODEL,
            speed: DEFAULT_SPEED,
            lang: DEFAULT_LANG,
        }
    }

    fn audio(line: &str) -> Vec<u8> {
        match parse_stream_line(line).unwrap() {
            StreamEvent::Audio(bytes) => bytes,
            _ => panic!("expected audio in {line}"),
        }
    }

    #[test]
    fn default_request_uses_beijing_flash_jennifer_without_instructions() {
        let request = build_request(&default_input("Hello from qwen tts.")).unwrap();
        assert_eq!(
            BEIJING_URL,
            "https://dashscope.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation"
        );
        assert_eq!(request["model"], DEFAULT_MODEL);
        assert_eq!(request["input"]["text"], "Hello from qwen tts.");
        assert_eq!(request["input"]["voice"], "Jennifer");
        assert_eq!(request["input"]["language_type"], "Auto");
        assert!(request["input"].get("instructions").is_none());
        assert!(request["input"].get("optimize_instructions").is_none());
    }

    #[test]
    fn missing_api_key_errors_without_secret() {
        let err = require_api_key(None).unwrap_err();
        assert_eq!(err, "Error: DASHSCOPE_API_KEY is not set");
        assert!(!err.contains("sk-"));
        assert!(
            !require_api_key(Some(String::new()))
                .unwrap_err()
                .contains("sk-")
        );
    }

    #[test]
    fn stream_skips_framing_lines_and_reports_finish() {
        for line in ["", "id:1", "event:result", ":HTTP_STATUS/200"] {
            assert!(matches!(
                parse_stream_line(line).unwrap(),
                StreamEvent::Skip
            ));
        }
        assert!(matches!(
            parse_stream_line(r#"data:{"output":{"audio":{"data":"","url":"https://x/a.wav"},"finish_reason":"stop"}}"#)
                .unwrap(),
            StreamEvent::Finished
        ));
        assert!(matches!(
            parse_stream_line(r#"data:{"output":{"finish_reason":"null"}}"#).unwrap(),
            StreamEvent::Skip
        ));
    }

    #[test]
    fn stream_decodes_audio_chunks() {
        assert_eq!(
            audio(r#"data:{"output":{"audio":{"data":"aGVsbG8="}}}"#),
            b"hello"
        );
        assert_eq!(decode_base64("UklGRg==").unwrap(), b"RIFF");
        assert_eq!(decode_base64("").unwrap(), b"");
        assert!(decode_base64("aGVsbG8*").is_err());
    }

    #[test]
    fn stream_surfaces_auth_and_parameter_errors() {
        // Auth failures skip SSE framing and come back as a bare JSON body.
        let err =
            parse_stream_line(r#"{"code":"InvalidApiKey","message":"Invalid API-key provided."}"#)
                .unwrap_err();
        assert!(err.contains("invalid or expired"), "{err}");
        assert!(!err.contains("sk-"));

        let err = parse_stream_line(
            r#"data:{"code":"InvalidParameter","message":"Invalid input.voice specified"}"#,
        )
        .unwrap_err();
        assert!(err.contains("voice"), "{err}");

        let err = parse_stream_line(r#"data:{"code":"Throttling","message":"too many requests"}"#)
            .unwrap_err();
        assert!(err.contains("rate limited"), "{err}");
    }

    #[test]
    fn only_the_first_chunk_keeps_its_wav_header() {
        let mut first = b"RIFF".to_vec();
        first.extend(std::iter::repeat_n(0u8, WAV_HEADER_BYTES - 4));
        first.extend_from_slice(b"PCM");
        assert_eq!(strip_wav_header(&first), b"PCM");
        assert_eq!(strip_wav_header(b"RAWPCM"), b"RAWPCM");
        assert_eq!(strip_wav_header(b"RIFF"), b"RIFF");
    }

    #[test]
    fn long_text_splits_into_sendable_segments_without_losing_characters() {
        let long = "这是一句话。".repeat(300);
        let segments = split_text(&long).unwrap();
        assert!(segments.len() > 1);
        for segment in &segments {
            assert!(segment.chars().count() <= MAX_TEXT_CHARS);
            assert!(build_request(&default_input(segment)).is_ok());
        }
        assert_eq!(segments.concat(), long);

        // A single sentence longer than the limit still gets through, hard-cut.
        let wall = "a".repeat(MAX_TEXT_CHARS * 2 + 5);
        let segments = split_text(&wall).unwrap();
        assert_eq!(segments.len(), 3);
        assert_eq!(segments.concat(), wall);

        assert_eq!(split_text("你好").unwrap(), ["你好"]);
        assert!(split_text("   ").is_err());
        assert!(validate_text("").is_err());
    }

    #[test]
    fn jennifer_rejects_non_default_speed() {
        let err = build_request(&SynthesisInput {
            text: "hello",
            voice: "Jennifer",
            model: DEFAULT_MODEL,
            speed: 1.3,
            lang: DEFAULT_LANG,
        })
        .unwrap_err();
        assert!(err.contains("speed other than 1.0"), "{err}");
        assert!(!err.to_lowercase().contains("http"));
    }

    #[test]
    fn cherry_speed_switches_to_instruct_model_with_instructions() {
        let request = build_request(&SynthesisInput {
            text: "hello",
            voice: "Cherry",
            model: DEFAULT_MODEL,
            speed: 1.3,
            lang: DEFAULT_LANG,
        })
        .unwrap();
        assert_eq!(request["model"], INSTRUCT_MODEL);
        assert_eq!(
            request["input"]["instructions"],
            "请用略快的语速朗读，保持吐字清晰。"
        );
        assert_eq!(request["input"]["optimize_instructions"], true);
        assert_eq!(request["input"]["voice"], "Cherry");
    }

    #[test]
    fn parse_speed_accepts_supported_range() {
        assert_eq!(parse_speed("1.0").unwrap(), 1.0);
        assert_eq!(parse_speed("0.5").unwrap(), 0.5);
        assert_eq!(parse_speed("2.0").unwrap(), 2.0);
        assert!(parse_speed("0.4").is_err());
        assert!(parse_speed("abc").is_err());
    }
}
