//! # BitchX slash-command parser
//!
//! Pure parsing of the text typed after a leading `/` in the message bar.
//! Nothing here knows about Matrix; dispatch happens elsewhere.
use std::fmt;

use crate::bitchx::channels::{ListArgs, parse_list_args};
use crate::bitchx::media::{GetArgs, parse_get, parse_upload};

mod secret;

pub(crate) use self::secret::{Secret, mask_secret, redact_secret};

/// A parsed BitchX/IRC-style slash command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum BitchxCommand {
    Msg {
        target: String,
        text: String,
    },
    Me {
        text: String,
    },
    Action {
        text: String,
    },
    Join {
        room: String,
        key: Option<String>,
    },
    Part {
        room: Option<String>,
        reason: Option<String>,
    },
    Leave,
    Quit {
        reason: Option<String>,
    },
    Nick {
        nick: String,
    },
    Topic {
        topic: String,
    },
    Away {
        reason: Option<String>,
    },
    Back,
    Clear,
    Close,
    Who {
        target: Option<String>,
    },
    Whois {
        target: String,
    },
    /// `/channels` (hidden alias `/rooms`): the joined channels.
    Channels,
    Names {
        target: Option<String>,
    },
    /// `/list [server] [-s text]`: the public channel directory.
    List(ListArgs),
    /// `/mode [#chan] [+imt-imt] [+o|+b nick ...]`: room modes mapped onto Matrix
    /// state; bare `/mode` prints them.
    Mode {
        target: Option<String>,
        modes: Option<String>,
    },
    /// `/create #x [-public] [-noencrypt]`: a new room with alias `#x` on our server.
    Create {
        room: String,
        public: bool,
        encrypt: bool,
    },
    /// `/alias [[-]NAME [body]]`: list, show, define or (`-NAME`) remove a
    /// user alias.
    UserAlias {
        name: Option<String>,
        body: Option<String>,
    },
    /// `/bind [[-]KEY [/command]]`: list, show, bind or (`-KEY`) unbind a key.
    Bind {
        key: Option<String>,
        command: Option<String>,
    },
    /// `/alias add|del #x:server`: an alias for the current room.
    Alias {
        add: bool,
        alias: String,
    },
    /// `/publish on|off`: list the current room in the room directory.
    Publish(bool),
    Ban {
        target: String,
        reason: Option<String>,
    },
    Unban {
        target: String,
    },
    /// `/kickban nick [reason]`: on Matrix a ban also removes the user.
    Kickban {
        target: String,
        reason: Option<String>,
    },
    /// `/power nick <0..100>`: a raw power level.
    Power {
        target: String,
        level: i64,
    },
    Kick {
        target: String,
        reason: Option<String>,
    },
    Op {
        target: String,
    },
    Deop {
        target: String,
    },
    Invite {
        target: String,
        room: Option<String>,
    },
    /// `/query nick`; `/query` alone ends the current query.
    Query {
        target: Option<String>,
    },
    Ctcp {
        target: String,
        text: String,
    },
    /// `/ignore` lists; `/ignore NICK|@user:server` ignores.
    Ignore {
        pattern: Option<String>,
    },
    Unignore {
        pattern: String,
    },
    Window {
        target: Option<String>,
    },
    NextWindow,
    PrevWindow,
    /// `/window split on|off|toggle`: the top status bar.
    WindowSplit(Option<bool>),
    Version,
    Help,
    /// `/encrypt`: enable megolm in the current room (asks y/n first).
    Encrypt,
    /// `/verify [accept|start|confirm|mismatch|cancel] <user> [device]`.
    Verify(VerifyCmd),
    /// `/devices [user]`: list devices with verified flags.
    Devices {
        user: Option<String>,
    },
    /// `/trust`: own cross-signing status.
    Trust,
    /// `/trust reset`: new cross-signing identity (asks y/n first).
    TrustReset,
    /// `/recover setup`: enable secret storage + key backup, show the new
    /// recovery key once.
    RecoverSetup,
    /// `/recover <recovery key>`: import secrets from secure backup.
    Recover {
        key: Secret,
    },
    /// `/set`: list all variables; `/set NAME`: show one; `/set NAME value`: set it.
    Set {
        name: Option<String>,
        value: Option<String>,
    },
    /// `/lastlog [-i] TEXT`: search the current window (`-i`: any case).
    Lastlog {
        pattern: String,
        ignore_case: bool,
    },
    /// `/lastlog -clear`: remove the `/lastlog` output from the window.
    LastlogClear,
    /// `/react <emoji|text> [N]`: react to the last (N = 1) or Nth-last message.
    React {
        key: String,
        nth: usize,
    },
    /// `/get [-o] [N | #N]`: save the Nth-last (or shown `#N`) media of the
    /// window; `-o` also opens it (passive types only, see `risky_to_open`).
    Get(GetArgs),
    /// `/upload PATH [caption]`: send a local file.
    Upload {
        path: String,
        caption: Option<String>,
    },
    /// `/theme`: open the theme picker; `/theme name`: switch to a theme.
    Theme {
        name: Option<String>,
    },
    /// `/edit [N] text`: replace our last (or Nth-last) message in the window.
    Edit {
        n: usize,
        text: String,
    },
    /// `/redact [N] [reason]`: delete our last (or Nth-last) message.
    Redact {
        n: usize,
        reason: Option<String>,
    },
    /// `/reply NICK text`: a rich reply to NICK's last message in the window.
    Reply {
        target: String,
        text: String,
    },
}

/// `/verify` subcommands.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum VerifyCmd {
    /// `/verify`: list pending verifications.
    List,
    /// `flow` picks one of several pending flows with `user` (F44).
    Accept {
        user: String,
        flow: Option<String>,
    },
    Start {
        user: String,
        device: Option<String>,
    },
    Confirm {
        user: String,
        flow: Option<String>,
    },
    Mismatch {
        user: String,
        flow: Option<String>,
    },
    Cancel {
        user: String,
        flow: Option<String>,
    },
}

/// Why a slash command could not be parsed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum BitchxError {
    UnknownCommand(String),
    MissingArgument { command: &'static str, argument: &'static str },
    InvalidArgument { command: &'static str, argument: String },
}

impl fmt::Display for BitchxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BitchxError::UnknownCommand(cmd) => {
                write!(f, "Unknown command: {}", cmd.to_uppercase())
            },
            BitchxError::MissingArgument { command, argument } => {
                write!(f, "/{command}: missing argument <{argument}>")
            },
            BitchxError::InvalidArgument { command, argument } => {
                write!(f, "/{command}: invalid argument {argument:?}")
            },
        }
    }
}

impl std::error::Error for BitchxError {}

/// Every command word understood by [`parse`], including aliases, for `/help`.
pub(crate) const COMMAND_NAMES: &[&str] = &[
    "action",
    "alias",
    "away",
    "back",
    "ban",
    "bind",
    "channels",
    "clear",
    "close",
    "create",
    "ctcp",
    "deop",
    "devices",
    "edit",
    "encrypt",
    "exit",
    "get",
    "help",
    "ignore",
    "invite",
    "j",
    "join",
    "kick",
    "kickban",
    "lastlog",
    "leave",
    "list",
    "me",
    "mircslap",
    "mircslaps",
    "mode",
    "msg",
    "names",
    "next",
    "nick",
    "op",
    "part",
    "power",
    "prev",
    "previous",
    "publish",
    "query",
    "quit",
    "react",
    "recover",
    "redact",
    "reply",
    "set",
    "slap",
    "slaps",
    "theme",
    "topic",
    "trust",
    "unban",
    "unignore",
    "upload",
    "verify",
    "version",
    "who",
    "whois",
    "window",
];

/// The original BitchX slap (script/menu.bx:1385).
pub(crate) fn slap_text(nick: &str) -> String {
    format!("slaps {nick} around a bit with a substantially large Brown Cow...")
}

/// The classic mIRC slap.
pub(crate) fn mircslap_text(nick: &str) -> String {
    format!("slaps {nick} around a bit with a large trout")
}

/// Split off the first whitespace-delimited word, returning it and the rest
/// with only the separating whitespace removed (so bodies keep their spaces).
fn split_word(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();

    if s.is_empty() {
        return None;
    }

    let end = s.find(char::is_whitespace).unwrap_or(s.len());

    Some((&s[..end], s[end..].trim_start()))
}

/// Whether a word is a `/alias add|del #x` subcommand (room alias).
fn is_room_alias_sub(w: &str) -> bool {
    crate::bitchx::aliases::ROOM_ALIAS_SUBS.contains(&w.to_lowercase().as_str())
}

/// A `/edit` `/redact` message count: 1..=99.
fn count(w: &str) -> Option<usize> {
    w.parse::<usize>().ok().filter(|n| (1..=99).contains(n))
}

fn missing_arg(command: &'static str, argument: &'static str) -> BitchxError {
    BitchxError::MissingArgument { command, argument }
}

/// Whether a token looks like a Matrix room reference (alias or ID).
fn is_room_ref(s: &str) -> bool {
    s.starts_with('#') || s.starts_with('!')
}

/// Argument cursor for a single command.
struct Args<'a> {
    command: &'static str,
    rest: &'a str,
}

impl<'a> Args<'a> {
    fn word(&mut self) -> Option<String> {
        let (word, rest) = split_word(self.rest)?;
        self.rest = rest;
        Some(word.to_string())
    }

    fn required_word(&mut self, argument: &'static str) -> Result<String, BitchxError> {
        self.word()
            .ok_or(BitchxError::MissingArgument { command: self.command, argument })
    }

    fn peek_word(&self) -> Option<&'a str> {
        split_word(self.rest).map(|(word, _)| word)
    }

    /// The remainder of the line, untouched, or `None` if only whitespace.
    fn rest(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.rest);

        if rest.trim().is_empty() {
            None
        } else {
            Some(rest.to_string())
        }
    }

    fn required_rest(&mut self, argument: &'static str) -> Result<String, BitchxError> {
        self.rest()
            .ok_or(BitchxError::MissingArgument { command: self.command, argument })
    }

    /// Fail if any argument is left over.
    fn finish(self) -> Result<(), BitchxError> {
        let rest = self.rest.trim();

        if rest.is_empty() {
            Ok(())
        } else {
            Err(BitchxError::InvalidArgument { command: self.command, argument: rest.to_string() })
        }
    }

    fn none(self, cmd: BitchxCommand) -> Result<BitchxCommand, BitchxError> {
        self.finish().map(|()| cmd)
    }

    /// [`Self::none`] through a borrow.
    fn none_ref(&mut self, cmd: BitchxCommand) -> Result<BitchxCommand, BitchxError> {
        let rest = std::mem::take(&mut self.rest);
        Args { command: self.command, rest }.none(cmd)
    }
}

/// `/verify` with no args lists; otherwise `<sub> <user> [device|flow]`.
fn parse_verify(args: &mut Args<'_>) -> Result<VerifyCmd, BitchxError> {
    let Some(sub) = args.word() else {
        return Ok(VerifyCmd::List);
    };
    let sub = sub.to_lowercase();
    let cmd = match sub.as_str() {
        "list" => VerifyCmd::List,
        "accept" => VerifyCmd::Accept {
            user: args.required_word("user")?,
            flow: args.word(),
        },
        "start" => {
            let user = args.required_word("user")?;
            VerifyCmd::Start { user, device: args.word() }
        },
        "confirm" | "yes" => VerifyCmd::Confirm {
            user: args.required_word("user")?,
            flow: args.word(),
        },
        "mismatch" | "no" => VerifyCmd::Mismatch {
            user: args.required_word("user")?,
            flow: args.word(),
        },
        "cancel" => VerifyCmd::Cancel {
            user: args.required_word("user")?,
            flow: args.word(),
        },
        _ => return Err(BitchxError::InvalidArgument { command: "verify", argument: sub }),
    };
    let rest = std::mem::take(&mut args.rest).trim().to_string();
    if rest.is_empty() {
        Ok(cmd)
    } else {
        Err(BitchxError::InvalidArgument { command: "verify", argument: rest })
    }
}

/// `/create #x [-public] [-noencrypt]`, flags in any order. The channel is a
/// bare `#x` (our own server) or `#x:our.server`; which server is ours is
/// checked at dispatch.
fn parse_create(args: &mut Args<'_>) -> Result<BitchxCommand, BitchxError> {
    let mut room = None;
    let (mut public, mut encrypt) = (false, true);
    while let Some(w) = args.word() {
        match w.to_lowercase().as_str() {
            "-public" => public = true,
            "-noencrypt" => encrypt = false,
            _ if room.is_none() && w.starts_with('#') && w.len() > 1 => room = Some(w),
            _ => return Err(BitchxError::InvalidArgument { command: "create", argument: w }),
        }
    }
    let room =
        room.ok_or(BitchxError::MissingArgument { command: "create", argument: "#channel" })?;
    Ok(BitchxCommand::Create { room, public, encrypt })
}

/// `/lastlog [-i] TEXT` or `/lastlog -clear`. Flags come first (any case);
/// `--` ends them, so `/lastlog -- -i` searches for `-i`. The text keeps its
/// inner spaces.
fn parse_lastlog(args: &mut Args<'_>) -> Result<BitchxCommand, BitchxError> {
    let mut ignore_case = false;
    while let Some(w) = args.peek_word() {
        match w.to_lowercase().as_str() {
            "-i" => ignore_case = true,
            "-clear" => {
                args.word();
                return args.none_ref(BitchxCommand::LastlogClear);
            },
            "--" => {
                args.word();
                break;
            },
            _ => break,
        }
        args.word();
    }
    let pattern = args.required_rest("text")?.trim().to_string();
    Ok(BitchxCommand::Lastlog { pattern, ignore_case })
}

/// `/react <key> [N]`: a trailing positive number after the key picks the
/// Nth-last message; the key may be text with spaces (`/react lol ok 2`).
fn parse_react(args: &mut Args<'_>) -> Result<BitchxCommand, BitchxError> {
    let rest = args.required_rest("emoji|text")?;
    let rest = rest.trim();
    let (key, nth) = match rest.rsplit_once(char::is_whitespace) {
        Some((key, n)) if !key.trim().is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
            let nth = n.parse::<usize>().ok().filter(|n| *n >= 1).ok_or_else(|| {
                BitchxError::InvalidArgument { command: "react", argument: n.to_string() }
            })?;
            (key.trim(), nth)
        },
        _ => (rest, 1),
    };
    Ok(BitchxCommand::React { key: key.to_string(), nth })
}

/// Parse the text typed after the leading `/`.
///
/// Returns `Ok(None)` for empty/whitespace-only input, which the caller
/// should treat as a normal message.
pub(crate) fn parse(input: &str) -> Result<Option<BitchxCommand>, BitchxError> {
    let Some((word, rest)) = split_word(input) else {
        return Ok(None);
    };

    let lower = word.to_lowercase();
    let canonical: &'static str = match lower.as_str() {
        "exit" => "quit",
        "j" => "join",
        "previous" => "prev",
        "rooms" => "channels",
        other => match COMMAND_NAMES.iter().copied().find(|name| *name == other) {
            Some(name) => name,
            None => return Err(BitchxError::UnknownCommand(word.to_string())),
        },
    };

    let mut args = Args { command: canonical, rest };

    let cmd = match canonical {
        "msg" => {
            let target = args.required_word("target")?;
            let text = args.required_rest("text")?;
            BitchxCommand::Msg { target, text }
        },
        "me" => BitchxCommand::Me { text: args.required_rest("text")? },
        "action" => BitchxCommand::Action { text: args.required_rest("text")? },
        // BitchX menu.bx "Slap" action (script/menu.bx:1385), sent as /me.
        "slap" | "slaps" => {
            let nick = args.required_word("nick")?;
            BitchxCommand::Me { text: slap_text(&nick) }
        },
        "mircslap" | "mircslaps" => {
            let nick = args.required_word("nick")?;
            BitchxCommand::Me { text: mircslap_text(&nick) }
        },
        "join" => {
            let room = args.required_word("channel")?;
            let key = args.word();
            args.finish()?;
            BitchxCommand::Join { room, key }
        },
        "part" => {
            // IRC-style: `/part [#chan] [reason]`; a first word that is not a
            // channel reference starts the reason.
            let room = match args.peek_word() {
                Some(w) if is_room_ref(w) => args.word(),
                _ => None,
            };
            let reason = args.rest();
            BitchxCommand::Part { room, reason }
        },
        // BitchX: /leave is an alias of /part, so it takes the same arguments.
        "leave" if args.peek_word().is_none() => BitchxCommand::Leave,
        "leave" => {
            let room = match args.peek_word() {
                Some(w) if is_room_ref(w) => args.word(),
                _ => None,
            };
            let reason = args.rest();
            BitchxCommand::Part { room, reason }
        },
        "quit" => BitchxCommand::Quit { reason: args.rest() },
        "nick" => BitchxCommand::Nick { nick: args.required_rest("nick")? },
        "topic" => BitchxCommand::Topic { topic: args.required_rest("topic")? },
        "away" => BitchxCommand::Away { reason: args.rest() },
        "back" => args.none(BitchxCommand::Back)?,
        "clear" => args.none(BitchxCommand::Clear)?,
        "close" => args.none(BitchxCommand::Close)?,
        "who" => {
            let target = args.word();
            args.finish()?;
            BitchxCommand::Who { target }
        },
        "names" => {
            let target = args.word();
            args.finish()?;
            BitchxCommand::Names { target }
        },
        "list" => {
            let rest = args.rest().unwrap_or_default();
            match parse_list_args(&rest) {
                Ok(l) => BitchxCommand::List(l),
                Err(_) => {
                    return Err(BitchxError::InvalidArgument {
                        command: "list",
                        argument: rest.trim().to_string(),
                    });
                },
            }
        },
        "channels" => args.none(BitchxCommand::Channels)?,
        "whois" => {
            let target = args.required_word("nick")?;
            args.finish()?;
            BitchxCommand::Whois { target }
        },
        "mode" => {
            // IRC: `/mode #chan +i`; the channel may be left out.
            let target = match args.peek_word() {
                Some(w) if is_room_ref(w) => args.word(),
                _ => None,
            };
            let modes = args.rest().map(|m| m.trim().to_string());
            BitchxCommand::Mode { target, modes }
        },
        "create" => parse_create(&mut args)?,
        // `/alias add|del #x` is a room alias; anything else a user alias.
        "alias" if !args.peek_word().is_some_and(is_room_alias_sub) => {
            let name = args.word();
            let body = args.rest().map(|b| b.trim().to_string());
            BitchxCommand::UserAlias { name, body }
        },
        "bind" => {
            let key = args.word();
            let command = args.rest().map(|b| b.trim().to_string());
            BitchxCommand::Bind { key, command }
        },
        "alias" => {
            let sub = args.required_word("add|del")?;
            let add = match sub.to_lowercase().as_str() {
                "add" => true,
                "del" | "delete" | "rm" | "remove" => false,
                _ => return Err(BitchxError::InvalidArgument { command: "alias", argument: sub }),
            };
            let alias = args.required_word("#alias:server")?;
            if !alias.starts_with('#') {
                return Err(BitchxError::InvalidArgument { command: "alias", argument: alias });
            }
            args.finish()?;
            BitchxCommand::Alias { add, alias }
        },
        "publish" => {
            let on = args.required_word("on|off")?;
            args.finish()?;
            match on.to_lowercase().as_str() {
                "on" => BitchxCommand::Publish(true),
                "off" => BitchxCommand::Publish(false),
                _ => return Err(BitchxError::InvalidArgument { command: "publish", argument: on }),
            }
        },
        "ban" => {
            let target = args.required_word("nick")?;
            let reason = args.rest();
            BitchxCommand::Ban { target, reason }
        },
        "unban" => {
            let target = args.required_word("nick")?;
            args.finish()?;
            BitchxCommand::Unban { target }
        },
        "kickban" => {
            let target = args.required_word("nick")?;
            let reason = args.rest();
            BitchxCommand::Kickban { target, reason }
        },
        "power" => {
            let target = args.required_word("nick")?;
            let level = args.required_word("level")?;
            args.finish()?;
            match level.parse::<i64>() {
                Ok(level) if (0..=100).contains(&level) => BitchxCommand::Power { target, level },
                _ => {
                    return Err(BitchxError::InvalidArgument { command: "power", argument: level });
                },
            }
        },
        "edit" => {
            let n = match (args.peek_word().and_then(count), split_word(args.rest).map(|(_, r)| r))
            {
                (Some(n), Some(r)) if !r.trim().is_empty() => {
                    args.word();
                    n
                },
                _ => 1,
            };
            let text = args.rest().ok_or(missing_arg("edit", "text"))?;
            BitchxCommand::Edit { n, text }
        },
        "redact" => {
            let n = match args.peek_word().and_then(count) {
                Some(n) => {
                    args.word();
                    n
                },
                None => 1,
            };
            BitchxCommand::Redact { n, reason: args.rest() }
        },
        "reply" => {
            let target = args.required_word("nick")?;
            let text = args.rest().ok_or(missing_arg("reply", "text"))?;
            BitchxCommand::Reply { target, text }
        },
        "kick" => {
            let target = args.required_word("target")?;
            let reason = args.rest();
            BitchxCommand::Kick { target, reason }
        },
        "op" => {
            let target = args.required_word("target")?;
            args.finish()?;
            BitchxCommand::Op { target }
        },
        "deop" => {
            let target = args.required_word("target")?;
            args.finish()?;
            BitchxCommand::Deop { target }
        },
        "invite" => {
            let target = args.required_word("target")?;
            let room = args.word();
            args.finish()?;
            BitchxCommand::Invite { target, room }
        },
        "query" => {
            let target = args.word();
            args.finish()?;
            BitchxCommand::Query { target }
        },
        "set" => {
            let name = args.word();
            // The value keeps its spaces (`TIMESTAMP_STRING` has a trailing one).
            let value = args.rest();
            BitchxCommand::Set { name, value }
        },
        "lastlog" => parse_lastlog(&mut args)?,
        "theme" => {
            let name = args.word();
            args.finish()?;
            BitchxCommand::Theme { name }
        },
        "ctcp" => {
            let target = args.required_word("target")?;
            let text = args.required_rest("text")?;
            BitchxCommand::Ctcp { target, text }
        },
        "ignore" => {
            let pattern = args.word();
            args.finish()?;
            BitchxCommand::Ignore { pattern }
        },
        "unignore" => {
            let pattern = args.required_word("pattern")?;
            args.finish()?;
            BitchxCommand::Unignore { pattern }
        },
        "window" => {
            let target = args.word();
            if target.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("split")) {
                let mode = args.required_word("on|off|toggle")?;
                args.finish()?;
                return Ok(Some(match mode.to_lowercase().as_str() {
                    "on" => BitchxCommand::WindowSplit(Some(true)),
                    "off" => BitchxCommand::WindowSplit(Some(false)),
                    "toggle" => BitchxCommand::WindowSplit(None),
                    _ => {
                        return Err(BitchxError::InvalidArgument {
                            command: "window",
                            argument: mode,
                        });
                    },
                }));
            }
            args.finish()?;

            // BitchX-style `/window next` and `/window prev`.
            match target.as_deref().map(str::to_lowercase).as_deref() {
                Some("next") => BitchxCommand::NextWindow,
                Some("prev" | "previous") => BitchxCommand::PrevWindow,
                _ => BitchxCommand::Window { target },
            }
        },
        "next" => args.none(BitchxCommand::NextWindow)?,
        "prev" => args.none(BitchxCommand::PrevWindow)?,
        "version" => args.none(BitchxCommand::Version)?,
        "help" => args.none(BitchxCommand::Help)?,
        "encrypt" => args.none(BitchxCommand::Encrypt)?,
        "trust" => match args.rest().map(|r| r.trim().to_string()) {
            None => BitchxCommand::Trust,
            Some(r) if r.eq_ignore_ascii_case("reset") => BitchxCommand::TrustReset,
            Some(argument) => {
                return Err(BitchxError::InvalidArgument { command: "trust", argument });
            },
        },
        "devices" => {
            let user = args.word();
            args.finish()?;
            BitchxCommand::Devices { user }
        },
        "recover" => {
            // The whole remainder: recovery keys are space-separated groups.
            // Errors must never echo it, so only `required_rest` is used.
            let key = args.required_rest("recovery key")?;
            // `setup` (5 chars) can never be a recovery key (groups of 4).
            if key.trim().eq_ignore_ascii_case(secret::SETUP) {
                BitchxCommand::RecoverSetup
            } else {
                BitchxCommand::Recover { key: Secret::new(key.trim()) }
            }
        },
        "react" => parse_react(&mut args)?,
        "verify" => BitchxCommand::Verify(parse_verify(&mut args)?),
        "get" => {
            let rest = args.rest().unwrap_or_default();
            match parse_get(&rest) {
                Ok(g) => BitchxCommand::Get(g),
                Err(argument) => {
                    return Err(BitchxError::InvalidArgument { command: "get", argument });
                },
            }
        },
        "upload" => {
            let rest = args.required_rest("path")?;
            match parse_upload(&rest) {
                Some((path, caption)) => BitchxCommand::Upload { path, caption },
                None => {
                    return Err(BitchxError::InvalidArgument {
                        command: "upload",
                        argument: rest.trim().to_string(),
                    });
                },
            }
        },
        _ => return Err(BitchxError::UnknownCommand(word.to_string())),
    };

    Ok(Some(cmd))
}

#[cfg(test)]
mod tests;
