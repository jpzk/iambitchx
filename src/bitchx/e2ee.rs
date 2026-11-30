//! # End-to-end encryption UX helpers
//!
//! Pure text for the E2EE `-:-` lines: SAS emoji, decryption failures,
//! in-room `m.key.verification.*` events, the `/encrypt` confirmation.
use matrix_sdk::deserialized_responses::UnableToDecryptReason;

use crate::bitchx::model::Line;

/// The `/encrypt` question. Encryption can never be turned off again.
///
/// B1: `room` is the spoof-safe channel label (`Window::channel`) and the
/// room ID is always named too, so a room whose display name poses as
/// another channel cannot hide which room is about to be encrypted.
pub(crate) fn encrypt_prompt(room: &str, room_id: &str) -> String {
    format!(
        "Enable end-to-end encryption in {room} [room id {room_id}]? This is IRREVERSIBLE: \
         encryption can never be turned off again. [y/n]"
    )
}

/// The SAS block: a header naming what is verified (E4: `subject`, a device
/// or the whole identity), the 7 emoji with their names, and the hint.
pub(crate) fn sas_lines(peer: &str, subject: &str, emojis: &[(String, String)]) -> Vec<Line> {
    let mut out = vec![Line::Info(format!(
        "Verification with {peer} ({subject}): compare these emoji with the other device"
    ))];
    out.extend(emojis.iter().enumerate().map(|(i, (emoji, name))| Line::Sas {
        n: i + 1,
        emoji: emoji.clone(),
        name: name.clone(),
    }));
    out.push(Line::Info(format!(
        "They match? /verify confirm {peer} -- if not: /verify mismatch {peer}"
    )));
    out
}

/// A short, human reason for a decryption failure.
pub(crate) fn utd_reason(reason: &UnableToDecryptReason) -> String {
    match reason {
        UnableToDecryptReason::MissingMegolmSession { withheld_code: Some(code) } => {
            format!("key withheld: {code}")
        },
        UnableToDecryptReason::MissingMegolmSession { withheld_code: None } => {
            "missing session key".into()
        },
        UnableToDecryptReason::UnknownMegolmMessageIndex => "unknown message index".into(),
        UnableToDecryptReason::MalformedEncryptedEvent => "malformed event".into(),
        UnableToDecryptReason::MegolmDecryptionFailure => "decryption failure".into(),
        UnableToDecryptReason::PayloadDeserializationFailure => "bad payload".into(),
        UnableToDecryptReason::MismatchedIdentityKeys => "mismatched identity keys".into(),
        UnableToDecryptReason::SenderIdentityNotTrusted(level) => {
            format!("sender not trusted: {level}")
        },
        _ => "unknown reason".into(),
    }
}

/// `-:-` text for an in-room `m.key.verification.<kind>` event (or the
/// `m.key.verification.request` message type).
pub(crate) fn verification_event_text(nick: &str, kind: &str) -> String {
    match kind {
        "request" => format!("{nick} requested key verification"),
        "ready" => format!("{nick} is ready to verify"),
        "start" => format!("{nick} started emoji verification"),
        "accept" => format!("{nick} accepted the verification"),
        "key" => format!("{nick} sent verification keys"),
        "mac" => format!("{nick} confirmed the emoji"),
        "done" => format!("{nick} finished key verification"),
        "cancel" => format!("{nick} cancelled key verification"),
        other => format!("{nick} sent m.key.verification.{other}"),
    }
}

/// The `/trust reset` question: what a reset does, before anything is sent.
pub(crate) const RESET_PROMPT: &str = "Reset your cross-signing identity? This creates a NEW identity \
     for your account: the old key backup and secret storage are dropped, and your other devices \
     and contacts must verify you again. [y/n]";

/// The one-line hint for a device its own identity does not vouch for.
pub(crate) const UNVERIFIED_HINT: &str = "This device is not verified by your identity: \
     /recover <key>, verify it from another device, or /trust reset";

/// The hint when the account has no recovery (secret storage) set up.
pub(crate) const RECOVERY_HINT: &str =
    "Recovery is not set up: /recover setup creates a recovery key for your secrets";

/// Our own cross-signing state after the first sync.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct OwnTrust {
    /// The account has a cross-signing identity (master key) on the server.
    pub identity: bool,
    /// This device is signed by that identity.
    pub cross_signed: bool,
    /// This device holds all three cross-signing private keys.
    pub private_keys: bool,
    /// Secret storage is set up and complete (`RecoveryState::Enabled`).
    pub recovery: bool,
}

/// The startup warning (BitchX error lines) for `t`; empty when the device
/// is fine or the account has no identity yet (nothing to be verified by).
pub(crate) fn own_trust_lines(t: OwnTrust) -> Vec<Line> {
    if !t.identity || (t.cross_signed && t.private_keys) {
        return vec![];
    }
    let mut out = vec![Line::Error(UNVERIFIED_HINT.into())];
    if !t.recovery {
        out.push(Line::Error(RECOVERY_HINT.into()));
    }
    out
}

#[cfg(test)]
mod tests {
    use matrix_sdk::deserialized_responses::WithheldCode;
    use ratatui::text::Line as TLine;

    use super::*;
    use crate::bitchx::format::format_line;

    fn text(l: &TLine<'_>) -> String {
        l.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    fn sample() -> Vec<(String, String)> {
        [
            ("🐶", "Dog"),
            ("🔑", "Key"),
            ("🎅", "Santa"),
            ("🌍", "Globe"),
            ("📕", "Book"),
            ("⏰", "Clock"),
            ("🔒", "Lock"),
        ]
        .iter()
        .map(|(e, n)| (e.to_string(), n.to_string()))
        .collect()
    }

    #[test]
    fn test_sas_emoji_lines() {
        let lines = sas_lines("armin", "device DEV", &sample());
        assert_eq!(lines.len(), 9);
        assert_eq!(lines[1], Line::Sas { n: 1, emoji: "🐶".into(), name: "Dog".into() });
        assert_eq!(lines[7], Line::Sas { n: 7, emoji: "🔒".into(), name: "Lock".into() });
        let rendered: Vec<String> =
            lines.iter().flat_map(|l| format_line(l, "#r")).map(|l| text(&l)).collect();
        assert_eq!(rendered[1], " SAS 1/7  🐶  Dog");
        assert_eq!(rendered[4], " SAS 4/7  🌍  Globe");
        assert_eq!(rendered[7], " SAS 7/7  🔒  Lock");
        assert!(rendered[0].starts_with(" Verification with armin"));
        assert!(rendered[8].contains("/verify confirm armin"));
        assert!(rendered[8].contains("/verify mismatch armin"));
        assert!(rendered.iter().all(|l| l.starts_with(' ')));
    }

    #[test]
    fn test_utd_lines() {
        let r = UnableToDecryptReason::MissingMegolmSession { withheld_code: None };
        assert_eq!(utd_reason(&r), "missing session key");
        let r = UnableToDecryptReason::MissingMegolmSession {
            withheld_code: Some(WithheldCode::Unverified),
        };
        assert!(utd_reason(&r).starts_with("key withheld: "));
        let l = Line::Undecryptable {
            nick: "armin".into(),
            reason: "missing session key".into(),
        };
        let r = format_line(&l, "#r");
        assert_eq!(text(&r[0]), " [unable to decrypt: missing session key] from armin");
    }

    #[test]
    fn test_verification_event_text() {
        assert_eq!(verification_event_text("bob", "request"), "bob requested key verification");
        assert_eq!(verification_event_text("bob", "cancel"), "bob cancelled key verification");
        assert_eq!(verification_event_text("bob", "zzz"), "bob sent m.key.verification.zzz");
        let r = format_line(&Line::Info(verification_event_text("bob", "done")), "#r");
        assert_eq!(text(&r[0]), " bob finished key verification");
    }

    #[test]
    fn test_encrypt_prompt_says_irreversible() {
        let p = encrypt_prompt("#room", "!r:example.org");
        assert!(
            p.contains("#room")
                && p.contains("[room id !r:example.org]")
                && p.contains("IRREVERSIBLE")
                && p.ends_with("[y/n]")
        );
    }

    #[test]
    fn test_own_trust_warning() {
        let ok = OwnTrust {
            identity: true,
            cross_signed: true,
            private_keys: true,
            recovery: true,
        };
        assert!(own_trust_lines(ok).is_empty());
        // no identity on the account yet: nothing to be verified by
        assert!(own_trust_lines(OwnTrust::default()).is_empty());

        // the unsigned device of the bug: identity made elsewhere, no keys
        let bad = OwnTrust { identity: true, ..OwnTrust::default() };
        let lines = own_trust_lines(bad);
        assert_eq!(lines.len(), 2);
        assert!(matches!(&lines[0], Line::Error(t)
            if t.contains("not verified by your identity")
                && t.contains("/recover <key>")
                && t.contains("/trust reset")));
        assert!(matches!(&lines[1], Line::Error(t) if t.contains("/recover setup")));

        // signed but missing private keys still warns; recovery on: no setup hint
        let keys = OwnTrust { private_keys: false, ..ok };
        assert_eq!(own_trust_lines(keys), vec![Line::Error(UNVERIFIED_HINT.into())]);
        // BitchX error style: ` iamBitchX: ...`
        let rows = format_line(&own_trust_lines(keys)[0], "");
        let row = text(&rows[0]);
        assert!(row.contains("iamBitchX: This device is not verified"), "{row:?}");
    }

    #[test]
    fn test_reset_prompt_says_what_it_does() {
        for w in [
            "NEW identity",
            "backup",
            "secret storage",
            "verify you again",
            "[y/n]",
        ] {
            assert!(RESET_PROMPT.contains(w), "{w}");
        }
    }
}
