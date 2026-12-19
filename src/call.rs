//! TDLib owns the call and its key exchange. ntgcalls carries the audio.

use std::sync::{Arc, OnceLock, mpsc};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures::FutureExt;
use futures::channel::oneshot;
use tdlib_rs::{enums::{CallDiscardReason, CallId, CallServerType, CallState}, functions, types};

use crate::{ntgcalls::{self, Device, RtcServer}, tg};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Ringing,
    Calling,
    Connecting,
    Active,
    Ending,
}

pub struct Call {
    pub id: Option<i32>,
    pub user_id: i64,
    pub outgoing: bool,
    pub phase: Phase,
    pub emojis: Vec<String>,
    pub muted: bool,
    pub mute_pending: bool,
    pub connected_at: Option<Instant>,
    pub local_error: bool,
    pub media_started: bool,
    pub signaling: Signaling,
    pub canceled: Arc<AtomicBool>,
    ended_at: Option<Instant>,
}

pub enum Update {
    None,
    Start(types::CallStateReady),
    Stop,
    End(String),
}

impl Call {
    pub fn new(id: Option<i32>, user_id: i64, outgoing: bool) -> Self {
        Self {
            id, user_id, outgoing,
            phase: if outgoing { Phase::Calling } else { Phase::Ringing },
            emojis: Vec::new(),
            muted: false,
            mute_pending: false,
            connected_at: None,
            local_error: false,
            media_started: false,
            signaling: Signaling::default(),
            canceled: Arc::default(),
            ended_at: None,
        }
    }

    pub fn update(&mut self, state: CallState) -> Update {
        match state {
            CallState::ExchangingKeys if matches!(self.phase, Phase::Ringing | Phase::Calling) => {
                self.phase = Phase::Connecting;
                Update::None
            }
            CallState::Ready(ready) if !self.media_started && self.phase != Phase::Ending => {
                self.media_started = true;
                self.phase = Phase::Connecting;
                self.emojis.clone_from(&ready.emojis);
                Update::Start(ready)
            }
            CallState::HangingUp => {
                self.end();
                Update::Stop
            }
            CallState::Discarded(discarded) => Update::End(end_text(discarded.reason, self.duration())),
            CallState::Error(error) => Update::End(error_text(error.error)),
            _ => Update::None,
        }
    }

    pub fn connected(&mut self) {
        self.connected_at.get_or_insert_with(Instant::now);
        self.phase = Phase::Active;
    }

    pub fn end(&mut self) {
        self.canceled.store(true, Ordering::Relaxed);
        self.ended_at.get_or_insert_with(Instant::now);
        self.phase = Phase::Ending;
    }

    pub fn duration(&self) -> u64 {
        self.connected_at.map_or(0, |start| {
            self.ended_at.unwrap_or_else(Instant::now).saturating_duration_since(start).as_secs()
        })
    }

    pub fn can_mute(&self) -> bool {
        self.media_started && self.phase != Phase::Ending
    }
}

#[derive(Default)]
pub struct Signaling {
    connected: bool,
    queued: Vec<Vec<u8>>,
}

impl Signaling {
    pub fn push(&mut self, data: Vec<u8>) -> Option<Vec<u8>> {
        if self.connected {
            Some(data)
        } else {
            self.queued.push(data);
            None
        }
    }

    pub fn connected(&mut self) -> Vec<Vec<u8>> {
        self.connected = true;
        std::mem::take(&mut self.queued)
    }
}

pub fn fmt_duration(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn end_text(reason: CallDiscardReason, seconds: u64) -> String {
    match reason {
        CallDiscardReason::Missed => "Missed call".into(),
        CallDiscardReason::Declined => "Call declined".into(),
        CallDiscardReason::Disconnected => "Call failed: no connection".into(),
        CallDiscardReason::UpgradeToGroupCall(_) => "Call upgraded to a group call".into(),
        CallDiscardReason::HungUp | CallDiscardReason::Empty if seconds > 0 => {
            format!("Call ended · {}", fmt_duration(seconds))
        }
        _ => "Call ended".into(),
    }
}

fn error_text(error: types::Error) -> String {
    if error.code == 4005000 {
        "No answer".into()
    } else {
        format!("Call failed: {}", error.message)
    }
}

pub fn decode_signaling(data: &str) -> Result<Vec<u8>, String> {
    STANDARD.decode(data).map_err(|e| format!("Invalid call signaling: {e}"))
}

fn server_of(server: &types::CallServer) -> Result<RtcServer, String> {
    let mut rtc = RtcServer {
        id: server.id as u64,
        ipv4: server.ip_address.clone(),
        ipv6: server.ipv6_address.clone(),
        port: server.port as u16,
        ..RtcServer::default()
    };
    match &server.r#type {
        CallServerType::TelegramReflector(reflector) => {
            rtc.turn = true;
            rtc.tcp = reflector.is_tcp;
            rtc.peer_tag = STANDARD.decode(&reflector.peer_tag)
                .map_err(|e| format!("Invalid call reflector tag: {e}"))?;
        }
        CallServerType::Webrtc(web) => {
            rtc.username.clone_from(&web.username);
            rtc.password.clone_from(&web.password);
            rtc.turn = web.supports_turn;
            rtc.stun = web.supports_stun;
        }
    }
    Ok(rtc)
}

fn pick_device<'a>(devices: &'a [Device], wanted: Option<&str>, microphone: bool) -> Option<&'a Device> {
    wanted.filter(|name| !name.is_empty()).and_then(|wanted| {
        let wanted = wanted.to_lowercase();
        devices.iter().find(|device| device.name.to_lowercase().contains(&wanted))
    }).or_else(|| {
        devices.iter().find(|device| !microphone || !is_monitor(&device.metadata))
    })
}

fn is_monitor(metadata: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(metadata).ok()
        .and_then(|json| json.get("id").and_then(|id| id.as_str()).map(|id| id.ends_with(".monitor")))
        .unwrap_or(false)
}

fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = Result<T, String>> {
    let (tx, rx) = oneshot::channel();
    let spawned = std::thread::Builder::new().name("call-request".into()).spawn(move || {
        let _ = tx.send(f());
    });
    async move {
        spawned.map_err(|e| format!("Cannot start call worker: {e}"))?;
        rx.await.map_err(|_| "Call worker stopped".into())
    }
}

async fn protocol() -> Result<types::CallProtocol, String> {
    let p = blocking(ntgcalls::protocol).await??;
    Ok(types::CallProtocol {
        min_layer: p.min_layer,
        max_layer: p.max_layer,
        udp_p2p: p.udp_p2p,
        udp_reflector: p.udp_reflector,
        library_versions: p.library_versions,
    })
}

fn check_canceled(canceled: &AtomicBool) -> Result<(), String> {
    if canceled.load(Ordering::Relaxed) { Err("Call canceled".into()) } else { Ok(()) }
}

pub async fn create(user_id: i64, canceled: Arc<AtomicBool>) -> Result<i32, String> {
    let tdlib_rs::enums::User::User(me) = functions::get_me(tg::client()).await.map_err(error_text)?;
    if me.id == user_id {
        return Err("You cannot call yourself".into());
    }
    let protocol = protocol().await?;
    check_canceled(&canceled)?;
    let CallId::CallId(call) = functions::create_call(user_id, protocol, false, tg::client())
        .await.map_err(error_text)?;
    Ok(call.id)
}

pub async fn answer(call_id: i32, canceled: Arc<AtomicBool>) -> Result<(), String> {
    let protocol = protocol().await?;
    check_canceled(&canceled)?;
    functions::accept_call(call_id, protocol, tg::client()).await.map_err(error_text)
}

pub async fn discard(
    call_id: i32, disconnected: bool, duration: u64, media_user: Option<i64>,
) -> Result<(), String> {
    let duration = i32::try_from(duration).unwrap_or(i32::MAX);
    // Queued now: the audio stops without waiting for TDLib's reply.
    let stop = media_user.map(|user| stop_media(call_id, user));
    let result = functions::discard_call(call_id, disconnected, String::new(), duration, false, 0, tg::client()).await;
    if let Some(stop) = stop
        && let Err(error) = stop.await
    {
        eprintln!("vimgram: cannot stop call media: {error}");
    }
    result.map_err(error_text)
}

pub async fn send_signaling(call_id: i32, data: Vec<u8>) -> Result<(), String> {
    functions::send_call_signaling_data(call_id, STANDARD.encode(data), tg::client()).await.map_err(error_text)
}

#[derive(Default)]
struct Media {
    call_id: Option<i32>,
}

type Job = Box<dyn FnOnce(&mut Media) + Send>;

/// Enqueue synchronously so connect, signaling and stop keep their order even
/// when iced polls their completion tasks out of order.
fn media_job(f: impl FnOnce(&mut Media) -> Result<(), String> + Send + 'static) -> impl Future<Output = Result<(), String>> {
    static WORKER: OnceLock<Result<mpsc::Sender<Job>, String>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new().name("call-media".into()).spawn(move || {
            let mut media = Media::default();
            for job in rx {
                job(&mut media);
            }
        }).map_err(|e| format!("Cannot start call media worker: {e}"))?;
        Ok(tx)
    });
    let (tx, rx) = oneshot::channel();
    let sent = worker.as_ref().map_err(Clone::clone).and_then(|worker| {
        worker.send(Box::new(move |media| {
            let _ = tx.send(f(media));
        })).map_err(|_| "Call media worker stopped".into())
    });
    async move {
        sent?;
        rx.await.map_err(|_| "Call media worker stopped".to_owned())?
    }
}

pub fn start_media(
    call: &Call, call_id: i32, ready: types::CallStateReady,
    microphone: Option<String>, speaker: Option<String>,
) -> impl Future<Output = Result<(), String>> + use<> {
    let (user, outgoing, canceled) = (call.user_id, call.outgoing, call.canceled.clone());
    media_job(move |media| {
        check_canceled(&canceled)?;
        ntgcalls::note(&format!(
            "call {call_id} ready: outgoing {outgoing}, versions {:?}, {} servers, p2p {}, custom parameters {:?}",
            ready.protocol.library_versions, ready.servers.len(), ready.allow_p2p, ready.custom_parameters,
        ));
        let key = STANDARD.decode(&ready.encryption_key).map_err(|e| format!("Invalid call key: {e}"))?;
        if key.len() != 256 {
            return Err("Invalid call key length".into());
        }
        let servers = ready.servers.iter().map(server_of).collect::<Result<Vec<_>, _>>()?;
        let devices = ntgcalls::devices()?;
        let mic = pick_device(&devices.microphones, microphone.as_deref(), true).ok_or("No microphone found")?;
        let speaker = pick_device(&devices.speakers, speaker.as_deref(), false).ok_or("No speaker found")?;
        let engine = ntgcalls::engine()?;
        check_canceled(&canceled)?;
        engine.create_p2p_call(user, call_id)?;
        media.call_id = Some(call_id);
        engine.set_devices(user, &mic.metadata, &speaker.metadata)?;
        engine.skip_exchange(user, &key, outgoing)?;
        check_canceled(&canceled)?;
        engine.connect_p2p(user, &servers, &ready.protocol.library_versions, ready.allow_p2p, &ready.custom_parameters)
    })
    .map(|result| {
        if let Err(error) = &result {
            ntgcalls::note(&format!("call media failed: {error}"));
        }
        result
    })
}

pub fn receive_signaling(call_id: i32, user: i64, packets: Vec<Vec<u8>>) -> impl Future<Output = Result<(), String>> {
    media_job(move |media| {
        if media.call_id == Some(call_id) {
            let engine = ntgcalls::engine()?;
            for packet in packets {
                engine.send_signaling(user, &packet)?;
            }
        }
        Ok(())
    })
}

pub fn set_muted(call_id: i32, user: i64, muted: bool) -> impl Future<Output = Result<(), String>> {
    media_job(move |media| {
        if media.call_id == Some(call_id) {
            ntgcalls::engine()?.set_muted(user, muted)?;
        }
        Ok(())
    })
}

/// Writes to calls.log whether audio flows both ways, a moment after the
/// connection is up: what to look at when one side hears nothing.
pub async fn log_streams(call_id: i32, user: i64) {
    for wait in [3, 10] {
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        let _ = media_job(move |media| {
            if media.call_id == Some(call_id) {
                let streams = ntgcalls::engine()?.streams(user)?;
                ntgcalls::note(&format!("call {call_id} streams: {streams}"));
            }
            Ok(())
        })
        .await;
    }
}

pub fn stop_media(call_id: i32, user: i64) -> impl Future<Output = Result<(), String>> {
    media_job(move |media| {
        if media.call_id == Some(call_id) {
            media.call_id = None;
            ntgcalls::engine()?.stop(user)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflector_and_webrtc_servers() {
        let mut server = types::CallServer {
            id: -1,
            ip_address: "192.0.2.1".into(),
            ipv6_address: "2001:db8::1".into(),
            port: 443,
            r#type: CallServerType::TelegramReflector(types::CallServerTypeTelegramReflector {
                peer_tag: "AP8=".into(), is_tcp: true,
            }),
        };
        let reflector = server_of(&server).unwrap();
        assert_eq!(reflector.id, u64::MAX);
        assert_eq!((reflector.ipv4, reflector.ipv6, reflector.port), (server.ip_address.clone(), server.ipv6_address.clone(), 443));
        assert_eq!(reflector.peer_tag, [0, 255]);
        assert!(reflector.turn && reflector.tcp && !reflector.stun);
        assert!(reflector.username.is_empty() && reflector.password.is_empty());

        server.r#type = CallServerType::Webrtc(types::CallServerTypeWebrtc {
            username: "user".into(), password: "pass".into(), supports_turn: false, supports_stun: true,
        });
        let web = server_of(&server).unwrap();
        assert_eq!((web.username.as_str(), web.password.as_str()), ("user", "pass"));
        assert!(web.stun && !web.turn && !web.tcp && web.peer_tag.is_empty());
    }

    #[test]
    fn default_microphone_skips_monitor() {
        let devices = [
            Device { name: "Monitor".into(), metadata: r#"{"id":"alsa_output.monitor"}"#.into() },
            Device { name: "USB Microphone".into(), metadata: r#"{"id":"alsa_input.usb"}"#.into() },
        ];
        assert_eq!(pick_device(&devices, Some("usb"), true).unwrap().name, "USB Microphone");
        assert_eq!(pick_device(&devices, Some("missing"), true).unwrap().name, "USB Microphone");
        assert_eq!(pick_device(&devices, Some("monitor"), true).unwrap().name, "Monitor");
        assert_eq!(pick_device(&devices, None, false).unwrap().name, "Monitor");
        assert!(pick_device(&devices[..1], None, true).is_none());
        assert!(pick_device(&[], None, false).is_none());
    }

    #[test]
    fn end_messages_and_duration() {
        assert_eq!(fmt_duration(0), "0:00");
        assert_eq!(fmt_duration(61), "1:01");
        assert_eq!(end_text(CallDiscardReason::HungUp, 201), "Call ended · 3:21");
        assert_eq!(end_text(CallDiscardReason::Missed, 0), "Missed call");
        assert_eq!(end_text(CallDiscardReason::Declined, 0), "Call declined");
        assert_eq!(end_text(CallDiscardReason::Disconnected, 0), "Call failed: no connection");
        assert_eq!(error_text(types::Error { code: 4005000, message: "timeout".into() }), "No answer");
    }

    #[test]
    fn signaling_waits_for_connect_and_flushes_in_order() {
        let mut queue = Signaling::default();
        assert!(queue.push(vec![1]).is_none());
        assert!(queue.push(vec![2, 3]).is_none());
        assert_eq!(queue.connected(), [vec![1], vec![2, 3]]);
        assert_eq!(queue.push(vec![4]), Some(vec![4]));
        assert!(queue.connected().is_empty());
    }

    #[test]
    fn ready_starts_media_once_and_reconnect_preserves_start_time() {
        let mut call = Call::new(Some(1), 2, false);
        assert!(matches!(call.update(CallState::Ready(types::CallStateReady::default())), Update::Start(_)));
        assert!(matches!(call.update(CallState::Ready(types::CallStateReady::default())), Update::None));
        call.connected();
        let start = call.connected_at;
        call.connected();
        assert_eq!(call.connected_at, start);
        call.end();
        assert!(!call.can_mute());
    }
}
