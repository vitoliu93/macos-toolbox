use std::io::{self, IsTerminal, Read};

pub fn has_chinese(text: &str) -> bool {
    text.chars()
        .any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch))
}

pub fn read_input(arg: Option<&str>) -> Result<String, String> {
    if let Some(value) = arg {
        return Ok(value.to_owned());
    }

    if std::io::stdin().is_terminal() {
        return Err("Error: no input. Provide an argument or pipe data.".to_owned());
    }

    let mut buffer = String::new();
    io::stdin()
        .read_to_string(&mut buffer)
        .map_err(|err| format!("Error: failed to read stdin: {err}"))?;
    Ok(buffer)
}

pub fn classify(text: &str) -> &'static str {
    if has_chinese(text) { "zh" } else { "other" }
}
#[cfg(test)]
mod tests {
    use super::{classify, has_chinese};

    #[test]
    fn detects_chinese() {
        assert!(has_chinese("你好"));
        assert_eq!(classify("Hello 你好"), "zh");
    }

    #[test]
    fn detects_other() {
        assert!(!has_chinese("Hello world"));
        assert_eq!(classify("Hello world"), "other");
    }
}
