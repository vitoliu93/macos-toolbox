//! en -> en rewrite: 改写自己的英语，指出中式英语错误；母语输入只出学习点.
fn main() -> std::process::ExitCode {
    vito_bin::en_core::main("en_r", Some(vito_bin::en_core::Mode::Rewrite))
}
