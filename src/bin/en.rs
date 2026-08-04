use serde_json::{Value, json};
use std::fs::OpenOptions;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;
use vito_bin::is_zh::has_chinese;
use vito_bin::llm;
use vito_bin::logging;

const REVIEW_PROMPT: &str = r#"你是一位母语级英语教练，服务对象是一位中文背景的程序员。他粘贴的英文有两种来源：一种是他自己写的、常带 Chinglish（直译、被动、啰嗦、搭配怪异）；另一种是他从书里、文章里、母语者那里抄来的地道英语，想从中学到表达。

请先判断输入属于哪一类，再严格按对应格式输出，不要加任何前言或结尾。

【情况 A：明显的 Chinglish / 中式直译 / 啰嗦生硬 / 搭配错误，需要改写】
按这个格式：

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

【情况 B：原文本身就是地道的母语英语，但里面有值得学的表达（搭配/习语/句式/语气）】
不要改写，只挑学习点。按这个格式（必须保留 `## 学习点` 这个标题）：

## 学习点
- **原文**: "<原文中值得学的片段>"
  **要点**: <用中文 1-2 句解释为什么地道、什么场景用、可以怎么迁移到自己的表达里；必要时补一个常见近义说法或对照的中式直译>

挑出 1-6 条最有学习价值的。可以涉及：
- 母语者常用的固定搭配 / 习语 / phrasal verb
- 中文背景容易用得不自然的动词、副词、连接词、介词
- 句式节奏、语气强弱、正式 / 口语层次
- 容易误用或混淆的近义表达

【情况 C：输入已经自然，但没有什么特别值得专门学的点】
只输出一行：`Looks natural.` 然后停止。

判断原则：宁可走 B 也不要硬挑 A。只有当原文确实有 Chinglish 或明显问题时才走 A；如果原文流畅、读起来像母语者写的，就走 B 或 C。

如果输入是图片，先默默识别图中的英文，再按上面格式输出，不要提及"图片"或 OCR 过程。"#;

const TRANSLATE_PROMPT: &str = r#"你是一位母语级英语教练，服务对象是一位想把中文表达练成地道英语的中文背景程序员。

用户会粘贴一段中文（可能来自剪贴板的图片），请你翻译成自然口语化的英语，并挑出最值得学的表达。严格按下面的格式输出，不要加任何额外的前言或结尾，必须保留这两个标题行：`## Translation` 和 `## 学习点`。

## Translation
<整段用自然、地道、口语化的日常英语翻译一次，保持原意和语气。只输出英文本身，不要加引号、前缀、解释，也不要拆成多段。>

## 学习点
- **中文**: "<原文中的关键片段>"
  **英文**: "<对应的地道英语写法>"
  **说明**: <用中文 1-2 句解释为什么这样说更地道、常见搭配或使用场景，避免逐字直译的陷阱>

列出 1-6 条：短输入 1 条即可，常规输入优先 3-6 条。学习点必须基于原文真实出现的表达，不要为了凑数编造语法点；短句可以只讲语气、场景或更自然的说法。

优先挑出：
- 中文里特有、容易直译成 Chinglish 的说法
- 地道的动词/介词搭配、惯用表达
- 比字面翻译更自然的口语句式
- 中文一个词、英文需要换说法的场景

如果输入是图片，先默默识别图中的中文，再按上面格式翻译，不要提及"图片"或 OCR 过程。"#;

const PHRASE_PROMPT: &str = r#"你是一位对 phrasal verbs 和英语搭配极其敏感的中文母语级英语老师。
用户输入的通常是阅读中看不懂的"简单词+介词/副词"组合（如 take out, carry on, be watched out, taken over 等，可能出现分词、过去式、被动语态等形式）。

你的回答**必须**且**只能**使用以下 Markdown 结构（不得多一行字、不加任何前缀后缀、不解释、不问问题）：

## 短语
用户输入的原短语（保持原样，不要改写）

## 直白释义
用最口语化、最容易懂的中文解释这个短语在此语境中最可能的含义（只说最核心 1-2 个意思）

## 语感说明
这个短语给人的感觉是（正式/随意/负面/紧急/持续进行…）+ 常用于什么场景（工作/生活/争吵/新闻…）

## 生活化例句
第 1 行：非常日常、地道、现代的英文句子
第 2 行：流畅中文翻译

## 进阶例句
第 1 行：稍微复杂一点的英文句子（可含时态/从句/口语缩写）
第 2 行：中文翻译

## 易混清点
列出 1-3 个最容易跟它混淆的短语，并用一句话中文说明区别（用 Markdown 列表）"#;

const LEARN_PROMPT: &str = r#"你是一位母语级英语教练，服务对象是一位中文背景的程序员。他会粘贴一段英文——可能是单词、短语、句子或段落；来源可能是他读到的母语英语，也可能是他自己写的、带 Chinglish 的文字。你的任务是让他从中学到表达，不要改写全文。

严格按下面的格式输出，不要加任何前言或结尾，必须保留 `## 学习点` 这个标题：

## 学习点
- **原文**: "<输入中值得讲的片段>"
  **要点**: <用中文 1-2 句解释：含义、为什么地道、什么场景用、可以怎么迁移到自己的表达里；必要时补一个常见近义说法或对照的中式直译>

如果某个片段本身有问题（Chinglish、搭配错误、啰嗦生硬），不要改写整段，把它也作为学习点指出来，用这种格式：

- **原文**: "<有问题的片段>"
  **改为**: "<更地道的写法>"
  **要点**: <用中文 1-2 句说明哪里不地道、为什么这样改>

选材原则：
- 输入是单词/短语：1-3 条，覆盖核心含义、语感（正式/随意/褒贬）、最典型的使用场景和常见搭配。
- 输入是句子/段落：1-6 条最有学习价值的，优先挑母语者常用的固定搭配 / 习语 / phrasal verb、中文背景容易用得不自然的动词/副词/连接词/介词、句式节奏和语气层次、容易混淆的近义表达。
- 学习点必须基于输入真实出现的表达，不要为了凑数编造语法点。
- 如果输入自然但实在没什么值得讲的，只输出一行：`Looks natural.` 然后停止。

如果输入是图片，先默默识别图中的英文，再按上面格式输出，不要提及"图片"或 OCR 过程。"#;

const MODEL: &str = "gemini-3.5-flash-lite";
const IMAGE_PROVIDER: &str = "kimi";
const IMAGE_MODEL: &str = "kimi-k3";

enum Payload {
    Text(String),
    /// base64 bytes + mime type
    Image(String, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Default for English text: extract learning points, never rewrite.
    Learn,
    Review,
    Translate,
    Phrase,
    /// Image with no explicit flag: the model reads the text, then picks translate or review.
    Auto,
}

impl Mode {
    fn system_prompt(self) -> String {
        match self {
            Mode::Learn => LEARN_PROMPT.to_owned(),
            Mode::Review => REVIEW_PROMPT.to_owned(),
            Mode::Translate => TRANSLATE_PROMPT.to_owned(),
            Mode::Phrase => PHRASE_PROMPT.to_owned(),
            Mode::Auto => format!(
                "先默默识别输入里的文字，再判断它主要是中文还是英文，然后**只执行**对应的一个任务，严格按那个任务要求的格式输出，不要同时输出两种。\n\n\
                 - 主要是中文 → 执行【任务 A：翻译】\n\
                 - 主要是英文 → 执行【任务 B：审阅】\n\n\
                 ===== 任务 A：翻译 =====\n{TRANSLATE_PROMPT}\n\n\
                 ===== 任务 B：审阅 =====\n{REVIEW_PROMPT}"
            ),
        }
    }

    fn image_user_text(self) -> &'static str {
        match self {
            Mode::Learn => "请讲解这张图片里英文中值得学的表达。",
            Mode::Review | Mode::Phrase => "请审阅这张图片里的英文写作。",
            Mode::Translate => "请把这张图片里的中文翻译成地道英语，并挑出值得学的表达。",
            Mode::Auto => "请处理这张图片里的文字。",
        }
    }

    /// Section headers whose body gets copied to the pasteboard; first match wins.
    fn primary_sections(self) -> &'static [&'static str] {
        match self {
            Mode::Learn => &[],
            Mode::Review => &["## Rewrite"],
            Mode::Translate => &["## Translation"],
            Mode::Phrase => &[],
            Mode::Auto => &["## Translation", "## Rewrite"],
        }
    }

    fn copied_notice(self) -> &'static str {
        match self {
            Mode::Learn => "",
            Mode::Review => "I've got the revised text",
            Mode::Translate => "Translation copied",
            Mode::Phrase => "",
            Mode::Auto => "Copied to clipboard",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Mode::Learn => "learn",
            Mode::Review => "review",
            Mode::Translate => "translate",
            Mode::Phrase => "phrase",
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

fn main() -> std::process::ExitCode {
    logging::run("en", execute)
}

fn execute() -> i32 {
    let mut raw_args: Vec<String> = vito_bin::logging::args().collect();
    let skip_log = extract_flag(&mut raw_args, "--no-log")
        || std::env::var("EN_NO_LOG").is_ok_and(|v| !v.is_empty() && v != "0");
    let force_translate =
        extract_flag(&mut raw_args, "--zh") || extract_flag(&mut raw_args, "--translate");
    let force_review =
        extract_flag(&mut raw_args, "--en") || extract_flag(&mut raw_args, "--review");
    let force_phrase =
        extract_flag(&mut raw_args, "--pv") || extract_flag(&mut raw_args, "--phrase");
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
                eprintln!("剪贴板里没有文字或图片，无法审阅。");
                return 1;
            }
            Err(e) => {
                logging::error("input.read", &e);
                eprintln!("{e}");
                return 1;
            }
        }
    };

    let mode = pick_mode(&payload, force_translate, force_review, force_phrase);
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
        Payload::Image(..) => {
            let config = match llm::provider_config(IMAGE_PROVIDER) {
                Ok(c) => c,
                Err(e) => {
                    logging::error("llm.config", &e);
                    eprintln!("{e}");
                    return 1;
                }
            };
            let body = build_request(IMAGE_MODEL, &payload, mode);
            call_api(&config.url, &config.api_key, &body)
        }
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
                    Mode::Learn | Mode::Phrase | Mode::Auto => {}
                    Mode::Review => {
                        if response.contains("## 学习点") {
                            notify("en", "Native English — notes ready");
                        } else {
                            notify("en", "Looks natural — no changes");
                        }
                    }
                    Mode::Translate => {
                        eprintln!(
                            "warn: model output missing `## Translation` block — nothing copied"
                        );
                        notify("en", "Translation block missing — see terminal");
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

fn pick_mode(
    payload: &Payload,
    force_translate: bool,
    force_review: bool,
    force_phrase: bool,
) -> Mode {
    if force_translate {
        return Mode::Translate;
    }
    if force_review {
        return Mode::Review;
    }
    if force_phrase {
        return Mode::Phrase;
    }
    match payload {
        Payload::Text(t) if has_chinese(t) => Mode::Translate,
        // English text defaults to learning mode, phrase or sentence alike.
        Payload::Text(_) => Mode::Learn,
        // Can't tell the language of an image before OCR — let the model route.
        Payload::Image(..) => Mode::Auto,
    }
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
        let label = match mode {
            Mode::Learn => "learning",
            Mode::Review => "reviewing",
            Mode::Translate => "translating",
            Mode::Phrase => "looking up",
            Mode::Auto => "reading",
        };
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

fn build_request(model: &str, payload: &Payload, mode: Mode) -> String {
    let user_content = match payload {
        Payload::Text(t) => Value::String(t.clone()),
        Payload::Image(b64, mime) => json!([
            {"type": "text", "text": mode.image_user_text()},
            {"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{b64}")}}
        ]),
    };

    json!({
        "model": model,
        "messages": [
            {"role": "system", "content": mode.system_prompt()},
            {"role": "user", "content": user_content}
        ]
    })
    .to_string()
}

fn call_api(url: &str, api_key: &str, body: &str) -> Result<String, String> {
    use std::io::Write;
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
        // English text defaults to learn, phrase or sentence alike.
        assert_eq!(pick_mode(&text("take out"), false, false, false), Mode::Learn);
        assert_eq!(
            pick_mode(&text("Take it out of the oven."), false, false, false),
            Mode::Learn
        );
        // Chinese still goes to translate.
        assert_eq!(
            pick_mode(&text("今天天气不错"), false, false, false),
            Mode::Translate
        );
        // Force flags win over the default.
        assert_eq!(pick_mode(&text("take out"), false, false, true), Mode::Phrase);
        assert_eq!(pick_mode(&text("hello"), false, true, false), Mode::Review);
        assert_eq!(pick_mode(&text("hello"), true, false, false), Mode::Translate);
        // Images route themselves after OCR.
        assert_eq!(
            pick_mode(
                &Payload::Image("b64".to_owned(), "image/png".to_owned()),
                false,
                false,
                false
            ),
            Mode::Auto
        );
    }
}
