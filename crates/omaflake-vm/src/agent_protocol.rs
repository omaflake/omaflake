// SPDX-License-Identifier: AGPL-3.0-or-later
//! The Mac side of the omaflake agent's port (spec §11.9): the link to a running VM's agent. Frames, messages and what
//! omaflake keeps from them are `omaflake_core::agent_protocol`. Port of AgentProtocol.swift.
//!
//! Not 1:1: Swift's `AgentLink` took a raw descriptor and was both reader and (thread-safe) writer. Here it owns a
//! `UnixStream`; `run(&mut self)` reads, and `sender()` hands out an `AgentSender` (a clone of the stream behind a
//! shared lock) for writing from other threads – camera frames, clipboard content. Times between messages are
//! measured with `Instant` (monotonic) instead of `Date`.

use omaflake_core::agent_protocol::{
    AgentDecoder, AgentForward, AgentFrame, AgentHello, AgentMessage, AgentMidiState, AgentPort, AgentProtocol,
    AgentReassembler, AgentRelay, AgentState, AgentStatus, AgentWelcome, MidiRecord, RoundTrip, Untrusted,
};
use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::Log;
use crate::file_format::write_atomic;
use omaflake_core::error::Result;
use omaflake_core::json;

/// The tunnels' lists of a link and its last welcome (plan B224)
#[derive(Debug, Default)]
struct TunnelLists {
    forwards: Vec<AgentForward>,
    relays: Vec<AgentRelay>,
    /// The welcome that went out last, without the lists; None before the first
    welcome: Option<AgentWelcome>,
}

impl TunnelLists {
    /// The last welcome again with the lists the agent's features allow
    fn send(&self, sender: &AgentSender) {
        let Some(w) = &self.welcome else { return };
        let mut w = w.clone();
        if w.features.iter().any(|f| f == "forward") {
            w.forwards = self.forwards.clone();
        }
        if w.features.iter().any(|f| f == "relay") {
            w.relays = self.relays.clone();
        }
        if let Ok(json) = serde_json::to_vec(&w) {
            sender.send(AgentMessage::Welcome, &json);
        }
    }
}

/// Changes a running link's tunnels: the agent is welcomed again with the new lists (it takes a second welcome)
#[derive(Clone)]
pub struct TunnelHandle {
    lists: Arc<Mutex<TunnelLists>>,
    sender: AgentSender,
}

impl TunnelHandle {
    /// Sets the lists; true when they went to the agent now (false: no welcome yet – they go with the first)
    pub fn set(&self, forwards: Vec<AgentForward>, relays: Vec<AgentRelay>) -> bool {
        let mut t = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        t.forwards = forwards;
        t.relays = relays;
        t.send(&self.sender);
        t.welcome.is_some()
    }
}

/// Called on the link's thread with a Docker VM's published ports
pub type PortsHandler = Box<dyn Fn(&[AgentPort]) + Send + Sync>;

/// This process's monotonic clock in nanoseconds (CLOCK_MONOTONIC): MIDI time stamps and the round trip's pings
pub fn monotonic_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `ts` is a valid timespec to write; CLOCK_MONOTONIC exists on macOS and Linux
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    (ts.tv_sec as u64).saturating_mul(1_000_000_000).saturating_add(ts.tv_nsec as u64)
}

/// `agent.json` in the run folder: a VM's `AgentState` on the disk
pub trait AgentStateFile: Sized {
    /// None when missing or unreadable
    fn load(path: &Path) -> Option<Self>;
    /// Written atomically, pretty and sorted (`json::to_pretty(self, true)`)
    fn save(&self, path: &Path) -> Result<()>;
}

impl AgentStateFile for AgentState {
    fn load(path: &Path) -> Option<AgentState> {
        let data = std::fs::read(path).ok()?;
        serde_json::from_slice(&data).ok()
    }

    fn save(&self, path: &Path) -> Result<()> {
        write_atomic(path, &json::to_pretty(self, true)?)
    }
}

// MARK: Link

/// How `AgentLink::run` ended
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkEnd {
    /// The VM closed the port
    Closed,
    /// The guest misbehaved (error budget spent)
    Abandoned,
}

/// What the guest asks of the Mac's camera
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraRequest {
    Start,
    Stop,
    Credits(u32),
}

/// `AgentLink::on_welcome`: the features the welcome enabled
pub type WelcomeHandler = Box<dyn Fn(&HashSet<String>) + Send + Sync>;
/// `AgentLink::on_clipboard`: (mime, data)
pub type ClipboardHandler = Box<dyn Fn(&str, &[u8]) + Send + Sync>;
/// `AgentLink::on_camera`
pub type CameraHandler = Box<dyn Fn(CameraRequest) + Send + Sync>;
/// `AgentLink::on_midi`: records the guest's apps played (checked: whole UMP messages, within the rate limit)
pub type MidiHandler = Box<dyn Fn(Vec<MidiRecord>) + Send + Sync>;

/// Writes to the guest from any thread (Swift `AgentLink.send`, thread-safe)
#[derive(Debug, Clone)]
pub struct AgentSender {
    stream: Arc<Mutex<UnixStream>>,
}

impl AgentSender {
    /// Sends a message to the guest; false when the port is gone. Large messages go in chunks – except camera frames:
    /// one frame each (at most 2 MiB, so a 1280×720 NV12 frame fits), the guest takes them whole
    pub fn send(&self, message: AgentMessage, payload: &[u8]) -> bool {
        let bytes = if message == AgentMessage::CameraFrame {
            AgentProtocol::encode(message as u16, 0, payload)
        } else {
            AgentProtocol::encode_message(message as u16, payload)
        };
        let stream = self.stream.lock().unwrap_or_else(|e| e.into_inner());
        (&*stream).write_all(&bytes).is_ok()
    }

    /// A ping for the MIDI round trip: its payload is the send time (`monotonic_ns`), the pong brings it back
    pub fn send_midi_ping(&self) -> bool {
        self.send(AgentMessage::MidiPing, &monotonic_ns().to_le_bytes())
    }

    /// Records to the guest (MIDI data messages of at most 64 KiB each); false when the port is gone
    pub fn send_midi(&self, records: &[MidiRecord]) -> bool {
        MidiRecord::encode(records).iter().all(|p| self.send(AgentMessage::MidiData, p))
    }
}

/// The diagnosis requests of one agent connection (plan B162, spec §11.9 `0x0600`/`0x0601`): a request gets an id and
/// waits for the answer of that id (`DIAGNOSE_TIMEOUT`); one request at a time, as the agent handles them. The link
/// hands it the answers (`AgentLink::handle`); answers to no waiting request are dropped.
#[derive(Debug, Default)]
pub struct DiagnoseRelay {
    next: std::sync::atomic::AtomicU32,
    pending: Mutex<HashMap<u32, std::sync::mpsc::Sender<serde_json::Value>>>,
    one: Mutex<()>,
    /// The welcome enabled `diagnose` (the agent offers it and the host allows it)
    enabled: std::sync::atomic::AtomicBool,
}

impl DiagnoseRelay {
    /// The guest's agent offers the diagnosis (its last welcome enabled it)
    pub fn enabled(&self) -> bool {
        self.enabled.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Sends `{"id", "check", "args"?}` and waits up to `timeout` for the answer (cleaned, `Untrusted::value`); Err
    /// with the reason when the port is gone or no answer came
    pub fn request(
        &self,
        sender: &AgentSender,
        check: &str,
        args: Option<&serde_json::Value>,
        timeout: Duration,
    ) -> std::result::Result<serde_json::Value, String> {
        let _one = self.one.lock().unwrap_or_else(|e| e.into_inner());
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst).wrapping_add(1);
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);
        let mut request = serde_json::json!({"id": id, "check": check});
        if let Some(args) = args {
            request["args"] = args.clone();
        }
        let sent = serde_json::to_vec(&request).is_ok_and(|bytes| sender.send(AgentMessage::DiagnoseRequest, &bytes));
        let answer = if sent { rx.recv_timeout(timeout).ok() } else { None };
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        match answer {
            Some(a) => Ok(a),
            None if !sent => Err("the VM's agent port is gone".into()),
            None => Err(format!("no answer from the guest's agent within {} s", timeout.as_secs())),
        }
    }

    /// An answer from the guest: to the request waiting for its id; false when none waits for it
    pub(crate) fn deliver(&self, answer: serde_json::Value) -> bool {
        let Some(id) = answer.get("id").and_then(serde_json::Value::as_u64).and_then(|i| u32::try_from(i).ok()) else {
            return false;
        };
        let waiting = self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        waiting.is_some_and(|tx| tx.send(answer).is_ok())
    }

    pub(crate) fn set_enabled(&self, on: bool) {
        self.enabled.store(on, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The Mac side of one agent connection: reads frames from the stream (QEMU: the port's Unix socket), answers the
/// hello with a welcome and keeps what the agent reports in `state_file`. Accepts only the messages above, with
/// limits: the guest is untrusted (spec §11.9). Nothing the guest sends makes the Mac do more than update that file.
pub struct AgentLink {
    stream: UnixStream,
    sender: AgentSender,
    state_file: PathBuf,
    host: String,
    status_interval: u32,
    log: Arc<Log<'static>>,
    state: AgentState,
    decoder: AgentDecoder,
    parts: AgentReassembler,
    errors: usize,
    last_accepted: HashMap<u16, Instant>,
    clipboard_times: Vec<Instant>,
    /// Features the Mac side allows for this VM (its switches); the welcome enables those the agent offers too
    allowed: HashSet<String>,
    /// The tunnels' lists (plan B224) and the last welcome, shared with `TunnelHandle`: changed while the VM runs
    tunnels: Arc<Mutex<TunnelLists>>,
    /// What the welcome enabled – messages of other features are dropped
    enabled: HashSet<String>,
    /// Called on the link's thread: the welcome went out with these features (also again after a new hello)
    pub on_welcome: Option<WelcomeHandler>,
    /// Clipboard content from the guest (mime, data – text or PNG, checked), when the clipboard is enabled
    pub on_clipboard: Option<ClipboardHandler>,
    /// The guest's camera requests, when the camera is enabled
    pub on_camera: Option<CameraHandler>,
    /// MIDI the guest's apps played, when MIDI is enabled; the receiver sends only to ids of its current list
    pub on_midi: Option<MidiHandler>,
    /// A Docker VM's published ports changed (feature "docker", plan B224) – after they are in `agent.json`
    pub on_ports: Option<PortsHandler>,
    /// MIDI from the guest: the token bucket (bytes), when it was last filled, how much was dropped
    midi_tokens: f64,
    midi_filled: Instant,
    midi_dropped: usize,
    /// Round trips of the last pings, in milliseconds
    round_trips: Vec<f64>,
    /// Diagnosis requests waiting for their answers (plan B162)
    diagnoses: Arc<DiagnoseRelay>,
}

impl AgentLink {
    /// Bad frames, malformed JSON or unknown types tolerated before the link stops listening
    pub const ERROR_BUDGET: usize = 64;
    /// Messages faster than this are dropped (a guest flooding the Mac side)
    pub const MIN_INTERVAL: Duration = Duration::from_millis(500);

    /// Swift defaults: host "omaflake", status interval 5, allowed ["status"] (always added), log ignored
    pub fn new(
        stream: UnixStream,
        state_file: PathBuf,
        host: &str,
        status_interval: u32,
        allowed: HashSet<String>,
        log: Arc<Log<'static>>,
    ) -> Result<Self> {
        let writer = stream.try_clone()?;
        let mut allowed = allowed;
        allowed.insert("status".to_string());
        Ok(AgentLink {
            stream,
            sender: AgentSender { stream: Arc::new(Mutex::new(writer)) },
            state_file,
            host: host.to_string(),
            status_interval,
            log,
            state: AgentState::default(),
            decoder: AgentDecoder::new(),
            parts: AgentReassembler::new(),
            errors: 0,
            last_accepted: HashMap::new(),
            clipboard_times: Vec::new(),
            allowed,
            tunnels: Arc::default(),
            enabled: HashSet::new(),
            on_welcome: None,
            on_clipboard: None,
            on_camera: None,
            on_midi: None,
            on_ports: None,
            midi_tokens: AgentProtocol::MIDI_BURST as f64,
            midi_filled: Instant::now(),
            midi_dropped: 0,
            round_trips: Vec::new(),
            diagnoses: Arc::default(),
        })
    }

    /// A handle for writing to the guest from other threads
    pub fn sender(&self) -> AgentSender {
        self.sender.clone()
    }

    /// The tunnels' lists before the link runs (`--forward`, `--relay`)
    pub fn set_tunnels(&self, forwards: Vec<AgentForward>, relays: Vec<AgentRelay>) {
        let mut t = self.tunnels.lock().unwrap_or_else(|e| e.into_inner());
        t.forwards = forwards;
        t.relays = relays;
    }

    /// Changes the tunnels' lists from other threads while the VM runs (the control command `tunnels`)
    pub fn tunnel_handle(&self) -> TunnelHandle {
        TunnelHandle { lists: self.tunnels.clone(), sender: self.sender.clone() }
    }

    /// The diagnosis requests (plan B162): from other threads through `sender()`, answered on the link's thread
    pub fn diagnoses(&self) -> Arc<DiagnoseRelay> {
        self.diagnoses.clone()
    }

    /// What the welcome enabled
    pub fn enabled(&self) -> &HashSet<String> {
        &self.enabled
    }

    pub fn state(&self) -> &AgentState {
        &self.state
    }

    /// Reads until the VM closes the port (`Closed`) or the guest misbehaves (`Abandoned`); blocking.
    pub fn run(&mut self) -> LinkEnd {
        let mut chunk = vec![0u8; 65536];
        loop {
            match (&self.stream).read(&mut chunk) {
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Ok(0) | Err(_) => return LinkEnd::Closed,
                Ok(n) => {
                    if !self.receive(&chunk[..n]) {
                        return LinkEnd::Abandoned;
                    }
                }
            }
        }
    }

    /// Handles bytes from the guest; false once the error budget is spent (then `problem` is set and persisted:
    /// "too many malformed messages from the guest – omaflake stopped listening")
    pub(crate) fn receive(&mut self, bytes: &[u8]) -> bool {
        self.decoder.feed(bytes);
        while let Some(frame) = self.decoder.next_frame() {
            self.handle(&frame);
        }
        if self.errors + self.decoder.errors > Self::ERROR_BUDGET {
            let problem = "too many malformed messages from the guest – omaflake stopped listening";
            self.state.problem = Some(problem.to_string());
            self.persist();
            (self.log)(&format!("agent: {problem}"));
            return false;
        }
        true
    }

    pub(crate) fn handle(&mut self, frame: &AgentFrame) {
        let now = Instant::now();
        let Some(message) = AgentMessage::from_u16(frame.type_) else {
            self.errors += 1; // unknown to this version; a newer agent only sends what the welcome enabled
            return;
        };
        if matches!(
            message,
            AgentMessage::Hello
                | AgentMessage::Status
                | AgentMessage::Goodbye
                | AgentMessage::MidiStatus
                | AgentMessage::Ports
        ) && let Some(last) = self.last_accepted.get(&frame.type_)
            && now.duration_since(*last) < Self::MIN_INTERVAL
        {
            return;
        }
        match message {
            AgentMessage::Hello => {
                let Ok(hello) = serde_json::from_slice::<AgentHello>(&frame.payload) else {
                    self.errors += 1;
                    return;
                };
                let hello = hello.sanitized();
                self.state = AgentState {
                    hello: Some(hello.clone()),
                    hello_at: Some(omaflake_core::time::now()),
                    ..Default::default()
                };
                if let Some(v) = AgentProtocol::agree(hello.protocol.min, hello.protocol.max) {
                    self.state.protocol_version = Some(v);
                    self.welcome(v);
                    let on = hello.os_name.as_deref().or(hello.os.as_deref()).unwrap_or("?");
                    (self.log)(&format!("agent: hello from {} (protocol {v}) on {on}", hello.agent));
                } else {
                    let problem = format!(
                        "the agent speaks protocol {}–{}, this omaflake {}–{}",
                        hello.protocol.min,
                        hello.protocol.max,
                        AgentProtocol::SUPPORTED.start(),
                        AgentProtocol::SUPPORTED.end()
                    );
                    (self.log)(&format!("agent: {problem}"));
                    self.state.problem = Some(problem);
                }
            }
            AgentMessage::Status => {
                if self.state.protocol_version.is_none() {
                    return; // only after a welcome
                }
                let Ok(status) = serde_json::from_slice::<AgentStatus>(&frame.payload) else {
                    self.errors += 1;
                    return;
                };
                self.state.status = Some(status.sanitized());
                self.state.status_at = Some(omaflake_core::time::now());
            }
            AgentMessage::Goodbye => {
                self.state.goodbye_at = Some(omaflake_core::time::now());
                (self.log)("agent: goodbye");
            }
            AgentMessage::Clipboard => {
                if !self.enabled.contains("clipboard") {
                    return;
                }
                let Some(payload) = self.parts.push(frame, AgentProtocol::MAX_CLIPBOARD_MESSAGE) else { return };
                // At most 4 contents a second – a guest flooding the pasteboard is cut off
                self.clipboard_times.retain(|t| now.duration_since(*t) < Duration::from_secs(1));
                self.clipboard_times.push(now);
                if self.clipboard_times.len() > 4 {
                    return;
                }
                let Some((mime, data)) = Self::clipboard(&payload) else {
                    self.errors += 1;
                    return;
                };
                if let Some(on_clipboard) = &self.on_clipboard {
                    on_clipboard(&mime, &data);
                }
                return; // no state change to keep
            }
            AgentMessage::CameraControl => {
                if !self.enabled.contains("camera") {
                    return;
                }
                #[derive(Deserialize)]
                struct Control {
                    action: String,
                }
                let request = match serde_json::from_slice::<Control>(&frame.payload).ok().map(|c| c.action) {
                    Some(a) if a == "start" => CameraRequest::Start,
                    Some(a) if a == "stop" => CameraRequest::Stop,
                    _ => {
                        self.errors += 1;
                        return;
                    }
                };
                if let Some(on_camera) = &self.on_camera {
                    on_camera(request);
                }
                return;
            }
            AgentMessage::CameraCredit => {
                if !self.enabled.contains("camera") {
                    return;
                }
                #[derive(Deserialize)]
                struct Credit {
                    credits: i64,
                }
                let credits = match serde_json::from_slice::<Credit>(&frame.payload) {
                    Ok(c) if c.credits > 0 => c.credits,
                    _ => {
                        self.errors += 1;
                        return;
                    }
                };
                if let Some(on_camera) = &self.on_camera {
                    on_camera(CameraRequest::Credits(credits.min(AgentProtocol::MAX_CAMERA_CREDITS as i64) as u32));
                }
                return;
            }
            AgentMessage::MidiData => {
                if !self.enabled.contains("midi") {
                    return;
                }
                // Token bucket: `MIDI_RATE` bytes a second on average, `MIDI_BURST` at once – beyond that dropped
                let elapsed = now.duration_since(self.midi_filled).as_secs_f64();
                self.midi_tokens = (self.midi_tokens + elapsed * AgentProtocol::MIDI_RATE as f64)
                    .min(AgentProtocol::MIDI_BURST as f64);
                self.midi_filled = now;
                if frame.payload.len() as f64 > self.midi_tokens {
                    self.midi_dropped += 1;
                    if self.midi_dropped == 1 || self.midi_dropped.is_multiple_of(1000) {
                        let rate = AgentProtocol::MIDI_RATE / 1024;
                        (self.log)(&format!(
                            "agent: MIDI from the guest beyond {rate} KiB/s dropped ({}×)",
                            self.midi_dropped
                        ));
                    }
                    return;
                }
                self.midi_tokens -= frame.payload.len() as f64;
                let Some(records) = MidiRecord::decode(&frame.payload) else {
                    self.errors += 1;
                    return;
                };
                if let Some(on_midi) = &self.on_midi {
                    on_midi(records);
                }
                return;
            }
            AgentMessage::MidiStatus => {
                if !self.enabled.contains("midi") {
                    return;
                }
                #[derive(Deserialize)]
                struct Status {
                    endpoints: i64,
                    #[serde(default)]
                    failed: Option<Vec<String>>,
                }
                let s = match serde_json::from_slice::<Status>(&frame.payload) {
                    Ok(s) if s.endpoints >= 0 => s,
                    _ => {
                        self.errors += 1;
                        return;
                    }
                };
                let midi = self.state.midi.get_or_insert_with(AgentMidiState::default);
                midi.endpoints = s.endpoints.min(1024) as u32;
                midi.failed = s.failed.unwrap_or_default().iter().take(64).map(|f| Untrusted::text(f)).collect();
            }
            AgentMessage::MidiPong => {
                if !self.enabled.contains("midi") || frame.payload.len() != 8 {
                    return;
                }
                let sent = u64::from_le_bytes(frame.payload[..8].try_into().unwrap_or_default());
                let now_ns = monotonic_ns();
                if sent > now_ns || now_ns - sent >= 10_000_000_000 {
                    return; // a forged or stale time
                }
                self.round_trips.push((now_ns - sent) as f64 / 1e6);
                if self.round_trips.len() > 60 {
                    self.round_trips.remove(0);
                }
                let mut sorted = self.round_trips.clone();
                sorted.sort_by(f64::total_cmp);
                let midi = self.state.midi.get_or_insert_with(AgentMidiState::default);
                midi.round_trip_ms = Some(RoundTrip {
                    min: sorted[0],
                    median: sorted[sorted.len() / 2],
                    max: sorted[sorted.len() - 1],
                    samples: sorted.len() as u32,
                });
                return; // kept with the next status; no file write per pong
            }
            AgentMessage::Ports => {
                if !self.enabled.contains("docker") {
                    return;
                }
                #[derive(Deserialize)]
                struct Ports {
                    ports: Vec<AgentPort>,
                }
                let Ok(ports) = serde_json::from_slice::<Ports>(&frame.payload) else {
                    self.errors += 1;
                    return;
                };
                let mut ports: Vec<AgentPort> = ports
                    .ports
                    .into_iter()
                    .filter(|p| p.port > 0)
                    .take(AgentProtocol::MAX_PORTS)
                    .map(|p| AgentPort {
                        port: p.port,
                        address: Untrusted::text(&p.address),
                        container: Untrusted::text(&p.container),
                    })
                    .collect();
                ports.sort();
                ports.dedup_by_key(|p| p.port);
                if self.state.published.as_ref() != Some(&ports) {
                    (self.log)(&format!(
                        "agent: published ports {:?}",
                        ports.iter().map(|p| p.port).collect::<Vec<_>>()
                    ));
                    self.state.published = Some(ports.clone());
                    self.persist();
                    if let Some(on_ports) = &self.on_ports {
                        on_ports(&ports);
                    }
                }
                return;
            }
            AgentMessage::DiagnoseAnswer => {
                if !self.enabled.contains("diagnose") {
                    return;
                }
                let Some(payload) = self.parts.push(frame, AgentProtocol::MAX_DIAGNOSE_ANSWER) else { return };
                let Ok(answer) = serde_json::from_slice::<serde_json::Value>(&payload) else {
                    self.errors += 1;
                    return;
                };
                if !answer.is_object() {
                    self.errors += 1;
                    return;
                }
                // An answer nobody waits for any more (it came too late) is dropped, no error
                self.diagnoses.deliver(Untrusted::value(&answer));
                return;
            }
            AgentMessage::Welcome
            | AgentMessage::CameraFrame
            | AgentMessage::CameraStatus
            | AgentMessage::MidiEndpoints
            | AgentMessage::MidiPing
            | AgentMessage::DiagnoseRequest => {
                self.errors += 1; // the Mac's messages, never the guest's
                return;
            }
        }
        self.last_accepted.insert(frame.type_, now);
        self.persist();
    }

    pub(crate) fn welcome(&mut self, version: u32) {
        // What the agent offers and this VM allows
        let offered: HashSet<String> = self
            .state
            .hello
            .as_ref()
            .and_then(|h| h.features.clone())
            .unwrap_or_else(|| vec!["status".to_string()])
            .into_iter()
            .collect();
        // Tunnels (plan B224) change while the VM runs, so their features are always allowed; "docker" is offered only
        // by an agent that sees Docker
        let mut allows = self.allowed.clone();
        allows.extend(["forward", "relay", "docker"].map(String::from));
        self.enabled = allows.intersection(&offered).cloned().collect();
        self.enabled.insert("status".to_string());
        let mut features: Vec<String> = self.enabled.iter().cloned().collect();
        features.sort();
        self.state.features = Some(features.clone());
        self.diagnoses.set_enabled(self.enabled.contains("diagnose"));
        let w = AgentWelcome {
            protocol: version,
            features,
            status_interval: self.status_interval,
            host: self.host.clone(),
            forwards: vec![],
            relays: vec![],
        };
        let mut lists = self.tunnels.lock().unwrap_or_else(|e| e.into_inner());
        lists.welcome = Some(w);
        lists.send(&self.sender);
        if let Some(on_welcome) = &self.on_welcome {
            on_welcome(&self.enabled);
        }
    }

    /// (mime, data) of a clipboard message if it is text ("text/plain;charset=utf-8") or PNG ("image/png") within the
    /// size limit
    pub(crate) fn clipboard(payload: &[u8]) -> Option<(String, Vec<u8>)> {
        let obj: HashMap<String, String> = serde_json::from_slice(payload).ok()?;
        let mime = obj.get("mime")?;
        if !["text/plain;charset=utf-8", "image/png"].contains(&mime.as_str()) {
            return None;
        }
        let data = omaflake_core::encoding::from_base64(obj.get("data")?)?;
        (data.len() <= AgentProtocol::MAX_CLIPBOARD).then(|| (mime.clone(), data))
    }

    pub(crate) fn persist(&self) {
        if let Err(e) = self.state.save(&self.state_file) {
            (self.log)(&format!("agent: cannot write {}: {e}", self.state_file.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omaflake_core::agent_protocol::{
        AgentDecoder, AgentFrame, AgentMessage, AgentProtocol, AgentState, AgentWelcome, MidiRecord,
    };
    use serde_json::Value;

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }

    /// A socket pair: the test plays the guest on one end, AgentLink reads the other
    struct Harness {
        guest: Option<UnixStream>,
        link: AgentLink,
        state_file: PathBuf,
        _dir: tempfile::TempDir,
    }

    impl Harness {
        fn new(allowed: &[&str]) -> Harness {
            let (guest, mac) = UnixStream::pair().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let state_file = dir.path().join("agent.json");
            let allowed = allowed.iter().map(|s| s.to_string()).collect();
            let link = AgentLink::new(mac, state_file.clone(), "omaflake", 7, allowed, Arc::new(|_: &str| {})).unwrap();
            Harness { guest: Some(guest), link, state_file, _dir: dir }
        }

        fn send(&mut self, message: AgentMessage, payload: &[u8]) -> bool {
            let frames = AgentProtocol::encode_message(message as u16, payload);
            self.link.receive(&frames)
        }

        /// What the Mac wrote back to the guest
        fn reply(&self) -> Vec<AgentFrame> {
            let guest = self.guest.as_ref().unwrap();
            guest.set_nonblocking(true).unwrap();
            let mut buf = vec![0u8; 4096];
            let mut d = AgentDecoder::new();
            if let Ok(n) = (&*guest).read(&mut buf) {
                d.feed(&buf[..n]);
            }
            std::iter::from_fn(|| d.next_frame()).collect()
        }

        fn state(&self) -> Option<AgentState> {
            AgentState::load(&self.state_file)
        }
    }

    const HELLO: &str = r#"{"agent":"0.1.0","protocol":{"min":1,"max":1},"os":"linux","osName":"NixOS\u001b[31m","features":["status"]}"#;

    #[test]
    fn hello_welcome_status() {
        let mut h = Harness::new(&["status"]);
        assert!(h.send(AgentMessage::Status, br#"{"uptime":1}"#)); // before the hello: ignored
        assert_eq!(h.state(), None);
        assert!(h.send(AgentMessage::Hello, HELLO.as_bytes()));
        let replies = h.reply();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].type_, AgentMessage::Welcome as u16);
        let welcome: AgentWelcome = serde_json::from_slice(&replies[0].payload).unwrap();
        assert!(welcome.protocol == 1 && welcome.status_interval == 7 && welcome.host == "omaflake");
        let state = h.state().unwrap();
        assert!(state.is_ready() && !state.agent_is_older());
        assert_eq!(state.hello.as_ref().unwrap().os_name.as_deref(), Some("NixOS[31m")); // control characters dropped
        assert!(h.send(
            AgentMessage::Status,
            br#"{"uptime":12.5,"load":[0.5,-1,0.1],"memory":{"total":4,"available":2},"addresses":[],"users":["alice"]}"#
        ));
        let state = h.state().unwrap();
        let status = state.status.unwrap();
        assert_eq!(status.uptime, Some(12.5));
        assert_eq!(status.load, Some(vec![0.5, 0.1])); // negative numbers are dropped
        assert_eq!(status.users, Some(vec!["alice".to_string()]));
        // The file is what Swift's JSONEncoder.agent writes: pretty, sorted, ISO 8601 dates
        let text = std::fs::read_to_string(&h.state_file).unwrap();
        assert!(text.starts_with("{\n  \"features\" : [\n    \"status\"\n  ],\n  \"hello\" : {"), "{text}");
        assert!(state.hello_at.is_some() && text.contains("\"helloAt\" : \"20"));
    }

    #[test]
    fn status_too_soon_is_dropped() {
        let mut h = Harness::new(&["status"]);
        assert!(h.send(AgentMessage::Hello, HELLO.as_bytes()));
        assert!(h.send(AgentMessage::Status, br#"{"uptime":1}"#));
        assert!(h.send(AgentMessage::Status, br#"{"uptime":2}"#)); // within MIN_INTERVAL
        assert_eq!(h.state().unwrap().status.unwrap().uptime, Some(1.0));
    }

    #[test]
    fn no_common_version() {
        let mut h = Harness::new(&["status"]);
        assert!(h.send(AgentMessage::Hello, br#"{"agent":"9.0","protocol":{"min":7,"max":8}}"#));
        assert!(h.reply().is_empty());
        let state = h.state().unwrap();
        assert!(!state.is_ready());
        assert!(state.problem.unwrap().contains("7–8"));
    }

    #[test]
    fn goodbye_ends_readiness() {
        let mut h = Harness::new(&["status"]);
        assert!(h.send(AgentMessage::Hello, HELLO.as_bytes()));
        assert!(h.send(AgentMessage::Goodbye, br#"{"reason":"stopping"}"#));
        assert!(!h.state().unwrap().is_ready());
    }

    #[test]
    fn garbage_spends_the_budget() {
        let mut h = Harness::new(&["status"]);
        let mut ok = true;
        for _ in 0..=AgentLink::ERROR_BUDGET {
            if !ok {
                break;
            }
            ok = h.link.receive(b"junk");
        }
        assert!(!ok);
        assert!(h.state().unwrap().problem.is_some());
    }

    /// The welcome enables what the agent offers and this VM allows; other features' messages are dropped
    #[test]
    fn features_and_clipboard() {
        let offering = br#"{"agent":"0.2.0","protocol":{"min":1,"max":1},"features":["status","clipboard","camera"]}"#;
        type Clip = Option<(String, Vec<u8>)>;
        let got: Arc<Mutex<Clip>> = Arc::default();
        let mut h = Harness::new(&["clipboard"]);
        let g = got.clone();
        h.link.on_clipboard = Some(Box::new(move |mime, data| *g.lock().unwrap() = Some((mime.into(), data.into()))));
        assert!(h.send(AgentMessage::Hello, offering));
        let welcome: AgentWelcome = serde_json::from_slice(&h.reply()[0].payload).unwrap();
        assert_eq!(welcome.features, ["clipboard", "status"]);
        let enabled: HashSet<String> = ["clipboard", "status"].map(String::from).into();
        assert_eq!(h.link.enabled(), &enabled);
        let content = "x".repeat(600_000).into_bytes(); // more than two chunks
        let message = serde_json::to_vec(
            &serde_json::json!({"mime": "text/plain;charset=utf-8", "data": omaflake_core::encoding::base64(&content)}),
        )
        .unwrap();
        assert!(h.send(AgentMessage::Clipboard, &message));
        assert_eq!(*got.lock().unwrap(), Some(("text/plain;charset=utf-8".to_string(), content)));
        // the camera was not allowed for this VM: its requests go nowhere
        let camera: Arc<Mutex<Option<CameraRequest>>> = Arc::default();
        let c = camera.clone();
        h.link.on_camera = Some(Box::new(move |r| *c.lock().unwrap() = Some(r)));
        assert!(h.send(AgentMessage::CameraControl, br#"{"action":"start"}"#));
        assert_eq!(*camera.lock().unwrap(), None);
        // other kinds of content are refused
        *got.lock().unwrap() = None;
        assert!(h.send(AgentMessage::Clipboard, br#"{"mime":"text/html","data":"aGk="}"#));
        assert_eq!(*got.lock().unwrap(), None);
    }

    #[test]
    fn camera_credits_are_capped() {
        let offering = br#"{"agent":"0.2.0","protocol":{"min":1,"max":1},"features":["status","camera"]}"#;
        let mut h = Harness::new(&["camera"]);
        let requests: Arc<Mutex<Vec<CameraRequest>>> = Arc::default();
        let r = requests.clone();
        h.link.on_camera = Some(Box::new(move |req| r.lock().unwrap().push(req)));
        assert!(h.send(AgentMessage::Hello, offering));
        assert!(h.send(AgentMessage::CameraControl, br#"{"action":"start"}"#));
        assert!(h.send(AgentMessage::CameraCredit, br#"{"credits":1000}"#));
        assert!(h.send(AgentMessage::CameraCredit, br#"{"credits":-3}"#));
        assert_eq!(
            *requests.lock().unwrap(),
            [CameraRequest::Start, CameraRequest::Credits(AgentProtocol::MAX_CAMERA_CREDITS)]
        );
    }

    /// A camera frame (1.4 MB) goes out as one frame, not in chunks – the guest writes it to /dev/video42 whole
    #[test]
    fn camera_frames_are_not_chunked() {
        let h = Harness::new(&["camera"]);
        let sender = h.link.sender();
        let t = std::thread::spawn(move || {
            sender.send(AgentMessage::CameraFrame, &vec![7u8; AgentProtocol::CAMERA_FRAME_BYTES])
        });
        let guest = h.guest.as_ref().unwrap();
        guest.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut d = AgentDecoder::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut got = None;
        while got.is_none() {
            let n = (&*guest).read(&mut buf).unwrap();
            assert!(n > 0);
            d.feed(&buf[..n]);
            got = d.next_frame();
        }
        assert!(t.join().unwrap());
        let got = got.unwrap();
        assert_eq!(got.type_, AgentMessage::CameraFrame as u16);
        assert_eq!((got.flags, got.payload.len()), (0, AgentProtocol::CAMERA_FRAME_BYTES));
    }

    #[test]
    fn run_ends_when_the_port_closes() {
        let mut h = Harness::new(&["status"]);
        h.guest = None;
        assert_eq!(h.link.run(), LinkEnd::Closed);
        // writing to a closed port fails instead of blocking
        assert!(!h.link.sender().send(AgentMessage::Welcome, b"{}"));
    }

    #[test]
    fn run_abandons_a_misbehaving_guest() {
        let mut h = Harness::new(&["status"]);
        let mut guest = h.guest.take().unwrap();
        let t = std::thread::spawn(move || {
            // Frames of a type this version does not know: one error each
            let _ = guest.write_all(&AgentProtocol::encode(0x0999, 0, b"").repeat(AgentLink::ERROR_BUDGET + 2));
            guest // kept open until the link gave up
        });
        assert_eq!(h.link.run(), LinkEnd::Abandoned);
        drop(t.join().unwrap());
    }

    #[test]
    fn midi_from_the_guest() {
        let offering = br#"{"agent":"0.3.0","protocol":{"min":1,"max":1},"features":["status","midi"]}"#;
        let mut h = Harness::new(&["midi"]);
        let got: Arc<Mutex<Vec<MidiRecord>>> = Arc::default();
        let g = got.clone();
        h.link.on_midi = Some(Box::new(move |r| g.lock().unwrap().extend(r)));
        assert!(h.send(AgentMessage::Hello, offering));
        assert!(h.link.enabled().contains("midi"));
        let note = MidiRecord { id: 3, protocol: 1, time: Some(77), words: vec![0x2090_3C64] };
        assert!(h.send(AgentMessage::MidiData, &MidiRecord::encode(std::slice::from_ref(&note))[0]));
        assert_eq!(*got.lock().unwrap(), [note]);
        // malformed data cost an error; the host's own messages too
        assert!(h.send(AgentMessage::MidiData, &bytes("0100000001020100643c9020")));
        assert!(h.send(AgentMessage::MidiPing, b"x"));
        assert_eq!(h.link.errors, 2);
        // status and round trip go into agent.json
        assert!(h.send(AgentMessage::MidiStatus, br#"{"endpoints":5,"failed":["bad\u001bname"]}"#));
        let sent = monotonic_ns().to_le_bytes();
        assert!(h.send(AgentMessage::MidiPong, &sent));
        assert!(h.send(AgentMessage::MidiPong, &u64::MAX.to_le_bytes())); // a forged time: ignored
        let midi = h.link.state().midi.clone().unwrap();
        assert_eq!((midi.endpoints, midi.failed), (5, vec!["badname".to_string()]));
        assert_eq!(midi.round_trip_ms.unwrap().samples, 1);
        assert_eq!(h.state().unwrap().midi.unwrap().endpoints, 5);
    }

    #[test]
    fn midi_off_for_the_vm_is_dropped() {
        let offering = br#"{"agent":"0.3.0","protocol":{"min":1,"max":1},"features":["status","midi"]}"#;
        let mut h = Harness::new(&["status"]);
        let got: Arc<Mutex<usize>> = Arc::default();
        let g = got.clone();
        h.link.on_midi = Some(Box::new(move |_| *g.lock().unwrap() += 1));
        assert!(h.send(AgentMessage::Hello, offering));
        assert!(h.send(AgentMessage::MidiData, &bytes("0403020101000100643c9020")));
        assert!(h.send(AgentMessage::MidiStatus, br#"{"endpoints":5}"#));
        assert_eq!(*got.lock().unwrap(), 0);
        assert!(h.state().unwrap().midi.is_none());
    }

    /// Diagnosis (plan B162): a request goes out with an id, the answer of that id comes back cleaned; answers nobody
    /// waits for and the guest sending requests are dropped
    #[test]
    fn diagnose_request_and_answer() {
        let offering = br#"{"agent":"0.4.0","protocol":{"min":1,"max":1},"features":["status","diagnose"]}"#;
        let mut h = Harness::new(&["diagnose"]);
        let relay = h.link.diagnoses();
        assert!(!relay.enabled());
        assert!(h.send(AgentMessage::Hello, offering));
        assert!(relay.enabled());
        assert_eq!(h.reply()[0].type_, AgentMessage::Welcome as u16);
        let sender = h.link.sender();
        let r = relay.clone();
        let asking = std::thread::spawn(move || {
            r.request(&sender, "clipboard-write", Some(&serde_json::json!({"text": "t"})), Duration::from_secs(5))
        });
        // The request on the guest's end
        let guest = h.guest.take().unwrap();
        guest.set_nonblocking(false).unwrap();
        guest.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut d = AgentDecoder::new();
        let mut buf = vec![0u8; 4096];
        let request = loop {
            if let Some(f) = d.next_frame() {
                break f;
            }
            let n = (&guest).read(&mut buf).unwrap();
            d.feed(&buf[..n]);
        };
        assert_eq!(request.type_, AgentMessage::DiagnoseRequest as u16);
        let request: Value = serde_json::from_slice(&request.payload).unwrap();
        assert_eq!((request["check"].as_str(), request["args"]["text"].as_str()), (Some("clipboard-write"), Some("t")));
        let id = request["id"].as_u64().unwrap();
        // A late answer of another id is dropped; the right one (with a control character) is delivered cleaned
        let other = serde_json::json!({"id": id + 7, "check": "x", "status": "pass", "detail": ""});
        assert!(h.send(AgentMessage::DiagnoseAnswer, other.to_string().as_bytes()));
        let answer =
            serde_json::json!({"id": id, "check": "clipboard-write", "status": "pass", "detail": "ok\u{1b}[1m\nnext"});
        assert!(h.send(AgentMessage::DiagnoseAnswer, answer.to_string().as_bytes()));
        let got = asking.join().unwrap().unwrap();
        assert_eq!(got["detail"], "ok[1m\nnext");
        assert_eq!(got["status"], "pass");
        // Requests are the Mac's: from the guest they cost an error; malformed answers too
        assert!(h.send(AgentMessage::DiagnoseRequest, br#"{"id":1,"check":"info"}"#));
        assert!(h.send(AgentMessage::DiagnoseAnswer, b"[1,2]"));
        assert_eq!(h.link.errors, 2);
        // No answer: the request gives up after its timeout
        let e = relay.request(&h.link.sender(), "info", None, Duration::from_millis(100)).unwrap_err();
        assert!(e.contains("no answer"), "{e}");
    }

    #[test]
    fn diagnose_off_without_the_feature() {
        let mut h = Harness::new(&["status"]);
        assert!(h.send(AgentMessage::Hello, HELLO.as_bytes()));
        assert!(!h.link.diagnoses().enabled());
        let answer = br#"{"id":1,"check":"info","status":"pass","detail":""}"#;
        assert!(h.send(AgentMessage::DiagnoseAnswer, answer));
        assert_eq!(h.link.errors, 0, "dropped quietly");
    }
}
