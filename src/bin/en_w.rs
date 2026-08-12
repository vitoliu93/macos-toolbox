//! Word / phrase lookup: 释义、背景、发音（IPA + say 读一遍）、常见搭配.
fn main() -> std::process::ExitCode {
    vito_bin::en_core::main("en_w", Some(vito_bin::en_core::Mode::Word))
}
