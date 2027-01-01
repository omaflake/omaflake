// SPDX-License-Identifier: AGPL-3.0-or-later
//! The host side of a NixOS guest's omaflake agent on a Linux host (plan B126) – what `omaf-runner bridge`
//! (Bridge.swift, Camera.swift) is on a Mac: `omaf bridge`, one process per VM, started detached by
//! `QemuRuntime::start` and ending with the VM (QEMU closes the agent port). It answers the agent's hello
//! (`AgentLink`: the instance's `agent.json`, so readiness and `omaf agent` work as on a Mac) and, when the VM's
//! switches allow them, carries the host's clipboard (`clipboard`: Wayland or X11), camera (`camera`, frames from
//! `v4l2` or the test pattern) and MIDI (`midi`: the ALSA sequencer, plan B161) over the agent. Only images whose agent carries clipboard and camera (plan B106 on) –
//! the old per-feature ports QEMU still attaches stay unserved on Linux.

pub mod camera;
pub mod clipboard;
pub mod control;
pub mod convert;
pub mod midi;
#[cfg(target_os = "linux")]
pub mod v4l2;

use std::collections::HashSet;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Log;
use crate::agent_protocol::{AgentLink, AgentSender, LinkEnd};
use crate::sockets::connect_unix;
use camera::{CameraBridge, FrameSource};
use clipboard::{ClipboardBackend, ClipboardBridge};
use midi::MidiHost;

/// What `omaf bridge` is asked to do (its options)
#[derive(Debug, Clone)]
pub struct BridgeOptions {
    /// The agent port's Unix socket (QEMU's `agent.sock`)
    pub agent: PathBuf,
    /// Where the agent's report goes (`agent.json`)
    pub agent_state: PathBuf,
    /// The VM's clipboard switch
    pub clipboard: bool,
    /// The VM's camera switch
    pub camera: bool,
    /// Frames of a test pattern instead of the camera
    pub camera_test_pattern: bool,
    /// The VM's MIDI switch (plan B161)
    pub midi: bool,
    /// The VM's name: the host's sequencer client for its own pair is "omaflake <name>"
    pub vm_name: String,
    /// The control socket (`--control`, plan B162): the core's diagnosis and MIDI state go through it
    pub control: Option<PathBuf>,
    /// Ports of other VMs on the guest's localhost (`--forward`, plan B180)
    pub forwards: Vec<omaflake_core::agent_protocol::AgentForward>,
}

/// The Mac side's host name in the welcome, as Bridge.swift sends it
pub const HOST: &str = "omaflake";
/// Seconds between the agent's status reports
pub const STATUS_INTERVAL: u32 = 5;

/// Runs the bridge until the VM closes the agent port (or the guest misbehaves). Connects to the socket QEMU created
/// (the VM may still be starting: up to 60 s), picks the clipboard and camera of this host and logs to stderr (the
/// instance's `bridge.log`).
pub fn run(options: &BridgeOptions) -> Result<LinkEnd, String> {
    let log: Arc<Log<'static>> =
        Arc::new(|line: &str| eprintln!("{} {line}", omaflake_core::time::local_now("%H:%M:%S")));
    let stream = connect(&options.agent, Duration::from_secs(60))?;
    let clipboard = if options.clipboard {
        match clipboard::detect() {
            Ok(backend) => {
                log(&format!("clipboard: {}", backend.describe()));
                Some(backend)
            }
            Err(why) => {
                log(&format!("clipboard: unavailable – {why}"));
                None
            }
        }
    } else {
        None
    };
    let camera: Option<(Box<dyn FrameSource>, &str)> = if !options.camera {
        None
    } else if options.camera_test_pattern {
        Some((Box::new(camera::TestPattern::new()), "test pattern"))
    } else {
        #[cfg(target_os = "linux")]
        {
            Some((Box::new(v4l2::V4l2Camera::new()), "camera"))
        }
        #[cfg(not(target_os = "linux"))]
        {
            log("camera: V4L2 exists on Linux only");
            None
        }
    };
    let midi: Option<Arc<dyn MidiHost>> = if !options.midi {
        None
    } else {
        #[cfg(target_os = "linux")]
        {
            match midi::start(&options.vm_name, log.clone()) {
                Ok(m) => Some(m),
                Err(why) => {
                    log(&format!("MIDI: unavailable – {why} – the VM runs without MIDI"));
                    None
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            log("MIDI: the ALSA sequencer exists on Linux only");
            None
        }
    };
    let bridge = Bridge::new(stream, &options.agent_state, clipboard, camera, midi, log.clone())?;
    bridge.link.set_tunnels(options.forwards.clone(), vec![]);
    if let Some(path) = &options.control
        && let Err(why) = control::serve(path, bridge.control(), log.clone())
    {
        log(&format!("control: unavailable – {why}"));
    }
    let end = bridge.run();
    if let Some(path) = &options.control {
        // The socket file goes with the process (no user content)
        let _ = std::fs::remove_file(path);
    }
    Ok(end)
}

/// Connects to QEMU's socket, retrying every 0.5 s until `wait` ran out; reads then wait forever (a connect timeout
/// left on the socket made the Mac's bridge take 2 s of silence for "VM gone", plan B36)
pub fn connect(path: &Path, wait: Duration) -> Result<UnixStream, String> {
    let deadline = Instant::now() + wait;
    loop {
        match connect_unix(path, Duration::from_secs(2)) {
            Ok(s) => {
                s.set_read_timeout(None).map_err(|e| e.to_string())?;
                return Ok(s);
            }
            Err(e) if Instant::now() >= deadline => return Err(e.message().to_string()),
            Err(_) => std::thread::sleep(Duration::from_millis(500)),
        }
    }
}

/// One agent connection with the features it serves
pub struct Bridge {
    link: AgentLink,
    midi: Option<Arc<dyn MidiHost>>,
}

impl Bridge {
    /// `clipboard`: the host's clipboard (None: off for this VM, or none in this session); `camera`: a frame source
    /// and its label for the "ready" status (None: off); `midi`: the host's MIDI (None: off, or no sequencer)
    pub fn new(
        stream: UnixStream,
        state_file: &Path,
        clipboard: Option<Arc<dyn ClipboardBackend>>,
        camera: Option<(Box<dyn FrameSource>, &str)>,
        midi: Option<Arc<dyn MidiHost>>,
        log: Arc<Log<'static>>,
    ) -> Result<Bridge, String> {
        // The diagnosis always (plan B162): the core asks through the control socket
        let mut allowed: HashSet<String> = HashSet::from(["status".to_string(), "diagnose".to_string()]);
        if clipboard.is_some() {
            allowed.insert("clipboard".into());
        }
        if camera.is_some() {
            allowed.insert("camera".into());
        }
        if midi.is_some() {
            allowed.insert("midi".into());
        }
        let mut link = AgentLink::new(stream, state_file.to_path_buf(), HOST, STATUS_INTERVAL, allowed, log.clone())
            .map_err(|e| e.message().to_string())?;
        let clipboard = clipboard.map(|backend| {
            let bridge = ClipboardBridge::new(backend, log.clone());
            bridge.start();
            bridge
        });
        let camera = camera.map(|(source, label)| Arc::new(CameraBridge::start(source, label, log.clone())));
        let sender = link.sender();
        let (clip, cam, mid) = (clipboard.clone(), camera.clone(), midi.clone());
        // MIDI's round trip: a ping a second once a welcome enabled MIDI (the pongs go into agent.json)
        let pings: Arc<Mutex<Option<AgentSender>>> = Arc::default();
        if midi.is_some() {
            let p = pings.clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    let sender = p.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    if let Some(s) = sender
                        && !s.send_midi_ping()
                    {
                        return; // the port is gone
                    }
                }
            });
        }
        // Each welcome (also after a new hello – the guest restarted its agent) hands the features it enabled the link
        link.on_welcome = Some(Box::new(move |features| {
            if let Some(c) = clip.as_ref().filter(|_| features.contains("clipboard")) {
                c.use_agent(sender.clone());
            }
            if let Some(c) = cam.as_ref().filter(|_| features.contains("camera")) {
                c.use_agent(sender.clone());
            }
            if let Some(m) = mid.as_ref().filter(|_| features.contains("midi")) {
                m.use_agent(sender.clone());
                *pings.lock().unwrap_or_else(|e| e.into_inner()) = Some(sender.clone());
            }
        }));
        if let Some(c) = clipboard {
            link.on_clipboard = Some(Box::new(move |mime, data| c.apply(mime, data)));
        }
        if let Some(c) = camera {
            link.on_camera = Some(Box::new(move |request| c.request(request)));
        }
        if let Some(m) = midi.clone() {
            link.on_midi = Some(Box::new(move |records| m.deliver(records)));
        }
        Ok(Bridge { link, midi })
    }

    /// What the control socket answers from (plan B162)
    pub fn control(&self) -> control::Control {
        control::Control {
            relay: self.link.diagnoses(),
            sender: self.link.sender(),
            midi: self.midi.clone(),
            tunnels: self.link.tunnel_handle(),
        }
    }

    /// Reads the agent until the VM closes the port (`Closed`) or the guest spent its error budget (`Abandoned`)
    pub fn run(mut self) -> LinkEnd {
        self.link.run()
    }
}

#[cfg(test)]
mod tests {
    use super::camera::TestPattern;
    use super::clipboard::tests::FakeClipboard;
    use super::*;
    use crate::agent_protocol::AgentStateFile;
    use omaflake_core::agent_protocol::{
        AgentDecoder, AgentFrame, AgentMessage, AgentProtocol, AgentReassembler, AgentState,
    };
    use std::io::{Read, Write};
    use std::sync::atomic::Ordering;

    /// What the bridge owes comes at once; this only ends a test that would wait forever (a busy CI machine takes
    /// seconds for what usually takes milliseconds)
    const LIMIT: Duration = Duration::from_secs(60);

    /// The guest's end of the agent port
    struct Guest {
        stream: UnixStream,
        decoder: AgentDecoder,
        parts: AgentReassembler,
    }

    impl Guest {
        fn send(&mut self, message: AgentMessage, json: serde_json::Value) {
            let bytes = AgentProtocol::encode_message(message as u16, json.to_string().as_bytes());
            self.stream.write_all(&bytes).unwrap();
        }

        /// The next whole message of `type_` from the host, skipping others
        fn expect(&mut self, message: AgentMessage) -> Vec<u8> {
            self.expect_one_of(&[message]).1
        }

        /// The next whole message of one of these types from the host, skipping others. `LIMIT` counts from the last
        /// bytes: a camera picture is 1.4 MB, which a busy machine carries over for half a minute
        fn expect_one_of(&mut self, messages: &[AgentMessage]) -> (AgentMessage, Vec<u8>) {
            let end = Instant::now() + 10 * LIMIT;
            let mut deadline = Instant::now() + LIMIT;
            let mut chunk = vec![0u8; 1 << 20];
            loop {
                while let Some(frame) = self.decoder.next_frame() {
                    let f: AgentFrame = frame;
                    if let Some(&message) = messages.iter().find(|m| f.type_ == **m as u16)
                        && let Some(whole) = self.parts.push(&f, 64 << 20)
                    {
                        return (message, whole);
                    }
                }
                assert!(Instant::now() < deadline.min(end), "no {messages:?} from the host");
                match self.stream.read(&mut chunk) {
                    Ok(0) => panic!("the host closed the port"),
                    Ok(n) => {
                        self.decoder.feed(&chunk[..n]);
                        deadline = Instant::now() + LIMIT;
                    }
                    Err(_) => {}
                }
            }
        }

        /// Asks for the camera with these credits, in one write: the host's 2 s without a credit start with the "start"
        fn start_camera(&mut self, credits: u32) {
            let mut bytes = vec![];
            for (message, json) in [
                (AgentMessage::CameraControl, serde_json::json!({"action": "start"})),
                (AgentMessage::CameraCredit, serde_json::json!({"credits": credits})),
            ] {
                bytes.extend(AgentProtocol::encode_message(message as u16, json.to_string().as_bytes()));
            }
            self.stream.write_all(&bytes).unwrap();
        }

        fn json(&mut self, message: AgentMessage) -> serde_json::Value {
            serde_json::from_slice(&self.expect(message)).unwrap()
        }
    }

    fn hello(features: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "agent": "0.2.0", "protocol": {"min": 1, "max": 1}, "os": "linux", "osName": "NixOS",
            "hostname": "guest", "features": features,
        })
    }

    fn start(
        clipboard: Option<Arc<dyn ClipboardBackend>>,
        camera: Option<Box<dyn FrameSource>>,
    ) -> (Guest, std::thread::JoinHandle<LinkEnd>, PathBuf, tempfile::TempDir) {
        start_with(clipboard, camera, None)
    }

    fn start_with(
        clipboard: Option<Arc<dyn ClipboardBackend>>,
        camera: Option<Box<dyn FrameSource>>,
        midi: Option<Arc<dyn MidiHost>>,
    ) -> (Guest, std::thread::JoinHandle<LinkEnd>, PathBuf, tempfile::TempDir) {
        let (guest, host) = UnixStream::pair().unwrap();
        guest.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("agent.json");
        let bridge =
            Bridge::new(host, &state, clipboard, camera.map(|c| (c, "test pattern")), midi, Arc::new(|_: &str| {}))
                .unwrap();
        let t = std::thread::spawn(move || bridge.run());
        (Guest { stream: guest, decoder: AgentDecoder::new(), parts: AgentReassembler::new() }, t, state, dir)
    }

    #[test]
    fn hello_welcome_status_and_report() {
        let (mut guest, t, state, _dir) = start(None, None);
        guest.send(AgentMessage::Hello, hello(&["status", "clipboard", "camera"]));
        let welcome = guest.json(AgentMessage::Welcome);
        // clipboard and camera are off for this VM: only status is enabled (and the diagnosis, which it did not offer)
        assert_eq!(welcome["features"], serde_json::json!(["status"]));
        assert_eq!((welcome["protocol"].as_u64(), welcome["host"].as_str()), (Some(1), Some(HOST)));
        assert_eq!(welcome["statusInterval"].as_u64(), Some(STATUS_INTERVAL as u64));
        guest.send(AgentMessage::Status, serde_json::json!({"uptime": 12.5, "users": ["u"]}));
        let deadline = Instant::now() + LIMIT;
        let report = loop {
            if let Some(s) = AgentState::load(&state).filter(|s| s.status.is_some()) {
                break s;
            }
            assert!(Instant::now() < deadline, "no status in agent.json");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(report.is_ready());
        assert_eq!(report.hello.unwrap().hostname.as_deref(), Some("guest"));
        assert_eq!(report.status.unwrap().uptime, Some(12.5));
        drop(guest);
        assert_eq!(t.join().unwrap(), LinkEnd::Closed, "the VM closing the port ends the bridge");
    }

    #[test]
    fn clipboard_both_ways() {
        let clip = FakeClipboard::new();
        clip.copy(clipboard::TEXT, b"there before"); // never sent: only what is copied from now on
        let (mut guest, _t, state, _dir) = start(Some(clip.clone()), None);
        guest.send(AgentMessage::Hello, hello(&["status", "clipboard"]));
        assert_eq!(guest.json(AgentMessage::Welcome)["features"], serde_json::json!(["clipboard", "status"]));
        // The bridge sends what is copied from now on once its handlers know the welcome (they do when it has taken the
        // guest's next message) and the clipboard is watched
        guest.send(AgentMessage::Status, serde_json::json!({"uptime": 1.0}));
        let deadline = Instant::now() + LIMIT;
        while AgentState::load(&state).is_none_or(|s| s.status.is_none()) || !clip.watched.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the bridge is not ready");
            std::thread::sleep(Duration::from_millis(20));
        }

        // host → guest, also large (chunked): 600 KB of PNG bytes
        let png: Vec<u8> = (0..600_000u32).map(|i| (i % 253) as u8).collect();
        clip.copy(clipboard::PNG, &png);
        let m = guest.json(AgentMessage::Clipboard);
        assert_eq!(m["mime"], clipboard::PNG);
        assert_eq!(omaflake_core::encoding::from_base64(m["data"].as_str().unwrap()).unwrap(), png);

        // guest → host: written, and its echo (the clipboard reports the change) not sent back
        let text = "Grüße aus dem Gast";
        let b64 = omaflake_core::encoding::base64(text);
        guest.send(AgentMessage::Clipboard, serde_json::json!({"mime": clipboard::TEXT, "data": b64}));
        let deadline = Instant::now() + LIMIT;
        while clip.written.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "nothing written");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(clip.written.lock().unwrap()[0], (clipboard::TEXT.to_string(), text.as_bytes().to_vec()));
        clip.copy(clipboard::TEXT, b"next");
        let m = guest.json(AgentMessage::Clipboard);
        assert_eq!(m["data"], omaflake_core::encoding::base64("next"), "the echo was skipped");
    }

    #[test]
    fn camera_frames_against_credits() {
        let (mut guest, _t, _state, _dir) = start(None, Some(Box::new(TestPattern::new())));
        guest.send(AgentMessage::Hello, hello(&["status", "camera"]));
        assert_eq!(guest.json(AgentMessage::Welcome)["features"], serde_json::json!(["camera", "status"]));
        assert_eq!(guest.json(AgentMessage::CameraStatus)["status"], "ready");
        guest.start_camera(2);
        let s = guest.json(AgentMessage::CameraStatus);
        assert_eq!((s["status"].as_str(), s["detail"].as_str()), (Some("streaming"), Some("test pattern")));
        for _ in 0..2 {
            assert_eq!(guest.expect(AgentMessage::CameraFrame).len(), AgentProtocol::CAMERA_FRAME_BYTES);
        }
        // No credit for 2 s: the host stops its camera
        let s = guest.json(AgentMessage::CameraStatus);
        assert_eq!(s["status"], "stopped");
        // Asked again: frames again
        guest.start_camera(1);
        assert_eq!(guest.json(AgentMessage::CameraStatus)["status"], "streaming");
        assert_eq!(guest.expect(AgentMessage::CameraFrame).len(), AgentProtocol::CAMERA_FRAME_BYTES);
        guest.send(AgentMessage::CameraControl, serde_json::json!({"action": "stop"}));
    }

    /// A camera whose pictures come when the test lets them: `frame` says that it was asked, then waits
    struct SlowCamera {
        asked: std::sync::mpsc::Sender<()>,
        deliver: std::sync::mpsc::Receiver<()>,
    }

    impl FrameSource for SlowCamera {
        fn open(&mut self) -> Result<String, String> {
            Ok("slow camera".into())
        }
        fn frame(&mut self, _timeout: Duration) -> Result<Option<Vec<u8>>, String> {
            let _ = self.asked.send(());
            self.deliver.recv().map_err(|_| "the test is over".to_string())?;
            Ok(Some(vec![0; AgentProtocol::CAMERA_FRAME_BYTES]))
        }
        fn close(&mut self) {}
    }

    #[test]
    fn a_credit_that_came_during_a_slow_frame_counts() {
        let (asked_tx, asked) = std::sync::mpsc::channel();
        let (deliver, deliver_rx) = std::sync::mpsc::channel();
        let camera = SlowCamera { asked: asked_tx, deliver: deliver_rx };
        let (mut guest, _t, state, _dir) = start(None, Some(Box::new(camera)));
        guest.send(AgentMessage::Hello, hello(&["status", "camera"]));
        assert_eq!(guest.json(AgentMessage::CameraStatus)["status"], "ready");
        guest.send(AgentMessage::CameraControl, serde_json::json!({"action": "start"}));
        assert_eq!(guest.json(AgentMessage::CameraStatus)["status"], "streaming");
        // The camera takes longer for a picture than the guest may stay without a credit, and the credit comes meanwhile
        asked.recv_timeout(LIMIT).unwrap();
        std::thread::sleep(camera::CREDIT_TIMEOUT + Duration::from_millis(100));
        guest.send(AgentMessage::CameraCredit, serde_json::json!({"credits": 1}));
        guest.send(AgentMessage::Status, serde_json::json!({"uptime": 1.0}));
        let deadline = Instant::now() + LIMIT;
        while AgentState::load(&state).is_none_or(|s| s.status.is_none()) {
            assert!(Instant::now() < deadline, "the credit was not taken");
            std::thread::sleep(Duration::from_millis(20));
        }
        deliver.send(()).unwrap();
        let (message, payload) = guest.expect_one_of(&[AgentMessage::CameraFrame, AgentMessage::CameraStatus]);
        assert_eq!(
            message,
            AgentMessage::CameraFrame,
            "{}",
            String::from_utf8_lossy(&payload[..payload.len().min(80)])
        );
    }

    #[test]
    fn camera_off_for_the_vm_drops_requests() {
        let (mut guest, t, _state, _dir) = start(None, None);
        guest.send(AgentMessage::Hello, hello(&["status", "camera"]));
        guest.json(AgentMessage::Welcome);
        guest.send(AgentMessage::CameraControl, serde_json::json!({"action": "start"}));
        guest.send(AgentMessage::CameraCredit, serde_json::json!({"credits": 2}));
        std::thread::sleep(Duration::from_millis(300));
        let mut buf = [0u8; 64];
        assert!(guest.stream.read(&mut buf).is_err(), "nothing comes back (read times out)");
        drop(guest);
        assert_eq!(t.join().unwrap(), LinkEnd::Closed);
    }

    /// A host MIDI system that lists one keyboard and keeps what the guest played
    #[derive(Default)]
    struct FakeMidi {
        played: Mutex<Vec<omaflake_core::agent_protocol::MidiRecord>>,
    }

    impl MidiHost for FakeMidi {
        fn use_agent(&self, sender: AgentSender) {
            let list = serde_json::json!({"endpoints": [
                {"id": 0x1401, "direction": "in", "name": "Keystation: MIDI 1", "protocol": 1}
            ]});
            sender.send(AgentMessage::MidiEndpoints, list.to_string().as_bytes());
            let note = omaflake_core::agent_protocol::MidiRecord {
                id: 0x1401,
                protocol: 1,
                time: Some(5),
                words: vec![0x2090_3C64],
            };
            sender.send_midi(&[note]);
        }

        fn deliver(&self, records: Vec<omaflake_core::agent_protocol::MidiRecord>) {
            self.played.lock().unwrap().extend(records);
        }
    }

    #[test]
    fn midi_both_ways_with_round_trip() {
        use omaflake_core::agent_protocol::MidiRecord;
        let fake = Arc::new(FakeMidi::default());
        let (mut guest, _t, state, _dir) = start_with(None, None, Some(fake.clone()));
        guest.send(AgentMessage::Hello, hello(&["status", "midi"]));
        assert_eq!(guest.json(AgentMessage::Welcome)["features"], serde_json::json!(["midi", "status"]));
        assert_eq!(guest.json(AgentMessage::MidiEndpoints)["endpoints"][0]["id"], 0x1401);
        let data = MidiRecord::decode(&guest.expect(AgentMessage::MidiData)).unwrap();
        assert_eq!(data[0].words, [0x2090_3C64]);
        // guest → host
        let played = MidiRecord { id: 0x1401, protocol: 2, time: None, words: vec![0x4090_3C00, 0xFFFF_0000] };
        let payload = &MidiRecord::encode(std::slice::from_ref(&played))[0];
        guest.stream.write_all(&AgentProtocol::encode(AgentMessage::MidiData as u16, 0, payload)).unwrap();
        // a ping within about a second: answered, then the status writes the round trip into agent.json
        let ping = guest.expect(AgentMessage::MidiPing);
        guest.stream.write_all(&AgentProtocol::encode(AgentMessage::MidiPong as u16, 0, &ping)).unwrap();
        guest.send(AgentMessage::MidiStatus, serde_json::json!({"endpoints": 3, "failed": []}));
        let deadline = Instant::now() + LIMIT;
        let midi = loop {
            if let Some(m) = AgentState::load(&state).and_then(|s| s.midi).filter(|m| m.round_trip_ms.is_some()) {
                break m;
            }
            assert!(Instant::now() < deadline, "no MIDI state in agent.json");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(midi.endpoints, 3);
        assert_eq!(*fake.played.lock().unwrap(), [played]);
    }

    #[test]
    fn connect_waits_for_the_socket() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.sock");
        assert!(connect(&path, Duration::from_millis(100)).is_err());
        let p = path.clone();
        let server = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let l = std::os::unix::net::UnixListener::bind(&p).unwrap();
            l.accept().unwrap()
        });
        let s = connect(&path, Duration::from_secs(5)).unwrap();
        assert_eq!(s.read_timeout().unwrap(), None);
        server.join().unwrap();
    }
}
