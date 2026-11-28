//! `/edit`, `/redact` and `/reply`: find the message in the current window
//! (see [`crate::bitchx::relations`]) and ask the Matrix side to relate to
//! it. The result comes back through sync and is applied to the window.

use crate::bitchx::app::App;
use crate::bitchx::model::{Effect, Line};
use crate::bitchx::relations::{last_of, nth_own};

/// `1st`, `2nd`, `3rd`, `4th` ... for the "no message" errors.
fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

impl App {
    /// The event id of our `n`th-last message here, or an error line.
    fn own_msg(&mut self, cmd: &str, n: usize) -> Option<String> {
        let win = self.cur();
        let found = nth_own(&win.lines, &win.eids, n);
        if found.is_none() {
            let which = if n == 1 {
                "last".to_string()
            } else {
                format!("{}-last", ordinal(n))
            };
            self.error(format!("/{cmd}: no {which} message of yours in this window"));
        }
        found
    }

    /// `/edit [N] text`.
    pub(super) fn edit_cmd(&mut self, n: usize, text: String) -> Vec<Effect> {
        let Some(room_id) = self.current_room() else {
            return vec![];
        };
        let Some(event_id) = self.own_msg("edit", n) else {
            return vec![];
        };
        let emote =
            self.cur()
                .find(&event_id)
                .map(|i| &self.cur().lines[i])
                .is_some_and(|l| match l {
                    Line::Edited(l) => matches!(**l, Line::Action { .. }),
                    l => matches!(l, Line::Action { .. }),
                });
        vec![Effect::Edit { room_id, event_id, text, emote }]
    }

    /// `/redact [N] [reason]`.
    pub(super) fn redact_cmd(&mut self, n: usize, reason: Option<String>) -> Vec<Effect> {
        let Some(room_id) = self.current_room() else {
            return vec![];
        };
        let Some(event_id) = self.own_msg("redact", n) else {
            return vec![];
        };
        vec![Effect::Redact { room_id, event_id, reason }]
    }

    /// `/reply NICK text`.
    pub(super) fn reply_cmd(&mut self, target: &str, text: String) -> Vec<Effect> {
        let Some(room_id) = self.current_room() else {
            return vec![];
        };
        let win = self.cur();
        let Some(event_id) = last_of(&win.lines, &win.eids, target, &self.nick) else {
            self.error(format!("/reply: no message from {target} in this window"));
            return vec![];
        };
        vec![Effect::Reply { room_id, event_id, text }]
    }
}
