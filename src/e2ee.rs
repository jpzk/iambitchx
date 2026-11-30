//! # End-to-end encryption on the Matrix side
//!
//! Verification handlers (to-device and in-room requests), the SAS emoji
//! flow, `/devices`, `/trust` (`reset`), `/recover` (`setup`) and
//! `/encrypt`. Progress goes to the UI as [`MxEvent::Verify`] and `-:-`
//! lines. Keys, recovery keys, passwords and tokens are never logged or
//! printed (the one exception: the new recovery key of `/recover setup`,
//! shown once as a never-logged [`Line::Secret`]).
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures::StreamExt;
use matrix_sdk::encryption::CrossSigningResetAuthType;
use matrix_sdk::encryption::identities::Device;
use matrix_sdk::encryption::recovery::RecoveryState;
use matrix_sdk::encryption::verification::{
    CancelInfo, Emoji, SasState, SasVerification, Verification, VerificationRequest,
    VerificationRequestState,
};
use matrix_sdk::ruma::api::client::uiaa::{MatrixUserIdentifier, UserIdentifier};
use matrix_sdk::ruma::events::key::verification::VerificationMethod;
use matrix_sdk::ruma::events::key::verification::request::ToDeviceKeyVerificationRequestEvent;
use matrix_sdk::ruma::events::room::message::{MessageType, OriginalSyncRoomMessageEvent};
use matrix_sdk::ruma::{DeviceId, OwnedRoomId, OwnedUserId, UserId};
use matrix_sdk::{Client, Room};
use tokio::sync::oneshot;

use crate::bitchx::e2ee::{OwnTrust, RECOVERY_HINT, UNVERIFIED_HINT};
use crate::bitchx::model::{Line, MxEvent, ReqDevice, Secret, VerifyAction, VerifyUpdate};
use crate::bitchx::text::terminal_text;
use crate::matrix::Tx;

fn update(tx: &Tx, user: &UserId, update: VerifyUpdate) {
    let _ = tx.send(MxEvent::Verify { user: user.to_owned(), update });
}

fn info(tx: &Tx, room_id: Option<OwnedRoomId>, text: String) {
    let _ = tx.send(MxEvent::Info { room_id, line: Line::Info(text) });
}

/// Register the handlers for incoming key verification requests:
/// `m.key.verification.request` as a to-device event (device verification)
/// and as an in-room `m.room.message` (user verification, e.g. Element's
/// "Verify user" in a DM).
pub(crate) fn register_verification_handlers(client: &Client, tx: Tx) {
    let to_device_tx = tx.clone();
    client.add_event_handler(move |ev: ToDeviceKeyVerificationRequestEvent, client: Client| {
        let tx = to_device_tx.clone();
        async move {
            let flow_id = ev.content.transaction_id.to_string();
            if let Some(req) =
                client.encryption().get_verification_request(&ev.sender, &flow_id).await
            {
                let dev = request_device(&client, &ev.sender, &ev.content.from_device).await;
                track_request(req, Some(dev), false, tx);
            }
        }
    });

    client.add_event_handler(move |ev: OriginalSyncRoomMessageEvent, client: Client| {
        let tx = tx.clone();
        async move {
            let MessageType::VerificationRequest(content) = &ev.content.msgtype else {
                return;
            };
            if client.user_id() == Some(&*ev.sender) {
                // Our own request: tracked where it was created.
                return;
            }
            if let Some(req) = client
                .encryption()
                .get_verification_request(&ev.sender, &ev.event_id)
                .await
            {
                let dev = request_device(&client, &ev.sender, &content.from_device).await;
                // In-room requests verify the user (cross-signing identity).
                track_request(req, Some(dev), true, tx);
            }
        }
    });
}

/// E3: `from_device` is chosen by the sender; show it only as resolved by
/// the SDK's device list for that user (id + ed25519 key), else as unknown.
async fn request_device(client: &Client, user: &UserId, from_device: &DeviceId) -> ReqDevice {
    let dev = client.encryption().get_device(user, from_device).await.ok().flatten();
    req_device(from_device.as_str(), dev.as_ref().map(sdk_device))
}

/// The SDK's id and ed25519 key (base64) of a device.
fn sdk_device(d: &Device) -> (String, Option<String>) {
    (d.device_id().to_string(), d.ed25519_key().map(|k| k.to_base64()))
}

fn req_device(claimed: &str, sdk: Option<(String, Option<String>)>) -> ReqDevice {
    match sdk {
        Some((id, ed25519)) => ReqDevice::Known { id, ed25519 },
        None => ReqDevice::Unknown(claimed.to_owned()),
    }
}

/// Report a request and follow it: ready -> SAS -> emoji -> done/cancelled.
/// E4: `device` and `identity` say what is being verified, for the UI.
pub(crate) fn track_request(
    req: VerificationRequest,
    device: Option<ReqDevice>,
    identity: bool,
    tx: Tx,
) {
    let user = req.other_user_id().to_owned();
    update(
        &tx,
        &user,
        VerifyUpdate::Requested {
            flow_id: req.flow_id().to_string(),
            device,
            room_id: req.room_id().map(ToOwned::to_owned),
            we_started: req.we_started(),
            identity,
        },
    );

    tokio::spawn(async move {
        let mut changes = req.changes();
        let mut state = Some(req.state());
        // The live SAS and its tracker. Start glare (both sides sent
        // `m.key.verification.start` before any accept) makes the SDK replace
        // our SAS with the peer's when their user id is smaller: the request
        // transitions again and the new SAS is followed. C1: the SDK replaces
        // at ANY stage, so a replacement after the old SAS got past
        // Created/Started cancels the whole request instead.
        let mut live: Option<(SasVerification, tokio::task::JoinHandle<()>)> = None;
        loop {
            let st = match state.take() {
                Some(s) => s,
                None => match changes.next().await {
                    Some(s) => s,
                    None => break,
                },
            };
            match st {
                VerificationRequestState::Created { .. }
                | VerificationRequestState::Requested { .. } => {},
                VerificationRequestState::Ready { .. } => {
                    update(&tx, &user, VerifyUpdate::Ready);
                    // C2: the peer's start may have been processed since this
                    // `Ready` was read; `start_sas` on a transitioned request
                    // would send a second start and the SDK cancels both. Not
                    // ready any more: the Transitioned state follows theirs.
                    if !should_start(req.we_started(), req.is_ready()) {
                        continue;
                    }
                    // E6: `Ok(None)` means no SAS is running -- report it, never as success.
                    if let Err(e) = start_sas(&req).await {
                        update(&tx, &user, VerifyUpdate::Cancelled(e.to_string()));
                        let _ = req.cancel().await;
                        break;
                    }
                },
                VerificationRequestState::Transitioned { verification, .. } => {
                    let Verification::SasV1(sas) = verification else {
                        update(
                            &tx,
                            &user,
                            VerifyUpdate::Cancelled("only emoji (SAS) is supported".into()),
                        );
                        let _ = req.cancel().await;
                        break;
                    };
                    let old = live.take();
                    let old_stage = old.as_ref().map(|(s, _)| SasStage::of(&s.state()));
                    if let Some((_, task)) = old {
                        task.abort();
                    }
                    if replacement(old_stage) == Replace::Cancel {
                        let _ = sas.cancel().await;
                        let _ = req.cancel().await;
                        update(
                            &tx,
                            &user,
                            VerifyUpdate::Restarted { flow_id: req.flow_id().to_string() },
                        );
                        break;
                    }
                    let task = track_sas(sas.clone(), req.we_started(), tx.clone());
                    live = Some((sas, task));
                },
                // Once a SAS runs, its tracker reports the end.
                VerificationRequestState::Done | VerificationRequestState::Cancelled(_)
                    if live.is_some() =>
                {
                    break;
                },
                VerificationRequestState::Done => {
                    update(&tx, &user, VerifyUpdate::Done);
                    break;
                },
                VerificationRequestState::Cancelled(info) => {
                    update(&tx, &user, cancelled(&info));
                    break;
                },
            }
        }
    });
}

/// Follow a SAS verification. E2: one the other side started on THEIR
/// request is never accepted here -- it is offered to the user, who runs
/// `/verify accept`. One the peer started on a ready request WE sent (start
/// glare they won, or they simply started first) is accepted: sending the
/// request was our consent. Confirm / mismatch always stay manual.
pub(crate) fn track_sas(
    sas: SasVerification,
    our_request: bool,
    tx: Tx,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let user = sas.other_user_id().to_owned();
        let mut changes = sas.changes();
        let mut state = Some(sas.state());
        loop {
            let st = match state.take() {
                Some(s) => s,
                None => match changes.next().await {
                    Some(s) => s,
                    None => break,
                },
            };
            match st {
                // `Started`: the peer sent `m.key.verification.start`.
                SasState::Started { .. } => match peer_sas(our_request) {
                    PeerSas::Offer => update(&tx, &user, VerifyUpdate::SasOffered),
                    PeerSas::Accept => match sas.accept().await {
                        Ok(()) => update(&tx, &user, VerifyUpdate::SasAccepted),
                        Err(e) => {
                            update(&tx, &user, VerifyUpdate::Cancelled(e.to_string()));
                            let _ = sas.cancel().await;
                            break;
                        },
                    },
                },
                SasState::KeysExchanged { emojis, decimals } => {
                    let pairs = sas_pairs(emojis.as_ref().map(|e| &e.emojis[..]), decimals);
                    let block = sas_block(&pairs);
                    update(&tx, &user, VerifyUpdate::Emoji { pairs, block });
                },
                SasState::Confirmed => update(&tx, &user, VerifyUpdate::Confirmed),
                SasState::Done { .. } => {
                    update(&tx, &user, VerifyUpdate::Done);
                    break;
                },
                SasState::Cancelled(info) => {
                    update(&tx, &user, cancelled(&info));
                    break;
                },
                _ => {},
            }
        }
    })
}

/// A cancel with its code (`m.user`, `m.timeout`, ...) and the SDK's reason
/// for it; one the peer sent is reported as theirs.
fn cancelled(info: &CancelInfo) -> VerifyUpdate {
    cancel_update(info.cancelled_by_us(), info.cancel_code().as_str(), info.reason())
}

fn cancel_update(by_us: bool, code: &str, reason: &str) -> VerifyUpdate {
    if by_us {
        VerifyUpdate::Cancelled(format!("{code}: {reason}"))
    } else {
        VerifyUpdate::PeerCancelled { code: code.to_owned(), reason: reason.to_owned() }
    }
}

/// What a SAS the peer started (state `Started`) gets.
#[derive(Debug, PartialEq, Eq)]
enum PeerSas {
    /// E2: their own flow -- wait for an explicit `/verify accept`.
    Offer,
    /// On the request we sent: we consented by sending it.
    Accept,
}

/// E2 + start glare: `our_request` is the SDK's `we_started()` of the
/// request the SAS transitioned from (it is ready: it transitioned).
fn peer_sas(our_request: bool) -> PeerSas {
    if our_request {
        PeerSas::Accept
    } else {
        PeerSas::Offer
    }
}

/// How far a SAS got, as far as C1 cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SasStage {
    /// `Created` (our start sent) or `Started` (theirs received): no accept yet.
    BeforeAccept,
    /// Accepted, keys exchanged (emoji on screen), confirmed or ended.
    Past,
}

impl SasStage {
    fn of(state: &SasState) -> Self {
        match state {
            SasState::Created { .. } | SasState::Started { .. } => Self::BeforeAccept,
            _ => Self::Past,
        }
    }
}

/// What a SAS that (re)transitions the request gets.
#[derive(Debug, PartialEq, Eq)]
enum Replace {
    /// The first SAS, or start glare before any accept: follow it.
    Follow,
    /// C1: the SDK swapped a SAS that was past accept (emoji may be on
    /// screen, maybe confirmed): cancel the whole request.
    Cancel,
}

/// C1: `old` is the stage of the SAS being replaced (`None`: first SAS).
fn replacement(old: Option<SasStage>) -> Replace {
    match old {
        None | Some(SasStage::BeforeAccept) => Replace::Follow,
        Some(SasStage::Past) => Replace::Cancel,
    }
}

/// C2: start our SAS only on a request we sent that is STILL ready; once
/// the peer's start transitioned it, a second start makes the SDK cancel both.
fn should_start(we_started: bool, still_ready: bool) -> bool {
    we_started && still_ready
}

/// The short auth string as (symbol, name) pairs; decimals when the peer
/// has no emoji. Same for the shown block and the confirm check.
fn sas_pairs(emojis: Option<&[Emoji]>, decimals: (u16, u16, u16)) -> Vec<(String, String)> {
    if let Some(e) = emojis {
        e.iter()
            .map(|e| (e.symbol.to_string(), e.description.to_string()))
            .collect()
    } else {
        let (a, b, c) = decimals;
        [a, b, c].iter().map(|n| (n.to_string(), "number".to_owned())).collect()
    }
}

/// C3: the raw (unsanitised) text of a SAS block. The UI keeps it with the
/// block it rendered and hands it back on `/verify confirm`.
fn sas_block(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(s, d)| format!("{s} {d}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// C3: the SAS `/verify confirm` would act on, as a block (`None`: no keys
/// exchanged yet, nothing to compare).
fn current_block(sas: &SasVerification) -> Option<String> {
    let decimals = sas.decimals()?;
    Some(sas_block(&sas_pairs(sas.emoji().as_ref().map(|e| &e[..]), decimals)))
}

/// C3: confirm only the SAS whose emoji were shown.
fn confirm_bound(user: &UserId, shown: &str, current: Option<&str>) -> anyhow::Result<()> {
    if current == Some(shown) {
        return Ok(());
    }
    anyhow::bail!(
        "the emoji verification with {user} changed since its emoji were shown -- not confirmed; /verify cancel {user} and /verify start again"
    )
}

/// E6: `start_sas` answers `Ok(None)` (not an error) when the request is not
/// ready or the other device does not support SAS; that is a failure.
fn sas_started<T>(started: Option<T>) -> anyhow::Result<T> {
    started.ok_or_else(|| {
        anyhow::anyhow!(
            "emoji verification did not start: the request is not ready or the other device does not support emoji (SAS)"
        )
    })
}

/// E5: `/verify start` on a pending request drives only a ready request
/// that WE sent; one the peer started is theirs to start (we accepted it).
/// `Ok(false)`: not ready, a fresh request is sent instead.
fn start_on_request(user: &UserId, ready: bool, we_started: bool) -> anyhow::Result<bool> {
    if ready && !we_started {
        anyhow::bail!(
            "the verification with {user} was started by them -- wait for their emoji, or /verify cancel it and /verify start again"
        );
    }
    Ok(ready)
}

async fn start_sas(req: &VerificationRequest) -> anyhow::Result<SasVerification> {
    sas_started(req.start_sas().await?)
}

async fn sas_of(client: &Client, user: &UserId, flow_id: &str) -> anyhow::Result<SasVerification> {
    match client.encryption().get_verification(user, flow_id).await {
        Some(Verification::SasV1(sas)) => Ok(sas),
        _ => Err(anyhow::anyhow!("no emoji verification with {user} yet")),
    }
}

/// `/verify accept|start|confirm|mismatch|cancel`.
pub(crate) async fn verify(
    client: &Client,
    user: OwnedUserId,
    flow_id: Option<String>,
    action: VerifyAction,
    tx: &Tx,
) -> anyhow::Result<()> {
    let enc = client.encryption();
    let req = match &flow_id {
        Some(f) => enc.get_verification_request(&user, f).await,
        None => None,
    };

    match action {
        VerifyAction::Accept => {
            // E2: the emoji flow the peer started on their request is
            // accepted only here (explicit consent accepts any waiting one).
            if let Some(f) = &flow_id
                && let Ok(sas) = sas_of(client, &user, f).await
                && matches!(sas.state(), SasState::Started { .. })
            {
                sas.accept().await?;
                info(
                    tx,
                    sas.room_id().map(ToOwned::to_owned),
                    format!("Accepted emoji verification from {user}, compare the emoji"),
                );
                return Ok(());
            }
            let req = req.ok_or_else(|| anyhow::anyhow!("request from {user} expired"))?;
            req.accept_with_methods(vec![VerificationMethod::SasV1]).await?;
            info(
                tx,
                req.room_id().map(ToOwned::to_owned),
                format!("Accepted verification from {user}"),
            );
        },
        VerifyAction::Start { device } => {
            if let Some(req) = req
                && start_on_request(&user, req.is_ready(), req.we_started())?
            {
                // The tracker picks up the SAS when the request transitions.
                start_sas(&req).await?;
                return Ok(());
            }
            // E4: the started flow carries what it verifies: one device or the identity.
            let (req, device, identity) = match device {
                Some(device) => {
                    let dev = enc
                        .get_device(&user, device.as_str().into())
                        .await?
                        .ok_or_else(|| anyhow::anyhow!("{user} has no device {device}"))?;
                    let shown = req_device(device.as_str(), Some(sdk_device(&dev)));
                    let req = dev
                        .request_verification_with_methods(vec![VerificationMethod::SasV1])
                        .await?;
                    (req, Some(shown), false)
                },
                None if client.user_id() == Some(&*user) => {
                    anyhow::bail!(
                        "give one of your devices: /verify start {user} <device> (see /devices)"
                    );
                },
                None => {
                    let identity = enc
                        .get_user_identity(&user)
                        .await?
                        .ok_or_else(|| anyhow::anyhow!("{user} has no cross-signing identity"))?;
                    let req = identity
                        .request_verification_with_methods(vec![VerificationMethod::SasV1])
                        .await?;
                    (req, None, true)
                },
            };
            track_request(req, device, identity, tx.clone());
        },
        VerifyAction::Confirm { shown } => {
            let f = flow_id.unwrap_or_default();
            let sas = sas_of(client, &user, &f).await?;
            confirm_bound(&user, &shown, current_block(&sas).as_deref())?;
            sas.confirm().await?;
        },
        VerifyAction::Mismatch => {
            let f = flow_id.unwrap_or_default();
            sas_of(client, &user, &f).await?.mismatch().await?;
        },
        VerifyAction::Cancel => {
            let f = flow_id.unwrap_or_default();
            match sas_of(client, &user, &f).await {
                Ok(sas) => sas.cancel().await?,
                Err(_) => {
                    req.ok_or_else(|| anyhow::anyhow!("no verification with {user}"))?
                        .cancel()
                        .await?;
                },
            }
        },
    }
    Ok(())
}

/// `/devices <user>`: one `-:-` line per device with its verified flag.
pub(crate) async fn devices(client: &Client, user: OwnedUserId, tx: &Tx) -> anyhow::Result<()> {
    let enc = client.encryption();
    let own_device = client.device_id().map(ToOwned::to_owned);
    let devices = enc.get_user_devices(&user).await?;
    let identity = enc.get_user_identity(&user).await?;
    let who = match &identity {
        Some(i) if i.is_verified() => "verified",
        Some(_) => "unverified",
        None => "no cross-signing identity",
    };
    info(tx, None, format!("Devices of {user} [{who}]"));
    let mut n = 0;
    for d in devices.devices() {
        n += 1;
        let flag = if d.is_verified() {
            "verified"
        } else {
            "UNVERIFIED"
        };
        let me = if Some(d.device_id()) == own_device.as_deref() {
            " (this device)"
        } else {
            ""
        };
        let name = d.display_name().map(crate::bitchx::format::sanitize).unwrap_or_default();
        info(tx, None, format!("  {:<12} [{flag}] {name}{me}", d.device_id()));
    }
    info(tx, None, format!("End of /DEVICES for {user} ({n} devices)"));
    Ok(())
}

/// `/trust`: our own cross-signing / recovery status.
pub(crate) async fn trust(client: &Client, tx: &Tx) -> anyhow::Result<()> {
    let enc = client.encryption();
    let yn = |b: bool| if b { "yes" } else { "NO" };
    match enc.cross_signing_status().await {
        Some(s) => {
            info(
                tx,
                None,
                format!(
                    "Cross-signing: master {} self-signing {} user-signing {}",
                    yn(s.has_master),
                    yn(s.has_self_signing),
                    yn(s.has_user_signing)
                ),
            );
        },
        None => info(tx, None, "Cross-signing: encryption not initialised".into()),
    }
    let mut signed = true;
    if let Some(dev) = enc.get_own_device().await? {
        signed = dev.is_cross_signed_by_owner();
        info(
            tx,
            None,
            format!(
                "This device {}: {}",
                dev.device_id(),
                if signed {
                    "cross-signed"
                } else {
                    "NOT cross-signed"
                }
            ),
        );
    }
    let state = enc.recovery().state();
    info(tx, None, format!("Recovery: {state:?} -- /recover <recovery key> to import"));
    if !signed {
        info(tx, None, UNVERIFIED_HINT.into());
    }
    if state == RecoveryState::Disabled {
        info(tx, None, RECOVERY_HINT.into());
    }
    Ok(())
}

/// `/recover <key>`: import secrets from secure backup, then bootstrap
/// cross-signing if it is still missing. The key is never printed.
pub(crate) async fn recover(client: &Client, key: Secret, tx: &Tx) -> anyhow::Result<()> {
    let enc = client.encryption();
    enc.recovery()
        .recover(key.expose())
        .await
        .map_err(|e| anyhow::anyhow!("recovery failed: {e}"))?;
    drop(key);
    info(tx, None, "Secrets imported from secure backup".into());
    let complete = enc.cross_signing_status().await.is_some_and(|s| s.is_complete());
    if !complete {
        info(tx, None, "Cross-signing missing, bootstrapping...".into());
        enc.bootstrap_cross_signing_if_needed(None).await?;
    }
    trust(client, tx).await
}

/// `/encrypt` (after y): enable megolm in the room. Irreversible.
pub(crate) async fn enable_encryption(room: &Room, tx: &Tx) -> anyhow::Result<()> {
    room.enable_encryption().await?;
    info(tx, Some(room.room_id().to_owned()), "End-to-end encryption enabled (megolm), +e".into());
    Ok(())
}

/// One `/trust reset` at a time.
static RESET_BUSY: AtomicBool = AtomicBool::new(false);

/// Where the UI's password goes while a UIAA `/trust reset` waits for it.
static RESET_PASSWORD: PasswordSlot = Mutex::new(None);

/// The waiting reset's end of the password hand-over (`None`: cancelled).
type PasswordSlot = Mutex<Option<oneshot::Sender<Option<Secret>>>>;

/// How long a UIAA reset waits for the password before it gives up.
const PASSWORD_WAIT: Duration = Duration::from_mins(5);

/// Holds a busy flag for the life of one reset; dropping it frees the flag
/// (also when the reset fails or its task ends early).
struct BusyGuard(&'static AtomicBool);

impl BusyGuard {
    fn take(flag: &'static AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| BusyGuard(flag))
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Hand `pw` to the reset waiting in `slot`; `false` if none is waiting
/// (the password is then dropped, never sent anywhere).
fn hand_password(slot: &PasswordSlot, pw: Option<Secret>) -> bool {
    let waiting = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    waiting.is_some_and(|s| s.send(pw).is_ok())
}

/// `/trust reset` (after y): a new cross-signing identity via the SDK's
/// `Recovery::reset_identity`. OAuth servers get an approval URL (the SDK
/// polls up to 2 minutes); UIAA servers ask the UI for the password, which
/// arrives as [`hand_password`] and is never printed or logged.
pub(crate) async fn reset_identity(client: &Client, tx: &Tx) -> anyhow::Result<()> {
    let Some(_busy) = BusyGuard::take(&RESET_BUSY) else {
        info(tx, None, "Identity reset already in progress".into());
        return Ok(());
    };
    let me = client
        .user_id()
        .ok_or_else(|| anyhow::anyhow!("not logged in"))?
        .to_owned();
    let Some(handle) = client.encryption().recovery().reset_identity().await? else {
        reset_done(tx);
        return Ok(());
    };
    match handle.auth_type() {
        CrossSigningResetAuthType::OAuth(o) => {
            // homeserver-chosen text: one line, no escapes
            let url = terminal_text(o.approval_url.as_str());
            info(tx, None, format!("Approve the identity reset: {url}"));
            info(tx, None, "Approve it in the browser, waiting (up to 2 minutes)...".into());
            handle.reset(o.as_auth_data()).await?;
        },
        CrossSigningResetAuthType::Uiaa(u) => {
            let (send, recv) = oneshot::channel();
            *RESET_PASSWORD.lock().unwrap_or_else(PoisonError::into_inner) = Some(send);
            let _ = tx.send(MxEvent::PasswordNeeded);
            let answer = tokio::time::timeout(PASSWORD_WAIT, recv).await;
            RESET_PASSWORD.lock().unwrap_or_else(PoisonError::into_inner).take();
            let Ok(Ok(Some(pw))) = answer else {
                handle.cancel().await;
                info(
                    tx,
                    None,
                    "Identity reset cancelled (the old backup is already gone: /trust reset again \
                     to finish)"
                        .into(),
                );
                return Ok(());
            };
            let user = UserIdentifier::Matrix(MatrixUserIdentifier::new(me.to_string()));
            let auth = u.as_password_auth_data(user, pw.expose().to_owned());
            drop(pw);
            handle.reset(auth).await?;
        },
    }
    reset_done(tx);
    Ok(())
}

fn reset_done(tx: &Tx) {
    info(tx, None, "Cross-signing identity reset: this device is now cross-signed".into());
    info(tx, None, RECOVERY_HINT.into());
}

/// The password line the UI read for a waiting `/trust reset` (`None`:
/// cancelled).
pub(crate) fn reset_password(pw: Option<Secret>, tx: &Tx) {
    let cancel = pw.is_none();
    if !hand_password(&RESET_PASSWORD, pw) && !cancel {
        info(tx, None, "No identity reset is waiting for a password (nothing sent)".into());
    }
}

/// `/recover setup`: secret storage + key backup via `Recovery::enable`.
/// The new recovery key is shown ONCE as a [`Line::Secret`] (never logged).
pub(crate) async fn recover_setup(client: &Client, tx: &Tx) -> anyhow::Result<()> {
    let recovery = client.encryption().recovery();
    match recovery.state() {
        RecoveryState::Enabled => {
            info(
                tx,
                None,
                "Recovery is already enabled -- /recover <key> imports your secrets with the \
                 existing key"
                    .into(),
            );
            return Ok(());
        },
        RecoveryState::Incomplete => {
            info(
                tx,
                None,
                "Recovery is set up but this device lacks the secrets -- /recover <key> to import \
                 them (or /trust reset to start over)"
                    .into(),
            );
            return Ok(());
        },
        RecoveryState::Disabled | RecoveryState::Unknown => {},
    }
    let enabled = client.encryption().recovery().enable().await;
    let key = enabled.map_err(|e| anyhow::anyhow!("recovery setup failed: {e}"))?;
    info(
        tx,
        None,
        "Your recovery key (shown ONCE, never logged -- store it in a password manager; \
         /recover <key> restores your secrets on a new device):"
            .into(),
    );
    let _ = tx.send(MxEvent::Info {
        room_id: None,
        line: Line::Secret(Secret::new(key)),
    });
    Ok(())
}

/// Our own cross-signing state, for the warning after the first sync.
pub(crate) async fn own_trust(client: &Client) -> anyhow::Result<OwnTrust> {
    let enc = client.encryption();
    enc.wait_for_e2ee_initialization_tasks().await;
    let me = client.user_id().ok_or_else(|| anyhow::anyhow!("not logged in"))?;
    Ok(OwnTrust {
        identity: enc.request_user_identity(me).await?.is_some(),
        cross_signed: enc.get_own_device().await?.is_some_and(|d| d.is_cross_signed_by_owner()),
        private_keys: enc.cross_signing_status().await.is_some_and(|s| s.is_complete()),
        recovery: enc.recovery().state() == RecoveryState::Enabled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_e2_peer_sas_needs_explicit_accept() {
        // the peer started it on their own request: only /verify accept moves it
        assert_eq!(peer_sas(false), PeerSas::Offer);
    }

    /// Start glare (live, 2026-11-28): we sent the request, both sides sent
    /// a start, the peer's smaller user id won and the SDK runs their SAS on
    /// our ready request. It is accepted without `/verify accept`.
    #[test]
    fn test_glare_lost_on_our_request_auto_accepts() {
        assert_eq!(peer_sas(true), PeerSas::Accept);
    }

    #[test]
    fn test_peer_cancel_carries_code() {
        assert_eq!(
            cancel_update(false, "m.user", "The user cancelled the verification."),
            VerifyUpdate::PeerCancelled {
                code: "m.user".into(),
                reason: "The user cancelled the verification.".into(),
            }
        );
        assert_eq!(
            cancel_update(true, "m.mismatched_sas", "x"),
            VerifyUpdate::Cancelled("m.mismatched_sas: x".into())
        );
    }

    #[test]
    fn test_e6_sas_not_started_is_an_error() {
        let err = sas_started::<()>(None).unwrap_err().to_string();
        assert!(err.contains("did not start"), "{err}");
        assert_eq!(sas_started(Some(7)).unwrap(), 7);
    }

    #[test]
    fn test_e5_start_requires_our_ready_request() {
        let u = matrix_sdk::ruma::user_id!("@a:x");
        // a ready request the peer sent is refused, not driven into a SAS
        assert!(start_on_request(u, true, false).is_err());
        assert!(start_on_request(u, true, true).unwrap());
        assert!(!start_on_request(u, false, true).unwrap());
        assert!(!start_on_request(u, false, false).unwrap());
    }

    fn sas_v1() -> matrix_sdk::ruma::events::key::verification::start::SasV1Content {
        matrix_sdk::ruma::events::key::verification::start::SasV1ContentInit {
            key_agreement_protocols: vec![],
            hashes: vec![],
            message_authentication_codes: vec![],
            short_authentication_string: vec![],
        }
        .into()
    }

    /// C1: genuine start glare (our SAS still Created / Started, no accept)
    /// follows the peer's SAS; a replacement of a SAS past accept (emoji on
    /// screen, maybe confirmed) cancels the whole request.
    #[test]
    fn test_c1_replacement_only_before_accept() {
        let stage = |s: SasState| replacement(Some(SasStage::of(&s)));
        assert_eq!(replacement(None), Replace::Follow);
        assert_eq!(stage(SasState::Created { protocols: sas_v1() }), Replace::Follow);
        assert_eq!(stage(SasState::Started { protocols: sas_v1() }), Replace::Follow);
        assert_eq!(
            stage(SasState::KeysExchanged { emojis: None, decimals: (1, 2, 3) }),
            Replace::Cancel
        );
        assert_eq!(stage(SasState::Confirmed), Replace::Cancel);
        assert_eq!(
            stage(SasState::Done {
                verified_devices: vec![],
                verified_identities: vec![]
            }),
            Replace::Cancel
        );
    }

    /// C2: a lost start race (request no longer ready) sends no second start.
    #[test]
    fn test_c2_no_start_once_transitioned() {
        assert!(should_start(true, true));
        assert!(!should_start(true, false));
        assert!(!should_start(false, true));
    }

    /// C3: confirm acts only on the SAS whose block was shown.
    #[test]
    fn test_c3_confirm_bound_to_shown_block() {
        let u = matrix_sdk::ruma::user_id!("@a:x");
        let shown = sas_block(&sas_pairs(None, (1, 2, 3)));
        assert!(confirm_bound(u, &shown, Some(&shown)).is_ok());
        let other = sas_block(&sas_pairs(None, (1, 2, 4)));
        let err = confirm_bound(u, &shown, Some(&other)).unwrap_err().to_string();
        assert!(err.contains("changed since its emoji were shown"), "{err}");
        assert!(confirm_bound(u, &shown, None).is_err());
        assert!(confirm_bound(u, "", Some(&shown)).is_err());
    }

    #[test]
    fn test_e3_request_device_comes_from_sdk() {
        // the SDK knows the device: its id and key are shown
        assert_eq!(
            req_device("DEV", Some(("DEV".into(), Some("k3y".into())))),
            ReqDevice::Known { id: "DEV".into(), ed25519: Some("k3y".into()) }
        );
        // a sender-chosen id the SDK does not know is never shown as a device
        assert_eq!(req_device("EVIL", None), ReqDevice::Unknown("EVIL".into()));
    }

    #[test]
    fn test_reset_busy_guard() {
        static FLAG: AtomicBool = AtomicBool::new(false);
        let first = BusyGuard::take(&FLAG).expect("free");
        // a second /trust reset while one runs: refused
        assert!(BusyGuard::take(&FLAG).is_none());
        drop(first);
        // finished (or failed): the next reset may run
        assert!(BusyGuard::take(&FLAG).is_some());
    }

    #[test]
    fn test_reset_password_hand_over() {
        let slot: PasswordSlot = Mutex::new(None);
        // nobody waiting: dropped, not sent
        assert!(!hand_password(&slot, Some(Secret::new("hunter2"))));

        let (send, mut recv) = oneshot::channel();
        *slot.lock().unwrap() = Some(send);
        assert!(hand_password(&slot, Some(Secret::new("hunter2"))));
        let got = recv.try_recv().expect("delivered").expect("a password");
        assert_eq!(got.expose(), "hunter2");
        // the slot is one-shot
        assert!(slot.lock().unwrap().is_none());
        // and the password never shows in debug output
        assert!(!format!("{got:?}").contains("hunter2"));

        // empty line: the reset is told to cancel
        let (send, mut recv) = oneshot::channel();
        *slot.lock().unwrap() = Some(send);
        assert!(hand_password(&slot, None));
        assert_eq!(recv.try_recv().expect("delivered"), None);
    }
}
