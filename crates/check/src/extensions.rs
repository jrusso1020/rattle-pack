use super::{case_seed, check, generate, shrink, verified, Config, Failure};
use std::cell::Cell;

/// The first difference, or the point where one sequence ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteMismatch {
    pub offset: usize,
    /// None if the expected sequence ended at the difference.
    pub expected: Option<u8>,
    /// None if the actual sequence ended at the difference.
    pub actual: Option<u8>,
    pub expected_len: usize,
    pub actual_len: usize,
}

/// Compare byte sequences and locate their first difference.
pub fn assert_bytes(expected: &[u8], actual: &[u8]) -> Result<(), ByteMismatch> {
    let offset = verified::common_prefix(expected, actual);
    if offset == expected.len() && offset == actual.len() {
        return Ok(());
    }
    Err(ByteMismatch {
        offset,
        expected: expected.get(offset).copied(),
        actual: actual.get(offset).copied(),
        expected_len: expected.len(),
        actual_len: actual.len(),
    })
}

/// The assertion failure on the shrunk bytes, with everything needed for replay.
#[derive(Debug, PartialEq, Eq)]
pub struct DiagnosticFailure {
    pub config: Config,
    pub failure: Failure,
    pub mismatch: ByteMismatch,
}

/// Check and shrink byte assertions. The diagnostic corresponds to the shrunk input.
///
/// The property should be deterministic. This uses the same corpus and attempt
/// budget as [check]. It retains the diagnostic when a failing candidate is
/// accepted, so no additional calls are needed.
pub fn check_bytes<F: Fn(&[u8]) -> Result<(), ByteMismatch>>(
    config: Config,
    property: F,
) -> Result<(), DiagnosticFailure> {
    let last_failure = Cell::new(None);
    match check(config, |bytes: &[u8]| match property(bytes) {
        Ok(()) => true,
        Err(mismatch) => {
            last_failure.set(Some(mismatch));
            false
        }
    }) {
        Ok(()) => Ok(()),
        Err(failure) => Err(DiagnosticFailure {
            config,
            failure,
            mismatch: last_failure.get().unwrap(),
        }),
    }
}

/// A generated counterexample, its simpler form and the replay settings.
#[derive(Debug, PartialEq, Eq)]
pub struct CaseFailure<T> {
    pub config: Config,
    /// Zero-based case index.
    pub case: u32,
    pub original: T,
    pub shrunk: T,
    pub shrink_attempts: u32,
}

/// Inclusive unsigned range. Construct with [U64Range::new].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct U64Range {
    min: u64,
    max: u64,
}

impl U64Range {
    /// Returns None for an inverted range.
    pub fn new(min: u64, max: u64) -> Option<Self> {
        if min > max {
            return None;
        }
        Some(Self { min, max })
    }

    /// Try the lower and upper boundary, then seeded values.
    ///
    /// Shrinking searches toward the lower boundary using the attempt budget.
    pub fn check<F: Fn(u64) -> bool>(
        self,
        config: Config,
        property: F,
    ) -> Result<(), CaseFailure<u64>> {
        check_ordered(config, self.min, self.max, self.min, property)
    }

    /// Regenerate the indicated case. Use the same range and configuration.
    pub fn replay(self, config: Config, case: u32) -> Option<u64> {
        if case >= config.cases {
            return None;
        }
        Some(ordered_case(
            config.seed,
            case,
            self.min,
            self.max,
            self.min,
        ))
    }
}

/// Inclusive signed range. Construct with [I64Range::new].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct I64Range {
    min: i64,
    max: i64,
}

impl I64Range {
    /// Returns None for an inverted range.
    pub fn new(min: i64, max: i64) -> Option<Self> {
        if min > max {
            return None;
        }
        Some(Self { min, max })
    }

    /// Try the lower and upper boundaries, then zero when it lies between them,
    /// then seeded values.
    ///
    /// Shrinking searches toward the nearest value to zero using the attempt budget.
    pub fn check<F: Fn(i64) -> bool>(
        self,
        config: Config,
        property: F,
    ) -> Result<(), CaseFailure<i64>> {
        let (min, max, target) = self.ordered();
        match check_ordered(config, min, max, target, |value| {
            property(decode_signed(value))
        }) {
            Ok(()) => Ok(()),
            Err(failure) => Err(CaseFailure {
                config,
                case: failure.case,
                original: decode_signed(failure.original),
                shrunk: decode_signed(failure.shrunk),
                shrink_attempts: failure.shrink_attempts,
            }),
        }
    }

    /// Regenerate the indicated case. Use the same range and configuration.
    pub fn replay(self, config: Config, case: u32) -> Option<i64> {
        if case >= config.cases {
            return None;
        }
        let (min, max, target) = self.ordered();
        Some(decode_signed(ordered_case(
            config.seed,
            case,
            min,
            max,
            target,
        )))
    }

    fn ordered(self) -> (u64, u64, u64) {
        (
            (self.min as u64) ^ SIGN_BIT,
            (self.max as u64) ^ SIGN_BIT,
            (0i64.clamp(self.min, self.max) as u64) ^ SIGN_BIT,
        )
    }
}

const SIGN_BIT: u64 = 1u64 << 63;

fn decode_signed(value: u64) -> i64 {
    (value ^ SIGN_BIT) as i64
}

fn ordered_case(seed: u64, case: u32, min: u64, max: u64, target: u64) -> u64 {
    if case == 0 {
        return min;
    }
    if case == 1 {
        return max;
    }
    if case == 2 && min < target && target < max {
        return target;
    }
    let draw = case_seed(seed, case);
    let span = max - min;
    if span == u64::MAX {
        return draw;
    }
    min + verified::bounded_draw(draw, span + 1)
}

fn check_ordered<F: Fn(u64) -> bool>(
    config: Config,
    min: u64,
    max: u64,
    target: u64,
    property: F,
) -> Result<(), CaseFailure<u64>> {
    for case in 0..config.cases {
        let original = ordered_case(config.seed, case, min, max, target);
        if !property(original) {
            let (shrunk, shrink_attempts) =
                shrink_ordered(original, target, config.max_shrink_attempts, &property);
            return Err(CaseFailure {
                config,
                case,
                original,
                shrunk,
                shrink_attempts,
            });
        }
    }
    Ok(())
}

fn shrink_ordered<F: Fn(u64) -> bool>(
    original: u64,
    target: u64,
    limit: u32,
    property: &F,
) -> (u64, u32) {
    if original == target || limit == 0 {
        return (original, 0);
    }
    if !property(target) {
        return (target, 1);
    }
    let from_distance = |distance| {
        if original < target {
            target - distance
        } else {
            target + distance
        }
    };
    let mut attempts = 1;
    let mut passing = 0;
    let mut failing = original.abs_diff(target);

    while attempts < limit && failing - passing > 1 {
        let middle = verified::shrink_midpoint(passing, failing);
        attempts += 1;
        if property(from_distance(middle)) {
            passing = middle;
        } else {
            failing = middle;
        }
    }
    (from_distance(failing), attempts)
}

fn text_indices(config: Config, case: u32) -> Vec<u8> {
    let mut indices = generate(config, case);
    let mut index = 0;
    while index < indices.len() {
        indices[index] = verified::bounded_draw(indices[index] as u64, 95) as u8;
        index += 1;
    }
    indices
}

fn text(indices: &[u8]) -> String {
    let mut text = String::new();
    for &index in indices {
        text.push(char::from(index + b' '));
    }
    text
}

/// Check and shrink generated printable ASCII strings.
///
/// Length and shrink budgets follow [Config]. Shrinking preserves the alphabet
/// and prefers shorter strings and smaller ASCII values.
pub fn check_text<F: Fn(&str) -> bool>(
    config: Config,
    property: F,
) -> Result<(), CaseFailure<String>> {
    for case in 0..config.cases {
        let indices = text_indices(config, case);
        let original = text(&indices);
        if !property(&original) {
            let (shrunk, shrink_attempts) =
                shrink(&indices, config.max_shrink_attempts, &|candidate| {
                    property(&text(candidate))
                });
            return Err(CaseFailure {
                config,
                case,
                original,
                shrunk: text(&shrunk),
                shrink_attempts,
            });
        }
    }
    Ok(())
}

/// Regenerate a printable ASCII case without evaluating earlier cases.
pub fn replay_text(config: Config, case: u32) -> Option<String> {
    if case >= config.cases {
        return None;
    }
    Some(text(&text_indices(config, case)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> Config {
        Config {
            seed: 42,
            cases: 16,
            max_len: 8,
            max_shrink_attempts: 1024,
        }
    }

    #[test]
    fn byte_assertions_report_values_and_eof() {
        assert!(assert_bytes(b"abc", b"abc").is_ok());
        assert_eq!(
            assert_bytes(b"abc", b"ax").unwrap_err(),
            ByteMismatch {
                offset: 1,
                expected: Some(b'b'),
                actual: Some(b'x'),
                expected_len: 3,
                actual_len: 2
            }
        );
        let eof = assert_bytes(b"ab", b"a").unwrap_err();
        assert_eq!(eof.offset, 1);
        assert_eq!(eof.expected, Some(b'b'));
        assert_eq!(eof.actual, None);
        let trailing = assert_bytes(b"", b"x").unwrap_err();
        assert_eq!(trailing.offset, 0);
        assert_eq!(trailing.expected, None);
        assert_eq!(trailing.actual, Some(b'x'));
    }

    #[test]
    fn remembers_the_shrunk_assertion_and_replay_settings() {
        let config = test_config();
        let calls = Cell::new(0);
        let diagnostic = check_bytes(config, |bytes: &[u8]| {
            calls.set(calls.get() + 1);
            let expected = if bytes.len() < 2 { bytes } else { &bytes[..1] };
            assert_bytes(expected, bytes)
        })
        .unwrap_err();
        assert_eq!(diagnostic.config, config);
        assert_eq!(diagnostic.failure.case, 1);
        assert_eq!(diagnostic.failure.shrunk, vec![0, 0]);
        assert_eq!(diagnostic.mismatch.offset, 1);
        assert_eq!(diagnostic.mismatch.expected, None);
        assert_eq!(diagnostic.mismatch.actual, Some(0));
        assert_eq!(calls.get(), 2 + diagnostic.failure.shrink_attempts);
        assert_eq!(
            super::super::replay(diagnostic.config, diagnostic.failure.case),
            Some(diagnostic.failure.original)
        );
    }

    #[test]
    fn unsigned_ranges_generate_boundaries_and_shrink() {
        let config = test_config();
        assert!(U64Range::new(3, 2).is_none());
        let range = U64Range::new(3, 300).unwrap();
        assert_eq!(range.replay(config, 0), Some(3));
        assert_eq!(range.replay(config, 1), Some(300));
        assert_eq!(range.replay(config, 3), Some(87));
        let mut other_seed = config;
        other_seed.seed = 43;
        assert_eq!(range.replay(other_seed, 3), Some(250));
        let failure = range.check(config, |n| n < 67).unwrap_err();
        assert_eq!(failure.original, 300);
        assert_eq!(failure.shrunk, 67);
        assert_eq!(range.replay(config, failure.case), Some(failure.original));
        assert_eq!(range.replay(config, config.cases), None);
        assert!(U64Range::new(11, 11)
            .unwrap()
            .check(config, |n| n == 11)
            .is_ok());
        assert!(U64Range::new(0, u64::MAX)
            .unwrap()
            .replay(config, 3)
            .is_some());
        assert!(U64Range::new(u64::MAX - 2, u64::MAX)
            .unwrap()
            .check(config, |n| n >= u64::MAX - 2)
            .is_ok());
    }

    #[test]
    fn signed_ranges_replay_and_shrink_without_overflow() {
        let config = test_config();
        assert!(I64Range::new(0, -1).is_none());
        let range = I64Range::new(i64::MIN, i64::MAX).unwrap();
        assert_eq!(range.replay(config, 0), Some(i64::MIN));
        assert_eq!(range.replay(config, 1), Some(i64::MAX));
        assert_eq!(range.replay(config, 2), Some(0));
        let failure = range.check(config, |n| n > -17).unwrap_err();
        assert_eq!(failure.original, i64::MIN);
        assert_eq!(failure.shrunk, -17);
        assert_eq!(range.replay(config, failure.case), Some(failure.original));
        let failure = range.check(config, |n| n < 50).unwrap_err();
        assert_eq!(failure.original, i64::MAX);
        assert_eq!(failure.shrunk, 50);
        let negative = I64Range::new(-20, -10).unwrap();
        assert_eq!(negative.check(config, |_| false).unwrap_err().shrunk, -10);
    }

    #[test]
    fn integer_shrinking_respects_a_one_call_budget() {
        let mut config = test_config();
        config.max_shrink_attempts = 1;
        let range = U64Range::new(0, 100).unwrap();
        let failure = range.check(config, |n| n < 30).unwrap_err();
        assert_eq!(failure.original, failure.shrunk);
        assert_eq!(failure.shrink_attempts, 1);
    }

    #[test]
    fn printable_text_replays_and_shrinks() {
        let config = test_config();
        assert_eq!(replay_text(config, 2).unwrap().as_str(), ">u;+ Mu");
        let failure = check_text(config, |text: &str| text.len() < 3).unwrap_err();
        assert_eq!(failure.original.len(), 8);
        assert_eq!(failure.shrunk.as_str(), "   ");
        assert_eq!(replay_text(config, failure.case), Some(failure.original));
        assert_eq!(replay_text(config, config.cases), None);
        assert!(check_text(config, |text: &str| {
            for &byte in text.as_bytes() {
                if !(b' '..=b'~').contains(&byte) {
                    return false;
                }
            }
            true
        })
        .is_ok());
        let mut empty = config;
        empty.max_len = 0;
        assert!(check_text(empty, |text: &str| text.is_empty()).is_ok());
    }
}
