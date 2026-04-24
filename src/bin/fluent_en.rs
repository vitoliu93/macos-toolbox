use serde_json::{Value, json};
use std::fs::OpenOptions;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

const SYSTEM_PROMPT: &str = r#"你是一位母语级英语教练，服务对象是一位中文背景、英文表达常写成 Chinglish 的程序员：直译、被动、啰嗦、用词生硬、搭配怪异。

用户会粘贴一段英文（可能来自剪贴板的图片），请你审阅并严格按下面的格式输出，不要加任何额外的前言或结尾：

## Rewrite
<整段用自然、地道、口语化的日常英语重写一次，保持原意和语气。只输出改写后的英文本身，不要加引号、前缀、解释，也不要拆成多段。>

## 点评
- **原文**: "<原句中有问题的片段>"
  **改为**: "<更地道的写法>"
  **原因**: <用中文 1-2 句话说明哪里不地道、为什么这样改、对应的地道表达或搭配是什么>

最多列出最有价值的 3-6 条。优先指出：
- Chinglish / 中式直译 / 生硬搭配
- 啰嗦、空洞、过度正式的词，其实换成常用动词就行
- 应该用主动语态的被动句
- 抽象含糊的说法，可以更具体
- 错误的介词/动宾搭配

如果整段英文已经基本自然，没有明显问题，只输出一行：`Looks natural.` 然后停止。

如果输入是图片，先默默识别图中的英文，再按上面格式评改，不要提及"图片"或 OCR 过程。"#;

const DEFAULT_MODEL: &str = "kimi-k2.6";

enum Payload {
    Text(String),
    Image(String),
}

fn main() -> ExitCode {
    let mut raw_args: Vec<String> = std::env::args().skip(1).collect();
    let skip_log = extract_flag(&mut raw_args, "--no-log")
        || std::env::var("FLUENT_EN_NO_LOG").is_ok_and(|v| !v.is_empty() && v != "0");
    let arg_text: Vec<String> = raw_args;

    let stdin_text = if io::stdin().is_terminal() {
        None
    } else {
        let mut buf = String::new();
        match io::stdin().read_to_string(&mut buf) {
            Ok(_) if !buf.trim().is_empty() => Some(buf),
            _ => None,
        }
    };

    let payload = if !arg_text.is_empty() {
        Payload::Text(arg_text.join(" "))
    } else if let Some(text) = stdin_text {
        Payload::Text(text)
    } else {
        match read_clipboard() {
            Ok(Some(p)) => p,
            Ok(None) => {
                eprintln!("剪贴板里没有文字或图片，无法审阅。");
                return ExitCode::from(1);
            }
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(1);
            }
        }
    };

    let api_key = match std::env::var("MOONSHOT_API_KEY") {
        Ok(k) if !k.is_empty() => k,
        _ => {
            eprintln!("Error: MOONSHOT_API_KEY is not set");
            return ExitCode::from(1);
        }
    };
    let base_url = std::env::var("MOONSHOT_BASE_URL")
        .unwrap_or_else(|_| "https://api.moonshot.cn/v1".to_owned());
    let model = std::env::var("MOONSHOT_MODEL_ID")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_MODEL.to_owned());

    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let body = build_request(&model, &payload);

    let spinner = Spinner::start_if_tty();
    let result = call_moonshot(&url, &api_key, &body);
    spinner.stop();

    match result {
        Ok(text) => {
            let response = text.trim_end();
            let document = compose_document(&payload, response);

            if !skip_log {
                if let Err(e) = append_log(&payload, response) {
                    eprintln!("warn: failed to write log: {e}");
                }
            }

            render_output(&document);

            match extract_rewrite(response) {
                Some(rewrite) if !rewrite.is_empty() => {
                    if let Err(e) = copy_to_pasteboard(&rewrite) {
                        eprintln!("warn: pbcopy failed: {e}");
                    }
                    notify("fluent_en", "I've got the revised text");
                }
                _ => {
                    notify("fluent_en", "Looks natural — no changes");
                }
            }

            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

fn extract_rewrite(response: &str) -> Option<String> {
    let mut in_section = false;
    let mut lines: Vec<&str> = Vec::new();
    for line in response.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("## Rewrite") {
            in_section = true;
            continue;
        }
        if in_section {
            if trimmed.starts_with("## ") {
                break;
            }
            lines.push(line);
        }
    }
    let joined = lines.join("\n").trim().to_owned();
    if joined.is_empty() { None } else { Some(joined) }
}

fn copy_to_pasteboard(text: &str) -> Result<(), String> {
    let mut child = Command::new("pbcopy")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn pbcopy: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("write pbcopy: {e}"))?;
    }
    child.wait().map_err(|e| format!("wait pbcopy: {e}"))?;
    Ok(())
}

fn notify(title: &str, message: &str) {
    let script = format!(
        r#"display notification "{}" with title "{}""#,
        message.replace('\\', "\\\\").replace('"', "\\\""),
        title.replace('\\', "\\\\").replace('"', "\\\""),
    );
    let _ = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn extract_flag(args: &mut Vec<String>, flag: &str) -> bool {
    let before = args.len();
    args.retain(|a| a != flag);
    before != args.len()
}

fn compose_document(payload: &Payload, response: &str) -> String {
    match payload {
        Payload::Text(t) => {
            let quoted = t
                .trim()
                .lines()
                .map(|l| format!("> {l}"))
                .collect::<Vec<_>>()
                .join("\n");
            format!("{quoted}\n\n{response}")
        }
        Payload::Image(_) => response.to_owned(),
    }
}

fn render_output(document: &str) {
    if !io::stdout().is_terminal() {
        println!("{document}");
        return;
    }

    let child = Command::new("glow")
        .arg("-")
        .stdin(Stdio::piped())
        .spawn();

    match child {
        Ok(mut c) => {
            if let Some(mut stdin) = c.stdin.take() {
                let _ = stdin.write_all(document.as_bytes());
            }
            let _ = c.wait();
        }
        Err(_) => {
            println!("{document}");
        }
    }
}

struct Spinner {
    stop: Option<Arc<AtomicBool>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Spinner {
    fn start_if_tty() -> Self {
        if !io::stderr().is_terminal() {
            return Self { stop: None, handle: None };
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            let mut i = 0usize;
            while !stop_clone.load(Ordering::Relaxed) {
                eprint!("\r{} reviewing... ", frames[i % frames.len()]);
                let _ = io::stderr().flush();
                i += 1;
                thread::sleep(Duration::from_millis(80));
            }
            eprint!("\r\x1b[2K");
            let _ = io::stderr().flush();
        });
        Self { stop: Some(stop), handle: Some(handle) }
    }

    fn stop(mut self) {
        if let Some(flag) = self.stop.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn append_log(payload: &Payload, response: &str) -> Result<(), String> {
    let home = std::env::var("HOME").map_err(|_| "HOME not set".to_owned())?;
    let path = std::env::var("FLUENT_EN_LOG")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{home}/Documents/fluent_en_history.txt"));

    if let Some(parent) = Path::new(&path).parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }

    let timestamp = Command::new("date")
        .arg("+%Y-%m-%d %H:%M:%S")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|_| "unknown".to_owned());

    let input_block = match payload {
        Payload::Text(t) => t.trim().to_owned(),
        Payload::Image(_) => "[image from clipboard]".to_owned(),
    };

    let entry = format!(
        "=== {timestamp} ===\n[input]\n{input_block}\n\n[output]\n{response}\n\n"
    );

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("open {path}: {e}"))?;
    file.write_all(entry.as_bytes())
        .map_err(|e| format!("write {path}: {e}"))
}

fn build_request(model: &str, payload: &Payload) -> String {
    let user_content = match payload {
        Payload::Text(t) => Value::String(t.clone()),
        Payload::Image(b64) => json!([
            {"type": "text", "text": "请审阅这张图片里的英文写作。"},
            {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{}", b64)}}
        ]),
    };

    json!({
        "model": model,
        "messages": [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": user_content}
        ]
    })
    .to_string()
}

fn call_moonshot(url: &str, api_key: &str, body: &str) -> Result<String, String> {
    let output = Command::new("curl")
        .arg("-sS")
        .arg("-X").arg("POST")
        .arg(url)
        .arg("-H").arg("Content-Type: application/json")
        .arg("-H").arg(format!("Authorization: Bearer {}", api_key))
        .arg("--data-binary").arg("@-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Error: failed to spawn curl: {e}"))?
        .wait_with_output_from_stdin(body)?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if stderr.is_empty() {
            "Error: moonshot request failed".to_owned()
        } else {
            stderr
        });
    }

    let resp = String::from_utf8_lossy(&output.stdout).to_string();
    let v: Value = serde_json::from_str(&resp)
        .map_err(|_| format!("Error: invalid JSON response: {resp}"))?;

    v.get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("Error: unexpected response: {resp}"))
}

trait WaitWithStdin {
    fn wait_with_output_from_stdin(self, input: &str) -> Result<std::process::Output, String>;
}

impl WaitWithStdin for std::process::Child {
    fn wait_with_output_from_stdin(mut self, input: &str) -> Result<std::process::Output, String> {
        if let Some(mut stdin) = self.stdin.take() {
            stdin
                .write_all(input.as_bytes())
                .map_err(|e| format!("Error: failed to write to curl stdin: {e}"))?;
        }
        self.wait_with_output()
            .map_err(|e| format!("Error: curl failed: {e}"))
    }
}

fn read_clipboard() -> Result<Option<Payload>, String> {
    let info_out = Command::new("osascript")
        .arg("-e").arg("clipboard info")
        .output()
        .map_err(|e| format!("Error: osascript failed: {e}"))?;
    let info = String::from_utf8_lossy(&info_out.stdout).to_string();

    if info.contains("«class PNGf»")
        || info.contains("TIFF picture")
        || info.contains("«class PICT»")
        || info.contains("picture")
    {
        if let Some(b64) = read_clipboard_image()? {
            return Ok(Some(Payload::Image(b64)));
        }
    }

    if info.contains("«class utf8»") || info.contains("Unicode text") || info.contains("string") {
        let text_out = Command::new("pbpaste")
            .output()
            .map_err(|e| format!("Error: pbpaste failed: {e}"))?;
        let text = String::from_utf8_lossy(&text_out.stdout).to_string();
        if !text.trim().is_empty() {
            return Ok(Some(Payload::Text(text)));
        }
    }

    Ok(None)
}

fn read_clipboard_image() -> Result<Option<String>, String> {
    let path = format!(
        "{}/fluent_en_clip_{}.png",
        std::env::temp_dir().display(),
        std::process::id()
    );

    let save = Command::new("osascript")
        .arg("-e").arg("set the_data to (the clipboard as «class PNGf»)")
        .arg("-e").arg(format!(
            "set file_ref to open for access POSIX file \"{}\" with write permission",
            path
        ))
        .arg("-e").arg("set eof of file_ref to 0")
        .arg("-e").arg("write the_data to file_ref")
        .arg("-e").arg("close access file_ref")
        .output()
        .map_err(|e| format!("Error: osascript image save failed: {e}"))?;

    if !save.status.success() {
        return Ok(None);
    }

    let b64_out = Command::new("base64")
        .arg("-i").arg(&path)
        .output()
        .map_err(|e| format!("Error: base64 failed: {e}"))?;

    let _ = std::fs::remove_file(&path);

    if !b64_out.status.success() {
        return Err("Error: base64 encoding failed".to_owned());
    }

    let b64: String = String::from_utf8_lossy(&b64_out.stdout)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();

    if b64.is_empty() {
        Ok(None)
    } else {
        Ok(Some(b64))
    }
}
