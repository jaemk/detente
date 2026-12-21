//! The activity indicator (WORKSP-15), in gpui's headless test platform.

use std::time::Duration;

use detente_gui::busy;
use gpui::TestAppContext;

fn label(cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| busy::label(cx).map(|label| label.to_string()))
}

fn pass(cx: &mut TestAppContext, millis: u64) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
}

#[gpui::test]
fn a_wait_is_said_while_it_lasts(cx: &mut TestAppContext) {
    // Before the app keeps them, a wait is not said, and ending it does nothing.
    drop(cx.update(|cx| busy::start("Too early...", cx)));
    cx.update(busy::init);
    assert_eq!(label(cx), None);

    let waiting = cx.update(|cx| busy::start("Reading o/r#7 from GitHub...", cx));
    pass(cx, 100);
    assert_eq!(label(cx), None, "a quick call does not flicker");
    pass(cx, 100);
    assert_eq!(label(cx).as_deref(), Some("Reading o/r#7 from GitHub..."));
    // It ends on another thread, as the work does; the label stays long enough to read.
    std::thread::spawn(move || drop(waiting)).join().unwrap();
    pass(cx, 100);
    assert_eq!(label(cx).as_deref(), Some("Reading o/r#7 from GitHub..."));
    pass(cx, 300);
    assert_eq!(label(cx), None);

    // Work run through it is said until it is done, and gives what it made.
    let made = cx.update(|cx| {
        let long = cx.background_executor().timer(Duration::from_millis(500));
        busy::spawn("Posting comment...", cx, async move {
            long.await;
            7
        })
    });
    pass(cx, 200);
    assert_eq!(label(cx).as_deref(), Some("Posting comment..."));
    pass(cx, 400);
    assert_eq!(cx.foreground_executor().block_test(made), 7);
    pass(cx, 400);
    assert_eq!(label(cx), None);

    // A read the app makes of itself says nothing.
    let quiet =
        cx.update(|cx| busy::spawn_when(false, "Reading pull requests...", cx, async { 1 }));
    pass(cx, 400);
    assert_eq!(label(cx), None);
    assert_eq!(cx.foreground_executor().block_test(quiet), 1);
}
