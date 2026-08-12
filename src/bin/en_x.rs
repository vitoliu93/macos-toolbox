//! zh -> en expression finding: 这个意思母语者会怎么说.
fn main() -> std::process::ExitCode {
    vito_bin::en_core::main("en_x", Some(vito_bin::en_core::Mode::Expr))
}
