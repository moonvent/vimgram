//! Runtime binding to the ntgcalls C API in vendor/ntgcalls/include/ntgcalls.h.

use std::ffi::{CStr, CString, c_char, c_void};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};

use futures::{Stream, StreamExt, channel::mpsc};
use libloading::Library;

const NTG_OK: i32 = 0;
const NTG_MEDIA_SOURCE_DEVICE: i32 = 4;
const NTG_STREAM_MODE_CAPTURE: i32 = 0;
const NTG_STREAM_MODE_PLAYBACK: i32 = 1;
const NTG_CONNECTION_KIND_NORMAL: i32 = 0;
const MISSING: &str = "Calls need libntgcalls: run scripts/fetch-ntgcalls.sh";

#[repr(C)]
struct Instance {
    _opaque: [u8; 0],
}

#[repr(C)]
struct RawProtocol {
    min_layer: i32,
    max_layer: i32,
    udp_p2p: bool,
    udp_reflector: bool,
    library_versions: *mut *mut c_char,
    library_versions_len: usize,
}

#[repr(C)]
struct RawDevice {
    name: *mut c_char,
    metadata: *mut c_char,
}

#[repr(C)]
struct RawDevices {
    microphone: *mut RawDevice,
    microphone_len: usize,
    speaker: *mut RawDevice,
    speaker_len: usize,
    camera: *mut RawDevice,
    camera_len: usize,
    screen: *mut RawDevice,
    screen_len: usize,
}

#[repr(C)]
struct RawAudio {
    media_source: i32,
    sample_rate: u32,
    channel_count: u8,
    input: *mut c_char,
    keep_open: bool,
}

#[repr(C)]
struct RawMedia {
    microphone: *mut RawAudio,
    speaker: *mut RawAudio,
    // These are ntg_video_description pointers, always null for a voice call.
    camera: *mut c_void,
    screen: *mut c_void,
}

#[repr(C)]
struct RawServer {
    id: u64,
    ipv4: *mut c_char,
    ipv6: *mut c_char,
    port: u16,
    username: *mut c_char,
    password: *mut c_char,
    turn: bool,
    stun: bool,
    tcp: bool,
    peer_tag: *mut u8,
    peer_tag_len: usize,
}

#[repr(C)]
struct RawCallEntry {
    key: i64,
    playback: i32,
    capture: i32,
}

#[repr(C)]
struct RawConnection {
    state: i32,
    kind: i32,
}

#[repr(C)]
struct RawLog {
    level: i32,
    source: i32,
    file: *const c_char,
    line: u32,
    message: *const c_char,
}

type LogCallback = extern "C" fn(RawLog, *mut c_void);
type SignalCallback = extern "C" fn(*mut Instance, i64, *const u8, usize, *mut c_void);
type ConnectionCallback = extern "C" fn(*mut Instance, i64, RawConnection, *mut c_void);

struct Lib {
    _library: Library,
    last_error: unsafe extern "C" fn() -> *const c_char,
    create: unsafe extern "C" fn() -> *mut Instance,
    protocol: unsafe extern "C" fn(*mut RawProtocol) -> i32,
    protocol_free: unsafe extern "C" fn(*mut RawProtocol),
    devices: unsafe extern "C" fn(*mut RawDevices) -> i32,
    devices_free: unsafe extern "C" fn(*mut RawDevices),
    create_p2p: unsafe extern "C" fn(*mut Instance, i64) -> i32,
    skip_exchange: unsafe extern "C" fn(*mut Instance, i64, *const u8, usize, bool) -> i32,
    connect: unsafe extern "C" fn(*mut Instance, i64, *const RawServer, usize, *mut *const c_char, usize, bool, *const c_char) -> i32,
    set_sources: unsafe extern "C" fn(*mut Instance, i64, i32, RawMedia) -> i32,
    send_signaling: unsafe extern "C" fn(*mut Instance, i64, *const u8, usize) -> i32,
    mute: unsafe extern "C" fn(*mut Instance, i64, *mut bool) -> i32,
    unmute: unsafe extern "C" fn(*mut Instance, i64, *mut bool) -> i32,
    stop: unsafe extern "C" fn(*mut Instance, i64) -> i32,
    calls: unsafe extern "C" fn(*mut Instance, *mut *mut RawCallEntry, *mut usize) -> i32,
    calls_free: unsafe extern "C" fn(*mut RawCallEntry, usize),
    on_signaling: unsafe extern "C" fn(*mut Instance, SignalCallback, *mut c_void) -> i32,
    on_connection: unsafe extern "C" fn(*mut Instance, ConnectionCallback, *mut c_void) -> i32,
}

impl Lib {
    fn open(path: PathBuf) -> Result<Self, String> {
        // The signatures below match the bundled 3.0.7 header. Keep the
        // library loaded for as long as any function pointer can be called.
        let library = unsafe { open_isolated(&path) }.map_err(|e| e.to_string())?;
        macro_rules! symbol {
            ($name:literal) => {
                *unsafe { library.get(concat!($name, "\0").as_bytes()) }.map_err(|e| e.to_string())?
            };
        }
        let version: unsafe extern "C" fn() -> *const c_char = symbol!("ntg_get_version");
        let set_log: unsafe extern "C" fn(LogCallback, *mut c_void) = symbol!("ntg_set_log_callback");
        if unsafe { version() }.is_null() {
            return Err("libntgcalls did not report a version".into());
        }
        let lib = Self {
            last_error: symbol!("ntg_last_error"),
            create: symbol!("ntg_instance_create"),
            protocol: symbol!("ntg_get_protocol"),
            protocol_free: symbol!("ntg_protocol_free"),
            devices: symbol!("ntg_get_media_devices"),
            devices_free: symbol!("ntg_media_devices_free"),
            create_p2p: symbol!("ntg_create_p2p_call"),
            skip_exchange: symbol!("ntg_skip_exchange"),
            connect: symbol!("ntg_connect_p2p"),
            set_sources: symbol!("ntg_set_stream_sources"),
            send_signaling: symbol!("ntg_send_signaling_data"),
            mute: symbol!("ntg_mute"),
            unmute: symbol!("ntg_unmute"),
            stop: symbol!("ntg_stop"),
            calls: symbol!("ntg_calls"),
            calls_free: symbol!("ntg_call_info_entry_free"),
            on_signaling: symbol!("ntg_on_signaling_data_callback"),
            on_connection: symbol!("ntg_on_connection_change_callback"),
            _library: library,
        };
        let _ = LOG.set(Mutex::new(CallLog {
            path: crate::config::dirs().data_dir().join("calls.log"),
            debug: std::env::var("VIMGRAM_CALL_LOG").is_ok_and(|value| value == "debug"),
            file: None,
            len: 0,
        }));
        unsafe { set_log(log_callback, null_mut()) };
        Ok(lib)
    }

    fn result(&self, code: i32) -> Result<(), String> {
        if code == NTG_OK {
            return Ok(());
        }
        Err(self.error(code))
    }

    fn error(&self, code: i32) -> String {
        let message = unsafe { copy_string((self.last_error)()) };
        let message = if message.is_empty() { "Unknown ntgcalls error" } else { &message };
        format!("{code}: {message}")
    }
}

/// libntgcalls has GLib built in. Loaded the usual way, its GLib calls would
/// bind to the system GLib GStreamer already loaded, and its start-up check
/// of GLib's types aborts the process. RTLD_DEEPBIND keeps it on its own copy.
#[cfg(target_os = "linux")]
unsafe fn open_isolated(path: &std::path::Path) -> Result<Library, libloading::Error> {
    use libloading::os::unix::{Library as UnixLibrary, RTLD_LOCAL, RTLD_NOW};
    // glibc's value; libloading does not export it.
    const RTLD_DEEPBIND: std::ffi::c_int = 0x0008;
    unsafe { UnixLibrary::open(Some(path), RTLD_NOW | RTLD_LOCAL | RTLD_DEEPBIND) }.map(Library::from)
}

#[cfg(not(target_os = "linux"))]
unsafe fn open_isolated(path: &std::path::Path) -> Result<Library, libloading::Error> {
    unsafe { Library::new(path) }
}

fn lib() -> Result<&'static Lib, String> {
    static LIB: OnceLock<Result<Lib, String>> = OnceLock::new();
    LIB.get_or_init(|| {
        if !cfg!(target_os = "linux") {
            return Err("Voice calls are available on Linux".into());
        }
        let paths = [
            std::env::var_os("VIMGRAM_NTGCALLS").map(PathBuf::from),
            std::env::current_exe().ok().and_then(|path| Some(path.parent()?.join("libntgcalls.so"))),
            Some(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/ntgcalls/lib/libntgcalls.so"))),
        ];
        for path in paths.into_iter().flatten() {
            match Lib::open(path.clone()) {
                Ok(lib) => return Ok(lib),
                Err(error) if path.exists() => eprintln!("vimgram: {}: {error}", path.display()),
                Err(_) => {}
            }
        }
        Err(MISSING.into())
    })
    .as_ref()
    .map_err(Clone::clone)
}

// The pointer is null or a NUL-terminated string borrowed from ntgcalls.
unsafe fn c_text<'a>(ptr: *const c_char) -> std::borrow::Cow<'a, str> {
    if ptr.is_null() {
        "".into()
    } else {
        unsafe { CStr::from_ptr(ptr) }.to_string_lossy()
    }
}

unsafe fn copy_string(ptr: *const c_char) -> String {
    unsafe { c_text(ptr) }.into_owned()
}

// A non-empty array returned by ntgcalls is valid until its matching free or
// until the callback returns.
unsafe fn array<'a, T>(ptr: *const T, len: usize) -> &'a [T] {
    if len == 0 || ptr.is_null() {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

pub struct Protocol {
    pub min_layer: i32,
    pub max_layer: i32,
    pub udp_p2p: bool,
    pub udp_reflector: bool,
    pub library_versions: Vec<String>,
}

pub fn protocol() -> Result<Protocol, String> {
    let lib = lib()?;
    // The out struct contains only integers, bools and pointers.
    let mut raw: RawProtocol = unsafe { std::mem::zeroed() };
    unsafe {
        lib.result((lib.protocol)(&mut raw))?;
        let protocol = Protocol {
            min_layer: raw.min_layer,
            max_layer: raw.max_layer,
            udp_p2p: raw.udp_p2p,
            udp_reflector: raw.udp_reflector,
            library_versions: array(raw.library_versions, raw.library_versions_len)
                .iter()
                .map(|&version| copy_string(version))
                .collect(),
        };
        (lib.protocol_free)(&mut raw);
        Ok(protocol)
    }
}

pub struct Device {
    pub name: String,
    pub metadata: String,
}

pub struct Devices {
    pub microphones: Vec<Device>,
    pub speakers: Vec<Device>,
}

pub fn devices() -> Result<Devices, String> {
    let lib = lib()?;
    let mut raw: RawDevices = unsafe { std::mem::zeroed() };
    let copy = |ptr, len| unsafe {
        array::<RawDevice>(ptr, len).iter().map(|device| Device {
            name: copy_string(device.name),
            metadata: copy_string(device.metadata),
        }).collect()
    };
    unsafe {
        lib.result((lib.devices)(&mut raw))?;
        let devices = Devices {
            microphones: copy(raw.microphone, raw.microphone_len),
            speakers: copy(raw.speaker, raw.speaker_len),
        };
        (lib.devices_free)(&mut raw);
        Ok(devices)
    }
}

#[derive(Default)]
pub struct RtcServer {
    pub id: u64,
    pub ipv4: String,
    pub ipv6: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub turn: bool,
    pub stun: bool,
    pub tcp: bool,
    pub peer_tag: Vec<u8>,
}

fn c_input(value: &str) -> Result<CString, String> {
    CString::new(value).map_err(|_| "Call parameters contain a NUL byte".into())
}

pub struct Engine {
    handle: *mut Instance,
    lib: &'static Lib,
}

// The handle lives for the process lifetime, and ntgcalls synchronizes access
// internally. Vimgram also orders operations on its media worker.
unsafe impl Send for Engine {}
unsafe impl Sync for Engine {}

pub fn engine() -> Result<&'static Engine, String> {
    static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let lib = lib()?;
        let handle = unsafe { (lib.create)() };
        if handle.is_null() {
            return Err(lib.error(-2));
        }
        unsafe {
            lib.result((lib.on_signaling)(handle, signaling_callback, null_mut()))?;
            lib.result((lib.on_connection)(handle, connection_callback, null_mut()))?;
        }
        Ok(Engine { handle, lib })
    })
    .as_ref()
    .map_err(Clone::clone)
}

impl Engine {
    pub fn create_p2p_call(&self, user: i64, call_id: i32) -> Result<(), String> {
        // Tag callbacks before starting the peer so events already queued
        // by the time the UI switches calls still belong to the old call.
        if let Ok(mut peer) = CALLBACK_PEER.lock() {
            *peer = Some((user, call_id));
        }
        let result = unsafe { self.lib.result((self.lib.create_p2p)(self.handle, user)) };
        if result.is_err() {
            clear_peer(user);
        }
        result
    }

    pub fn skip_exchange(&self, user: i64, key: &[u8], outgoing: bool) -> Result<(), String> {
        unsafe { self.lib.result((self.lib.skip_exchange)(self.handle, user, key.as_ptr(), key.len(), outgoing)) }
    }

    pub fn connect_p2p(&self, user: i64, servers: &[RtcServer], versions: &[String], p2p_allowed: bool, custom_parameters: &str) -> Result<(), String> {
        let strings = servers.iter().map(|server| {
            Ok([c_input(&server.ipv4)?, c_input(&server.ipv6)?, c_input(&server.username)?, c_input(&server.password)?])
        }).collect::<Result<Vec<_>, String>>()?;
        let raw: Vec<_> = servers.iter().zip(&strings).map(|(server, [ipv4, ipv6, username, password])| RawServer {
            id: server.id,
            ipv4: ipv4.as_ptr().cast_mut(),
            ipv6: ipv6.as_ptr().cast_mut(),
            port: server.port,
            username: username.as_ptr().cast_mut(),
            password: password.as_ptr().cast_mut(),
            turn: server.turn,
            stun: server.stun,
            tcp: server.tcp,
            peer_tag: if server.peer_tag.is_empty() { null_mut() } else { server.peer_tag.as_ptr().cast_mut() },
            peer_tag_len: server.peer_tag.len(),
        }).collect();
        let versions = versions.iter().map(|version| c_input(version)).collect::<Result<Vec<_>, _>>()?;
        let mut pointers: Vec<_> = versions.iter().map(|version| version.as_ptr()).collect();
        // 3.0.7 parses any string given, and an empty one fails as JSON;
        // TDLib sends "" when there is nothing.
        let custom = Some(custom_parameters.trim()).filter(|c| !c.is_empty()).map(c_input).transpose()?;
        unsafe {
            self.lib.result((self.lib.connect)(
                self.handle, user,
                if raw.is_empty() { null() } else { raw.as_ptr() }, raw.len(),
                if pointers.is_empty() { null_mut() } else { pointers.as_mut_ptr() }, pointers.len(),
                p2p_allowed, custom.as_ref().map_or(null(), |c| c.as_ptr()),
            ))
        }
    }

    pub fn set_devices(&self, user: i64, mic: &str, speaker: &str) -> Result<(), String> {
        let mic = c_input(mic)?;
        let speaker = c_input(speaker)?;
        let audio = |input: &CString| RawAudio {
            media_source: NTG_MEDIA_SOURCE_DEVICE,
            sample_rate: 48000,
            channel_count: 2,
            input: input.as_ptr().cast_mut(),
            keep_open: false,
        };
        let mut mic = audio(&mic);
        let mut speaker = audio(&speaker);
        let capture = RawMedia {
            microphone: &mut mic,
            speaker: null_mut(),
            camera: null_mut(),
            screen: null_mut(),
        };
        // In playback the slots are the other side's devices: their
        // microphone is what we hear. ntgcalls turns incoming audio on only
        // when that slot has a sink, so the speaker goes there.
        let playback = RawMedia {
            microphone: &mut speaker,
            speaker: null_mut(),
            camera: null_mut(),
            screen: null_mut(),
        };
        unsafe {
            self.lib.result((self.lib.set_sources)(self.handle, user, NTG_STREAM_MODE_CAPTURE, capture))?;
            self.lib.result((self.lib.set_sources)(self.handle, user, NTG_STREAM_MODE_PLAYBACK, playback))
        }
    }

    pub fn send_signaling(&self, user: i64, data: &[u8]) -> Result<(), String> {
        unsafe { self.lib.result((self.lib.send_signaling)(self.handle, user, data.as_ptr(), data.len())) }
    }

    pub fn set_muted(&self, user: i64, muted: bool) -> Result<(), String> {
        let set = if muted { self.lib.mute } else { self.lib.unmute };
        unsafe { self.lib.result(set(self.handle, user, &mut false)) }
    }

    /// Whether the call's capture and playback run, for calls.log:
    /// e.g. "capture active, playback idling".
    pub fn streams(&self, user: i64) -> Result<String, String> {
        let status = |s| match s {
            0 => "active",
            1 => "paused",
            2 => "idling",
            _ => "unknown",
        };
        let mut entries = null_mut();
        let mut len = 0;
        unsafe {
            self.lib.result((self.lib.calls)(self.handle, &mut entries, &mut len))?;
            let found = array(entries, len).iter().find(|e| e.key == user)
                .map(|e| format!("capture {}, playback {}", status(e.capture), status(e.playback)));
            if !entries.is_null() {
                (self.lib.calls_free)(entries, len);
            }
            Ok(found.unwrap_or_else(|| "no such call".into()))
        }
    }

    pub fn stop(&self, user: i64) -> Result<(), String> {
        clear_peer(user);
        unsafe { self.lib.result((self.lib.stop)(self.handle, user)) }
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    Signaling { call_id: i32, user_id: i64, data: Vec<u8> },
    Connection { call_id: i32, user_id: i64, state: ConnState },
}

#[derive(Debug, Clone, Copy)]
pub enum ConnState {
    Connecting,
    Connected,
    Failed,
    Timeout,
    Closed,
}

static CALLBACK_PEER: Mutex<Option<(i64, i32)>> = Mutex::new(None);

fn clear_peer(user_id: i64) {
    if let Ok(mut peer) = CALLBACK_PEER.lock()
        && peer.is_some_and(|(user, _)| user == user_id)
    {
        *peer = None;
    }
}

struct Events {
    sender: mpsc::UnboundedSender<Event>,
    receiver: Mutex<Option<mpsc::UnboundedReceiver<Event>>>,
}

fn channel() -> &'static Events {
    static CHANNEL: OnceLock<Events> = OnceLock::new();
    CHANNEL.get_or_init(|| {
        let (sender, receiver) = mpsc::unbounded();
        Events { sender, receiver: Mutex::new(Some(receiver)) }
    })
}

/// The subscription can start before the library has been loaded.
pub fn events() -> impl Stream<Item = Event> {
    futures::stream::iter(channel().receiver.lock().ok().and_then(|mut rx| rx.take()))
        .flatten()
}

fn send_event(user_id: i64, event: impl FnOnce(i32) -> Event) {
    if let Ok(peer) = CALLBACK_PEER.lock()
        && let Some((user, call_id)) = *peer
        && user == user_id
    {
        let _ = channel().sender.unbounded_send(event(call_id));
    }
}

extern "C" fn signaling_callback(_: *mut Instance, user_id: i64, data: *const u8, len: usize, _: *mut c_void) {
    send_event(user_id, |call_id| Event::Signaling {
        call_id, user_id, data: unsafe { array(data, len) }.to_vec(),
    });
}

extern "C" fn connection_callback(_: *mut Instance, user_id: i64, info: RawConnection, _: *mut c_void) {
    if info.kind != NTG_CONNECTION_KIND_NORMAL {
        return;
    }
    let state = match info.state {
        0 => ConnState::Connecting,
        1 => ConnState::Connected,
        2 => ConnState::Failed,
        3 => ConnState::Timeout,
        4 => ConnState::Closed,
        _ => return,
    };
    send_event(user_id, |call_id| Event::Connection { call_id, user_id, state });
}

struct CallLog {
    path: PathBuf,
    debug: bool,
    file: Option<File>,
    len: usize,
}

static LOG: OnceLock<Mutex<CallLog>> = OnceLock::new();

impl CallLog {
    fn append(&mut self, line: &str) -> std::io::Result<()> {
        const LIMIT: usize = 10 << 20;
        if self.file.is_none() {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let file = OpenOptions::new().create(true).append(true).open(&self.path)?;
            self.len = file.metadata()?.len() as usize;
            self.file = Some(file);
        }
        if self.len >= LIMIT {
            self.file = None;
            std::fs::rename(&self.path, self.path.with_extension("log.old"))?;
            self.file = Some(File::create(&self.path)?);
            self.len = 0;
        }
        if let Some(file) = &mut self.file {
            file.write_all(line.as_bytes())?;
            self.len += line.len();
        }
        Ok(())
    }
}

/// A line of vimgram's own about a call, among the library's in calls.log.
pub fn note(text: &str) {
    if let Some(mut log) = LOG.get().and_then(|log| log.lock().ok()) {
        let _ = log.append(&format!("{} INFO vimgram {text}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f")));
    }
    eprintln!("vimgram: call: {text}");
}

extern "C" fn log_callback(raw: RawLog, _: *mut c_void) {
    let _ = std::panic::catch_unwind(|| {
        let Some(mut log) = LOG.get().and_then(|log| log.lock().ok()) else { return };
        let level = match raw.level {
            1 if log.debug => "DEBUG",
            2 => "INFO",
            4 => "WARNING",
            8 => "ERROR",
            _ => return,
        };
        let source = if raw.source == 1 { "webrtc" } else { "self" };
        let file = unsafe { c_text(raw.file) };
        let message = unsafe { c_text(raw.message) };
        let _ = log.append(&format!(
            "{} {level} {source} {file}:{} {}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            raw.line,
            message.trim_end().replace(['\n', '\r'], " "),
        ));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app has GStreamer (and so the system GLib) loaded before a call
    /// loads ntgcalls; that order once aborted the process.
    #[test]
    fn loads_after_gstreamer() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/ntgcalls/lib/libntgcalls.so");
        if !std::path::Path::new(path).exists() {
            eprintln!("skipped: no {path}");
            return;
        }
        gstreamer::init().unwrap();
        let protocol = protocol().unwrap();
        assert!(!protocol.library_versions.is_empty());
        engine().unwrap();
    }
}
