use pack_check::{check, replay, Config};

fn accepts(bytes: &[u8]) -> bool {
    bytes.len() < 2 || bytes[0] < 3
}

fn main() {
    let config = Config {
        seed: 42,
        cases: 16,
        max_len: 8,
        max_shrink_attempts: 1024,
    };
    let failure = check(config, accepts).expect_err("the faulty property should fail");
    assert_eq!(replay(config, failure.case), Some(failure.original));
    assert_eq!(failure.shrunk, vec![3, 0]);
    assert!(!accepts(&failure.shrunk));
    println!(
        "seed {} case {} shrank to {:?} in {} attempts",
        failure.seed, failure.case, failure.shrunk, failure.shrink_attempts
    );
}
