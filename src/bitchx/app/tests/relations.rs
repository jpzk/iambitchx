//! Tests for replies, edits and redactions: applied in place, never as a
//! second line, and only from whoever may do it.

use super::*;

use crate::bitchx::format::{format_line, plain};

fn rid() -> OwnedRoomId {
    owned_room_id!("!a:example.org")
}

fn by(mxid: &str, line: Line) -> Line {
    Line::By { mxid: mxid.into(), line: Box::new(line) }
}

fn public(nick: &str, own: bool, text: &str) -> Line {
    Line::Public { nick: nick.into(), own, text: text.into() }
}

fn bob(text: &str) -> Line {
    by("@bob:example.org", public("bob", false, text))
}

fn feed(app: &mut App, backfill: bool, lines: Vec<(&str, Line)>) {
    let lines = lines
        .into_iter()
        .enumerate()
        .map(|(i, (id, l))| (Some(id.to_string()), Some(i64::try_from(i).unwrap_or(0) + 1), l))
        .collect();
    app.handle_mx(MxEvent::Lines { room_id: rid(), lines, backfill });
}

fn edit(target: &str, mxid: &str, text: &str) -> Line {
    Line::Edit {
        target: target.into(),
        mxid: mxid.into(),
        text: text.into(),
    }
}

fn redact(target: &str, mxid: &str, reason: Option<&str>) -> Line {
    Line::Redact {
        target: target.into(),
        mxid: mxid.into(),
        reason: reason.map(Into::into),
    }
}

fn shown(line: &Line) -> String {
    plain(&format_line(line, "#room")).join("\n")
}

/// App focused on `#room` with bob's `$1 helo` in it.
fn with_msg() -> App {
    let mut app = app();
    app.switch(1);
    feed(&mut app, false, vec![("$1", bob("helo"))]);
    app
}

#[test]
fn test_edit_replaces_line_in_place() {
    let mut app = with_msg();
    let n = app.cur().lines.len();
    feed(&mut app, false, vec![("$e1", edit("$1", "@bob:example.org", "hello"))]);
    assert_eq!(app.cur().lines.len(), n, "an edit is never a second line");
    let line = app.cur().lines.last().unwrap();
    assert_eq!(*line, Line::Edited(Box::new(public("bob", false, "hello"))));
    assert_eq!(shown(line), "<bob> hello (edited)");
    assert!(rows(&mut app).iter().any(|r| r.ends_with("<bob> hello (edited)")));
    assert!(!rows(&mut app).iter().any(|r| r.contains("helo")));
    // A second edit replaces again, still one `(edited)`.
    feed(&mut app, false, vec![("$e2", edit("$1", "@bob:example.org", "hello!"))]);
    assert_eq!(shown(app.cur().lines.last().unwrap()), "<bob> hello! (edited)");
    assert_eq!(app.cur().lines.len(), n);
}

#[test]
fn test_edit_from_other_sender_ignored() {
    let mut app = with_msg();
    let n = app.cur().lines.len();
    // armin cannot rewrite bob's message, not even an op can.
    feed(&mut app, false, vec![("$e1", edit("$1", "@armin:remote.tld", "pwned"))]);
    feed(&mut app, false, vec![("$e2", edit("$1", "@carla:example.org", "pwned"))]);
    assert_eq!(app.cur().lines.len(), n);
    assert_eq!(*app.cur().lines.last().unwrap(), public("bob", false, "helo"));
    // A line with no known sender (not from the Matrix side) is never edited.
    feed(&mut app, false, vec![("$2", public("bob", false, "x"))]);
    feed(&mut app, false, vec![("$e3", edit("$2", "@bob:example.org", "y"))]);
    assert_eq!(*app.cur().lines.last().unwrap(), public("bob", false, "x"));
}

#[test]
fn test_edit_before_original_applies_on_backfill() {
    let mut app = app();
    app.switch(1);
    // The edit arrives live; its original only with older history.
    feed(&mut app, false, vec![("$e", edit("$old", "@bob:example.org", "new"))]);
    let n = app.cur().lines.len();
    feed(&mut app, true, vec![("$old", bob("old"))]);
    assert_eq!(app.cur().lines.len(), n + 1);
    assert_eq!(shown(&app.cur().lines[0]), "<bob> new (edited)");
    // Same batch: original then edit.
    feed(
        &mut app,
        true,
        vec![
            ("$a", bob("a")),
            ("$ea", edit("$a", "@bob:example.org", "A")),
        ],
    );
    assert_eq!(shown(&app.cur().lines[0]), "<bob> A (edited)");
}

#[test]
fn test_redaction_shows_deleted() {
    let mut app = with_msg();
    let n = app.cur().lines.len();
    feed(&mut app, false, vec![("$r", redact("$1", "@bob:example.org", None))]);
    assert_eq!(app.cur().lines.len(), n);
    assert_eq!(shown(app.cur().lines.last().unwrap()), "<bob> * message deleted");
    // Once deleted, an edit cannot bring it back.
    feed(&mut app, false, vec![("$e", edit("$1", "@bob:example.org", "back"))]);
    assert_eq!(shown(app.cur().lines.last().unwrap()), "<bob> * message deleted");
}

#[test]
fn test_redaction_needs_sender_or_op() {
    let mut app = with_msg();
    // armin (power 0) cannot delete bob's message.
    feed(&mut app, false, vec![("$r1", redact("$1", "@armin:remote.tld", Some("x")))]);
    assert_eq!(*app.cur().lines.last().unwrap(), public("bob", false, "helo"));
    // carla (power 100) can, with a reason.
    feed(&mut app, false, vec![("$r2", redact("$1", "@carla:example.org", Some("spam")))]);
    assert_eq!(shown(app.cur().lines.last().unwrap()), "<bob> * message deleted (spam)");
}

#[test]
fn test_reply_renders_quote() {
    let mut app = with_msg();
    let reply = Line::Reply {
        nick: "armin".into(),
        own: false,
        to: "$1".into(),
        quote: "fallback".into(),
        text: "yes".into(),
    };
    feed(&mut app, false, vec![("$2", by("@armin:remote.tld", reply))]);
    // The original is in the window: its nick and text are the quote.
    assert_eq!(shown(app.cur().lines.last().unwrap()), "<armin> > bob: helo | yes");
    // Editing the original updates the quote.
    feed(&mut app, false, vec![("$e", edit("$1", "@bob:example.org", "hello"))]);
    assert_eq!(shown(app.cur().lines.last().unwrap()), "<armin> > bob: hello | yes");
    // Not in the window: the body fallback quote stays.
    let far = Line::Reply {
        nick: "armin".into(),
        own: false,
        to: "$gone".into(),
        quote: "fallback".into(),
        text: "yes".into(),
    };
    feed(&mut app, false, vec![("$3", by("@armin:remote.tld", far))]);
    assert_eq!(shown(app.cur().lines.last().unwrap()), "<armin> > fallback | yes");
    // A reply can be edited too.
    feed(&mut app, false, vec![("$e3", edit("$3", "@armin:remote.tld", "no"))]);
    assert_eq!(shown(app.cur().lines.last().unwrap()), "<armin> > fallback | no (edited)");
}

#[test]
fn test_reply_mentions_highlight() {
    let mut app = with_msg();
    let reply = Line::Reply {
        nick: "armin".into(),
        own: false,
        to: "$1".into(),
        quote: String::new(),
        text: "carla look".into(),
    };
    app.switch(2);
    feed(&mut app, false, vec![("$2", by("@armin:remote.tld", reply))]);
    assert!(app.windows[1].hilite);
}

#[test]
fn test_edit_redact_reply_commands() {
    let mut app = with_msg();
    feed(
        &mut app,
        false,
        vec![
            ("$o1", by("@carla:example.org", public("carla", true, "first"))),
            (
                "$o2",
                by(
                    "@carla:example.org",
                    Line::Action {
                        nick: "carla".into(),
                        own: true,
                        text: "waves".into(),
                    },
                ),
            ),
        ],
    );
    assert_eq!(
        typed(&mut app, "/edit fixed"),
        vec![Effect::Edit {
            room_id: rid(),
            event_id: "$o2".into(),
            text: "fixed".into(),
            emote: true
        }]
    );
    assert_eq!(
        typed(&mut app, "/edit 2 first!"),
        vec![Effect::Edit {
            room_id: rid(),
            event_id: "$o1".into(),
            text: "first!".into(),
            emote: false
        }]
    );
    assert!(typed(&mut app, "/edit 3 nope").is_empty());
    assert_eq!(
        last(&app),
        Line::Error("/edit: no 3rd-last message of yours in this window".into())
    );
    assert_eq!(
        typed(&mut app, "/redact 2 oops"),
        vec![Effect::Redact {
            room_id: rid(),
            event_id: "$o1".into(),
            reason: Some("oops".into())
        }]
    );
    assert_eq!(
        typed(&mut app, "/reply bob hi"),
        vec![Effect::Reply {
            room_id: rid(),
            event_id: "$1".into(),
            text: "hi".into()
        }]
    );
    assert!(typed(&mut app, "/reply nobody hi").is_empty());
    assert_eq!(last(&app), Line::Error("/reply: no message from nobody in this window".into()));
    // Not in a channel.
    app.switch(0);
    assert!(typed(&mut app, "/edit x").is_empty());
    // A deleted own message is skipped.
    app.switch(1);
    feed(&mut app, false, vec![("$r", redact("$o2", "@carla:example.org", None))]);
    assert_eq!(
        typed(&mut app, "/redact"),
        vec![Effect::Redact {
            room_id: rid(),
            event_id: "$o1".into(),
            reason: None
        }]
    );
}
