use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Output};
use vito_bin::llm;

const X_GUEST_ACTIVATE_URL: &str = "https://api.x.com/1.1/guest/activate.json";
const X_API_ORIGIN: &str = "https://x.com/i/api/graphql";
const X_WEB_BOOTSTRAP_URL: &str = "https://x.com/";
const X_USER_AGENT: &str = "Mozilla/5.0";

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

    let url = positional.first().ok_or_else(|| {
        "Error: URL is required. Usage: reader <url> [output_filename]".to_owned()
    })?;

    Ok(CliArgs {
        url: url.clone(),
        output_filename: positional.get(1).cloned(),
    })
}

fn fetch_content(url: &str, output_filename: Option<&str>) -> Result<(String, String), String> {
    if let Some(status_id) = x_status_id(url) {
        if let Some(article) = fetch_x_article(status_id)? {
            let filename = match output_filename {
                Some(name) => format!("{name}.md"),
                None => filename_for_content(&article.title, &article.plain_text),
            };
            return Ok((filename, article.to_markdown()));
        }
    }

    match output_filename {
        Some(name) => fetch_markdown(url, name),
        None => fetch_json_and_derive_filename(url),
    }
}

fn fetch_markdown(url: &str, filename: &str) -> Result<(String, String), String> {
    let mut cmd = Command::new("curl");
    cmd.arg("-sS");
    if let Ok(key) = std::env::var("JINA_API_KEY") {
        cmd.arg("-H").arg(format!("Authorization: Bearer {key}"));
    }
    let output = cmd
        .arg(format!("https://r.jina.ai/{}", url))
        .output()
        .map_err(|err| format!("Error: failed to call curl: {err}"))?;

    ensure_curl_success(output.status.success(), &output, "request")?;

    let content = String::from_utf8_lossy(&output.stdout).to_string();
    let full_filename = format!("{}.md", filename);
    Ok((full_filename, content))
}

fn fetch_json_and_derive_filename(url: &str) -> Result<(String, String), String> {
    let mut cmd = Command::new("curl");
    cmd.arg("-sS");
    if let Ok(key) = std::env::var("JINA_API_KEY") {
        cmd.arg("-H").arg(format!("Authorization: Bearer {key}"));
    }
    let output = cmd
        .arg("-H")
        .arg("Accept: application/json")
        .arg(format!("https://r.jina.ai/{}", url))
        .output()
        .map_err(|err| format!("Error: failed to call curl: {err}"))?;

    ensure_curl_success(output.status.success(), &output, "request")?;

    let body = String::from_utf8_lossy(&output.stdout).to_string();
    let json: Value =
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

    let filename = filename_for_content(title, content);
    Ok((filename, content.to_string()))
}

struct XArticle {
    title: String,
    plain_text: String,
}

impl XArticle {
    fn to_markdown(&self) -> String {
        let body = self
            .plain_text
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n\n");
        format!("# {}\n\n{}\n", self.title.trim(), body.trim())
    }
}

struct XWebConfig {
    bearer_token: String,
    query_id: String,
}

fn fetch_x_article(status_id: &str) -> Result<Option<XArticle>, String> {
    let config = fetch_x_web_config()?;
    let guest_token = activate_x_guest_token(&config.bearer_token)?;
    let response = fetch_x_status_json(status_id, &config, &guest_token)?;
    parse_x_article_response(&response)
}

fn fetch_x_web_config() -> Result<XWebConfig, String> {
    let page = curl_text(
        Command::new("curl")
            .arg("-sS")
            .arg("--fail-with-body")
            .arg("-L")
            .arg("-A")
            .arg(X_USER_AGENT)
            .arg(X_WEB_BOOTSTRAP_URL),
        "fetch X web bootstrap",
    )?;
    let main_bundle_url = extract_x_main_bundle_url(&page)
        .ok_or_else(|| "Error: X page did not expose its main web bundle".to_owned())?;
    let main_bundle = curl_text(
        Command::new("curl")
            .arg("-sS")
            .arg("--fail-with-body")
            .arg("-L")
            .arg("-A")
            .arg(X_USER_AGENT)
            .arg(main_bundle_url),
        "fetch X web bundle",
    )?;

    let bearer_token = extract_x_bearer_token(&main_bundle)
        .ok_or_else(|| "Error: failed to discover X web bearer token".to_owned())?;
    let query_id = extract_graphql_query_id(&main_bundle, "TweetResultByRestId")
        .ok_or_else(|| "Error: failed to discover X TweetResultByRestId query ID".to_owned())?;

    Ok(XWebConfig {
        bearer_token,
        query_id,
    })
}

fn activate_x_guest_token(bearer_token: &str) -> Result<String, String> {
    let body = curl_text(
        Command::new("curl")
            .arg("-sS")
            .arg("--fail-with-body")
            .arg("-X")
            .arg("POST")
            .arg(X_GUEST_ACTIVATE_URL)
            .arg("-H")
            .arg(format!("Authorization: {bearer_token}")),
        "activate X guest session",
    )?;
    let value: Value = serde_json::from_str(&body)
        .map_err(|err| format!("Error: invalid X guest response: {err}"))?;
    value
        .get("guest_token")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "Error: X guest response did not contain a guest token".to_owned())
}

fn fetch_x_status_json(
    status_id: &str,
    config: &XWebConfig,
    guest_token: &str,
) -> Result<String, String> {
    let variables = json!({
        "tweetId": status_id,
        "withCommunity": false,
        "includePromotedContent": false,
        "withVoice": false
    })
    .to_string();
    let features = json!({
        "responsive_web_twitter_article_tweet_consumption_enabled": true,
        "articles_preview_enabled": true,
        "longform_notetweets_consumption_enabled": true,
        "longform_notetweets_rich_text_read_enabled": true,
        "longform_notetweets_inline_media_enabled": true
    })
    .to_string();
    let field_toggles = json!({
        "withPayments": false,
        "withAuxiliaryUserLabels": false,
        "withArticleRichContentState": true,
        "withArticlePlainText": true,
        "withArticleSummaryText": true,
        "withArticleVoiceOver": false,
        "withGrokAnalyze": false,
        "withDisallowedReplyControls": false
    })
    .to_string();
    let endpoint = format!("{}/{}/TweetResultByRestId", X_API_ORIGIN, config.query_id);

    curl_text(
        Command::new("curl")
            .arg("-sS")
            .arg("--fail-with-body")
            .arg("--get")
            .arg(endpoint)
            .arg("--data-urlencode")
            .arg(format!("variables={variables}"))
            .arg("--data-urlencode")
            .arg(format!("features={features}"))
            .arg("--data-urlencode")
            .arg(format!("fieldToggles={field_toggles}"))
            .arg("-H")
            .arg(format!("Authorization: {}", config.bearer_token))
            .arg("-H")
            .arg(format!("x-guest-token: {guest_token}"))
            .arg("-H")
            .arg("x-twitter-active-user: yes")
            .arg("-H")
            .arg("x-twitter-client-language: en"),
        "fetch X post",
    )
}

fn parse_x_article_response(body: &str) -> Result<Option<XArticle>, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|err| format!("Error: invalid X response: {err}"))?;

    if let Some(errors) = value.get("errors") {
        return Err(format!("Error: X GraphQL returned errors: {errors}"));
    }

    let result = value
        .pointer("/data/tweetResult/result")
        .ok_or_else(|| "Error: X response did not contain a post result".to_owned())?;
    let tweet =
        if result.get("__typename").and_then(Value::as_str) == Some("TweetWithVisibilityResults") {
            result
                .get("tweet")
                .ok_or_else(|| "Error: X visibility result did not contain a post".to_owned())?
        } else {
            result
        };

    let Some(article) = tweet.pointer("/article/article_results/result") else {
        return Ok(None);
    };
    let title = article
        .get("title")
        .and_then(Value::as_str)
        .filter(|title| !title.trim().is_empty())
        .ok_or_else(|| "Error: X Article response did not contain a title".to_owned())?;
    let plain_text = article
        .get("plain_text")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| "Error: X Article response did not contain the full text".to_owned())?;

    Ok(Some(XArticle {
        title: title.to_owned(),
        plain_text: plain_text.to_owned(),
    }))
}

fn curl_text(command: &mut Command, operation: &str) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|err| format!("Error: failed to {operation}: {err}"))?;
    ensure_curl_success(output.status.success(), &output, operation)?;
    String::from_utf8(output.stdout)
        .map_err(|err| format!("Error: {operation} returned invalid UTF-8: {err}"))
}

fn ensure_curl_success(success: bool, output: &Output, operation: &str) -> Result<(), String> {
    if success {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let body = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let detail = if !stderr.is_empty() {
        stderr
    } else if !body.is_empty() {
        body
    } else {
        "request failed".to_owned()
    };
    Err(format!("Error: failed to {operation}: {detail}"))
}

fn x_status_id(url: &str) -> Option<&str> {
    let without_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let (host, path) = without_scheme.split_once('/')?;
    let host = host.to_ascii_lowercase();
    if !matches!(
        host.as_str(),
        "x.com" | "www.x.com" | "twitter.com" | "www.twitter.com" | "mobile.twitter.com"
    ) {
        return None;
    }

    let parts: Vec<&str> = path.split('/').collect();
    parts.windows(2).find_map(|pair| {
        if pair[0] != "status" {
            return None;
        }
        let id = pair[1].split(['?', '#']).next()?;
        (!id.is_empty() && id.chars().all(|c| c.is_ascii_digit())).then_some(id)
    })
}

fn extract_x_main_bundle_url(page: &str) -> Option<String> {
    const MARKER: &str = "responsive-web/client-web/main.";
    let marker_start = page.find(MARKER)?;
    let start = page[..marker_start].rfind(['"', '\''])? + 1;
    let suffix = &page[marker_start..];
    let end = marker_start + suffix.find(".js")? + 3;
    let url = &page[start..end];

    if url.starts_with("https://") {
        Some(url.to_owned())
    } else if url.starts_with("//") {
        Some(format!("https:{url}"))
    } else {
        None
    }
}

fn extract_x_bearer_token(bundle: &str) -> Option<String> {
    let start = bundle.find("Bearer ")?;
    let token = bundle[start..].split(['"', '\'', '\\']).next()?.trim();
    (token.len() > 50).then(|| token.to_owned())
}

fn extract_graphql_query_id(bundle: &str, operation_name: &str) -> Option<String> {
    let marker = format!("operationName:\"{operation_name}\"");
    let operation_start = bundle.find(&marker)?;
    let prefix = &bundle[..operation_start];
    let query_marker = "queryId:\"";
    let query_start = prefix.rfind(query_marker)? + query_marker.len();
    let query_id = prefix[query_start..].split('"').next()?;
    (!query_id.is_empty()).then(|| query_id.to_owned())
}

fn filename_for_content(title: &str, content: &str) -> String {
    let tentative_filename = title_to_filename(title);
    let effective_title = if tentative_filename.len() > 60 {
        let context: String = content.chars().take(500).collect();
        let user_prompt = format!("{}\n\n{}", title, context);
        let system_prompt = "Output ONLY a short title that captures the core topic. Use the same language as the content. Keep it under 25 characters total. No quotes, no punctuation, no explanation.";
        let raw = match llm::invoke_with_model(
            "gemini",
            "models/gemini-3.1-flash-lite-preview",
            &user_prompt,
            system_prompt,
        ) {
            Ok(summary) => summary.trim().to_owned(),
            Err(_) => title.chars().take(25).collect(),
        };
        // hard cap regardless of LLM output
        raw.chars().take(25).collect()
    } else {
        title.to_owned()
    };

    title_to_filename(&effective_title)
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

#[cfg(test)]
mod tests {
    use super::{
        extract_graphql_query_id, extract_x_bearer_token, extract_x_main_bundle_url,
        parse_x_article_response, x_status_id,
    };

    #[test]
    fn parses_x_and_twitter_status_ids() {
        assert_eq!(
            x_status_id("https://x.com/satyanadella/status/2066182223213293753"),
            Some("2066182223213293753")
        );
        assert_eq!(
            x_status_id("https://twitter.com/user/status/12345?ref=home"),
            Some("12345")
        );
        assert_eq!(x_status_id("https://example.com/user/status/12345"), None);
        assert_eq!(x_status_id("https://x.com/user/status/not-a-number"), None);
    }

    #[test]
    fn extracts_x_web_bootstrap_values() {
        let page =
            r#"<script src="//abs.twimg.com/responsive-web/client-web/main.abc123.js"></script>"#;
        assert_eq!(
            extract_x_main_bundle_url(page).as_deref(),
            Some("https://abs.twimg.com/responsive-web/client-web/main.abc123.js")
        );

        let bundle = r#"a=()=>"Bearer AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",b={queryId:"query-123",operationName:"TweetResultByRestId"}"#;
        assert_eq!(
            extract_x_bearer_token(bundle).as_deref(),
            Some("Bearer AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")
        );
        assert_eq!(
            extract_graphql_query_id(bundle, "TweetResultByRestId").as_deref(),
            Some("query-123")
        );
    }

    #[test]
    fn parses_article_content() {
        let body = r#"{
            "data": {
                "tweetResult": {
                    "result": {
                        "__typename": "Tweet",
                        "article": {
                            "article_results": {
                                "result": {
                                    "title": "Article title",
                                    "plain_text": "First paragraph.\nSecond paragraph."
                                }
                            }
                        }
                    }
                }
            }
        }"#;
        let article = parse_x_article_response(body).unwrap().unwrap();
        assert_eq!(article.title, "Article title");
        assert_eq!(
            article.to_markdown(),
            "# Article title\n\nFirst paragraph.\n\nSecond paragraph.\n"
        );
    }

    #[test]
    fn parses_visibility_wrapped_article() {
        let body = r#"{
            "data": {
                "tweetResult": {
                    "result": {
                        "__typename": "TweetWithVisibilityResults",
                        "tweet": {
                            "article": {
                                "article_results": {
                                    "result": {
                                        "title": "Wrapped",
                                        "plain_text": "Body"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }"#;
        assert_eq!(
            parse_x_article_response(body).unwrap().unwrap().title,
            "Wrapped"
        );
    }

    #[test]
    fn returns_none_for_regular_post() {
        let body = r#"{
            "data": {
                "tweetResult": {
                    "result": {
                        "__typename": "Tweet",
                        "legacy": {"full_text": "regular post"}
                    }
                }
            }
        }"#;
        assert!(parse_x_article_response(body).unwrap().is_none());
    }

    #[test]
    fn rejects_incomplete_article_response() {
        let body = r#"{
            "data": {
                "tweetResult": {
                    "result": {
                        "__typename": "Tweet",
                        "article": {
                            "article_results": {
                                "result": {"title": "Missing body"}
                            }
                        }
                    }
                }
            }
        }"#;
        assert!(parse_x_article_response(body).is_err());
    }
}
