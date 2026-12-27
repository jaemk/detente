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
        cx.update(|cx| busy::transfer_as(label, cx, std::future::pending::<()>()))
    };
    let (fetching, fetch) = git(cx, "Fetching...");
    let (pushing, push) = git(cx, "Pushing...");
    pass(cx, 5_100);
    assert_eq!(label(cx).as_deref(), Some("Pushing... 5 s"));
    cx.update(|cx| busy::cancel(cx));
    pass(cx, 100);
    assert_eq!(label(cx).as_deref(), Some("Fetching... 5 s"), "the other");
    let of = |id, cx: &mut TestAppContext| {
        cx.update(|cx| busy::text_of(id, cx).map(|text| text.to_string()))
    };
    let said = of(pushing, cx);
    assert_eq!(said.as_deref(), Some("Pushing... stopping, 5 s"));
    assert_eq!(of(fetching, cx).as_deref(), Some("Fetching... 5 s"));
    cx.update(|cx| busy::cancel(cx));
    pass(cx, 100);
    let said = label(cx);
    assert_eq!(said.as_deref(), Some("Pushing... stopping, 5 s"));
    assert!(!cx.update(|cx| busy::can_cancel(cx)));
    drop((fetch, push));
}

#[gpui::test]
fn the_wait_cancel_is_beside_stays_said_and_others_have_their_own(cx: &mut TestAppContext) {
    cx.update(busy::init);
    let commit = |cx: &mut TestAppContext| {
        cx.update(|cx| busy::transfer_as("Committing...", cx, std::future::pending::<()>()))
    };
    let (first, one) = commit(cx);
    pass(cx, 5_100);
    let (second, two) = commit(cx);
    pass(cx, 6_000);
    // Both can be ended now: the button is not put beside the other under the pointer.
    assert_eq!(label(cx).as_deref(), Some("Committing... 11 s"));
    let of = |id, cx: &mut TestAppContext| {
        cx.update(|cx| busy::text_of(id, cx).map(|text| text.to_string()))
    };
    assert_eq!(of(second, cx).as_deref(), Some("Committing... 6 s"));
    let can = |id, cx: &mut TestAppContext| {
        cx.update(|cx| busy::cancel_button("cancel", id, cx).is_some())
    };
    assert!(can(first, cx) && can(second, cx));
    drop(one);
    pass(cx, 100);
    assert_eq!(of(first, cx), None);
    assert!(!can(first, cx) && can(second, cx));
    assert_eq!(label(cx).as_deref(), Some("Committing... 6 s"));
    drop(two);
}

#[gpui::test]
fn only_what_ends_at_once_can_be_cancelled_with_changes_aside(cx: &mut TestAppContext) {
    cx.update(busy::init);
    for transfer in [false, true] {
        let work = std::future::pending::<()>();
        let done = cx.update(|cx| busy::steps("Merging...", transfer, cx, work, |_| true));
        pass(cx, 6_000);
        assert_eq!(cx.update(|cx| busy::can_cancel(cx)), transfer);
        assert_eq!(label(cx).as_deref(), Some("Merging... 6 s"));
        assert!(cx.update(|cx| busy::unfinished(cx).is_some()));
        drop(done);
        pass(cx, 400);
        assert!(cx.update(|cx| busy::unfinished(cx).is_none()));
    }
}
