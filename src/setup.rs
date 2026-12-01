//! # First-run setup
//!
//! Without a config file (or with `--setup`) [`ensure_config`] runs before the
//! settings are loaded:
//!
//! - stdin is a terminal: a short wizard asks for the Matrix user id and a
//!   profile name, shows the config and writes it after a `y`. The homeserver
//!   is not asked for: the login step discovers it from the user id's server
//!   (`.well-known`, via matrix-sdk), exactly as for a hand-written config
//!   without `url`.
//! - otherwise: no prompts; an error with the path, a minimal example and a
//!   `--setup` hint.
//!
//! A config file is only ever created (`O_CREAT|O_EXCL`, mode 0600, new
//! directories 0700), never overwritten: `--setup` with an existing config
//! refuses and shows the block to add by hand instead. Nothing secret is
//! asked for or written; the password/OAuth login stays in [`crate::login`].
use std::fmt::Write as _;
use std::fs::{DirBuilder, OpenOptions};
use std::io::{BufRead, ErrorKind, IsTerminal as _, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow, bail};
use matrix_sdk::ruma::{OwnedUserId, UserId};

use crate::config::{Cli, Config};

/// What [`ensure_config`] found or did.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    /// A config file already exists; nothing was asked.
    Existing,
    /// The wizard wrote a new config file.
    Written,
}

/// The config file this directory would use, if one exists (`config.toml`
/// first, then `config.json`, like [`Config::load`]).
pub(crate) fn existing_config(dir: &Path) -> Option<PathBuf> {
    ["config.toml", "config.json"]
        .into_iter()
        .map(|f| dir.join(f))
        .find(|p| p.exists())
}

/// Make sure there is a config before the settings are loaded; see the module
/// docs. Errors carry the full user-facing message.
pub(crate) fn ensure_config(cli: &Cli) -> anyhow::Result<Outcome> {
    let dir = crate::config::config_dir(cli)?;
    let toml_path = dir.join("config.toml");

    match existing_config(&dir) {
        Some(path) if cli.setup => bail!("{}", refuse_existing(&path)),
        Some(_) => Ok(Outcome::Existing),
        None if !std::io::stdin().is_terminal() => {
            bail!("{}", missing_config_help(&toml_path, cli.setup))
        },
        None => {
            let stdin = std::io::stdin();
            let mut out = std::io::stdout();
            if run_wizard(&mut stdin.lock(), &mut out, &toml_path, cli.profile.as_deref())? {
                Ok(Outcome::Written)
            } else {
                bail!("Setup cancelled; nothing was written. Run `iambitchx --setup` to try again.")
            }
        },
    }
}

/// Parse a Matrix user id; a missing leading `@` is added.
pub(crate) fn parse_user_id(input: &str) -> anyhow::Result<OwnedUserId> {
    let input = input.trim();
    let full = match input.chars().next() {
        Some('@') => input.to_owned(),
        // `#room`, `!id` etc. are not users; only a bare localpart gets an `@`.
        Some(c) if c.is_ascii_alphanumeric() || "._=-/".contains(c) => format!("@{input}"),
        _ => bail!("{input:?} is not a Matrix user id (@user:server)"),
    };
    UserId::parse(full.as_str())
        .map_err(|e| anyhow!("{input:?} is not a Matrix user id (@user:server): {e}"))
}

/// Default profile name: the user's server host, reduced to the characters a
/// profile name may contain (`default` if nothing is left).
pub(crate) fn default_profile_name(user: &UserId) -> String {
    let mapped: String = user
        .server_name()
        .host()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let name = mapped.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    if crate::config::valid_profile_name(name) {
        name.to_owned()
    } else {
        "default".to_owned()
    }
}

/// A TOML basic string (quoted, escaped).
fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            },
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The config the wizard writes: one profile, made the default.
pub(crate) fn render_config(user: &UserId, profile: &str) -> String {
    let profile = toml_string(profile);
    let user = toml_string(user.as_str());
    format!(
        "# iamBitchX config, written by `iambitchx --setup`.\n\
         # All options: iambitchx(5) and config.full.toml.\n\
         default_profile = {profile}\n\
         \n\
         [profiles.{profile}]\n\
         user_id = {user}\n\
         # The homeserver is discovered from the user id (.well-known).\n\
         # Uncomment to set it explicitly:\n\
         # url = \"https://matrix.example.org\"\n"
    )
}

/// Check that `contents` parses and selects `profile` for `user`.
pub(crate) fn validate_config(contents: &str, user: &UserId, profile: &str) -> anyhow::Result<()> {
    let config = Config::parse_toml(contents).context("generated config does not parse")?;
    if config.default_profile.as_deref() != Some(profile) {
        bail!("generated config does not select profile {profile:?}");
    }
    let p = config
        .profiles
        .get(profile)
        .ok_or_else(|| anyhow!("generated config lacks profile {profile:?}"))?;
    if p.user_id.as_deref() != Some(user) {
        bail!("generated config has the wrong user_id");
    }
    Ok(())
}

/// Create `path` with `contents`: mode 0600, missing parent directories 0700.
/// Fails, leaving it untouched, if the file already exists.
pub(crate) fn write_new_config(path: &Path, contents: &str) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
            .create(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = match options.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            bail!("{} already exists; refusing to overwrite it", path.display())
        },
        Err(e) => return Err(e).with_context(|| format!("cannot create {}", path.display())),
    };
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

/// Ask `question` and read one trimmed line; end of input is an error.
fn ask<R: BufRead, W: Write>(input: &mut R, out: &mut W, question: &str) -> anyhow::Result<String> {
    write!(out, "*** {question}")?;
    out.flush()?;
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        writeln!(out)?;
        bail!("Setup aborted (end of input); nothing was written.");
    }
    Ok(line.trim().to_owned())
}

/// The interactive setup. Returns `true` once `toml_path` was written, `false`
/// if the user declined at the confirmation.
pub(crate) fn run_wizard<R: BufRead, W: Write>(
    input: &mut R,
    out: &mut W,
    toml_path: &Path,
    profile_hint: Option<&str>,
) -> anyhow::Result<bool> {
    writeln!(out, "*** iamBitchX first-run setup")?;
    writeln!(out, "*** No configuration found; this creates {}", toml_path.display())?;
    writeln!(out, "*** (no passwords here: you log in right after)")?;

    let user = loop {
        let answer = ask(input, out, "Matrix user id (@user:server): ")?;
        match parse_user_id(&answer) {
            Ok(user) => break user,
            Err(e) => writeln!(out, "*** {}", crate::bitchx::text::terminal_text(&e.to_string()))?,
        }
    };

    let default = profile_hint.map_or_else(|| default_profile_name(&user), str::to_owned);
    let profile = loop {
        let answer = ask(input, out, &format!("Profile name [{default}]: "))?;
        let name = if answer.is_empty() {
            default.clone()
        } else {
            answer
        };
        if crate::config::valid_profile_name(&name) {
            break name;
        }
        writeln!(out, "*** Use letters, digits, '.' and '-' (starting with a letter or digit)")?;
    };

    let contents = render_config(&user, &profile);
    validate_config(&contents, &user, &profile)?;

    writeln!(out, "*** This will be written to {} (mode 0600):", toml_path.display())?;
    writeln!(out)?;
    for line in contents.lines() {
        writeln!(out, "    {line}")?;
    }
    writeln!(out)?;
    let confirm = ask(input, out, "Write it? [y/N]: ")?;
    if !matches!(confirm.to_ascii_lowercase().as_str(), "y" | "yes") {
        writeln!(out, "*** Nothing written.")?;
        return Ok(false);
    }

    write_new_config(toml_path, &contents)?;
    writeln!(out, "*** Wrote {}", toml_path.display())?;
    writeln!(out, "*** Homeserver: discovered from {} at login", user.server_name())?;
    Ok(true)
}

/// The message when there is no config and no terminal to ask on.
pub(crate) fn missing_config_help(toml_path: &Path, setup_requested: bool) -> String {
    let why = if setup_requested {
        "--setup needs an interactive terminal (stdin is not a tty)."
    } else {
        "No configuration file found."
    };
    format!(
        "{why}\n\
         \n\
         Create {path} with at least:\n\
         \n\
         {example}\n\
         or run `iambitchx --setup` in a terminal for an interactive setup.\n\
         Examples: config.example.toml, config.full.toml; reference: iambitchx(5).",
        path = toml_path.display(),
        example = indent(EXAMPLE_CONFIG),
    )
}

/// The minimal config shown by [`missing_config_help`].
pub(crate) const EXAMPLE_CONFIG: &str = "[profiles.default]\nuser_id = \"@you:matrix.org\"\n";

/// The message for `--setup` when a config already exists.
pub(crate) fn refuse_existing(path: &Path) -> String {
    format!(
        "{path} already exists; --setup never overwrites a config.\n\
         \n\
         To add another account, add a profile to it by hand and start with -P <name>:\n\
         \n\
         {example}\n\
         or run the setup for a separate config directory: iambitchx -C <dir> --setup",
        path = path.display(),
        example = indent("[profiles.other]\nuser_id = \"@you:example.org\"\n"),
    )
}

fn indent(s: &str) -> String {
    s.lines().fold(String::new(), |mut acc, l| {
        let _ = writeln!(acc, "    {l}");
        acc
    })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn scratch_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("iambitchx-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn user(s: &str) -> OwnedUserId {
        UserId::parse(s).unwrap()
    }

    #[test]
    fn test_parse_user_id() {
        assert_eq!(parse_user_id(" @test:matrix.org \n").unwrap(), user("@test:matrix.org"));
        assert_eq!(parse_user_id("test:matrix.org").unwrap(), user("@test:matrix.org"));
        assert!(parse_user_id("").is_err());
        assert!(parse_user_id("@test").is_err());
        assert!(parse_user_id("@test:").is_err());
        assert!(parse_user_id("#room:matrix.org").is_err());
    }

    #[test]
    fn test_default_profile_name() {
        assert_eq!(default_profile_name(&user("@a:matrix.org")), "matrix.org");
        assert_eq!(default_profile_name(&user("@a:Example.ORG:8448")), "example.org");
        assert_eq!(default_profile_name(&user("@a:1.2.3.4")), "1.2.3.4");
        let v6 = default_profile_name(&user("@a:[::1]:8448"));
        assert!(crate::config::valid_profile_name(&v6), "{v6}");
    }

    #[test]
    fn test_render_config_round_trips() {
        let u = user("@test:matrix.org");
        let s = render_config(&u, "matrix.org");
        validate_config(&s, &u, "matrix.org").unwrap();

        // The generated config resolves to that profile like a hand-written one.
        let cfg = Config::parse_toml(&s).unwrap();
        let dir = scratch_dir("resolve");
        let settings = crate::config::ApplicationSettings::resolve(
            cfg,
            &dir,
            None,
            Some(dir.join("data")),
            Some(dir.join("cache")),
        )
        .unwrap();
        assert_eq!(settings.profile_name, "matrix.org");
        assert_eq!(settings.user_id, u);
        assert_eq!(settings.url, None, "homeserver is left to discovery");
    }

    #[test]
    fn test_render_config_escapes() {
        assert_eq!(toml_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000A\"");
        // A historical user id with a quote still yields valid TOML.
        let u = user("@we\"ird:matrix.org");
        validate_config(&render_config(&u, "matrix.org"), &u, "matrix.org").unwrap();
    }

    #[test]
    fn test_validate_config_rejects_mismatch() {
        let u = user("@test:matrix.org");
        let s = render_config(&u, "matrix.org");
        assert!(validate_config(&s, &user("@other:matrix.org"), "matrix.org").is_err());
        assert!(validate_config(&s, &u, "other").is_err());
        assert!(validate_config("not = [toml", &u, "matrix.org").is_err());
    }

    #[test]
    fn test_example_config_is_valid() {
        let cfg = Config::parse_toml(EXAMPLE_CONFIG).unwrap();
        assert!(cfg.profiles["default"].user_id.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn test_write_new_config_modes_and_no_overwrite() {
        use std::os::unix::fs::PermissionsExt as _;

        let base = scratch_dir("write");
        let path = base.join("iambitchx").join("config.toml");
        write_new_config(&path, "a = 1\n").unwrap();

        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);

        let err = write_new_config(&path, "b = 2\n").unwrap_err();
        assert!(err.to_string().contains("refusing to overwrite"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 1\n");
    }

    #[test]
    fn test_wizard_writes_config() {
        let path = scratch_dir("wizard").join("iambitchx").join("config.toml");
        let mut input = Cursor::new("not-a-user\n@test:matrix.org\n\ny\n");
        let mut out = Vec::new();
        assert!(run_wizard(&mut input, &mut out, &path, None).unwrap());

        let written = std::fs::read_to_string(&path).unwrap();
        validate_config(&written, &user("@test:matrix.org"), "matrix.org").unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("is not a Matrix user id"), "{out}");
        assert!(out.contains("Profile name [matrix.org]"), "{out}");
        assert!(out.contains("Wrote "), "{out}");
    }

    #[test]
    fn test_wizard_custom_profile_and_hint() {
        let path = scratch_dir("wizard-hint").join("config.toml");
        let mut input = Cursor::new("@me:example.org\nbad name\nwork\nyes\n");
        let mut out = Vec::new();
        assert!(run_wizard(&mut input, &mut out, &path, Some("home")).unwrap());
        let written = std::fs::read_to_string(&path).unwrap();
        validate_config(&written, &user("@me:example.org"), "work").unwrap();
        assert!(String::from_utf8(out).unwrap().contains("Profile name [home]"));
    }

    #[test]
    fn test_wizard_decline_and_eof_write_nothing() {
        let path = scratch_dir("wizard-no").join("config.toml");
        let mut out = Vec::new();
        assert!(!run_wizard(&mut Cursor::new("@a:b.org\n\nn\n"), &mut out, &path, None).unwrap());
        assert!(!run_wizard(&mut Cursor::new("@a:b.org\n\n\n"), &mut out, &path, None).unwrap());
        assert!(run_wizard(&mut Cursor::new("@a:b.org\n"), &mut out, &path, None).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn test_wizard_never_overwrites() {
        let path = scratch_dir("wizard-exists").join("config.toml");
        write_new_config(&path, "keep = 1\n").unwrap();
        let mut out = Vec::new();
        let res = run_wizard(&mut Cursor::new("@a:b.org\n\ny\n"), &mut out, &path, None);
        assert!(res.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep = 1\n");
    }

    #[test]
    fn test_existing_config_prefers_toml() {
        let dir = scratch_dir("existing");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(existing_config(&dir), None);
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        assert_eq!(existing_config(&dir), Some(dir.join("config.json")));
        std::fs::write(dir.join("config.toml"), "").unwrap();
        assert_eq!(existing_config(&dir), Some(dir.join("config.toml")));
    }

    #[test]
    fn test_messages() {
        let p = Path::new("/x/iambitchx/config.toml");
        let help = missing_config_help(p, false);
        assert!(help.contains("/x/iambitchx/config.toml"));
        assert!(help.contains("[profiles.default]"));
        assert!(help.contains("user_id = "));
        assert!(help.contains("--setup"));
        assert!(missing_config_help(p, true).contains("not a tty"));

        let refuse = refuse_existing(p);
        assert!(refuse.contains("never overwrites"));
        assert!(refuse.contains("-C <dir> --setup"));
    }
}
