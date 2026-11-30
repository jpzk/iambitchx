//! Per-window and per-session state types: numbered [`Window`]s, pending
//! y/n confirmations and key verifications, and the self-whois probe.

use std::collections::{HashMap, HashSet};

use matrix_sdk::ruma::{OwnedRoomId, OwnedUserId, UserId};

use crate::bitchx::media::{MEDIA_KEEP, MediaRef};
use crate::bitchx::model::{Line, RoomSnapshot, nick_of, short_quote};

pub(super) const MAX_LINES: usize = 2000;
/// Parked edits/redactions per window (targets not loaded yet).
const MAX_PENDING: usize = 500;

/// Now, in unix millis.
pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// One numbered window: the status window (no room) or a room.
#[derive(Clone, Debug, Default)]
pub(crate) struct Window {
    pub room: RoomSnapshot,
    pub lines: Vec<Line>,
    /// When each of `lines` happened (unix millis): the event's
    /// `origin_server_ts`, or the time a client line was printed.
    pub times: Vec<i64>,
    pub(super) ids: HashSet<String>,
    /// The event id of each of `lines` (parallel to `lines`), if any.
    pub(super) eids: Vec<Option<String>>,
    /// Who sent each message event seen here (event id -> mxid): an edit
    /// only applies from the original sender.
    pub(super) senders: HashMap<String, String>,
    /// Edits/redactions whose target is not (yet) in the window, by target;
    /// applied when a backfill brings the target in.
    pub(super) pending: HashMap<String, (i64, Line)>,
    /// When each edited event was last replaced (newest edit wins).
    pub(super) edited_at: HashMap<String, i64>,
    pub unread: bool,
    /// Unread mention (BitchX `AUTO_REPLY)`: shown apart in `Act:`.
    pub hilite: bool,
    /// Rows scrolled up from the bottom (PageUp/PageDown).
    pub scroll: usize,
    pub backfill_requested: bool,
    /// F29: the room name cannot be trusted as a channel name (it clashes
    /// with another window, or poses as an alias on our own server, which
    /// real aliases never show), or (M-03) is a room name, not an alias, so
    /// it reads like one of our own aliases: the room ID is shown instead.
    pub spoof: bool,
    /// Lines pushed since the last [`super::App::flush_log`], for the log
    /// file: (time, line). Only [`crate::bitchx::logfile::loggable`] lines.
    pub(super) log_queue: Vec<(i64, Line)>,
    /// Message events in the scrollback, oldest first: (event id, body).
    /// `/react` picks from the end; reactions quote from it.
    pub msgs: Vec<(String, String)>,
    /// The newest event seen live (or the newest of the first backfill):
    /// what a read receipt points at.
    pub last_event: Option<String>,
    /// The event our last read receipt went to (never sent twice).
    pub receipt_sent: Option<String>,
    /// Nicks typing right now (`m.typing`, ourselves left out).
    pub typing: Vec<String>,
    /// Media messages seen in this window, oldest first, for `/get`.
    pub media: Vec<MediaRef>,
    /// The last media number handed out (`[m.image #n]`).
    pub(super) media_seq: usize,
}

impl Window {
    pub(crate) fn room_id(&self) -> Option<&OwnedRoomId> {
        self.room.room_id.as_ref()
    }

    /// The `#channel` shown in the prompt and status line.
    pub(crate) fn channel(&self) -> Option<&str> {
        self.room.room_id.as_ref().map(|id| {
            if self.spoof {
                id.as_str()
            } else {
                self.room.name.as_str()
            }
        })
    }

    /// In a query (DM) window, `<nick>` lines become BitchX query lines:
    /// `[msg(peer)] text` for ours and `[peer(mxid)] text` for theirs.
    pub(super) fn query_line(&self, line: Line) -> Line {
        match (&self.room.dm_peer, line) {
            (Some(peer), Line::Public { nick, own, text }) => {
                let nick = if own { self.room.name.clone() } else { nick };
                Line::Private { nick, mxid: peer.to_string(), own, text }
            },
            (_, line) => line,
        }
    }

    /// A media line gets the next number of this window and becomes a
    /// `<nick> [m.image #n] name` line; its reference goes to `out` (for
    /// [`Window::add_media`]). An event already shown is not renumbered.
    /// Other lines pass through.
    pub(super) fn number_media(
        &mut self,
        id: Option<&str>,
        line: Line,
        out: &mut Vec<MediaRef>,
    ) -> Line {
        let Line::Media { nick, own, media } = line else {
            return line;
        };
        if id.is_some_and(|id| self.ids.contains(id)) {
            let text = format!("[{}] {}", media.kind, media.name);
            return Line::Public { nick, own, text };
        }
        self.media_seq += 1;
        let n = self.media_seq;
        let text = media.text(n);
        out.push(MediaRef { n, media });
        Line::Public { nick, own, text }
    }

    /// Remember numbered media: in front for backfill (older history),
    /// else at the end. At most [`MEDIA_KEEP`] are kept.
    pub(super) fn add_media(&mut self, mut refs: Vec<MediaRef>, older: bool) {
        if older {
            refs.append(&mut self.media);
            self.media = refs;
        } else {
            self.media.append(&mut refs);
        }
        if self.media.len() > MEDIA_KEEP {
            let n = self.media.len() - MEDIA_KEEP;
            self.media.drain(..n);
        }
    }

    /// Append a client-generated line, stamped now.
    pub(super) fn push(&mut self, id: Option<String>, line: Line) -> bool {
        self.push_at(id, now_ms(), line)
    }

    /// Append a line stamped `ts` (unix millis).
    pub(super) fn push_at(&mut self, id: Option<String>, ts: i64, line: Line) -> bool {
        if let Some(id) = &id {
            if !self.ids.insert(id.clone()) {
                return false;
            }
            if let Some(text) = msg_text(&line) {
                self.msgs.push((id.clone(), text.to_string()));
                if self.msgs.len() > MAX_LINES {
                    self.msgs.remove(0);
                }
            }
            self.last_event = Some(id.clone());
        }
        if matches!(line, Line::Edit { .. } | Line::Redact { .. }) {
            self.relate(ts, line);
            return false;
        }
        let mut line = line;
        self.resolve_reply(&mut line);
        if crate::bitchx::logfile::loggable(&line) {
            if self.log_queue.len() >= MAX_LINES {
                self.log_queue.remove(0);
            }
            self.log_queue.push((ts, line.clone()));
        }
        self.lines.push(line);
        self.times.push(ts);
        self.eids.push(id.clone());
        if self.lines.len() > MAX_LINES {
            let n = self.lines.len() - MAX_LINES;
            self.lines.drain(..n);
            self.times.drain(..n);
            self.eids.drain(..n);
        }
        if let Some(id) = id
            && let Some((ts, op)) = self.pending.remove(&id)
        {
            self.relate(ts, op);
        }
        true
    }

    pub(super) fn prepend(&mut self, lines: Vec<(Option<String>, i64, Line)>) {
        let mut fresh = vec![];
        let mut times = vec![];
        let mut msgs = vec![];
        let mut last = None;
        let mut eids = vec![];
        let mut ops = vec![];
        for (id, ts, line) in lines {
            if let Some(id) = &id {
                if !self.ids.insert(id.clone()) {
                    continue;
                }
                if let Some(text) = msg_text(&line) {
                    msgs.push((id.clone(), text.to_string()));
                }
                last = Some(id.clone());
            }
            if matches!(line, Line::Edit { .. } | Line::Redact { .. }) {
                ops.push((ts, line));
                continue;
            }
            fresh.push(line);
            times.push(ts);
            eids.push(id);
        }
        let n = fresh.len();
        fresh.append(&mut self.lines);
        times.append(&mut self.times);
        eids.append(&mut self.eids);
        self.lines = fresh;
        self.times = times;
        msgs.append(&mut self.msgs);
        let over = msgs.len().saturating_sub(MAX_LINES);
        msgs.drain(..over);
        self.msgs = msgs;
        if self.last_event.is_none() {
            self.last_event = last;
        }
        self.eids = eids;
        for i in 0..n {
            let mut line = std::mem::replace(&mut self.lines[i], Line::WhoisRule);
            self.resolve_reply(&mut line);
            self.lines[i] = line;
        }
        for (ts, op) in ops {
            self.relate(ts, op);
        }
        for i in 0..n {
            if let Some(id) = self.eids[i].clone()
                && let Some((ts, op)) = self.pending.remove(&id)
            {
                self.relate(ts, op);
            }
        }
    }

    /// Drop all scrollback (`/clear`).
    pub(super) fn clear(&mut self) {
        self.lines.clear();
        self.times.clear();
        self.eids.clear();
    }

    /// Unwrap a Matrix-side [`Line::By`], remembering who sent event `id`.
    pub(super) fn take_sender(&mut self, id: Option<&str>, line: Line) -> Line {
        match line {
            Line::By { mxid, line } => {
                if let Some(id) = id {
                    self.senders.insert(id.to_string(), mxid);
                }
                *line
            },
            l => l,
        }
    }

    /// Where event `id` is in the window.
    pub(super) fn find(&self, id: &str) -> Option<usize> {
        self.eids.iter().rposition(|e| e.as_deref() == Some(id))
    }

    /// Fill a reply's quote from the replied-to line, if it is here.
    fn resolve_reply(&self, line: &mut Line) {
        let Line::Reply { to, quote, .. } = line else {
            return;
        };
        let Some(orig) = self.find(to).map(|i| &self.lines[i]) else {
            return;
        };
        let text = match orig {
            Line::Deleted { .. } => "* message deleted",
            l => l.msg_text().unwrap_or_default(),
        };
        let nick = match orig.msg_nick() {
            Some(("", true)) => self.sender_nick(to).unwrap_or_default(),
            Some((n, _)) => n.to_string(),
            None => String::new(),
        };
        *quote = short_quote(&nick, text);
    }

    /// The nick of whoever sent event `id`, if known.
    fn sender_nick(&self, id: &str) -> Option<String> {
        let mxid = self.senders.get(id)?;
        UserId::parse(mxid.as_str()).ok().map(|u| nick_of(&u))
    }

    /// Apply an edit or redaction (`Line::Edit`/`Line::Redact`, stamped
    /// `ts`) to its target line in place; park it if the target is not here.
    /// An edit counts only from the original sender, a redaction from the
    /// sender or an op (power 50+). Returns whether a line changed.
    pub(super) fn relate(&mut self, ts: i64, op: Line) -> bool {
        let target = match &op {
            Line::Edit { target, .. } | Line::Redact { target, .. } => target.clone(),
            _ => return false,
        };
        let Some(idx) = self.find(&target) else {
            if self.pending.len() >= MAX_PENDING {
                return false;
            }
            let keep_old = self
                .pending
                .get(&target)
                .is_some_and(|(old_ts, old)| matches!(old, Line::Redact { .. }) || *old_ts > ts);
            if !keep_old {
                self.pending.insert(target, (ts, op));
            }
            return false;
        };
        let sender = self.senders.get(&target).cloned();
        match op {
            Line::Edit { mxid, text, .. } => {
                if sender.as_deref() != Some(mxid.as_str()) {
                    return false;
                }
                if self.edited_at.get(&target).is_some_and(|t| *t > ts) {
                    return false;
                }
                let line = std::mem::replace(&mut self.lines[idx], Line::WhoisRule);
                let (line, changed) = match line.clone().edited(text) {
                    Some(new) => (new, true),
                    None => (line, false),
                };
                self.lines[idx] = line;
                if changed {
                    self.edited_at.insert(target.clone(), ts);
                    self.requote(&target);
                }
                changed
            },
            Line::Redact { mxid, reason, .. } => {
                let op_power = self
                    .room
                    .members
                    .iter()
                    .any(|m| m.user_id.as_str() == mxid && m.power >= 50);
                if sender.as_deref() != Some(mxid.as_str()) && !op_power {
                    return false;
                }
                let Some((nick, own)) = self.lines[idx].msg_nick() else {
                    return false;
                };
                let nick = if nick.is_empty() {
                    self.sender_nick(&target).unwrap_or_default()
                } else {
                    nick.to_string()
                };
                self.lines[idx] = Line::Deleted { nick, own, reason };
                self.requote(&target);
                true
            },
            _ => false,
        }
    }

    /// Refresh the quote of every reply to `target` after it changed.
    fn requote(&mut self, target: &str) {
        for i in 0..self.lines.len() {
            if matches!(&self.lines[i], Line::Reply { to, .. } if to == target)
                || matches!(&self.lines[i], Line::Edited(l) if matches!(&**l, Line::Reply { to, .. } if to == target))
            {
                let mut line = std::mem::replace(&mut self.lines[i], Line::WhoisRule);
                match &mut line {
                    Line::Edited(l) => self.resolve_reply(l),
                    l => self.resolve_reply(l),
                }
                self.lines[i] = line;
            }
        }
    }

    /// Members this nick may mean: the displayed (maybe qualified) nick or
    /// the bare localpart, case-insensitively.
    pub(super) fn members_by_nick(&self, nick: &str) -> Vec<OwnedUserId> {
        let nick = nick.to_lowercase();
        let exact: Vec<OwnedUserId> = self
            .room
            .members
            .iter()
            .filter(|m| m.nick.to_lowercase() == nick)
            .map(|m| m.user_id.clone())
            .collect();
        let local: Vec<OwnedUserId> = self
            .room
            .members
            .iter()
            .filter(|m| m.user_id.localpart().to_lowercase() == nick)
            .map(|m| m.user_id.clone())
            .collect();
        // The shown nick is already disambiguated (`bob` next to
        // `bob@evil.org`); a bare localpart shown nowhere (both users
        // qualified) matches all of them.
        if exact.is_empty() { local } else { exact }
    }
}

/// The body of a message line (what `/react` can react to and a reaction
/// quotes); `None` for every other line.
pub(crate) fn msg_text(line: &Line) -> Option<&str> {
    match line {
        Line::Public { text, .. }
        | Line::Action { text, .. }
        | Line::Private { text, .. }
        | Line::Notice { text, .. } => Some(text),
        _ => None,
    }
}

/// The short quote of event `id` if it is a message in `msgs`.
pub(crate) fn quote_of(msgs: &[(String, String)], id: &str) -> Option<String> {
    msgs.iter()
        .rev()
        .find(|(e, _)| e == id)
        .map(|(_, t)| crate::bitchx::text::short_quote(t))
}

/// A y/n question waiting for the next input line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Confirm {
    /// `/encrypt` in this room.
    Encrypt(OwnedRoomId),
    /// Create `#localpart` on our server after a `/join` 404.
    Create(String),
    /// `/trust reset`: a new cross-signing identity.
    ResetIdentity,
}

/// A key verification in progress with another user (or own device).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PendingVerify {
    pub user: OwnedUserId,
    pub flow_id: String,
    pub device: Option<String>,
    pub room_id: Option<OwnedRoomId>,
    pub we_started: bool,
    /// E4: what the emoji verify, shown in the SAS and done lines.
    pub subject: String,
    /// requested / ready / emoji / confirmed.
    pub state: &'static str,
    /// Several flows with this user reached SAS: the emoji shown cannot be
    /// tied to this flow, so `/verify confirm` refuses it (F44).
    pub ambiguous: bool,
    /// C3: the raw text of the SAS block rendered for this flow (set with
    /// state "emoji"); `/verify confirm` is refused without it and carries it
    /// so the Matrix side confirms only a SAS with exactly these emoji.
    pub shown: Option<String>,
}

/// DBG flood guard: at most this many DBG lines per second per window.
pub(crate) const DBG_PER_SEC: u32 = 20;

/// The connect-time self-whois: its lines are swallowed, the `ircname` row
/// becomes [`App::display_name`](crate::bitchx::app::App::display_name).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Probe {
    /// Not sent yet (sent on the first lag measurement, i.e. once online).
    #[default]
    Start,
    /// Sent; `rule` = the leading `WhoisRule` was swallowed.
    Pending {
        rule: bool,
    },
    /// Inside our own whois block.
    Block,
    Done,
}
