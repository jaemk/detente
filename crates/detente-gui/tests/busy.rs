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
        cx.update(|cx| busy::read_when(false, "Reading pull requests...", cx, async { Ok(1) }));
    pass(cx, 400);
    assert_eq!(label(cx), None);
    assert_eq!(cx.foreground_executor().block_test(quiet), Ok(1));
}

#[gpui::test]
fn a_slow_wait_says_for_how_long_and_can_be_cancelled(cx: &mut TestAppContext) {
    cx.update(busy::init);
    let long = |cx: &mut TestAppContext| cx.executor().timer(Duration::from_secs(600));
    let (read, sent) = (long(cx), long(cx));
    let read = cx.update(|cx| {
        busy::read("Reading #7...", cx, async move {
            read.await;
            Ok(())
        })
    });
    pass(cx, 4_900);
    assert_eq!(label(cx).as_deref(), Some("Reading #7..."));
    assert!(!cx.update(|cx| busy::can_cancel(cx)));
    pass(cx, 200);
    assert_eq!(label(cx).as_deref(), Some("Reading #7... 5 s"));
    pass(cx, 1_000);
    assert_eq!(label(cx).as_deref(), Some("Reading #7... 6 s"));
    // Another does not come over its Cancel.
    let sent = cx.update(|cx| busy::spawn("Posting comment...", cx, sent));
    pass(cx, 6_000);
    assert_eq!(label(cx).as_deref(), Some("Reading #7... 12 s"));
    assert!(cx.update(|cx| busy::can_cancel(cx)));
    cx.update(|cx| busy::cancel(cx));
    pass(cx, 100);
    let read = cx.foreground_executor().block_test(read);
    assert_eq!(read, Err("cancelled".to_string()));
    // A comment being sent is not given up on: it may have been posted.
    assert_eq!(label(cx).as_deref(), Some("Posting comment... 6 s"));
    assert!(!cx.update(|cx| busy::can_cancel(cx)));
    pass(cx, 24_000);
    assert_eq!(
        label(cx).as_deref(),
        Some("Posting comment... 30 s, no answer, the connection may be down")
    );
    drop(sent);
    pass(cx, 400);
    assert_eq!(label(cx), None);
}

#[gpui::test]
fn cancel_ends_the_wait_beside_it_alone(cx: &mut TestAppContext) {
    cx.update(busy::init);
    // As a git command that puts things back first when it is told to stop.
    let git = |cx: &mut TestAppContext, label: &'static str| {
        cx.update(|cx| busy::transfer(label, cx, std::future::pending::<()>()))
    };
    let fetch = git(cx, "Fetching...");
    let push = git(cx, "Pushing...");
    pass(cx, 5_100);
    assert_eq!(label(cx).as_deref(), Some("Pushing... 5 s"));
    cx.update(|cx| busy::cancel(cx));
    pass(cx, 100);
    assert_eq!(label(cx).as_deref(), Some("Fetching... 5 s"), "the other");
    let of = |label: &str, cx: &mut TestAppContext| {
        cx.update(|cx| busy::text_of(label, cx).map(|text| text.to_string()))
    };
    assert_eq!(of("Push", cx).as_deref(), Some("Pushing... stopping, 5 s"));
    assert_eq!(of("Fetching", cx).as_deref(), Some("Fetching... 5 s"));
    assert_eq!(of("Pulling", cx), None);
    cx.update(|cx| busy::cancel(cx));
    pass(cx, 100);
    let said = label(cx);
    assert_eq!(said.as_deref(), Some("Pushing... stopping, 5 s"));
    assert!(!cx.update(|cx| busy::can_cancel(cx)));
    drop((fetch, push));
}
