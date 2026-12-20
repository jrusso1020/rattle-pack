// Rattle accepts a u8 status directly. Rust expects the ExitCode wrapper.
#[path = "src/main.rs"]
mod demo;

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(demo::main())
}
