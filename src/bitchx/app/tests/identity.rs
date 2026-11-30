//! `/trust reset`, its hidden password prompt, `/recover setup` and the
//! never-logged recovery key, and the unverified-device warning.

use super::*;

use crate::bitchx::e2ee::OwnTrust;
use crate::bitchx::model::Secret;

const KEY: &str = "EsTc 9Xyz Qw3r";

fn all_text(app: &App) -> String {
    let lines = app.windows.iter().flat_map(|w| w.lines.iter());
    lines.map(|l| format!("{l:?}")).collect::<Vec<_>>().join("\n")
}

#[test]
fn test_trust_reset_asks_and_sends_only_on_y() {
    let mut app = app();
    // asking sends nothing and says what a reset does
    assert_eq!(typed(&mut app, "/trust reset"), vec![]);
    assert!(matches!(last(&app), Line::Info(t)
        if t.contains("NEW identity") && t.contains("verify you again") && t.ends_with("[y/n]")));
    assert_eq!(app.confirm, Some(Confirm::ResetIdentity));
    // n: nothing sent, and "n" is not a message either
    assert_eq!(typed(&mut app, "n"), vec![]);
    assert_eq!(app.confirm, None);
    assert_eq!(last(&app), Line::Info("Identity not reset".into()));
    // anything but y/yes declines
    typed(&mut app, "/trust reset");
    assert_eq!(typed(&mut app, "sure"), vec![]);
    // y: the reset effect
    typed(&mut app, "/trust reset");
    assert_eq!(typed(&mut app, "y"), vec![Effect::ResetIdentity]);
    typed(&mut app, "/trust reset");
    assert_eq!(typed(&mut app, "YES"), vec![Effect::ResetIdentity]);
    // plain /trust still only shows the status
    assert_eq!(typed(&mut app, "/trust"), vec![Effect::Trust]);
}

#[test]
fn test_reset_password_is_hidden_and_never_kept() {
    let mut app = app();
    app.handle_key(alt('2'));
    app.handle_mx(MxEvent::PasswordNeeded);
    assert!(app.password_prompt);
    assert!(app.input.is_hidden());
    assert!(matches!(last(&app), Line::Info(t) if t.contains("password") && t.contains("hidden")));

    for c in "hunter2 /quit".chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
    // drawn as stars, whatever it looks like
    assert_eq!(app.input.display_chars(), vec!['*'; 13]);
    let fx = app.handle_key(key(KeyCode::Enter));
    // goes to the reset only: not a /command, not a room message
    assert_eq!(fx, vec![Effect::ResetPassword(Some(Secret::new("hunter2 /quit")))]);
    assert!(!app.password_prompt && !app.input.is_hidden() && !app.quit);
    // not echoed, not in any window or log queue, not in history
    assert!(!all_text(&app).contains("hunter2"));
    assert!(
        app.windows
            .iter()
            .all(|w| w.log_queue.iter().all(|(_, l)| !format!("{l:?}").contains("hunter2")))
    );
    app.handle_key(key(KeyCode::Up));
    assert!(!app.input.text().contains("hunter2"));
    // the effect's debug form (used for error lines) is redacted
    assert!(!format!("{fx:?}").contains("hunter2"));

    // the next line is a normal line again
    app.handle_key(ctrl('u'));
    assert!(matches!(typed(&mut app, "hello")[..], [Effect::Send { .. }]));

    // an empty line cancels the waiting reset
    app.handle_mx(MxEvent::PasswordNeeded);
    assert_eq!(app.handle_key(key(KeyCode::Enter)), vec![Effect::ResetPassword(None)]);
    assert_eq!(last(&app), Line::Info("Identity reset cancelled".into()));
}

#[test]
fn test_recover_setup_effect() {
    let mut app = app();
    assert_eq!(typed(&mut app, "/recover setup"), vec![Effect::RecoverSetup]);
    // "setup" is not masked in history: Up brings back a runnable command
    app.handle_key(key(KeyCode::Up));
    assert_eq!(app.input.text(), "/recover setup");
}

#[test]
fn test_recovery_key_shown_once_never_logged() {
    let mut app = app();
    app.handle_key(alt('2'));
    let line = Line::Secret(Secret::new(KEY));
    app.handle_mx(MxEvent::Info { room_id: None, line: line.clone() });
    // shown in the current window
    assert_eq!(last(&app), line);
    assert!(rows(&mut app).iter().any(|r| r.contains(KEY)));
    // never logged: not loggable, not in the window's log queue
    assert!(!crate::bitchx::logfile::loggable(&line));
    assert!(app.cur().log_queue.iter().all(|(_, l)| !matches!(l, Line::Secret(_))));
    // not searchable: /lastlog finds nothing
    assert!(!crate::bitchx::lastlog::searchable(&line));
    let hits =
        crate::bitchx::lastlog::search(std::slice::from_ref(&line), &[0], "#room", "EsTc", false);
    assert!(hits.iter().all(|l| !matches!(l, Line::Lastlog { .. })), "{hits:?}");
    typed(&mut app, "/lastlog EsTc");
    assert!(app.cur().lines.iter().all(|l| !matches!(l, Line::Lastlog { .. })));
    // the debug form (debug log, error lines) is redacted
    assert!(!format!("{line:?}").contains("EsTc"));
    // no desktop notification
    assert!(app.take_notify().is_none());
}

#[test]
fn test_unverified_device_warning_in_status_window() {
    let mut app = app();
    app.handle_key(alt('2'));
    let before = app.windows[0].lines.len();
    // fine: silent
    let ok = OwnTrust {
        identity: true,
        cross_signed: true,
        private_keys: true,
        recovery: true,
    };
    app.handle_mx(MxEvent::OwnTrust(ok));
    assert_eq!(app.windows[0].lines.len(), before);
    // identity made elsewhere, this device unsigned, no recovery
    app.handle_mx(MxEvent::OwnTrust(OwnTrust { identity: true, ..OwnTrust::default() }));
    let new = &app.windows[0].lines[before..];
    assert!(matches!(&new[0], Line::Error(t) if t.contains("not verified by your identity")
        && t.contains("/recover <key>") && t.contains("/trust reset")));
    assert!(matches!(&new[1], Line::Error(t) if t.contains("/recover setup")));
    // in the status window, not the channel being looked at
    assert!(
        app.cur()
            .lines
            .iter()
            .all(|l| !matches!(l, Line::Error(t) if t.contains("not verified")))
    );
}
