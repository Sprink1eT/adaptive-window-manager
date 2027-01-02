use super::*;
#[test]
fn replacing_or_destroying_a_document_cancels_its_own_request() {
    let mut page = Page::default();
    let mut resources = ResourceTable::default();
    page.loading(&mut resources, true);
    let old = current(&resources).unwrap();
    page.loading(&mut resources, false);
    assert!(!old.load(Ordering::Acquire));
    assert!(current(&resources).is_none());
    page.loading(&mut resources, true);
    let new = current(&resources).unwrap();
    assert!(!old.load(Ordering::Acquire) && new.load(Ordering::Acquire));
    page.revoke();
    assert!(!new.load(Ordering::Acquire));
}
#[test]
fn finished_without_started_and_early_close_revoke_only_this_window() {
    let mut native = ResourceTable::default();
    let mut web = ResourceTable::default();
    let binding = window_binding(&mut native);
    let mut page = binding.0.lock().unwrap();
    assert!(!page.loading(&mut web, true));
    let first = current(&web).unwrap();
    assert!(
        page.loading(&mut web, true),
        "replacement must wake the native UI"
    );
    assert!(!first.load(Ordering::Acquire));
    let second = current(&web).unwrap();
    assert!(second.load(Ordering::Acquire));
    drop(page);
    window_binding(&mut native).close_page();
    assert!(!second.load(Ordering::Acquire));
    let mut other = ResourceTable::default();
    let early = window_binding(&mut other);
    early.close_page();
    let mut doc = ResourceTable::default();
    window_binding(&mut other)
        .0
        .lock()
        .unwrap()
        .loading(&mut doc, true);
    assert!(current(&doc).is_none());
    assert!(!Arc::ptr_eq(&binding, &early));
}
