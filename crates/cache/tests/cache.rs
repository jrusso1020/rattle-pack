use pack_cache::{Cache, Error};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(10);

#[test]
fn expiry_precedes_eviction_and_only_writes_reset_age() -> Result<(), Error> {
    let start = Instant::now();
    let tick = Arc::new(AtomicUsize::new(0));
    let clock = tick.clone();
    let cache = Cache::with_clock(2, 20, TTL, move || {
        start + Duration::from_secs(clock.load(Ordering::Relaxed) as u64)
    })?;
    cache.put("a", b"1")?;
    cache.put("b", b"1")?;
    tick.store(9, Ordering::Relaxed);
    cache.put("b", b"2")?;
    assert_eq!(cache.get("a")?, Some(vec![b'1']));
    tick.store(10, Ordering::Relaxed);
    cache.put("c", b"3")?;
    assert_eq!(cache.get("a")?, None);
    assert_eq!(cache.get("b")?, Some(vec![b'2']));
    tick.store(19, Ordering::Relaxed);
    assert_eq!(cache.get("b")?, None);
    Ok(())
}

#[test]
fn enforce_both_limits_and_preserve_hits_on_rejection() -> Result<(), Error> {
    for limits in [(0, 1, TTL), (1, 0, TTL), (1, 1, Duration::ZERO)] {
        assert!(matches!(
            Cache::new(limits.0, limits.1, limits.2),
            Err(Error::InvalidLimits)
        ));
    }
    let cache = Cache::new(2, 5, TTL)?;
    cache.put("", b"")?;
    cache.put("b", b"1")?;
    assert_eq!(cache.get("")?, Some(vec![]));
    cache.put("c", b"2")?;
    assert_eq!(cache.get("b")?, None);
    assert_eq!(cache.put("c", b"12345"), Err(Error::TooLarge));
    assert_eq!(cache.put("茶茶", b""), Err(Error::TooLarge));
    assert_eq!(cache.get("c")?, Some(vec![b'2']));
    cache.put("d", b"3")?;
    cache.put("茶", b"12")?;
    assert_eq!(cache.get("d")?, None);
    assert_eq!(cache.get("")?, None);
    assert_eq!(cache.get("c")?, None);
    assert_eq!(cache.get("茶")?, Some(b"12".to_vec()));
    Ok(())
}

#[test]
fn share_and_invalidate() -> Result<(), Error> {
    let cache = Cache::new(8, 32, TTL)?;
    std::thread::scope(|scope| {
        for key in ["a", "b", "c", "d"] {
            let shared = &cache;
            scope.spawn(move || shared.put(key, b"v").unwrap());
        }
    });
    cache.delete("a")?;
    cache.delete("a")?;
    assert_eq!(cache.get("a")?, None);
    assert_eq!(cache.get("b")?, Some(vec![b'v']));
    cache.clear()?;
    assert_eq!(cache.get("b")?, None);
    Ok(())
}
