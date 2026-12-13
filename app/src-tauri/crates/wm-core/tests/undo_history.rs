use wm_core::undo_history::{Error, UndoHistory};

#[test]
fn shared_cases() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/undo_history.json")).unwrap();
    let cases = cases.as_array().unwrap();
    let mut names: Vec<_> = cases.iter().map(|c| c["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, ["capacity", "empty", "first", "lifo"]);
    for case in cases {
        let inputs: Vec<i32> = serde_json::from_value(case["inputs"].clone()).unwrap();
        let mut h = UndoHistory::default();
        for x in inputs {
            let t = h.begin().unwrap();
            h.record(&t, 1, x).unwrap();
            for added in case["appended"].as_array().unwrap() {
                h.record(&t, 1, added.as_i64().unwrap() as i32).unwrap();
            }
            h.commit(&t, &[1]).unwrap();
        }
        let mut actual = vec![];
        while h.undo().is_ok() {
            let (t, _, value) = h.next_item().unwrap();
            actual.push(*value);
            h.confirm(&t, true).unwrap();
        }
        assert_eq!(
            actual,
            serde_json::from_value::<Vec<i32>>(case["expected"].clone()).unwrap()
        );
    }
}

#[test]
fn cancellation_and_stale_tokens() {
    let mut h = UndoHistory::new(1).unwrap();
    let a = h.begin().unwrap();
    h.record(&a, 1, 100).unwrap();
    h.commit(&a, &[1]).unwrap();
    let b = h.begin().unwrap();
    h.record(&b, 1, 200).unwrap();
    h.cancel(&b).unwrap();
    let c = h.begin().unwrap();
    assert_eq!(h.cancel(&b), Err(Error::InvalidToken));
    assert_eq!(h.begin().unwrap_err(), Error::Busy);
    h.cancel(&c).unwrap();
    h.undo().unwrap();
    let (t, _, value) = h.next_item().unwrap();
    assert_eq!(*value, 100);
    h.confirm(&t, true).unwrap();
    let fresh = h.begin().unwrap();
    h.record(&fresh, 1, 300).unwrap();
    h.commit(&fresh, &[1]).unwrap();
    assert_eq!(h.cancel(&b), Err(Error::InvalidToken));
    h.undo().unwrap();
    let (last, _, value) = h.next_item().unwrap();
    assert_eq!(*value, 300);
    h.confirm(&last, true).unwrap();
}

#[test]
fn retry_failed_without_repeating_success() {
    let mut h = UndoHistory::default();
    let g = h.begin().unwrap();
    h.record(&g, 1, 100).unwrap();
    h.record(&g, 2, 200).unwrap();
    h.rollback(&g).unwrap();
    let (first, key, _) = h.next_item().unwrap();
    assert_eq!(*key, 1);
    assert_eq!(h.next_item().unwrap_err(), Error::Busy);
    h.confirm(&first, true).unwrap();
    let (failed, key, _) = h.next_item().unwrap();
    assert_eq!(*key, 2);
    h.confirm(&failed, false).unwrap();
    let (retry, key, _) = h.next_item().unwrap();
    assert_eq!(*key, 2);
    assert_eq!(h.confirm(&failed, true), Err(Error::InvalidToken));
    assert_eq!(h.begin().unwrap_err(), Error::Busy);
    h.confirm(&retry, true).unwrap();
    assert!(h.begin().is_ok());
}

#[test]
fn subset_and_cross_instance() {
    let mut h = UndoHistory::default();
    let mut other: UndoHistory<i32, i32> = UndoHistory::default();
    let a = h.begin().unwrap();
    let b = other.begin().unwrap();
    assert_eq!(h.record(&b, 1, 1), Err(Error::InvalidToken));
    h.record(&a, 1, 10).unwrap();
    h.record(&a, 2, 20).unwrap();
    assert_eq!(h.commit(&a, &[3]), Err(Error::InvalidItem));
    h.commit(&a, &[2]).unwrap();
    h.undo().unwrap();
    let (t, key, val) = h.next_item().unwrap();
    assert_eq!((*key, *val), (2, 20));
    h.confirm(&t, true).unwrap();
    assert_eq!(h.undo(), Err(Error::Empty));
    assert_eq!(
        UndoHistory::<i32, i32>::new(0).err(),
        Some(Error::InvalidCapacity)
    );
}

#[test]
fn committed_restore_failure_preserves_pending_item() {
    let mut h = UndoHistory::default();
    let t = h.begin().unwrap();
    h.record(&t, 1, 10).unwrap();
    h.record(&t, 2, 20).unwrap();
    h.commit(&t, &[1, 2]).unwrap();
    h.undo().unwrap();
    let (a, _, _) = h.next_item().unwrap();
    h.confirm(&a, true).unwrap();
    let (b, _, _) = h.next_item().unwrap();
    h.confirm(&b, false).unwrap();
    assert_eq!(h.undo(), Err(Error::Busy));
    let (retry, key, val) = h.next_item().unwrap();
    assert_eq!((*key, *val), (2, 20));
    h.confirm(&retry, true).unwrap();
    assert_eq!(h.undo(), Err(Error::Empty));
}

#[test]
fn empty_commit_and_unknown_subset_preserve_history() {
    let mut h = UndoHistory::new(1).unwrap();
    let a = h.begin().unwrap();
    h.record(&a, 1, 7).unwrap();
    h.commit(&a, &[1]).unwrap();
    let b = h.begin().unwrap();
    h.record(&b, 2, 8).unwrap();
    assert_eq!(h.commit(&b, &[3]), Err(Error::InvalidItem));
    h.commit(&b, &[]).unwrap();
    assert_eq!(h.len(), 1);
    h.undo().unwrap();
    let (t, key, val) = h.next_item().unwrap();
    assert_eq!((*key, *val), (1, 7));
    h.confirm(&t, true).unwrap();
}
