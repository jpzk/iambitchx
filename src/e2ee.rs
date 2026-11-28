//! # End-to-end encryption on the Matrix side
//!
//! Verification handlers (to-device and in-room requests), the SAS emoji
//! flow, `/devices`, `/trust`, `/recover` and `/encrypt`. Progress goes to
//! the UI as [`MxEvent::Verify`] and `-:-` lines. Keys, recovery keys and
//! tokens are never logged or printed.
use futures::StreamExt;
use matrix_sdk::encryption::identities::Device;
use matrix_sdk::encryption::verification::{
    CancelInfo, SasState, SasVerification, Verification, VerificationRequest,
    VerificationRequestState,
};
use matrix_sdk::ruma::events::key::verification::VerificationMethod;
use matrix_sdk::ruma::events::key::verification::request::ToDeviceKeyVerificationRequestEvent;
use matrix_sdk::ruma::events::room::message::{MessageType, OriginalSyncRoomMessageEvent};
use matrix_sdk::ruma::{DeviceId, OwnedRoomId, OwnedUserId, UserId};
use matrix_sdk::{Client, Room};

use crate::bitchx::model::{Line, MxEvent, ReqDevice, Secret, VerifyAction, VerifyUpdate};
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
        // The tracker of the live SAS. Start glare (both sides sent
        // `m.key.verification.start`) makes the SDK replace our SAS with the
        // peer's when their user id is smaller: the request transitions
        // again, the old tracker is dropped and the new SAS followed.
        let mut sas_task: Option<tokio::task::JoinHandle<()>> = None;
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
                    // E6: `Ok(None)` means no SAS is running -- report it, never as success.
                    if req.we_started()
                        && let Err(e) = start_sas(&req).await
                    {
                        // The peer's start arrived first: the request already
                        // follows their SAS, the next state reports it.
                        if matches!(req.state(), VerificationRequestState::Transitioned { .. }) {
                            continue;
                        }
                        update(&tx, &user, VerifyUpdate::Cancelled(e.to_string()));
                        let _ = req.cancel().await;
                        break;
                    }
                },
                VerificationRequestState::Transitioned { verification, .. } => {
                    if let Verification::SasV1(sas) = verification {
                        if let Some(old) = sas_task.take() {
                            old.abort();
                        }
                        sas_task = Some(track_sas(sas, req.we_started(), tx.clone()));
                    } else {
                        update(
                            &tx,
                            &user,
                            VerifyUpdate::Cancelled("only emoji (SAS) is supported".into()),
                        );
                        let _ = req.cancel().await;
                        break;
                    }
                },
                // Once a SAS runs, its tracker reports the end.
                VerificationRequestState::Done | VerificationRequestState::Cancelled(_)
                    if sas_task.is_some() =>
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
                    let pairs = if let Some(e) = emojis {
                        e.emojis
                            .iter()
                            .map(|e| (e.symbol.to_string(), e.description.to_string()))
                            .collect()
                    } else {
                        let (a, b, c) = decimals;
                        vec![
                            (a.to_string(), "number".into()),
                            (b.to_string(), "number".into()),
                            (c.to_string(), "number".into()),
                        ]
                    };
                    update(&tx, &user, VerifyUpdate::Emoji(pairs));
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
        VerifyAction::Confirm => {
            let f = flow_id.unwrap_or_default();
            sas_of(client, &user, &f).await?.confirm().await?;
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
    if let Some(dev) = enc.get_own_device().await? {
        info(
            tx,
            None,
            format!(
                "This device {}: {}",
                dev.device_id(),
                if dev.is_cross_signed_by_owner() {
                    "cross-signed"
                } else {
                    "NOT cross-signed"
                }
            ),
        );
    }
    info(
        tx,
        None,
        format!("Recovery: {:?} -- /recover <recovery key> to import", enc.recovery().state()),
    );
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
}
