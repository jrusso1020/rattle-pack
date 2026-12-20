/// Lazily enumerates schedules of fault IDs in length-major, lexicographic order.
///
/// The IDs are zero-based indices into a caller-provided alphabet. The empty
/// schedule is included, even when the alphabet has no entries. Memory use
/// grows with the current schedule and construction does not calculate the
/// total number of schedules.
pub struct Schedules {
    alphabet_len: usize,
    max_len: usize,
    ids: Vec<usize>,
    started: bool,
    finished: bool,
}

impl Schedules {
    /// Enumerate all schedules of length at most `max_len`.
    pub fn new(alphabet_len: usize, max_len: usize) -> Self {
        Self {
            alphabet_len,
            max_len,
            ids: Vec::new(),
            started: false,
            finished: false,
        }
    }

    /// Borrow the next schedule, or return `None` after the last schedule.
    pub fn next_schedule(&mut self) -> Option<&[usize]> {
        if self.finished {
            return None;
        }
        if !self.started {
            self.started = true;
            return Some(self.ids.as_slice());
        }

        let mut pivot = self.ids.len();
        while pivot > 0 {
            pivot -= 1;
            let next = self.ids[pivot] + 1;
            if next < self.alphabet_len {
                self.ids[pivot] = next;
                return Some(self.ids.as_slice());
            }
            self.ids[pivot] = 0;
        }

        if self.ids.len() == self.max_len || self.alphabet_len == 0 {
            self.finished = true;
            return None;
        }
        self.ids.push(0);
        Some(self.ids.as_slice())
    }
}

/// Reconstruct a script from a saved schedule and the original ordered alphabet.
///
/// Returns `None` if an ID is outside the alphabet.
pub fn decode_schedule<T: Copy>(ids: &[usize], alphabet: &[T]) -> Option<Vec<T>> {
    let mut steps = Vec::new();
    let mut index = 0;
    while index < ids.len() {
        let id = ids[index];
        if id >= alphabet.len() {
            return None;
        }
        steps.push(alphabet[id]);
        index += 1;
    }
    Some(steps)
}

/// Delete steps from a failing schedule until no single deletion preserves failure.
///
/// The predicate must evaluate each candidate deterministically and return
/// `true` for the failure being minimized. Tests start from the left after
/// each successful deletion. Returns `None` if the original does not fail.
pub fn minimize_schedule<F: FnMut(&[usize]) -> bool>(
    schedule: &[usize],
    mut fails: F,
) -> Option<Vec<usize>> {
    if !fails(schedule) {
        return None;
    }

    let mut result = schedule.to_vec();
    let mut index = 0;
    while index < result.len() {
        let removed = super::verified::delete_schedule_step(&mut result, index);
        if fails(result.as_slice()) {
            index = 0;
        } else {
            result.insert(index, removed);
            index += 1;
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::{decode_schedule, minimize_schedule, Schedules};

    #[test]
    fn schedules_visit_each_word_through_the_length_bound() {
        let expected: [&[usize]; 7] = [&[], &[0], &[1], &[0, 0], &[0, 1], &[1, 0], &[1, 1]];
        let mut schedules = Schedules::new(2, 2);
        let mut index = 0;
        while index < expected.len() {
            assert!(schedules.next_schedule().unwrap() == expected[index]);
            index += 1;
        }
        assert!(schedules.next_schedule().is_none());
        assert!(schedules.next_schedule().is_none());
    }

    #[test]
    fn schedules_check_empty_and_large_bounds_without_preallocation() {
        let mut no_steps = Schedules::new(0, usize::MAX);
        assert!(no_steps.next_schedule().unwrap().is_empty());
        assert!(no_steps.next_schedule().is_none());

        let mut zero_len = Schedules::new(1, 0);
        assert!(zero_len.next_schedule().unwrap().is_empty());
        assert!(zero_len.next_schedule().is_none());

        let mut large = Schedules::new(usize::MAX, usize::MAX);
        assert!(large.next_schedule().unwrap().is_empty());
        assert!(large.next_schedule().unwrap() == &[0][..]);
        assert!(large.next_schedule().unwrap() == &[1][..]);
    }

    #[test]
    fn schedule_replay_validates_every_id_and_preserves_order() {
        let alphabet = *b"ab";
        let ids = [1, 0, 1];
        let expected = b"bab";
        assert!(decode_schedule(&ids, &alphabet).unwrap().as_slice() == &expected[..]);
        assert!(decode_schedule(&[1, 2], &alphabet).is_none());
        assert!(decode_schedule(&[], &alphabet).unwrap().is_empty());
    }

    #[test]
    fn schedule_minimization_restarts_after_a_deletion() {
        // Dropping 2 fails at length 3, but succeeds after 9 is removed.
        let fails = |ids: &[usize]| ids == &[1, 2, 9][..] || ids == &[1, 2][..] || ids == &[1][..];
        let result = minimize_schedule(&[1, 2, 9], fails).unwrap();
        assert!(result.as_slice() == &[1][..]);
        assert!(minimize_schedule(&[2], fails).is_none());
        assert!(minimize_schedule(&[2], |_| true).unwrap().is_empty());
    }
}
