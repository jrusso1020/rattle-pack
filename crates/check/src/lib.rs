//! Deterministic property checks for bytes, integers and text.

#[cfg_attr(feature = "rust-compat", path = "rust_compat.rs")]
mod verified;

mod extensions;

pub use extensions::{
    assert_bytes, check_bytes, check_text, replay_text, ByteMismatch, CaseFailure,
    DiagnosticFailure, I64Range, U64Range,
};

/// Controls case generation and the work spent shrinking the first failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Seed for generating case lengths and contents.
    pub seed: u64,
    /// Maximum number of generated cases. Zero skips property evaluation.
    pub cases: u32,
    /// Inclusive limit on generated input length in bytes.
    pub max_len: u16,
    /// Maximum extra property calls after a failure. Zero disables shrinking.
    pub max_shrink_attempts: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            seed: 0,
            cases: 256,
            max_len: 64,
            max_shrink_attempts: 1024,
        }
    }
}

/// The first failing case and its smallest discovered counterexample.
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub seed: u64,
    /// Zero-based index of the original failing case.
    pub case: u32,
    pub original: Vec<u8>,
    pub shrunk: Vec<u8>,
    /// Number of candidate property calls made during shrinking.
    pub shrink_attempts: u32,
}

/// Evaluate cases in order until the property returns false.
///
/// The property should return the same result each time it sees the same
/// input. A panic propagates through the caller's normal test machinery.
pub fn check<F: Fn(&[u8]) -> bool>(config: Config, property: F) -> Result<(), Failure> {
    for case in 0..config.cases {
        let original = generate(config, case);
        if !property(&original) {
            let (shrunk, shrink_attempts) =
                shrink(&original, config.max_shrink_attempts, &property);
            return Err(Failure {
                seed: config.seed,
                case,
                original,
                shrunk,
                shrink_attempts,
            });
        }
    }
    Ok(())
}

/// Regenerate a case using its original seed, length limit and zero-based index.
///
/// The case count must include the index. Earlier cases are skipped.
pub fn replay(config: Config, case: u32) -> Option<Vec<u8>> {
    if case >= config.cases {
        return None;
    }
    Some(generate(config, case))
}

const STEP: u64 = 0x9e3779b97f4a7c15;

// SplitMix64 finalizer. Wrapping arithmetic fixes the sequence across targets.
fn mix(mut bits: u64) -> u64 {
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d049bb133111eb);
    bits ^ (bits >> 31)
}

fn case_seed(seed: u64, case: u32) -> u64 {
    mix(seed.wrapping_add(STEP.wrapping_mul(case as u64)))
}

fn generate(config: Config, case: u32) -> Vec<u8> {
    if case == 0 {
        return Vec::new();
    }
    let mut state = case_seed(config.seed, case);
    let max_len = config.max_len as u64;
    let len = if case == 1 {
        max_len as usize
    } else {
        state = state.wrapping_add(STEP);
        verified::bounded_draw(mix(state), max_len + 1) as usize
    };

    let mut bytes = Vec::with_capacity(len);
    for _ in 0..len {
        state = state.wrapping_add(STEP);
        bytes.push(mix(state) as u8);
    }
    bytes
}

fn shrink<F: Fn(&[u8]) -> bool>(original: &[u8], limit: u32, property: &F) -> (Vec<u8>, u32) {
    let mut bytes = original.to_vec();
    let mut candidate = Vec::new();
    let mut attempts = 0;

    'search: while attempts < limit {
        // Try contiguous deletions, first in large chunks and finally one byte at a time.
        let mut chunk = bytes.len();
        while chunk > 0 {
            let mut start = 0;
            while start < bytes.len() {
                if attempts == limit {
                    break 'search;
                }
                let end = verified::cut_end(start, bytes.len(), chunk);
                candidate.clear();
                candidate.extend_from_slice(&bytes[..start]);
                candidate.extend_from_slice(&bytes[end..]);
                attempts += 1;
                if !property(&candidate) {
                    std::mem::swap(&mut bytes, &mut candidate);
                    continue 'search;
                }
                start = end;
            }
            chunk /= 2;
        }

        // Try smaller values in order, restoring the byte after a passing trial.
        for index in 0..bytes.len() {
            let previous = bytes[index];
            for smaller in 0..previous {
                if attempts == limit {
                    break 'search;
                }
                bytes[index] = smaller;
                attempts += 1;
                if !property(&bytes) {
                    continue 'search;
                }
                bytes[index] = previous;
            }
        }

        break;
    }

    (bytes, attempts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            seed: 42,
            cases: 4,
            max_len: 8,
            max_shrink_attempts: 1024,
        }
    }

    fn property(bytes: &[u8]) -> bool {
        bytes.len() < 2 || bytes[0] < 3
    }

    #[test]
    fn replay_pins_case_order_and_bytes() {
        let config = config();
        assert_eq!(replay(config, 0), Some(vec![]));
        assert_eq!(
            replay(config, 1),
            Some(vec![4, 85, 178, 168, 57, 183, 116, 142])
        );
        assert_eq!(replay(config, 2), Some(vec![125, 180, 217, 106, 0, 45, 85]));
        assert_eq!(replay(config, 4), None);

        let mut other_seed = config;
        other_seed.seed = 43;
        assert!(replay(other_seed, 2) != replay(config, 2));
    }

    #[test]
    fn replays_high_indices_and_maximum_lengths_directly() {
        let mut config = config();
        config.max_len = u16::MAX;
        config.cases = u32::MAX;
        assert_eq!(replay(config, 1).unwrap().len(), u16::MAX as usize);
        assert!(replay(config, u32::MAX - 1).unwrap().len() <= u16::MAX as usize);
        assert_eq!(replay(config, u32::MAX), None);
    }

    #[test]
    fn reports_and_shrinks_first_failure() {
        let config = config();
        let failure = check(config, property).unwrap_err();
        assert_eq!(failure.seed, 42);
        assert_eq!(failure.case, 1);
        assert_eq!(Some(failure.original), replay(config, 1));
        assert_eq!(failure.shrunk, vec![3, 0]);
        assert!(!property(&failure.shrunk));
        assert!(failure.shrink_attempts > 0);
        assert!(failure.shrink_attempts < config.max_shrink_attempts);
    }

    #[test]
    fn respects_shrink_budget() {
        let mut config = config();
        config.max_shrink_attempts = 0;
        let failure = check(config, property).unwrap_err();
        assert_eq!(failure.original, failure.shrunk);
        assert_eq!(failure.shrink_attempts, 0);

        config.max_shrink_attempts = 1;
        let failure = check(config, property).unwrap_err();
        assert_eq!(failure.original, failure.shrunk);
        assert_eq!(failure.shrink_attempts, 1);
    }

    #[test]
    fn handles_empty_and_passing_runs() {
        let mut config = config();
        assert!(check(config, |_: &[u8]| true).is_ok());

        config.max_len = 0;
        assert!(check(config, |bytes: &[u8]| bytes.is_empty()).is_ok());
        let failure = check(config, |_: &[u8]| false).unwrap_err();
        assert_eq!(failure.case, 0);
        assert!(failure.original.is_empty());
        assert!(failure.shrunk.is_empty());
        assert_eq!(failure.shrink_attempts, 0);

        config.cases = 0;
        assert!(check(config, |_: &[u8]| false).is_ok());
        assert_eq!(replay(config, 0), None);
    }

    #[test]
    fn rechecks_deletions_after_reducing_a_byte() {
        // Neither single-byte deletion initially fails. Reducing 5 to 2
        // discovers a failing two-byte input whose final byte can be removed.
        let (bytes, _) = shrink(&[5, 9], 128, &|bytes: &[u8]| {
            let failing_pair =
                bytes.len() == 2 && bytes[1] == 9 && (bytes[0] == 5 || bytes[0] == 2);
            let failing_single = bytes.len() == 1 && bytes[0] == 2;
            !failing_pair && !failing_single
        });
        assert_eq!(bytes, vec![2]);
    }
}
