use pack_telemetry::{Http, Registry};

fn main() {
    let mut registry = Registry::new(8).unwrap();
    registry.add("completed", 1);
    registry.set("queued", 0);
    registry.http(Http::new(b"GET", "/notes/:id", 200), 10, 135);
    print!("{}", registry.prometheus());
}
