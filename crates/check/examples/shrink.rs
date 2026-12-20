use pack_check::{
    assert_bytes, check, check_bytes, check_text, replay, replay_text, Config, I64Range,
};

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

    let report = check_bytes(config, |bytes: &[u8]| {
        let expected = if bytes.len() < 2 { bytes } else { &bytes[..1] };
        assert_bytes(expected, bytes)
    })
    .expect_err("the faulty byte assertion should fail");
    assert_eq!(
        (
            report.mismatch.offset,
            report.mismatch.expected,
            report.mismatch.actual
        ),
        (1, None, Some(0))
    );
    assert_eq!(
        replay(report.config, report.failure.case),
        Some(report.failure.original)
    );
    println!(
        "seed {} case {} first byte difference at {} expected {:?} got {:?}",
        report.config.seed,
        report.failure.case,
        report.mismatch.offset,
        report.mismatch.expected,
        report.mismatch.actual
    );

    let signed = I64Range::new(-128, 127).unwrap();
    let integer = signed.check(config, |value| value > -17).unwrap_err();
    assert_eq!(integer.shrunk, -17);
    assert_eq!(signed.replay(config, integer.case), Some(integer.original));
    let text = check_text(config, |value: &str| value.len() < 3).unwrap_err();
    assert_eq!(text.shrunk.as_str(), "   ");
    assert_eq!(replay_text(config, text.case), Some(text.original));
}
