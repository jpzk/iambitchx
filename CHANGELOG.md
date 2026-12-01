# Changelog

All notable changes to **iamBitchX** are recorded here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and the project uses [semantic versioning](https://semver.org/).

iamBitchX is a fork of [iamb](https://github.com/ulyssa/iamb) by Ulyssa
([iamb.chat](https://iamb.chat)). Everything before the fork point
(`fbc4700`) is iamb's work and is not listed here — see iamb's own history
for that.

> **Versioning note:** the first iamBitchX release is `v0.1.0`. The
> `0.14.0-alpha.1` we inherited from iamb is gone: our version line starts
> at `0.1.0`, independently of iamb's.

## [Unreleased]

### Changed

- Website and llms.txt for v0.1.4: install and verify use the v0.1.4
  asset names (no Intel macOS build, no GPG signature in this release;
  `SHA256SUMS` + attestations are the check), a "First run" step, and the
  first-run setup, `/trust reset`, `/recover setup` and unverified-device
  warning in the feature lists.

## [0.1.4] — 2026-12-01

### Added

- First-run setup: with no `config.toml`, starting on a terminal asks for
  the Matrix user id (homeserver discovered via `.well-known`), a profile
  name (default: the server name), shows the config and asks `[y/N]`, then
  writes `config.toml` with mode 0600 (new directories 0700, created
  exclusively, never overwritten) and continues into the normal login. No
  tokens or passwords are written.
- `--setup` runs the setup explicitly; it refuses an existing config (exit
  1, prints the profile block to add by hand, or `-C <dir> --setup`) and
  never merges into it.
- Without a terminal and no config, iamBitchX exits 1 with the config path,
  a minimal example config and the `--setup` hint instead of a bare
  "Please create a configuration file" line.
- `/trust reset`: create a new cross-signing identity when no device has
  the old keys (matrix-sdk `Recovery::reset_identity`). Says what it does
  and asks `[y/n]` (nothing is sent on n); OAuth servers get the approval
  URL (sanitised, one line), password servers a hidden password prompt
  (never echoed, logged or kept in history; empty line cancels). One reset
  at a time (`already in progress`).
- `/recover setup`: enable secret storage and key backup
  (`Recovery::enable`) and show the new recovery key once in the current
  window, on a line that never reaches log files, `/lastlog`, the debug log
  or notifications. Says so if recovery is already enabled.

### Fixed

- A device whose account identity was made elsewhere (e.g. a device-code
  login after the original device was wiped) was silently unverified: after
  the first sync the status window now warns `This device is not verified
  by your identity: /recover <key>, verify it from another device, or
  /trust reset` (plus a `/recover setup` hint when recovery is off), and
  `/trust` repeats the hint while the device is not cross-signed.

### Changed

- Site refreshed for v0.1.3: install and verify sections name the v0.1.3
  assets (new Apple Silicon `aarch64-apple-darwin` mac build), the verify
  section adds the maintainer GPG signature check (`SHA256SUMS.asc`), and
  the feature lists (page, JSON-LD, `llms.txt`) cover the 0.1.3 additions.

### Known issues

- Running the setup for a profile that already has a saved session from a
  config with an explicit `url` (e.g. after deleting `config.toml`) writes a
  config without `url`; the saved session is then refused (homeserver
  mismatch) until `url = "<homeserver>"` is added to the profile.

## [0.1.3] — 2026-11-28

### Security

- **SUP2-03 + R4: releases only from main, tag == crate version.** A new
  first `gate` job in release.yml fails the run unless the tagged commit is
  an ancestor of `origin/main` and the tag is exactly `v` + the Cargo.toml
  version; build, SBOM, attest and publish all need it.
- **SUP2-01: no attestations for dry runs.** Provenance and SBOM
  attestations are minted only on `refs/tags/v*`, not on a
  `workflow_dispatch` from a branch. The documented verify command (README,
  SECURITY.md, docs/release.md, site) now always pins
  `--signer-workflow jpzk/iambitchx/.github/workflows/release.yml` and
  `--source-ref refs/tags/vX.Y.Z`.
- **M-04: DM windows need the right peer.** A room only opens as a
  `/query` window if it has at most two members and the query peer is
  joined or invited. A two-member room with another user (or a peer that
  left, was banned or only knocked) is shown as a normal channel, and
  `/msg` refuses it and names the peer's state.
- Server error text from admin commands is sanitised before it is printed.
- **TUI2-1: wrapped rows hang under the message.** A row too wide for the
  window continues with a hanging indent under its body (BitchX style, at
  least two columns), never at column 0, so a body padded to the window
  edge can no longer forge a client row like ` -:- bob is now verified` or
  ` iamBitchX: ...`.
- **TUI2-5: invisible look-alike nicks are disambiguated.** Localpart
  collisions are checked on the nick as displayed (zero-width and other
  format characters stripped), so `@ali<ZWSP>ce:evil.org` next to
  `@alice:example.org` reads `alice@evil.org`. A localpart that loses
  characters on display is always shown qualified with its server.
- **C1/C2/C3: emoji verification is bound to the emoji you compared.**
  A peer SAS replacing ours on our request is followed only during genuine
  start glare (our SAS not yet accepted); a replacement after accept /
  keys exchanged cancels the whole request ("verification restarted by
  <nick> -- cancelled, /verify start again"). `/verify confirm` and
  `/verify mismatch` are refused until emoji are shown for the flow, and
  confirm is refused if the flow's SAS no longer has the emoji that were
  shown. A lost start race now follows the peer's SAS instead of sending a
  second start (which cancelled both).
- **MED-01/03: `/get -o` opens only an allowlist of passive types,** judged
  on the file name alone. The old denylist was checked against the full
  path, so a dot in a parent directory (`/home/john.doe/...`) let an
  extension-less file through to the opener, and any unknown extension was
  content-sniffed (HTML, `.desktop`, PostScript). Now only png jpg jpeg gif
  webp bmp avif heic pdf txt md mp3 ogg opus flac wav m4a mp4 webm mkv mov
  are opened; everything else is saved with a message saying why it was not
  opened.
- **MED-02: no hidden files from `/get`.** Leading dots and whitespace are
  stripped in any mix (`". .zshenv"` used to save as `.zshenv`).
- **MED-08: Windows device names** (`CON`, `PRN`, `AUX`, `NUL`, `COM0-9`,
  `LPT0-9`, any extension or case) get a `_` prefix when saved.
- The man page's MEDIA COMMANDS section was cut off after `/get`; it now
  documents `/get` and `/upload`.

### Added

- **`/lastlog [-i] TEXT`.** Searches the current window's scrollback
  (case-sensitive, `-i` ignores case) and prints the hits BitchX style
  between `Lastlog:` and `End of Lastlog`, each with its own timestamp (the
  `TIMESTAMP_STRING` format, even with `TIMESTAMP` off). `/lastlog -clear`
  removes the output. Earlier lastlog output is not searched again.
- **Logging to file, irssi style.** `/set LOG ON|OFF` (default `OFF`) and
  `/set LOG_DIR` (default `$XDG_DATA_HOME/iambitchx/logs`, must be
  absolute): each window appends plain text to
  `LOG_DIR/<server>/<window>.log` (DMs by peer nick, `status.log`), `HH:MM`
  stamps and `--- Log opened` / `--- Day changed` / `--- Log closed`
  markers. File names are sanitised; files are `0600`, directories `0700`,
  symlinks refused (`O_NOFOLLOW`). Debug-tap output and `/lastlog` views are
  never logged; both settings persist in `[settings.bitchx]`.
- **Highlights and notifications.** `/set HILIGHT word,word` adds highlight
  words to your nick, mxid and display name (case-insensitive, whole words
  only). A highlighted line uses the BitchX hilight colour from the palette,
  its window shows as hot activity (`[Act: 4*]`) in the status bar, and it
  beeps if `BEEP` is ON. `/set NOTIFY ON` (default OFF) also raises a
  desktop notification. No notification crate is in `Cargo.lock`, so this
  is an OSC 777 (urxvt, foot, VTE, Ghostty, WezTerm) or OSC 9 (iTerm2,
  kitty, ...) terminal escape, wrapped for tmux (`allow-passthrough on`).
  Nick, room and text are sanitised, `;` is replaced and fields are cut to
  120 characters.

- **Reactions.** `m.reaction` shows as `* nick reacted <key> to "short quote"`
  (key and quote sanitised and clipped). `/react <emoji|text> [N]` reacts to
  the last message, or the Nth-last.
- **Typing.** `[typing: nick, nick]` in the status bar for the active window;
  typing notices go out while the input line has text (throttled, stopped on
  send or clear). `/set SEND_TYPING ON|OFF` (default ON).
- **Read receipts.** Opening or switching to a window sends `m.read` and the
  `m.fully_read` marker for its newest event. `/set SEND_RECEIPTS ON|OFF`
  (default ON).
- **Replies, edits, deletions.** `/edit [N] text`, `/redact [N] [reason]`
  and `/reply NICK text`. Incoming edits (`m.replace`) change the original
  line in place, tagged `(edited)` (only from the original sender);
  redactions show `* message deleted`; replies render as
  `<nick> > orig: quote | text`.
- **Channel creation.** `/create #x [-public] [-noencrypt]` creates `#x` on
  your own homeserver: invite-only and encrypted by default. `-public` uses
  the public preset and lists the room in the directory (still encrypted;
  you get a warning that late joiners can't read older history).
  `/join #x:your.server` for a room that does not exist offers to create it
  (`[y/n]`). Other servers still say "no such channel".
- **Channel admin.** `/alias add|del`, `/publish on|off`, `/ban`, `/unban`,
  `/kickban`, `/power NICK 0..100` (refused above your own level).
- **`/ignore` on Matrix.** `/ignore NICK|@user:server` and `/unignore` use
  the account ignore list (`m.ignored_user_list`, via matrix-sdk
  `ignore_user`/`unignore_user`); bare `/ignore` lists it. A nick is
  resolved against the window members. Messages from ignored users are
  hidden client-side too. `/ignore` is no longer "Not supported on Matrix".
- **`/mode` on Matrix.** `+i/-i` join rule, `+m/-m` moderated
  (`events_default` 50/0), `+t/-t` topic lock, `+o/-o` op, `+b/-b` ban.
  Bare `/mode` prints the modes (e.g. `+it`), and the status bar shows them.
  Unknown letters are an error that names the supported ones.
- Spaces are tagged `[space]` in `/channels` and in their window.
- **User aliases and key binds.** `/alias NAME body` with `$1`..`$9` and
  `$*`, `/alias -NAME`, bare `/alias` lists; `/bind KEY /command` for `^X`,
  `M-x` and `F1`..`F12`, `/bind -KEY`, bare `/bind` lists. Saved in
  `config.toml` under `[settings.bitchx.aliases]` / `[settings.bitchx.binds]`.
  Aliases cannot shadow built-in commands and nest at most 8 deep.
- **Media (DCC-ish).** Media messages are numbered per window
  (`[m.image #3] cat.png`). `/get [-o] [N|#N]` downloads the Nth-last (or
  `#N`) media via the SDK (encrypted attachments decrypted) to
  `$XDG_DOWNLOAD_DIR` or `~/Downloads/iambitchx/` with a sanitised name that
  never overwrites (`-1`, `-2`); `-o` opens it, except types that run code.
  `/upload PATH [caption]` sends a file (mime from the extension; refuses
  directories, missing files and files over 100 MB).

### Changed

- A send refused with `M_FORBIDDEN` prints
  `iamBitchX: read-only channel (power N needed, you have M)`.
- `/join` prints `Joining #x...`. The "synched" line and NAMES wait for
  the first sync that has members, so there is no empty `[Users(0/0)]`.

### Fixed

- `/lastlog -clear` no longer shifts later edits, redactions and replies onto
  the wrong line (event ids were not filtered with the lines).
- `/set LOG ON` with the default directory logs inside the data directory
  in use (also a legacy `iamb/` one) instead of creating `iambitchx/`, which
  made the next start look for the session there and ask to log in again.
- **Emoji verification start glare.** When we sent `/verify start` and both
  sides started emoji (SAS) at once, the spec lets the smaller user id win;
  if that was the peer, their SAS ran on our request but waited silently for
  a `/verify accept` until the peer timed out. A SAS the peer starts on a
  request WE sent is now accepted for us (sending the request was the
  consent) and the emoji are shown; confirm / mismatch stay manual.
- A SAS the peer starts on THEIR request still needs `/verify accept`, and
  now says so: `iamBitchX: NICK started emoji verification -- /verify accept
  @user:server to compare emoji`; bare `/verify` lists it with the command.
- A peer cancel shows its code and reason, e.g. `NICK cancelled emoji
  verification (m.user: The user cancelled the verification.)`.

## [0.1.2] — 2026-11-27

First release after `v0.1.0`. `v0.1.1` was tagged but never released (its
gated release run was cancelled, and it lacks the security fixes below);
everything listed under `[0.1.1]` ships in this release.

### Security

- **Terminal-escape sanitiser (F-04, AUTH-3, F-FMT-1).** Remote text (login
  errors, device-link instructions, `/list` directory entries) goes through
  one central sanitiser; Info/Error lines render as one row, so an embedded
  LF can no longer forge rows.
- **Config (CONF-1).** An empty or relative `XDG_CONFIG_HOME` is ignored.
- **Session pinning (CONF-2).** A saved session is pinned to its homeserver.
- **Debug tap.** Fail-closed free-text redaction, raw bodies masked,
  status-window only, session-scoped debug switches; debug is never
  persisted.
- **Verification / E2E (E2–E6, B1).** Incoming SAS flows are offered, never
  auto-accepted; `/verify start` never guesses a pending flow; the
  requesting device is shown as resolved by the SDK; what a verification
  verifies is named; a SAS that fails to start is an error; `/encrypt`
  prompts name the spoof-safe label plus the room id.
- **Room id (M-03).** A window named from `m.room.name` shows the room id.
- **DM member cap (M-04).** An `m.direct` room with more than two members is
  never treated as a private query; `/msg`/`/query` into one is refused.

### Added

- `/theme` with a live-preview picker: 62 embedded iamb themes plus a
  `terminal` theme that uses the terminal's own colours.
- Website FEATURES section, `llms.txt`, `robots.txt`, `sitemap.xml`.

### Changed

- A terminal too small for the splash (< 78 columns or < 36 rows) now
  shows no logo at all instead of the compact block wordmark or the figlet
  slant; the `[ iamBitchX-ver]` credit line stays. Resizing to a big
  terminal brings the original art back, shrinking drops it again.

### Fixed

- The splash swap on resize no longer duplicates or loses the version
  credit line: the logo slot is tracked by position, not by line kind.

## [0.1.1] — 2026-11-27 (tagged, never released)

### Changed

- **Module refactor (pure moves, no behaviour change).** `app.rs` became
  `app/` (`state`, `logo`, `verify`, `events`, `keys`, `away`, `debug`,
  with tests split by topic under `app/tests/`); `debug_tap` became
  `debug_tap/{mod,layer,redact,sync,tests}.rs`; `commands` became
  `commands/{mod,secret,tests}.rs`. No source file is over 1000 lines.
  Visibility narrowed to `pub(crate)`/`pub(super)`, every module has a
  `//!` doc, and remaining `unwrap`/`expect` in non-test code are justified.
- **Lints.** `Cargo.toml` gains a `[lints]` table: `unsafe_code` and
  `clippy::all` deny, `clippy::pedantic` warn with a short allow-list,
  plus `clippy.toml` (`doc-valid-idents: BitchX`). Pedantic warnings went
  from 174 to 0. Formatting now checked with stable rustfmt in CI.
- **Website redesign.** The project page is pure UTF-8 text: one `<pre>`,
  box-drawing and block glyphs, lines within 72 columns, a barely-there
  dark page (#000/#fff, monospace, 16px), no graphics, no web fonts
  (JetBrains Mono and `site/fonts` are gone). URLs are clickable links.
  Adds install (deb, rpm, tarball, musl, macOS, Windows) and verify
  (SHA256SUMS, `gh attestation verify`) sections.

### Added

- `SECURITY.md`: security policy with private vulnerability reporting,
  scope and release verification; linked from README and CONTRIBUTING.

### Fixed

- Changelog compare links: `[Unreleased]` now compares `v0.1.1...HEAD`,
  and `[0.1.1]` links to its release tag.

## [0.1.0] — planned first release

### Added

**Frontend (the point of the fork)**

- A BitchX-style frontend replacing iamb's Vim/modalkit UI: full-screen
  layout with scrollback from row 0, two blue status lines at the bottom and
  a `[#channel]` input line.
- IRC vocabulary throughout: `/join` `/part` `/msg` `/query` `/me` `/topic`
  `/invite` `/kick` `/op` `/deop` `/mode` `/away` `/back` `/nick` `/set`
  `/window` `/next` `/prev` `/clear` `/ignore` `/list` `/names` `/who`
  `/whois` `/help` `/version` `/quit`.
- Slash commands are dispatched onto iamb's own actions rather than
  reimplemented.
- BitchX message formats taken from the BitchX 1.3 sources: the space glyph
  (no `:-`), join/part/notice/action/public colours, `iamBitchX:` error
  lines, `[Users(#chan:n/m)]` names grids, the `/whois` ruler, `Starting
  conversation with …`, and the `[09:24pm][@nick] [#room]` line format.
- Windows: `/window split on|off|toggle` shows the split top bar; the
  numbered room list is grouped by homeserver.

**Encryption**

- `/encrypt (y|n)` to enable encryption for a room, `+e` on a room line.
- SAS emoji verification: `/verify` (to-device and in-room), `/devices`,
  `/trust`, `/recover` (masked secrets). A verification flow is kept per
  user; an ambiguous `/verify <cmd> <user>` refuses and lists the flows.
- `--smoke` prints an encryption report (cross-signing status, device list).

**Login and sessions**

- OAuth 2.0 device authorization grant ([d]evice link, RFC 8628) as an
  alternative to the password login.
- Proactive token refresh 60 s before the access token expires, adopted
  from the rotated `session.json` under the session lock; the existing
  401-recovery path is unchanged.
- Atomic `session.json` writes, a read-only `--smoke` mode, and live
  recovery from `M_UNKNOWN_TOKEN` (reload the session file, refresh under
  the lock, or relogin).

**Presence, away and nick**

- Peers' last-seen next to the away marker in the query status bar and
  `/names`, a `WhoisMark` row and a BitchX `WHOIS_IDLE` row in `/whois`.
- `AUTO_AWAY` / `AUTO_AWAY_TIME` (`/set`): the idle timer sets the presence
  to unavailable, the first keypress ends only automatic aways, and
  `You were /away for …` is reported on the way back.
- `AWAY_NICK`, `AWAY_MSG` and `AUTO_AWAY_MSG` (`/set`): going away swaps
  the display name and coming back restores the exact original.
- `/sync set_presence` follows the away state (unavailable while away,
  online otherwise).

**IRC details**

- `/channels` (with hidden `/rooms`) and `/list` for the server's public
  channel directory; `/join #x` also works with `matrix.to` links.
- `/set` with `TIMESTAMP` and `TIMESTAMP_STRING`, rendered per line from
  the event timestamp.
- Mention highlighting (BitchX `AUTO_REPLY`): word-boundary matching on
  localpart, `@localpart`, MXID and display name, own lines excluded, one
  BEL unless `/set beep off`.
- `/leave` as an alias of `/part`.

**Tooling, release and supply chain**

- Release artifacts with SLSA provenance and SBOM attestations,
  `SHA256SUMS`, raw binaries and a static musl check; the publish job is
  draft-only and gated behind `workflow_dispatch`.
- CI produces an SBOM (`cargo-cyclonedx`) and a vulnerability report
  (`cargo-audit`); CodeQL runs on Rust with `build-mode: none`.
- Every GitHub action is SHA-pinned, workflow permissions are least
  privilege (`contents: read` everywhere, `contents: write` only in the
  publish job), and a local structural YAML check needs no parser.
- A plain-text log file (no ANSI escapes).

**Splash and identity**

- The client calls itself iamBitchX: banner, `iamBitchX:` prefix, logo,
  `/version`, `/help` and the top bar.
- The startup splash is the **original BitchX 1.3 art**, decoded from CP437
  to Unicode — the original client ships raw CP437 bytes, so a UTF-8
  terminal has always shown mojibake. The 3D letters are drawn with
  overlapping segments positioned by ANSI cursor jumps, so the layout is
  replayed rather than copied.
- The logo is picked by the terminal's capability and size: the original
  art (78 columns, ~36 rows), the original "acidjazz" ASCII art, a
  compact block wordmark, or the original figlet slant. Resizing the
  terminal re-picks it.
- The splash credits the base code (`iamb.chat`, Ulyssa) and the artists
  of the artwork (`PhonyEye`, `Awe/Cia`).

**Docs and site**

- A new README (the "Why BitchX?" and "History" texts are quoted from
  [prime001/BitchX](https://github.com/prime001/BitchX) and credited), a
  rewritten `NOTICE`, and `COPYRIGHT-BITCHX` for the artwork's BSD-3
  notice.
- `docs/project.md`: the working notes — the CP437 story, the logo tiers,
  the history rewrite and the lessons.
- A project page at <https://jpzk.github.io/iambitchx/>, set in JetBrains
  Mono (SIL OFL 1.1, self-hosted).

### Changed

- Nicks are the MXID localpart, never the display name.
- The repository history was rewritten to remove personal names from the
  codebase and from every commit (content, messages and identities).
  Existing clones need to be refreshed (`git fetch --force`).
- Metadata: authors, repository and homepage now point at
  `jpzk/iambitchx`; the description says what the project is.
- Message formats, colours and status lines follow BitchX 1.3 rather than
  iamb's Vim UI.

### Fixed

- Display bugs found against the BitchX recon captures: case twins on the
  same server stay bare (F28), status display fixes (F29–F31),
  `percent_decode` no longer panics on `%` before a multi-byte character
  in `/join` links (F32), a broken sync loop leaves a persistent
  `[SYNC LOST]` marker (F37), and the verification flow fixes (F44).
- `/msg` reuses an open DM window instead of opening a second one.
- Starting the client no longer waits on a cursor-position query (which
  timed out on some terminals).
- The log file contains no ANSI escapes.

### Security

- Dependency bumps: **matrix-sdk 0.20.0** (ruma 0.18, rusqlite 0.41 —
  fixes RUSTSEC-2026-0459), vodozemac 0.11.2 (RUSTSEC-2026-0510, -0445,
  -0451), ruma 0.17.2 (RUSTSEC-2026-0589), tokio 1.54.1, url 2.5.9,
  rustix 1.1.6, ctutils 0.4.8.
- Workflow permissions reduced to least privilege; the release publish job
  is the only one that can write.
- Release builds are attestable: SLSA provenance, SBOM, checksums.

### Removed

- The iamb/modalkit (Vim) frontend, and the legacy `iamb/` directory with
  its `iamb://` and `frontend="iamb"` fallbacks.
- The `nix-flake-test` CI job and the two cachix actions (iamb leftovers —
  no cache or secret exists for this repository).
- A token-coordination refactor was reverted: the backend stays as it was.

### Credits

- **iamb** by Ulyssa — <https://iamb.chat> — Apache-2.0: the Matrix engine,
  sync loop, E2EE stack and store that iamBitchX is built on.
- **BitchX** by panasync (Colten Edwards) and contributors — the artwork
  (BSD-3-Clause) and the look and the attitude. iamBitchX shares no code
  with it.
- **matrix-rust-sdk** — Apache-2.0.

[Unreleased]: https://github.com/jpzk/iambitchx/compare/v0.1.4...HEAD
[0.1.4]: https://github.com/jpzk/iambitchx/releases/tag/v0.1.4
[0.1.3]: https://github.com/jpzk/iambitchx/releases/tag/v0.1.3
[0.1.2]: https://github.com/jpzk/iambitchx/releases/tag/v0.1.2
[0.1.1]: https://github.com/jpzk/iambitchx/releases/tag/v0.1.1
[0.1.0]: https://github.com/jpzk/iambitchx/releases/tag/v0.1.0
