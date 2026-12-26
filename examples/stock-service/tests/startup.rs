use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn invalid_environment_overlay_exits_before_binding() {
    let path = std::env::temp_dir().join(format!("stock-{}.conf", std::process::id()));
    let mut file = std::fs::File::create_new(&path).unwrap();
    writeln!(file, "STOCK_DB_PORT=5432").unwrap();
    drop(file);
    let mut child = Command::new(env!("CARGO_BIN_EXE_pack-stock-service"))
        .env_clear()
        .env("STOCK_CONFIG_FILE", &path)
        .env("STOCK_DB_PORT", "synthetic-private-input")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(5) {
            child.kill().unwrap();
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(
        output.stderr,
        b"configuration error: Invalid(\"STOCK_DB_PORT\")\n"
    );
}
