//! Shared engine for the `en` family: en (auto), en_w, en_t, en_x, en_r.
use serde_json::{Value, json};
use std::fs::OpenOptions;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use crate::is_zh::has_chinese;
use crate::llm;
use crate::logging;

const WORD_PROMPT: &str = r#"你是一位母语级英语老师，服务对象是一位中文背景的程序员。用户输入一个英文单词或短语（可能是 phrasal verb、习语、搭配，可能带分词/过去式/被动形式），他想真正学会它。

严格按以下 Markdown 结构输出，不要加任何前言或结尾：

## 释义
用最口语化、最容易懂的中文解释核心含义（最多 1-2 个最常用的意思），并点明语感（正式/随意/褒贬/口语/书面）。

## 背景
用中文 1-3 句讲这个词/短语的来历、字面意象或文化背景——能帮他记住它、理解母语者为什么这么说的那种背景。没有值得讲的就写「无特别背景」。

## 发音
第 1 行：IPA（美音），用 / / 包住
第 2 行：用中文提示重音位置和中文背景容易读错的地方；没有就不写第 2 行

## 常见搭配
列出 3-5 个母语者最常用的搭配（英文 + 中文意思），优先动宾/介词搭配，用 Markdown 列表。

如果输入是图片，先默默识别图中的单词或短语，再按上面格式输出，不要提及"图片"或 OCR 过程。"#;

const TRANSLATE_PROMPT: &str = r#"你是一位母语级英语教练，服务对象是一位想把中文表达练成地道英语的中文背景程序员。用户粘贴一段中文，你要翻译成自然地道的英语，并帮他从译文中学习。

严格按以下格式输出，不要加任何前言或结尾，必须保留三个 `## ` 标题行：

## Translation
<整段用自然、地道、口语化的英语翻译一次，保持原意和语气。只输出英文本身，不要加引号、前缀、解释，也不要拆成多段。>

## 语法拆解
用中文拆解译文里 1-3 处关键语法组织（时态选择、从句、非谓语、语序调整等）：为什么这么组织句子，中文思维容易怎么写错。短句可以只讲 1 条；实在没有就写「无特别语法点」。

## 语句分析
挑出译文中非母语者值得关注和学习的地方，1-5 条：
- **英文**: "<译文中真实出现的片段>"
  **类型**: <固定搭配 / 俚语·习语 / 介词搭配 / 口语句式，选一个>
  **说明**: <中文 1-2 句：为什么地道、什么场景用、中文直译会怎么掉坑>

学习点必须来自译文真实出现的表达，不要为了凑数编造。

如果输入是图片，先默默识别图中的中文，再按上面格式输出，不要提及"图片"或 OCR 过程。"#;

const EXPR_PROMPT: &str = r#"你是一位母语级英语教练，服务对象是一位中文背景的程序员。用户给出一个中文的单词、短语或句子，他不要整段翻译，而是想知道「这个意思母语者会怎么说」——找到最合适、最地道的英语表达。

先判断输入是单词、短语还是句子，输出粒度随之调整：单词/短语给对应的地道说法，句子给母语者在同样场景会说的那句话。严格按以下格式输出，不要加任何前言或结尾：

## 表达
<最推荐的一个英语表达。只输出英文本身，不要加引号、前缀、解释。>

## 其他说法
列出 1-3 个也很地道的替代说法（Markdown 列表），每个用中文半句标注语感差异（更正式/更随意/更强烈…）。确实没有就省略整个小节。

## 解读
- **为什么这么说**: <中文 1-2 句，讲母语者的思维差异、意象或习惯，为什么是这个说法而不是直译>
- **类型**: <固定搭配 / 俚语·习语 / 介词搭配 / 口语句式，选一个>
- **直译的坑**: <中文直译会写成什么、为什么不对；没有明显的坑就省略这一行>

如果输入是图片，先默默识别图中的中文，再按上面格式输出，不要提及"图片"或 OCR 过程。"#;

const REWRITE_PROMPT: &str = r#"你是一位母语级英语教练，服务对象是一位中文背景的程序员。他粘贴的英文有两种来源：一种是他自己写的、常带 Chinglish（直译、被动、啰嗦、搭配怪异）；另一种是他从书里、文章里、母语者那里抄来的地道英语，想从中学到表达。

请先判断输入属于哪一类，再严格按对应格式输出，不要加任何前言或结尾。

【情况 A：明显的 Chinglish / 中式直译 / 啰嗦生硬 / 搭配错误，需要改写】
按这个格式：

## Rewrite
<整段用自然、地道、口语化的日常英语重写一次，保持原意和语气。只输出改写后的英文本身，不要加引号、前缀、解释，也不要拆成多段。>

## 点评
- **原文**: "<原句中有问题的片段>"
  **改为**: "<更地道的写法>"
  **错误**: <犯了哪类中式英语错误：中式直译 / 搭配错误 / 啰嗦空洞 / 被动滥用 / 语气不对，选一个>
  **原因**: <用中文 1-2 句说明为什么母语者这么写，对应的固定搭配、俚语·习语或口语句式是什么>

最多列出最有价值的 3-6 条。优先指出：
- Chinglish / 中式直译 / 生硬搭配
- 啰嗦、空洞、过度正式的词，其实换成常用动词就行
- 应该用主动语态的被动句
- 抽象含糊的说法，可以更具体
- 错误的介词/动宾搭配

【情况 B：原文本身就是地道的母语英语，但里面有值得学的表达（搭配/习语/句式/语气）】
不要改写，只挑学习点。按这个格式（必须保留 `## 学习点` 这个标题）：

## 学习点
- **原文**: "<原文中值得学的片段>"
  **要点**: <用中文 1-2 句解释为什么地道、什么场景用、可以怎么迁移到自己的表达里；必要时补一个常见近义说法或对照的中式直译>

挑出 1-6 条最有学习价值的。可以涉及：
- 母语者常用的固定搭配 / 俚语·习语 / phrasal verb
- 中文背景容易用得不自然的动词、副词、连接词、介词
- 句式节奏、语气强弱、正式 / 口语层次
- 容易误用或混淆的近义表达

【情况 C：输入已经自然，但没有什么特别值得专门学的点】
只输出一行：`Looks natural.` 然后停止。

判断原则：宁可走 B 也不要硬挑 A。只有当原文确实有 Chinglish 或明显问题时才走 A；如果原文流畅、读起来像母语者写的，就走 B 或 C。

如果输入是图片，先默默识别图中的英文，再按上面格式输出，不要提及"图片"或 OCR 过程。"#;

const MODEL: &str = "gemini-3.5-flash-lite";
const IMAGE_PROVIDER: &str = "gemini";
const IMAGE_FALLBACK_MODEL: &str = "openai/gpt-5.6-luna";

pub enum Payload {
    Text(String),
    /// base64 bytes + mime type
    Image(String, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Word / phrase lookup: 释义、背景、发音、常见搭配.
    Word,
    /// zh -> en full translation with 语法拆解 + 语句分析.
    Translate,
    /// zh -> en expression finding: 母语者会怎么说.
    Expr,
    /// en -> en rewrite of own English; native input falls back to 学习点.
    Rewrite,
    /// Image with no forced mode: the model reads the text, then picks translate or rewrite.
    Auto,
}

impl Mode {
    fn system_prompt(self) -> String {
        match self {
            Mode::Word => WORD_PROMPT.to_owned(),
            Mode::Translate => TRANSLATE_PROMPT.to_owned(),
            Mode::Expr => EXPR_PROMPT.to_owned(),
            Mode::Rewrite => REWRITE_PROMPT.to_owned(),
            Mode::Auto => format!(
                "先默默识别输入里的文字，再判断它主要是中文还是英文，然后**只执行**对应的一个任务，严格按那个任务要求的格式输出，不要同时输出两种。\n\n\
                 - 主要是中文 → 执行【任务 A：翻译】\n\
                 - 主要是英文 → 执行【任务 B：改写】\n\n\
                 ===== 任务 A：翻译 =====\n{TRANSLATE_PROMPT}\n\n\
                 ===== 任务 B：改写 =====\n{REWRITE_PROMPT}"
            ),
        }
    }

    fn image_user_text(self) -> &'static str {
        match self {
            Mode::Word => "请讲解这张图片里的英文单词或短语。",
            Mode::Translate => "请把这张图片里的中文翻译成地道英语，并按格式讲解。",
            Mode::Expr => "请为这张图片里的中文找到母语者会用的英语表达。",
            Mode::Rewrite => "请审阅这张图片里的英文写作。",
            Mode::Auto => "请处理这张图片里的文字。",
        }
    }

    /// Section headers whose body gets copied to the pasteboard; first match wins.
    fn primary_sections(self) -> &'static [&'static str] {
        match self {
            Mode::Word => &[],
            Mode::Translate => &["## Translation"],
            Mode::Expr => &["## 表达"],
            Mode::Rewrite => &["## Rewrite"],
            Mode::Auto => &["## Translation", "## Rewrite"],
        }
    }

    fn copied_notice(self) -> &'static str {
        match self {
            Mode::Word => "",
            Mode::Translate => "Translation copied",
            Mode::Expr => "Expression copied",
            Mode::Rewrite => "I've got the revised text",
            Mode::Auto => "Copied to clipboard",
        }
    }

    fn spinner_label(self) -> &'static str {
        match self {
            Mode::Word => "looking up",
            Mode::Translate => "translating",
            Mode::Expr => "finding",
            Mode::Rewrite => "rewriting",
            Mode::Auto => "reading",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Mode::Word => "word",
            Mode::Translate => "translate",
            Mode::Expr => "expr",
            Mode::Rewrite => "rewrite",
            Mode::Auto => "auto",
        }
    }
}

/// A lone argument naming an existing image file is an image payload, not text.
fn image_path_arg(args: &[String]) -> Option<&str> {
    let [arg] = args else { return None };
    let ext = Path::new(arg).extension()?.to_str()?.to_ascii_lowercase();
    let known = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "heic");
    (known && Path::new(arg).is_file()).then_some(arg.as_str())
}

fn mime_for(path: &str) -> String {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg".to_owned(),
        other => format!("image/{other}"),
    }
}

fn read_image_file(path: &str) -> Result<Payload, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Error: read {path}: {e}"))?;
    Ok(Payload::Image(base64_encode(&bytes), mime_for(path)))
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = u32::from_be_bytes([0, b[0], b[1], b[2]]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Entry point shared by all en-family binaries. `forced` = None means auto-route.
pub fn main(command: &'static str, forced: Option<Mode>) -> std::process::ExitCode {
    logging::run(command, move || execute(forced))
}

fn execute(forced: Option<Mode>) -> i32 {
    let mut raw_args: Vec<String> = logging::args().collect();
    let skip_log = extract_flag(&mut raw_args, "--no-log")
        || std::env::var("EN_NO_LOG").is_ok_and(|v| !v.is_empty() && v != "0");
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

    let payload = if let Some(path) = image_path_arg(&arg_text) {
        match read_image_file(path) {
            Ok(p) => p,
            Err(e) => {
                logging::error("input.read", &e);
                eprintln!("{e}");
                return 1;
            }
        }
    } else if !arg_text.is_empty() {
        Payload::Text(arg_text.join(" "))
    } else if let Some(text) = stdin_text {
        Payload::Text(text)
    } else {
        match read_clipboard() {
            Ok(Some(p)) => p,
            Ok(None) => {
                logging::error("input.read", "clipboard had no supported content");
                eprintln!("剪贴板里没有文字或图片，无法处理。");
                return 1;
            }
            Err(e) => {
                logging::error("input.read", &e);
                eprintln!("{e}");
                return 1;
            }
        }
    };

    let mode = forced.unwrap_or_else(|| pick_mode(&payload));
    let payload_kind = match &payload {
        Payload::Text(text) => format!("text bytes={}", text.len()),
        Payload::Image(image, mime) => format!("image mime={mime} base64_bytes={}", image.len()),
    };
    let mode_name = mode.name();
    logging::info(
        "input.read",
        &format!("success kind={payload_kind} mode={mode_name}"),
    );

    let request = logging::operation("llm.request", format!("mode={mode_name}"));
    let spinner = Spinner::start_if_tty(mode);
    let result = match &payload {
        Payload::Text(text) => {
            let system = mode.system_prompt();
            llm::invoke_model(MODEL, text, &system)
        }
        Payload::Image(..) => call_image(&payload, mode),
    };
    spinner.stop();

    match result {
        Ok(text) => {
            request.success(format!("response_bytes={}", text.len()));
            let response = text.trim_end();
            let document = compose_document(&payload, response);

            if !skip_log {
                if let Err(e) = append_log(&payload, response, mode) {
                    logging::warn("history.write", &e);
                    eprintln!("warn: failed to write log: {e}");
                } else {
                    logging::info("history.write", "success");
                }
            }

            logging::info("output.render", &format!("bytes={}", document.len()));
            render_output(&document);

            if mode == Mode::Word {
                if let Payload::Text(text) = &payload {
                    say(text.trim());
                }
            }

            match extract_primary(response, mode) {
                Some(primary) if !primary.is_empty() => {
                    if let Err(e) = copy_to_pasteboard(&primary) {
                        logging::warn("clipboard.write", &e);
                        eprintln!("warn: pbcopy failed: {e}");
                    } else {
                        logging::info(
                            "clipboard.write",
                            &format!("success bytes={}", primary.len()),
                        );
                    }
                    notify("en", mode.copied_notice());
                }
                _ => match mode {
                    Mode::Word | Mode::Auto => {}
                    Mode::Rewrite => {
                        if response.contains("## 学习点") {
                            notify("en", "Native English — notes ready");
                        } else {
                            notify("en", "Looks natural — no changes");
                        }
                    }
                    Mode::Translate | Mode::Expr => {
                        let header = mode.primary_sections()[0];
                        eprintln!("warn: model output missing `{header}` block — nothing copied");
                        notify("en", "Primary block missing — see terminal");
                    }
                },
            }

            0
        }
        Err(e) => {
            request.failure("request_failed; see stderr");
            eprintln!("{e}");
            1
        }
    }
}

/// Speak the looked-up word out loud. Fire-and-forget; failure is fine.
fn say(text: &str) {
    let _ = Command::new("say")
        .arg(text)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn pick_mode(payload: &Payload) -> Mode {
    match payload {
        Payload::Text(t) if has_chinese(t) => Mode::Translate,
        Payload::Text(t) if looks_like_word(t) => Mode::Word,
        Payload::Text(_) => Mode::Rewrite,
        // Can't tell the language of an image before OCR — let the model route.
        Payload::Image(..) => Mode::Auto,
    }
}

/// Short English input with no sentence punctuation reads as a lookup, not writing.
fn looks_like_word(text: &str) -> bool {
    let t = text.trim();
    t.split_whitespace().count() <= 4 && !t.contains(['.', '?', '!', ',', ';'])
}

fn extract_primary(response: &str, mode: Mode) -> Option<String> {
    mode.primary_sections()
        .iter()
        .find_map(|header| section_body(response, header))
}

fn section_body(response: &str, header: &str) -> Option<String> {
    let mut in_section = false;
    let mut lines: Vec<&str> = Vec::new();
    for line in response.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with(header) {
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
        Payload::Image(..) => response.to_owned(),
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
    fn start_if_tty(mode: Mode) -> Self {
        if !io::stderr().is_terminal() {
            return Self { stop: None, handle: None };
        }
        let label = mode.spinner_label();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            let mut i = 0usize;
            while !stop_clone.load(Ordering::Relaxed) {
                eprint!("\r{} {}... ", frames[i % frames.len()], label);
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

fn append_log(payload: &Payload, response: &str, mode: Mode) -> Result<(), String> {
    let home = std::env::var("HOME").map_err(|_| "HOME not set".to_owned())?;
    let path = std::env::var("EN_LOG")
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
        Payload::Image(..) => "[image]".to_owned(),
    };

    let mode_tag = mode.name();

    let entry = format!(
        "=== {timestamp} ({mode_tag}) ===\n[input]\n{input_block}\n\n[output]\n{response}\n\n"
    );

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("open {path}: {e}"))?;
    file.write_all(entry.as_bytes())
        .map_err(|e| format!("write {path}: {e}"))
}

/// Image requests: gemini first, openrouter luna on failure (mirrors the text path's fallback).
fn call_image(payload: &Payload, mode: Mode) -> Result<String, String> {
    let config = llm::provider_config(IMAGE_PROVIDER)?;
    let body = build_request(MODEL, payload, mode, &json!({}));
    match call_api(&config.url, &config.api_key, &body) {
        Ok(text) => Ok(text),
        Err(err) => {
            logging::warn(
                "llm.model",
                &format!("image via {IMAGE_PROVIDER} failed ({err}); falling back to openrouter"),
            );
            let fallback = llm::provider_config("openrouter")?;
            let body = build_request(IMAGE_FALLBACK_MODEL, payload, mode, &fallback.extra);
            call_api(&fallback.url, &fallback.api_key, &body)
        }
    }
}

fn build_request(model: &str, payload: &Payload, mode: Mode, extra: &Value) -> String {
    let user_content = match payload {
        Payload::Text(t) => Value::String(t.clone()),
        Payload::Image(b64, mime) => json!([
            {"type": "text", "text": mode.image_user_text()},
            {"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{b64}")}}
        ]),
    };

    let mut request = json!({
        "model": model,
        "messages": [
            {"role": "system", "content": mode.system_prompt()},
            {"role": "user", "content": user_content}
        ]
    });
    if let (Some(target), Some(extra_map)) = (request.as_object_mut(), extra.as_object()) {
        for (key, value) in extra_map {
            target.insert(key.clone(), value.clone());
        }
    }
    request.to_string()
}

fn call_api(url: &str, api_key: &str, body: &str) -> Result<String, String> {
    let mut child = Command::new("curl")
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
        .map_err(|e| format!("Error: failed to spawn curl: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(body.as_bytes())
            .map_err(|e| format!("Error: failed to write to curl stdin: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Error: curl failed: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if stderr.is_empty() {
            "Error: API request failed".to_owned()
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
            return Ok(Some(Payload::Image(b64, "image/png".to_owned())));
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
        "{}/en_clip_{}.png",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn mode_routing() {
        let text = |s: &str| Payload::Text(s.to_owned());
        // Short English with no sentence punctuation reads as a lookup.
        assert_eq!(pick_mode(&text("take out")), Mode::Word);
        assert_eq!(pick_mode(&text("serendipity")), Mode::Word);
        // English sentences go to rewrite.
        assert_eq!(pick_mode(&text("Take it out of the oven.")), Mode::Rewrite);
        assert_eq!(
            pick_mode(&text("I very like this movie because it is very good")),
            Mode::Rewrite
        );
        // Chinese goes to translate; en_x forces Expr instead.
        assert_eq!(pick_mode(&text("今天天气不错")), Mode::Translate);
        // Images route themselves after OCR.
        assert_eq!(
            pick_mode(&Payload::Image("b64".to_owned(), "image/png".to_owned())),
            Mode::Auto
        );
    }

    #[test]
    fn section_extraction() {
        let resp = "## 表达\npull it off\n\n## 解读\n- x";
        assert_eq!(
            extract_primary(resp, Mode::Expr).as_deref(),
            Some("pull it off")
        );
    }
}
