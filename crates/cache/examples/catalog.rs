//! Cache public product descriptions by catalog and product ID.
use pack_cache::Cache;
use std::{fs, io, path::Path, time::Duration};

fn description(cache: &Cache, root: &Path, catalog: u64, product: u64) -> io::Result<Vec<u8>> {
    let key = format!("{catalog}/{product}.txt");
    if let Ok(Some(bytes)) = cache.get(&key) {
        return Ok(bytes);
    }
    // Cache failures are optional. Source failures must reach the caller.
    let bytes = fs::read(root.join(&key))?;
    let _ = cache.put(&key, &bytes);
    Ok(bytes)
}

fn main() -> io::Result<()> {
    let cache = Cache::new(128, 256 * 1024, Duration::from_secs(30)).unwrap();
    let root = std::env::temp_dir().join(format!("pack-cache-{}", std::process::id()));
    fs::create_dir(&root)?;
    fs::create_dir(root.join("7"))?;
    let file = root.join("7/42.txt");
    fs::write(&file, "Blue mug")?;
    assert_eq!(description(&cache, &root, 7, 42)?, b"Blue mug");
    fs::write(&file, "Green mug")?;
    assert_eq!(description(&cache, &root, 7, 42)?, b"Blue mug");
    cache.delete("7/42.txt").unwrap();
    assert_eq!(description(&cache, &root, 7, 42)?, b"Green mug");
    assert_eq!(
        description(&cache, &root, 7, 43).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    fs::remove_file(file)?;
    fs::remove_dir(root.join("7"))?;
    fs::remove_dir(root)?;
    println!("Catalog hit, refresh after invalidation and missing product checked.");
    Ok(())
}
