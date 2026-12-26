use pack_config::{Config, Error, Key, Secret};

#[derive(Debug)]
struct Settings {
    workers: u8,
    trace: bool,
    token: Secret,
}

fn main() -> Result<(), Error> {
    let path = std::env::var_os("DEMO_FILE").map(std::path::PathBuf::from);
    let input = Config::load(
        &[
            Key::Public("DEMO_WORKERS"),
            Key::Public("DEMO_TRACE"),
            Key::Secret("DEMO_TOKEN"),
        ],
        path.as_deref(),
    )?;
    let settings = Settings {
        workers: input.bounded("DEMO_WORKERS", Some(2), 1, 8)?,
        trace: input.value("DEMO_TRACE", Some(false))?,
        token: input.secret("DEMO_TOKEN")?,
    };
    println!(
        "workers={} trace={} token={:?}",
        settings.workers, settings.trace, settings.token
    );
    Ok(())
}
