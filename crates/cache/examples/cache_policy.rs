//! Exercise the shared cache against a manual monotonic clock.
use pack_cache::{Cache, Error};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let tick = Arc::new(AtomicUsize::new(0));
    let clock = tick.clone();
    let start = Instant::now();
    let cache = Cache::with_clock(2, 6, Duration::from_secs(5), move || {
        start + Duration::from_secs(clock.load(Ordering::Relaxed) as u64)
    })
    .unwrap();

    cache.put("a", b"1").unwrap();
    cache.put("b", b"2").unwrap();
    tick.store(4, Ordering::Relaxed);
    assert_eq!(cache.get("a").unwrap(), Some(vec![b'1']));
    cache.put("c", b"3").unwrap();
    assert_eq!(cache.get("b").unwrap(), None);
    tick.store(5, Ordering::Relaxed);
    assert_eq!(cache.get("a").unwrap(), None);
    assert_eq!(cache.put("c", b"123456"), Err(Error::TooLarge));
    assert_eq!(cache.get("c").unwrap(), Some(vec![b'3']));
    cache.put("d", b"12345").unwrap();
    assert_eq!(cache.get("c").unwrap(), None);
    cache.delete("d").unwrap();
    assert_eq!(cache.get("d").unwrap(), None);
    let shared = Arc::new(Cache::new(2, 6, Duration::from_secs(60)).unwrap());
    let writer = shared.clone();
    std::thread::spawn(move || writer.put("x", b"v").unwrap())
        .join()
        .unwrap();
    assert_eq!(shared.get("x").unwrap(), Some(vec![b'v']));
    shared.clear().unwrap();
    assert_eq!(shared.get("x").unwrap(), None);
    println!("Cache entry, payload, expiry and invalidation checks passed.");
}
