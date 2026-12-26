use super::*;

#[test]
fn full_registry_keeps_existing_series_and_snapshot_is_detached() {
    let mut r = Registry::new(2).unwrap();
    assert!(r.add("jobs", u64::MAX));
    assert!(r.set("active", 3));
    let old = r.snapshot();
    assert!(!r.add("third", 1));
    assert!(!r.add("active", 1));
    assert!(r.set("active", -1));
    assert!(r.add("jobs", 1));
    assert_eq!(old.series[1].value, Value::Gauge(3));
    assert_eq!(r.snapshot().series[1].value, Value::Gauge(-1));
    assert_eq!(r.snapshot().series[0].value, Value::Counter(u64::MAX));
    assert_eq!(r.snapshot().dropped, 2);
}

#[test]
fn elapsed_boundaries_and_label_safety() {
    let mut r = Registry::new(4).unwrap();
    let h = Http::new(b"SECRET", "/notes?SECRET", 503);
    assert!(r.http(h, 7, 107));
    assert!(r.http(h, 7, 10000008));
    assert!(!r.http(h, 10, 9));
    assert!(!r.add("bad\nname", 1));
    assert!(r.observe_us("db", 101));
    assert!(r.http(Http::new(b"GET", "/notes/:id", 200), 0, 0));
    let text = r.prometheus();
    assert!(!text.contains("SECRET"));
    assert_eq!(text.matches("# TYPE pack_duration_http_server_duration").count(), 1);
    assert!(text.contains("method=\"OTHER\",route=\"unmatched\",status=\"5xx\",le=\"100\"} 1\n"));
    assert!(text.contains("le=\"+Inf\"} 2\n"));
    assert!(text.contains("status=\"5xx\"} 10000101\n"));
    assert!(text.contains("pack_duration_db_microseconds_bucket{le=\"100\"} 0\n"));
}
