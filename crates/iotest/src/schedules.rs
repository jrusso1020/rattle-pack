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
