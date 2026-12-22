//! One request, two components, one caller-owned sink.
use pack_log::{Field, Format, Level, Logger};

fn main() {
    let context = [Field::Uint("request_id", 17)];
    let log = Logger::new(Level::Info, Format::Json, "orders").with(&context);
    let mut out = Vec::new();
    assert!(!log.enabled(Level::Debug));
    log.log(
        &mut out,
        Level::Info,
        100,
        "accepted",
        &[Field::Bool("retry", false)],
    )
    .unwrap();
    log.component("db")
        .log(
            &mut out,
            Level::Warn,
            135,
            "rolled back",
            &[Field::Int("change", -2), Field::Secret("customer")],
        )
        .unwrap();
    let lines = String::from_utf8(out).unwrap();
    assert!(lines.contains("\"customer\":\"[redacted]\""));
    print!("{}", lines);
}
