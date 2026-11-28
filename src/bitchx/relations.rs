//! # Replies, edits and redactions
//!
//! Pure helpers for the Matrix relations shown in IRC terms: the rich
//! reply fallback (`> <@alice:x> quoted` + blank line before the text, as
//! sent by clients before Matrix 1.13) is stripped from the body and turned
//! into the short quote of `<nick> > quote | text`; `/edit [N]` and
//! `/redact [N]` pick the Nth-last own message of a window.

use crate::bitchx::model::{Line, short_quote};

/// Split a reply body into the quote of its fallback (if it has one) and
/// the reply text. A body without fallback is returned as the text.
pub(crate) fn strip_reply_fallback(body: &str) -> (Option<String>, String) {
    if !body.starts_with("> ") && !body.starts_with(">\n") && body != ">" {
        return (None, body.to_string());
    }
    let mut quoted = vec![];
    let mut rest = vec![];
    let mut in_quote = true;
    for line in body.split('\n') {
        if in_quote && (line.starts_with("> ") || line == ">") {
            quoted.push(line.strip_prefix("> ").unwrap_or(""));
            continue;
        }
        if in_quote {
            in_quote = false;
            if line.is_empty() {
                continue;
            }
        }
        rest.push(line);
    }
    let first = quoted.first().copied().unwrap_or_default();
    // `<@alice:x> text` (or `* <@alice:x> emote`): the localpart as nick.
    let first = first.strip_prefix("* ").unwrap_or(first);
    let quote = match first.strip_prefix('<').and_then(|s| s.split_once("> ")) {
        Some((who, text)) => {
            let nick = who.strip_prefix('@').and_then(|w| w.split(':').next()).unwrap_or(who);
            short_quote(nick, text)
        },
        None => short_quote("", first),
    };
    (Some(quote), rest.join("\n"))
}

/// Whether `line` is a message we can still edit or redact (not deleted,
/// not a client line).
fn live_msg(line: &Line) -> bool {
    !matches!(line, Line::Deleted { .. }) && line.msg_text().is_some()
}

/// The event id of the `n`th-last (1-based) own message among `lines`
/// (event ids parallel in `eids`).
pub(crate) fn nth_own(lines: &[Line], eids: &[Option<String>], n: usize) -> Option<String> {
    lines
        .iter()
        .zip(eids)
        .rev()
        .filter(|(l, id)| id.is_some() && live_msg(l) && l.msg_nick().is_some_and(|(_, own)| own))
        .nth(n.checked_sub(1)?)
        .and_then(|(_, id)| id.clone())
}

/// The event id of `nick`'s last message among `lines`, case-insensitive;
/// `own_nick` is what our own lines answer to.
pub(crate) fn last_of(
    lines: &[Line],
    eids: &[Option<String>],
    nick: &str,
    own_nick: &str,
) -> Option<String> {
    let want = nick.to_lowercase();
    lines
        .iter()
        .zip(eids)
        .rev()
        .filter(|(l, id)| id.is_some() && live_msg(l))
        .find(|(l, _)| match l.msg_nick() {
            Some((_, true)) => own_nick.to_lowercase() == want,
            Some((n, false)) => n.to_lowercase() == want,
            None => false,
        })
        .and_then(|(_, id)| id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public(nick: &str, own: bool, text: &str) -> Line {
        Line::Public { nick: nick.into(), own, text: text.into() }
    }

    #[test]
    fn test_strip_reply_fallback() {
        let (q, t) = strip_reply_fallback("> <@alice:x.org> hello there\n> second\n\nsure");
        assert_eq!(q.as_deref(), Some("alice: hello there"));
        assert_eq!(t, "sure");
        // No fallback: the body is the text.
        assert_eq!(strip_reply_fallback("plain"), (None, "plain".into()));
        assert_eq!(strip_reply_fallback(">no space").1, ">no space");
        // Long quotes are cut.
        let (q, _) = strip_reply_fallback(&format!("> <@bob:x> {}\n\nok", "a".repeat(80)));
        assert!(q.unwrap().ends_with("..."));
        // Emote fallback.
        let (q, t) = strip_reply_fallback("> * <@bob:x> waves\n\nhi");
        assert_eq!(q.as_deref(), Some("bob: waves"));
        assert_eq!(t, "hi");
    }

    #[test]
    fn test_nth_own_and_last_of() {
        let lines = vec![
            public("me", true, "one"),
            public("bob", false, "b1"),
            public("me", true, "two"),
            Line::Deleted { nick: "me".into(), own: true, reason: None },
            Line::Info("x".into()),
            public("Bob", false, "b2"),
        ];
        let eids: Vec<Option<String>> = ["$1", "$2", "$3", "$4", "", "$6"]
            .iter()
            .map(|s| (!s.is_empty()).then(|| s.to_string()))
            .collect();
        assert_eq!(nth_own(&lines, &eids, 1).as_deref(), Some("$3"));
        assert_eq!(nth_own(&lines, &eids, 2).as_deref(), Some("$1"));
        assert_eq!(nth_own(&lines, &eids, 3), None);
        assert_eq!(nth_own(&lines, &eids, 0), None);
        assert_eq!(last_of(&lines, &eids, "bob", "me").as_deref(), Some("$6"));
        assert_eq!(last_of(&lines, &eids, "ME", "me").as_deref(), Some("$3"));
        assert_eq!(last_of(&lines, &eids, "carla", "me"), None);
    }
}
