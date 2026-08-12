//! Auto-routing entry: zh -> translate, short en -> word, en sentence -> rewrite, image -> model routes.
fn main() -> std::process::ExitCode {
    vito_bin::en_core::main("en", None)
}
