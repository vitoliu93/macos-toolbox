use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const DEFAULT_SPEED: f64 = 1.0;
pub const DEFAULT_LANG: &str = "Auto";
pub const DEFAULT_ZH_VOICE_ID: &str = "com.apple.siri.natural.zh-CN-D";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceInfo {
    pub identifier: String,
    pub name: String,
    pub language: String,
    pub quality: i64,
    pub is_novelty: bool,
    pub is_personal: bool,
    pub is_system_default: bool,
}

impl VoiceInfo {
    pub fn quality_label(&self) -> &'static str {
        match self.quality {
            3 => "Premium",
            2 => "Enhanced",
            _ => "Default",
        }
    }

    pub fn is_siri(&self) -> bool {
        self.identifier.to_ascii_lowercase().contains("siri")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedSegment {
    pub text: String,
    pub language: String,
    pub voice_id: Option<String>,
    pub voice_name: Option<String>,
}

const SWIFT_HELPER: &str = r#"
import AVFoundation
import Foundation

struct SegmentReq: Decodable {
    let text: String
    let voice_id: String?
    let language: String?
}

struct HelperReq: Decodable {
    let action: String
    let rate: Float?
    let wav_path: String?
    let segments: [SegmentReq]?
}

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

func systemDefaultVoiceIds() -> [String] {
    var ids: [String] = []
    guard let a11y = UserDefaults(suiteName: "com.apple.Accessibility"),
          let raw = a11y.object(forKey: "SpokenContentDefaultVoiceSelectionsByLanguage") as? [Any]
    else {
        return ids
    }
    for entry in raw {
        if let dict = entry as? [String: Any],
           let voiceId = dict["voiceId"] as? String,
           !voiceId.isEmpty,
           !ids.contains(voiceId)
        {
            ids.append(voiceId)
        }
    }
    return ids
}

func voiceToDict(_ voice: AVSpeechSynthesisVoice, isSystemDefault: Bool) -> [String: Any] {
    var isNovelty = false
    var isPersonal = false
    if #available(macOS 14.0, *) {
        isNovelty = voice.voiceTraits.contains(.isNoveltyVoice)
        isPersonal = voice.voiceTraits.contains(.isPersonalVoice)
    }
    return [
        "identifier": voice.identifier,
        "name": voice.name,
        "language": voice.language,
        "quality": voice.quality.rawValue,
        "is_novelty": isNovelty,
        "is_personal": isPersonal,
        "is_system_default": isSystemDefault,
    ]
}

func handleListVoices() {
    let systemDefaults = systemDefaultVoiceIds()
    let systemSet = Set(systemDefaults)
    var seen = Set<String>()
    var items: [[String: Any]] = []

    for voiceId in systemDefaults {
        if let voice = AVSpeechSynthesisVoice(identifier: voiceId), !seen.contains(voice.identifier) {
            seen.insert(voice.identifier)
            items.append(voiceToDict(voice, isSystemDefault: true))
        }
    }

    for voice in AVSpeechSynthesisVoice.speechVoices() {
        if seen.contains(voice.identifier) { continue }
        seen.insert(voice.identifier)
        items.append(voiceToDict(voice, isSystemDefault: systemSet.contains(voice.identifier)))
    }

    do {
        let data = try JSONSerialization.data(withJSONObject: items, options: [])
        FileHandle.standardOutput.write(data)
    } catch {
        fail("failed to encode voices: \(error.localizedDescription)")
    }
}

func buildUtterance(_ seg: SegmentReq, rate: Float) -> AVSpeechUtterance {
    let utterance = AVSpeechUtterance(string: seg.text)
    utterance.rate = rate
    utterance.preUtteranceDelay = 0.0
    utterance.postUtteranceDelay = 0.0
    if let vid = seg.voice_id, !vid.isEmpty, let voice = AVSpeechSynthesisVoice(identifier: vid) {
        utterance.voice = voice
    } else if let lang = seg.language, !lang.isEmpty, let voice = AVSpeechSynthesisVoice(language: lang) {
        utterance.voice = voice
    }
    return utterance
}

final class SpeakDelegate: NSObject, AVSpeechSynthesizerDelegate {
    var remaining: Int = 0
    var done: Bool = false

    func finishOne() {
        remaining -= 1
        if remaining <= 0 {
            done = true
        }
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        finishOne()
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        finishOne()
    }
}

func handleSpeak(segments: [SegmentReq], rate: Float) {
    if segments.isEmpty { fail("no speech segments provided") }
    let synth = AVSpeechSynthesizer()
    let delegate = SpeakDelegate()
    delegate.remaining = segments.count
    synth.delegate = delegate

    for seg in segments {
        synth.speak(buildUtterance(seg, rate: rate))
    }

    while !delegate.done {
        RunLoop.current.run(mode: .default, before: Date(timeIntervalSinceNow: 0.02))
    }
    synth.delegate = nil
}

func writePcmBuffer(
    audioFile: AVAudioFile,
    targetFormat: AVAudioFormat,
    inputBuffer: AVAudioPCMBuffer,
    converterCache: inout AVAudioConverter?
) throws {
    if inputBuffer.frameLength == 0 { return }
    let inFormat = inputBuffer.format
    if inFormat == targetFormat {
        try audioFile.write(from: inputBuffer)
        return
    }
    if converterCache == nil || converterCache!.inputFormat != inFormat {
        guard let conv = AVAudioConverter(from: inFormat, to: targetFormat) else {
            throw NSError(domain: "apple_tts", code: 1, userInfo: [NSLocalizedDescriptionKey: "failed to create audio converter"])
        }
        converterCache = conv
    }
    let converter = converterCache!
    let ratio = targetFormat.sampleRate / inFormat.sampleRate
    let outCapacity = AVAudioFrameCount(ceil(Double(inputBuffer.frameLength) * ratio)) + 64
    guard let outBuffer = AVAudioPCMBuffer(pcmFormat: targetFormat, frameCapacity: outCapacity) else {
        throw NSError(domain: "apple_tts", code: 2, userInfo: [NSLocalizedDescriptionKey: "failed to allocate audio buffer"])
    }
    var supplied = false
    var convError: NSError?
    let status = converter.convert(to: outBuffer, error: &convError) { _, outStatus in
        if supplied {
            outStatus.pointee = .noDataNow
            return nil
        }
        supplied = true
        outStatus.pointee = .haveData
        return inputBuffer
    }
    if status == .error, let err = convError {
        throw err
    }
    if outBuffer.frameLength > 0 {
        try audioFile.write(from: outBuffer)
    }
}

func handleWriteWav(segments: [SegmentReq], rate: Float, wavPath: String) {
    if segments.isEmpty { fail("no speech segments provided") }
    let url = URL(fileURLWithPath: wavPath)
    let settings: [String: Any] = [
        AVFormatIDKey: kAudioFormatLinearPCM,
        AVSampleRateKey: 48000.0,
        AVNumberOfChannelsKey: 1,
        AVLinearPCMBitDepthKey: 16,
        AVLinearPCMIsFloatKey: false,
        AVLinearPCMIsBigEndianKey: false,
        AVLinearPCMIsNonInterleaved: false,
    ]
    guard let targetFormat = AVAudioFormat(settings: settings) else {
        fail("failed to initialize WAV format")
    }
    let audioFile: AVAudioFile
    do {
        audioFile = try AVAudioFile(
            forWriting: url,
            settings: settings,
            commonFormat: .pcmFormatInt16,
            interleaved: true
        )
    } catch {
        fail("failed to open WAV file: \(error.localizedDescription)")
    }

    let synth = AVSpeechSynthesizer()
    let delegate = SpeakDelegate()
    synth.delegate = delegate

    var converterCache: AVAudioConverter? = nil
    var writeError: Error? = nil
    var totalFrames: UInt64 = 0

    for seg in segments {
        let utterance = buildUtterance(seg, rate: rate)
        delegate.remaining = 1
        delegate.done = false
        var bufferDone = false

        synth.write(utterance) { buffer in
            guard let pcm = buffer as? AVAudioPCMBuffer else {
                bufferDone = true
                return
            }
            if pcm.frameLength == 0 {
                bufferDone = true
                return
            }
            if writeError != nil { return }
            do {
                try writePcmBuffer(
                    audioFile: audioFile,
                    targetFormat: targetFormat,
                    inputBuffer: pcm,
                    converterCache: &converterCache
                )
                totalFrames += UInt64(pcm.frameLength)
            } catch {
                writeError = error
            }
        }

        while !delegate.done && !bufferDone {
            RunLoop.current.run(mode: .default, before: Date(timeIntervalSinceNow: 0.02))
        }

        if let err = writeError {
            synth.delegate = nil
            fail("failed to write audio: \(err.localizedDescription)")
        }
    }

    synth.delegate = nil
    if totalFrames == 0 {
        fail("synthesizer produced no audio")
    }
}

let inputData = FileHandle.standardInput.readDataToEndOfFile()
guard let req = try? JSONDecoder().decode(HelperReq.self, from: inputData) else {
    fail("invalid helper request")
}

switch req.action {
case "list_voices":
    handleListVoices()
case "speak":
    handleSpeak(segments: req.segments ?? [], rate: req.rate ?? 0.5)
case "write_wav":
    guard let wavPath = req.wav_path, !wavPath.isEmpty else {
        fail("missing wav_path")
    }
    handleWriteWav(segments: req.segments ?? [], rate: req.rate ?? 0.5, wavPath: wavPath)
default:
    fail("unknown action: \(req.action)")
}
"#;

fn helper_script_path() -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join("apple_tts_helper_v1.swift");
    let needs_write = match fs::read_to_string(&path) {
        Ok(existing) => existing != SWIFT_HELPER,
        Err(_) => true,
    };
    if needs_write {
        fs::write(&path, SWIFT_HELPER)
            .map_err(|err| format!("Error: failed to prepare Apple TTS helper: {err}"))?;
    }
    Ok(path)
}

fn run_swift_helper(payload: &Value) -> Result<String, String> {
    let script_path = helper_script_path()?;
    let cache_dir = std::env::temp_dir().join("apple_tts_swift_cache");
    let body = serde_json::to_vec(payload)
        .map_err(|err| format!("Error: failed to encode TTS request: {err}"))?;

    let mut child = Command::new("swift")
        .arg("-module-cache-path")
        .arg(&cache_dir)
        .arg(&script_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Error: failed to launch swift for Apple TTS: {err}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(&body)
            .map_err(|err| format!("Error: failed to send request to Apple TTS helper: {err}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|err| format!("Error: failed to wait for Apple TTS helper: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let detail = if stderr.is_empty() {
            "Apple TTS synthesis failed".to_owned()
        } else {
            stderr
        };
        return Err(format!("Error: {detail}"));
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn list_voices() -> Result<Vec<VoiceInfo>, String> {
    let json_text = run_swift_helper(&json!({ "action": "list_voices" }))?;
    parse_voices_json(&json_text)
}

pub fn parse_voices_json(json_text: &str) -> Result<Vec<VoiceInfo>, String> {
    let value: Value = serde_json::from_str(json_text)
        .map_err(|err| format!("Error: invalid voice list from AVFoundation: {err}"))?;
    let items = value
        .as_array()
        .ok_or_else(|| "Error: invalid voice list format".to_owned())?;
    let mut voices = Vec::with_capacity(items.len());
    for item in items {
        voices.push(VoiceInfo {
            identifier: item
                .get("identifier")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            name: item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            language: item
                .get("language")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .replace('_', "-"),
            quality: item.get("quality").and_then(Value::as_i64).unwrap_or(1),
            is_novelty: item
                .get("is_novelty")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            is_personal: item
                .get("is_personal")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            is_system_default: item
                .get("is_system_default")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }
    Ok(voices)
}

fn segments_to_json(segments: &[PlannedSegment]) -> Vec<Value> {
    segments
        .iter()
        .map(|seg| {
            json!({
                "text": seg.text,
                "voice_id": seg.voice_id,
                "language": seg.language,
            })
        })
        .collect()
}

pub fn speak_segments(segments: &[PlannedSegment], speed: f64) -> Result<(), String> {
    if segments.is_empty() {
        return Err("Error: text is empty".to_owned());
    }
    let rate = speed_to_av_rate(speed);
    run_swift_helper(&json!({
        "action": "speak",
        "rate": rate,
        "segments": segments_to_json(segments),
    }))?;
    Ok(())
}

pub fn write_wav_segments(
    segments: &[PlannedSegment],
    speed: f64,
    wav_path: &str,
) -> Result<(), String> {
    if segments.is_empty() {
        return Err("Error: text is empty".to_owned());
    }
    let rate = speed_to_av_rate(speed);
    run_swift_helper(&json!({
        "action": "write_wav",
        "rate": rate,
        "wav_path": wav_path,
        "segments": segments_to_json(segments),
    }))?;
    Ok(())
}

pub fn play_wav(wav_path: &str) -> Result<(), String> {
    let status = Command::new("afplay")
        .arg(wav_path)
        .status()
        .map_err(|err| format!("Error: failed to call afplay: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Error: failed to play audio".to_owned())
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

/// Maps a user-facing speed multiplier (0.5..=2.0, default 1.0) to AVSpeechUtterance.rate.
/// AVSpeechUtteranceDefaultSpeechRate is 0.5; 1.0 is ~4x normal speed, so 2.0x maps to 0.75.
pub fn speed_to_av_rate(speed: f64) -> f32 {
    let clamped = speed.clamp(0.5, 2.0);
    let rate = if clamped <= 1.0 {
        0.5 * clamped
    } else {
        0.5 + (clamped - 1.0) * 0.25
    };
    (rate as f32).clamp(0.1, 0.9)
}

pub fn normalize_lang(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase().replace('_', "-");
    let mapped = match lower.as_str() {
        "zh" | "zh-hans" | "zh-cn" | "cmn" | "chinese" | "mandarin" => "zh-CN",
        "zh-hant" | "zh-tw" => "zh-TW",
        "zh-hk" | "cantonese" => "zh-HK",
        "en" | "en-us" | "english" => "en-US",
        "en-gb" => "en-GB",
        "en-au" => "en-AU",
        _ => return Some(trimmed.replace('_', "-")),
    };
    Some(mapped.to_owned())
}

pub fn plan_segments(
    text: &str,
    voices: &[VoiceInfo],
    voice_override: Option<&str>,
    lang_override: &str,
) -> Result<Vec<PlannedSegment>, String> {
    if text.trim().is_empty() {
        return Err("Error: text is empty".to_owned());
    }

    if let Some(query) = voice_override.map(str::trim).filter(|q| !q.is_empty()) {
        let voice = find_explicit_voice(voices, query)?;
        return Ok(vec![PlannedSegment {
            text: text.to_owned(),
            language: voice.language.clone(),
            voice_id: Some(voice.identifier.clone()),
            voice_name: Some(voice.name.clone()),
        }]);
    }

    if let Some(forced_lang) = normalize_lang(lang_override) {
        let selected = select_best_voice(voices, &forced_lang);
        return Ok(vec![PlannedSegment {
            text: text.to_owned(),
            language: selected
                .map(|v| v.language.clone())
                .unwrap_or(forced_lang),
            voice_id: selected.map(|v| v.identifier.clone()),
            voice_name: selected.map(|v| v.name.clone()),
        }]);
    }

    let target_lang = detect_zh_or_en(text);
    let selected = select_best_voice(voices, target_lang);
    let resolved_lang = selected
        .map(|v| v.language.clone())
        .unwrap_or_else(|| target_lang.to_owned());

    Ok(vec![PlannedSegment {
        text: text.to_owned(),
        language: resolved_lang,
        voice_id: selected.map(|v| v.identifier.clone()),
        voice_name: selected.map(|v| v.name.clone()),
    }])
}

fn is_han(ch: char) -> bool {
    matches!(ch, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}')
}

fn is_cjk_punctuation(ch: char) -> bool {
    matches!(ch, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FFEF}')
}

/// Whole-text language routing: any text containing Chinese uses Siri Chinese
/// (which natively handles bilingual zh+en in one smooth voice); pure English uses Siri English.
fn detect_zh_or_en(text: &str) -> &'static str {
    if text.chars().any(is_han) || text.chars().any(is_cjk_punctuation) {
        "zh-CN"
    } else {
        "en-US"
    }
}

pub fn find_explicit_voice<'a>(
    voices: &'a [VoiceInfo],
    query: &str,
) -> Result<&'a VoiceInfo, String> {
    let q = query.trim().to_ascii_lowercase();
    if let Some(voice) = voices
        .iter()
        .find(|v| v.identifier.to_ascii_lowercase() == q)
    {
        return Ok(voice);
    }

    let mut exact_name: Vec<&VoiceInfo> = voices
        .iter()
        .filter(|v| v.name.to_ascii_lowercase() == q)
        .collect();
    if !exact_name.is_empty() {
        exact_name.sort_by_key(|v| (v.is_system_default, v.is_siri(), v.quality, !v.is_novelty));
        return Ok(exact_name.pop().unwrap());
    }

    let mut partial: Vec<&VoiceInfo> = voices
        .iter()
        .filter(|v| {
            v.name.to_ascii_lowercase().contains(&q)
                || v.identifier.to_ascii_lowercase().contains(&q)
        })
        .collect();
    if !partial.is_empty() {
        partial.sort_by_key(|v| (v.is_system_default, v.is_siri(), v.quality, !v.is_novelty));
        return Ok(partial.pop().unwrap());
    }

    Err(format!(
        "Error: voice '{query}' not found (run `apple_tts --list-voices` to see available voices)"
    ))
}

fn is_legacy_novelty_voice(voice: &VoiceInfo) -> bool {
    if voice.is_novelty {
        return true;
    }
    let id = voice.identifier.to_ascii_lowercase();
    if id.starts_with("com.apple.eloquence.") {
        return true;
    }
    if id.starts_with("com.apple.speech.synthesis.voice.") {
        let name = voice.name.to_ascii_lowercase();
        if !matches!(name.as_str(), "alex" | "samantha" | "victoria" | "allison" | "ava") {
            return true;
        }
    }
    false
}

fn preferred_voice_rank(voice: &VoiceInfo) -> u8 {
    let name = voice.name.to_ascii_lowercase();
    if voice.is_siri() || name.contains("siri") {
        return 3;
    }
    if matches!(
        name.as_str(),
        "zoe" | "ava" | "samantha" | "alex" | "allison" | "tingting" | "lili" | "meijia" | "sinji"
            | "daniel" | "karen"
    ) {
        return 2;
    }
    1
}

pub fn select_best_voice<'a>(voices: &'a [VoiceInfo], target_lang: &str) -> Option<&'a VoiceInfo> {
    let target_lower = target_lang.replace('_', "-").to_ascii_lowercase();
    let target_primary = target_lower.split('-').next().unwrap_or(&target_lower);

    let mut candidates: Vec<&VoiceInfo> = voices
        .iter()
        .filter(|v| {
            let lang = v.language.replace('_', "-").to_ascii_lowercase();
            let primary = lang.split('-').next().unwrap_or(&lang);
            primary == target_primary && !is_legacy_novelty_voice(v)
        })
        .collect();

    if candidates.is_empty() {
        candidates = voices
            .iter()
            .filter(|v| {
                let lang = v.language.replace('_', "-").to_ascii_lowercase();
                let primary = lang.split('-').next().unwrap_or(&lang);
                primary == target_primary
            })
            .collect();
    }

    candidates.into_iter().max_by(|a, b| {
        let key = |v: &'a VoiceInfo| {
            let lang = v.language.replace('_', "-").to_ascii_lowercase();
            let id = v.identifier.to_ascii_lowercase();
            let preferred_default = target_primary == "zh"
                && v.identifier.eq_ignore_ascii_case(DEFAULT_ZH_VOICE_ID);
            let exact_locale = lang == target_lower;
            let not_compact = !id.contains("compact");
            let preferred = preferred_voice_rank(v);
            (
                preferred_default,
                v.is_system_default,
                v.is_siri(),
                exact_locale,
                v.quality,
                preferred,
                not_compact,
                std::cmp::Reverse(v.name.as_str()),
            )
        };
        key(a).cmp(&key(b))
    })
}

#[cfg(test)]
mod tests {
    use super::{
        VoiceInfo, find_explicit_voice, normalize_lang, parse_speed, plan_segments,
        select_best_voice, speed_to_av_rate,
    };

    fn voice(
        id: &str,
        name: &str,
        lang: &str,
        quality: i64,
        is_novelty: bool,
        is_system_default: bool,
    ) -> VoiceInfo {
        VoiceInfo {
            identifier: id.to_owned(),
            name: name.to_owned(),
            language: lang.to_owned(),
            quality,
            is_novelty,
            is_personal: false,
            is_system_default,
        }
    }

    fn sample_voices() -> Vec<VoiceInfo> {
        vec![
            voice("com.apple.siri.natural.Linfei", "Voice 2", "zh-CN", 2, false, true),
            voice("com.apple.siri.natural.zh-CN-D", "Voice 4", "zh-CN", 2, false, false),
            voice("com.apple.siri.natural.Nora", "Voice 4", "en-US", 2, false, true),
            voice("com.apple.speech.synthesis.voice.Albert", "Albert", "en-US", 1, true, false),
            voice("com.apple.voice.super-compact.en-US.Samantha", "Samantha", "en-US", 1, false, false),
            voice("com.apple.voice.premium.en-US.Zoe", "Zoe (Premium)", "en-US", 3, false, false),
            voice("com.apple.eloquence.zh-CN.Eddy", "Eddy", "zh-CN", 1, false, false),
            voice("com.apple.voice.compact.zh-CN.Tingting", "Tingting", "zh-CN", 1, false, false),
        ]
    }

    #[test]
    fn prefers_siri_voice4_for_zh_and_system_default_siri_for_en() {
        let voices = sample_voices();
        let best_zh = select_best_voice(&voices, "zh-CN").unwrap();
        assert_eq!(best_zh.identifier, "com.apple.siri.natural.zh-CN-D");

        let best_en = select_best_voice(&voices, "en-US").unwrap();
        assert_eq!(best_en.identifier, "com.apple.siri.natural.Nora");
    }

    #[test]
    fn falls_back_to_premium_when_no_siri_default_present() {
        let voices: Vec<VoiceInfo> = sample_voices()
            .into_iter()
            .filter(|v| !v.is_siri())
            .collect();
        let best_en = select_best_voice(&voices, "en-US").unwrap();
        assert_eq!(best_en.name, "Zoe (Premium)");

        let best_zh = select_best_voice(&voices, "zh-CN").unwrap();
        assert_eq!(best_zh.name, "Tingting");
    }

    #[test]
    fn mixed_zh_and_en_uses_single_siri_chinese_voice() {
        let voices = sample_voices();
        let text = "今天我们来聊聊 Rust 的 AVSpeechSynthesizer 吧！";
        let planned = plan_segments(text, &voices, None, "Auto").unwrap();

        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].text, text);
        assert_eq!(planned[0].language, "zh-CN");
        assert_eq!(
            planned[0].voice_id.as_deref(),
            Some("com.apple.siri.natural.zh-CN-D")
        );
    }

    #[test]
    fn pure_zh_and_pure_en_stay_single_segment() {
        let voices = sample_voices();
        let zh = plan_segments("你好，世界 2026！", &voices, None, "Auto").unwrap();
        assert_eq!(zh.len(), 1);
        assert_eq!(
            zh[0].voice_id.as_deref(),
            Some("com.apple.siri.natural.zh-CN-D")
        );

        let en = plan_segments("Hello world 2026!", &voices, None, "Auto").unwrap();
        assert_eq!(en.len(), 1);
        assert_eq!(en[0].voice_id.as_deref(), Some("com.apple.siri.natural.Nora"));
    }

    #[test]
    fn explicit_voice_matches_siri_by_identifier_fragment() {
        let voices = sample_voices();
        let linfei = find_explicit_voice(&voices, "linfei").unwrap();
        assert_eq!(linfei.identifier, "com.apple.siri.natural.Linfei");

        let nora = find_explicit_voice(&voices, "Nora").unwrap();
        assert_eq!(nora.identifier, "com.apple.siri.natural.Nora");

        assert!(find_explicit_voice(&voices, "nonexistent").is_err());
    }

    #[test]
    fn normalizes_zh_and_en_language_aliases() {
        assert_eq!(normalize_lang("Auto"), None);
        assert_eq!(normalize_lang("zh").as_deref(), Some("zh-CN"));
        assert_eq!(normalize_lang("cmn").as_deref(), Some("zh-CN"));
        assert_eq!(normalize_lang("Chinese").as_deref(), Some("zh-CN"));
        assert_eq!(normalize_lang("en").as_deref(), Some("en-US"));
        assert_eq!(normalize_lang("English").as_deref(), Some("en-US"));
    }

    #[test]
    fn speed_validation_and_rate_mapping() {
        assert_eq!(parse_speed("1.0").unwrap(), 1.0);
        assert_eq!(parse_speed("0.5").unwrap(), 0.5);
        assert_eq!(parse_speed("2.0").unwrap(), 2.0);
        assert!(parse_speed("0.4").is_err());
        assert!(parse_speed("2.5").is_err());

        assert!((speed_to_av_rate(1.0) - 0.5).abs() < 1e-6);
        assert!((speed_to_av_rate(0.5) - 0.25).abs() < 1e-6);
        assert!((speed_to_av_rate(2.0) - 0.75).abs() < 1e-6);
    }
}
