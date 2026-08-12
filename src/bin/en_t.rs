//! zh -> en translation: 译文、语法拆解、语句分析（固定搭配、俚语）.
fn main() -> std::process::ExitCode {
    vito_bin::en_core::main("en_t", Some(vito_bin::en_core::Mode::Translate))
}
