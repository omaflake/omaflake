// SPDX-License-Identifier: AGPL-3.0-or-later
//! Port of QEMURuntime.swift.
//!
//! Not 1:1: Swift took the window's initial resolution from CoreGraphics (`CGDisplayCopyDisplayMode`) and wrote the
//! Dock icon itself (`Brand.dockIconFile`, AppKit). The core writes the Dock icon now: the brand's 512 px app icon is
//! embedded (`DOCK_ICON`) and written to `<data>/cache/dock-icon.png` (`Paths::dock_icon`) when QEMU starts with a
//! window; QEMU gets `OMAFLAKE_DOCK_ICON` pointing at it. Likewise the loading image a 3D window shows until the guest
//! draws (`LOADING_IMAGE`, `Paths::loading_image`, `OMAFLAKE_LOADING_IMAGE`; plan B155).
//!
//! The main screen: a UI can tell the core its size with `set_main_screen_resolution`, process-wide; the API passes
//! none (decided: the core's own reading is exact). Without it macOS asks `system_profiler SPDisplaysDataType -json` once (cached for the process): the main display's pixels
//! and its "looks like" size in points give the Retina factor, so the result is Swift's. Elsewhere there is no
//! screen (None: QEMU picks its default size).
//!
//! The start's error kinds: already running → `vm-running`, base image missing → `not-found`, SSH port in use →
//! `in-use`, no virtio-gpu-gl or no UEFI firmware → `prerequisite`.
//!
//! Linux hosts (plan B124): `qemu-system-<host arch>`, KVM or TCG (`qemu_host::host_accel`, recorded in the run
//! folder's `accel` while the VM runs), GTK windows, PipeWire/PulseAudio, the firmware from `qemu_host::Firmware` –
//! x86_64's variable store is a copy of the firmware's template (a blank one does not boot OVMF). No Dock icon; the
//! bridge for the agent's report, clipboard and camera is `omaf bridge` instead of omaf-runner's (plan B126).

use crate::agent_protocol::AgentStateFile;
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;

use crate::backend::Readiness;
use crate::instance_store::InstanceStore;
use crate::nix_gl;
use crate::paths::{InstancePaths, Paths, Settings};
use crate::platform::{is_executable_file, resolve_symlinks};
use crate::prerequisites::Prerequisites;
use crate::qemu_command::{Accel, Arch, GlBackend, QemuCapabilities, QemuCommand, Target};
use crate::qemu_host::{Firmware, descriptor_dirs, host_accel, linux_audio};
use crate::qmp_client::QmpClient;
use crate::shell::{RunOptions, Shell};
use crate::sockets::{self, Ports};
use crate::spawn::{Pid, is_alive, live_pid, reap_if_exited, send_signal, spawn_detached, wait_for_exit};
use crate::ssh_command::SshCommand;
use crate::vz_backend::VzBackend;
use omaflake_core::agent_protocol::AgentState;
use omaflake_core::error::{Error, IoContext, Result, os_text};
use omaflake_core::instances::InstanceConfig;
use omaflake_core::models::{DisplayMode, GuestKind, NetworkMode, StopResult, VmStatus};
use omaflake_core::platform::Platform;
use omaflake_core::{codes, vm_err};

/// Starts, stops and monitors QEMU processes. QEMU runs in its own session (setsid)
/// and outlives CLI/app; state is derived only from files/sockets (plan §3).
#[derive(Debug, Clone)]
pub struct QemuRuntime {
    pub paths: Paths,
    pub qemu: String,
    pub firmware: String,
    /// The template of the UEFI variable store, where the firmware needs a formatted one (x86_64; plan B124)
    pub firmware_vars: Option<String>,
}

impl QemuRuntime {
    pub fn new(paths: Paths, qemu: &str, firmware: &str) -> Self {
        QemuRuntime { paths, qemu: qemu.into(), firmware: firmware.into(), firmware_vars: None }
    }

    /// The architecture of this host's NixOS guests (aarch64 where omaflake runs no NixOS guests)
    pub fn host_arch() -> Arch {
        Platform::host_system(GuestKind::Nixos).and_then(Arch::of_system).unwrap_or(Arch::Aarch64)
    }

    /// QEMU from VM_QEMU, config.json, else `preferred_binary` (`qemu-system-<host arch>`: aarch64 on a Mac); qemu-img lives next to the
    /// binary (else from PATH), the UEFI firmware too (`../share/qemu/edk2-<arch>-code.fd`) – on Linux else from the
    /// firmware descriptors (`qemu_host::Firmware`). Returns (runtime, qemu-img).
    pub fn locate(paths: &Paths) -> Result<(QemuRuntime, String)> {
        let settings = Settings::load(paths);
        let env = std::env::var("VM_QEMU").ok();
        let arch = Self::host_arch();
        let qemu = match env.as_deref().or(settings.qemu.as_deref()) {
            Some(chosen) => Shell::which(chosen)?,
            None => Self::preferred_binary(&arch.qemu_binary())?,
        };
        let resolved = resolve_symlinks(Path::new(&qemu));
        let bin = resolved.parent().unwrap_or(Path::new("/"));
        let prefix = bin.parent().unwrap_or(Path::new("/"));
        let found = if cfg!(target_os = "linux") {
            Firmware::locate(prefix, arch, &descriptor_dirs(prefix))
        } else {
            Firmware::bundled(prefix, arch)
        };
        let Some(firmware) = found else {
            let bundled = prefix.join(format!("share/qemu/edk2-{}-code.fd", arch.as_str()));
            if cfg!(target_os = "linux") {
                let dirs: Vec<String> = descriptor_dirs(prefix).iter().map(|d| d.display().to_string()).collect();
                return Err(vm_err!(
                    codes::PREREQUISITE,
                    "UEFI firmware not found: {} (nor a firmware descriptor in {})",
                    bundled.display(),
                    dirs.join(", ")
                ));
            }
            return Err(vm_err!(codes::PREREQUISITE, "UEFI firmware not found: {}", bundled.display()));
        };
        let qemu_img_next = bin.join("qemu-img");
        let qemu_img = if is_executable_file(&qemu_img_next) {
            qemu_img_next.to_string_lossy().into_owned()
        } else {
            Shell::which("qemu-img")?
        };
        let mut runtime = QemuRuntime::new(paths.clone(), &qemu, &firmware.code.to_string_lossy());
        runtime.firmware_vars = firmware.vars.map(|v| v.to_string_lossy().into_owned());
        Ok((runtime, qemu_img))
    }

    /// The QEMU to use when none is chosen (VM_QEMU, config.json): of the `name` binaries in
    /// `Shell::search_directories` (PATH first), the first with 3D, else the first – so omaflake's QEMU in the Nix
    /// profile wins over a Homebrew QEMU that comes earlier on a terminal's PATH, and a VM never falls back to 2D
    /// while a QEMU with 3D is here
    pub(crate) fn preferred_binary(name: &str) -> Result<String> {
        let mut seen = HashSet::new();
        let found: Vec<String> = Shell::search_directories()
            .iter()
            .map(|d| Path::new(d).join(name))
            .filter(|p| is_executable_file(p) && seen.insert(resolve_symlinks(p)))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        Self::choose(&found, &|q| Self::has_gl(q)).ok_or_else(|| vm_err!("Program not found: {name}"))
    }

    /// The first candidate with 3D, else the first
    pub(crate) fn choose(candidates: &[String], gl: &dyn Fn(&str) -> bool) -> Option<String> {
        candidates.iter().find(|q| gl(q)).or(candidates.first()).cloned()
    }

    /// Whether `qemu` has virtio-gpu-gl (`-device help`), remembered per binary and modification time – `locate`
    /// runs often, the answer changes only with the binary
    fn has_gl(qemu: &str) -> bool {
        static SEEN: Mutex<BTreeMap<(String, Option<SystemTime>), bool>> = Mutex::new(BTreeMap::new());
        let key = (qemu.to_string(), std::fs::metadata(qemu).and_then(|m| m.modified()).ok());
        if let Some(gl) = SEEN.lock().ok().and_then(|s| s.get(&key).copied()) {
            return gl;
        }
        let devices =
            Shell::run(qemu, &["-device", "help"], &RunOptions::default()).map(|r| r.stdout).unwrap_or_default();
        let gl = devices.contains("\"virtio-gpu-gl-pci\"");
        if let Ok(mut s) = SEEN.lock() {
            s.insert(key, gl);
        }
        gl
    }

    // MARK: Status

    /// PID of the instance's running QEMU, otherwise None (a stale pidfile is ignored; the process must be
    /// "qemu-system" – PID reuse).
    pub fn pid(&self, name: &str) -> Option<Pid> {
        let ip = self.paths.instance(name);
        // Rule out PID reuse: the process must be QEMU
        live_pid(&ip.pid_file(), "qemu-system")
    }

    /// The accelerator the instance's running QEMU was started with; None while it is stopped
    pub fn accelerator(&self, name: &str) -> Option<Accel> {
        self.pid(name)?;
        Accel::parse(&std::fs::read_to_string(self.paths.instance(name).accel_file()).ok()?)
    }

    /// What this host gives QEMU for guests of `system` (plan B124): the Mac's fixed target, or on Linux the
    /// accelerator, GTK and the session's sound server
    pub fn target(&self, system: &str) -> Target {
        if cfg!(target_os = "macos") {
            return Target::MAC;
        }
        let arch = Arch::of_system(system).unwrap_or_else(Self::host_arch);
        let drivers = Shell::run(&self.qemu, &["-audiodev", "help"], &RunOptions::default())
            .map(|r| r.stdout)
            .unwrap_or_default();
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        Target::linux(arch, host_accel(), linux_audio(&drivers, runtime.as_deref()))
    }

    pub fn status(&self, name: &str) -> VmStatus {
        if self.pid(name).is_none() { VmStatus::Stopped } else { VmStatus::Running }
    }

    // MARK: Start

    /// Capabilities of the binary: GL via `-device help` ("\"virtio-gpu-gl-pci\""), guest_owner via the option string
    /// "guest_owner_uid" in the binary.
    pub fn capabilities(&self) -> QemuCapabilities {
        let binary = std::fs::read(&self.qemu).unwrap_or_default();
        let contains = |needle: &[u8]| binary.windows(needle.len()).any(|w| w == needle);
        QemuCapabilities {
            gl: Self::has_gl(&self.qemu),
            guest_owner: contains(b"guest_owner_uid"),
            loading_image: contains(b"OMAFLAKE_LOADING_IMAGE"),
            // the name of the display windows' listener (patch qemu-cocoa-displays)
            displays: contains(b"cocoa-display-gl"),
        }
    }

    /// Starts QEMU detached (`spawn_detached`, log qemu.log), after removing an earlier run's agent.json; ready as soon
    /// as QMP answers `query-status` (15 s), then the omaf-runner bridge is started. Errors: already running, base
    /// image missing, SSH port in use, no virtio-gpu-gl for `gpu`, "QEMU exited during startup:\n<tail of qemu.log>",
    /// "QEMU does not answer over QMP (<socket>)". The default share folder is opened up (0777) for 9p (plan B18).
    pub fn start(&self, config: &InstanceConfig, display: DisplayMode, gl: GlBackend) -> Result<Pid> {
        let ip = self.paths.instance(&config.name);
        if self.pid(&config.name).is_some() {
            return Err(vm_err!(codes::VM_RUNNING, "\"{}\" is already running", config.name));
        }
        if InstanceStore::new(self.paths.clone(), "qemu-img").backing_image(config).is_none() {
            return Err(vm_err!(
                codes::NOT_FOUND,
                "Base image missing: {} – rebuild it (omaf build {}) or import it, then omaf reset",
                config.image,
                config.recipe
            ));
        }
        std::fs::create_dir_all(&ip.run).with_path(&ip.run)?;
        if config.network != NetworkMode::None && !Ports::is_free(config.ssh_port) {
            return Err(vm_err!(codes::IN_USE, "SSH port {} is in use", config.ssh_port));
        }
        let caps = self.capabilities();
        if display == DisplayMode::Gpu && !caps.gl {
            return Err(vm_err!(
                codes::PREREQUISITE,
                "{} does not support virtio-gpu-gl – use a custom build (qemu/build.sh, omaf config --qemu …) or --no-gl",
                self.qemu
            ));
        }
        // A default folder is opened up for 9p (plan B18); a folder the user chose keeps its permissions
        let volumes = crate::volumes::Volumes::new(self.paths.clone()).prepare_all(config, Some(0o777))?;
        let target = self.target(&config.system);
        if let Some(template) = &self.firmware_vars {
            prepare_efivars(&ip.efivars(), Path::new(template))?;
        }
        let mut cmd = QemuCommand::new(&self.firmware, ip.clone(), volumes, display);
        cmd.networks = crate::networks::Networks::new(self.paths.clone()).prepare(&config.name)?;
        // Which network has which port while it runs (plan B179: joining and leaving while it runs)
        crate::networks::live::LiveCards::new(&self.paths, &config.name).started(&cmd.networks)?;
        cmd.target = target;
        cmd.gl = gl;
        cmd.capabilities = caps;
        if display != DisplayMode::None {
            cmd.initial_resolution = Self::main_screen_resolution();
        }
        let args = cmd.arguments(config);
        // Dock icon for the window (patch qemu-cocoa-dock-icon; older builds ignore the variable)
        let icon = self.paths.dock_icon();
        let icon_text = icon.to_string_lossy().into_owned();
        let mut extra_env: Vec<(&str, &str)> = vec![];
        if display != DisplayMode::None && target.ui == crate::qemu_command::Ui::Cocoa && write_asset(&icon, DOCK_ICON)
        {
            extra_env.push(("OMAFLAKE_DOCK_ICON", &icon_text));
        }
        // The loading image until the guest draws (patch qemu-cocoa-loading-image, the 3D window only)
        let loading = self.paths.loading_image();
        let loading_text = loading.to_string_lossy().into_owned();
        if display == DisplayMode::Gpu
            && target.ui == crate::qemu_command::Ui::Cocoa
            && write_asset(&loading, LOADING_IMAGE)
        {
            extra_env.push(("OMAFLAKE_LOADING_IMAGE", &loading_text));
        }
        // A 3D window of QEMU from Nix outside NixOS: Mesa from QEMU's nixpkgs (plan B127)
        let gl_env = if display == DisplayMode::Gpu && target.ui == crate::qemu_command::Ui::Gtk {
            self.nix_mesa_environment(&ip)
        } else {
            vec![]
        };
        extra_env.extend(gl_env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        // What an earlier run's agent reported must not count for this one
        let _ = std::fs::remove_file(ip.agent_state());
        let _ = std::fs::write(ip.accel_file(), target.accel.as_str());
        let child = spawn_detached(&self.qemu, &args, &ip.qemu_log(), &extra_env)?;

        // Ready as soon as QMP answers; if QEMU dies first, show the log
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if reap_if_exited(child) {
                return Err(vm_err!("QEMU exited during startup:\n{}", tail(&ip.qemu_log(), 15)));
            }
            if let Ok(mut qmp) = QmpClient::connect(&ip.qmp_socket(), Duration::from_secs(1))
                && qmp.status().is_ok()
            {
                let midi = config.midi_on().then_some(config.name.as_str());
                // Its tunnels to other VMs from the first welcome (plan B224); the core sends the rest once it runs
                let forwards = crate::tunnel_runtime::forwards_at_start(&self.paths, config);
                self.start_bridge(&ip, config.clipboard_on(), config.camera_on(), midi, &forwards);
                return Ok(self.pid(&config.name).unwrap_or(child));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(vm_err!("QEMU does not answer over QMP ({})", ip.qmp_socket().display()))
    }

    /// QEMU from Nix on a Linux host without /run/opengl-driver (not NixOS): the environment that gives it Mesa from
    /// its own nixpkgs (`nix_gl`, plan B127), built the first time; empty elsewhere or when none can be had – QEMU
    /// then starts as before. What happened goes to qemu.log.
    fn nix_mesa_environment(&self, ip: &InstancePaths) -> Vec<(String, String)> {
        let qemu = resolve_symlinks(Path::new(&self.qemu));
        if !cfg!(target_os = "linux") || !nix_gl::needs_mesa(&qemu, Path::new(nix_gl::OPENGL_DRIVER)) {
            return vec![];
        }
        let note = |line: &str| {
            use std::io::Write;
            if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(ip.qemu_log()) {
                let _ = writeln!(log, "omaflake: {line}");
            }
        };
        let Some(nix) = Prerequisites::locate_nix(&Settings::load(&self.paths)) else {
            note("no /run/opengl-driver and no nix to get Mesa with – the 3D window may fail");
            return vec![];
        };
        match nix_gl::mesa_for(&self.paths, &nix, &qemu) {
            Ok(mesa) => {
                note(&format!("OpenGL from {} (no /run/opengl-driver on this host)", mesa.display()));
                nix_gl::environment(&mesa, std::env::var("LD_LIBRARY_PATH").ok().as_deref())
            }
            Err(e) => {
                note(&format!("no Mesa for QEMU's 3D window: {e}"));
                vec![]
            }
        }
    }

    /// The host side of the agent, clipboard, camera and MIDI, detached like QEMU: it ends when the VM closes a port.
    /// macOS: `omaf-runner bridge`; Linux: `omaf bridge` with the same options (plan B126). Without it the VM simply
    /// runs without them (readiness then by SSH). `midi`: the VM's name when its MIDI switch is on (plan B161 – the
    /// host's "omaflake <VM>" pair is named after it). OMAFLAKE_CAMERA_TEST_PATTERN=1 sends a test pattern instead of
    /// the camera (tests without camera permission).
    pub(crate) fn start_bridge(
        &self,
        ip: &InstancePaths,
        clipboard: bool,
        camera: bool,
        midi: Option<&str>,
        forwards: &[omaflake_core::agent_protocol::AgentForward],
    ) {
        let program =
            if cfg!(target_os = "linux") { Self::locate_omaf() } else { VzBackend::locate_runner(&self.paths).ok() };
        let Some(program) = program else { return };
        let test_pattern = std::env::var("OMAFLAKE_CAMERA_TEST_PATTERN").as_deref() == Ok("1");
        let mut args = bridge_arguments(ip, cfg!(target_os = "linux"), clipboard, camera, test_pattern, midi);
        for f in forwards {
            args.extend(["--forward".into(), f.argument()]);
        }
        let _ = spawn_detached(&program, &args, &ip.bridge_log(), &[]);
    }

    /// The `omaf` that serves as the bridge on a Linux host (`omaf bridge`, plan B126): this omaflake's own (the
    /// running `omaf`, or the one next to the Linux app), else the first on PATH
    fn locate_omaf() -> Option<String> {
        crate::cli_link::CliLink::running_omaf()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| Shell::which("omaf").ok())
    }

    /// Initial resolution from the main screen (points × Retina factor, `QemuCommand::initial_resolution_for`), None
    /// without a screen: what `set_main_screen_resolution` stored, else (macOS) `system_profiler` – see the module docs.
    pub(crate) fn main_screen_resolution() -> Option<(u32, u32)> {
        let screen = screen_override().or_else(|| *PROFILED_SCREEN.get_or_init(profiled_screen))?;
        screen.initial_resolution()
    }

    // MARK: Stop

    /// ACPI powerdown → after `timeout` (Swift default 60 s) QMP `quit` → SIGTERM → SIGKILL.
    pub fn stop(&self, name: &str, timeout: Duration) -> Result<StopResult> {
        let Some(pid) = self.pid(name) else { return Ok(StopResult::AlreadyStopped) };
        let socket = self.paths.instance(name).qmp_socket();
        // QEMU's monitor serves one client at a time: while another one holds it (a network joined or left, the
        // screen asked) a connection gets no greeting. Busy is not broken – try again before anything is forced
        let mut qmp = None;
        for attempt in 0..Self::QMP_ATTEMPTS {
            if attempt > 0 {
                if !is_alive(pid) {
                    return Ok(StopResult::Powerdown);
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            if let Ok(client) = QmpClient::connect(&socket, QmpClient::DEFAULT_TIMEOUT) {
                qmp = Some(client);
                break;
            }
        }
        if let Some(mut qmp) = qmp {
            let _ = qmp.execute("system_powerdown");
            if wait_for_exit(pid, timeout) {
                return Ok(StopResult::Powerdown);
            }
            let _ = qmp.execute("quit");
            if wait_for_exit(pid, Duration::from_secs(5)) {
                return Ok(StopResult::Quit);
            }
        }
        // Without the monitor: SIGTERM first – QEMU then ends as on `quit` and closes the disk image in order
        send_signal(pid, libc::SIGTERM);
        if wait_for_exit(pid, Duration::from_secs(10)) {
            return Ok(StopResult::Quit);
        }
        send_signal(pid, libc::SIGKILL);
        let _ = wait_for_exit(pid, Duration::from_secs(5));
        Ok(StopResult::Killed)
    }

    /// How often `stop` asks for the monitor before it goes on without it (each attempt waits up to
    /// `QmpClient::DEFAULT_TIMEOUT` for the greeting)
    const QMP_ATTEMPTS: u32 = 4;

    /// What the instance's agent last reported – None while the VM is stopped or before the agent's hello.
    pub fn agent_state(&self, name: &str) -> Option<AgentState> {
        self.pid(name)?;
        AgentState::load(&self.paths.instance(name).agent_state())
    }

    /// Ready once the agent says hello (also without network) or, for images without the agent, SSH answers
    /// (an image with the agent says hello as early as sshd: it gets a moment to win).
    pub fn wait_for_ready(&self, config: &InstanceConfig, timeout: Duration) -> Option<Readiness> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(state) = self.agent_state(&config.name).filter(AgentState::is_ready) {
                return Some(Readiness::Agent(Box::new(state)));
            }
            if config.network != NetworkMode::None
                && Ports::ssh_banner(SshCommand::DEFAULT_HOST, config.ssh_port, Duration::from_secs(1)).is_some()
            {
                // An image with the agent says hello as early as sshd: give it a moment to win
                if let Some(state) = self.agent_state(&config.name).filter(AgentState::is_ready) {
                    return Some(Readiness::Agent(Box::new(state)));
                }
                return Some(Readiness::Ssh);
            }
            self.pid(&config.name)?;
            std::thread::sleep(Duration::from_secs(1));
        }
        None
    }

    /// Waits until the instance's SSH server sends its banner.
    pub fn wait_for_ssh(&self, config: &InstanceConfig, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if Ports::ssh_banner(SshCommand::DEFAULT_HOST, config.ssh_port, sockets::DEFAULT_TIMEOUT).is_some() {
                return true;
            }
            if self.pid(&config.name).is_none() {
                return false;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        false
    }
}

// MARK: Main screen

/// The main screen: its size in pixels and, when known, in points (the Retina factor is pixels / points)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Screen {
    pub pixels: (u32, u32),
    pub points: Option<(u32, u32)>,
}

impl Screen {
    /// Swift's computation with points and Retina factor; with pixels only, the same on whole pixels (factor 1 – at
    /// most a few pixels off Swift's result, still 16:9 within rounding and even). None for an empty screen.
    pub(crate) fn initial_resolution(&self) -> Option<(u32, u32)> {
        let (w, h) = (self.pixels.0 as f64, self.pixels.1 as f64);
        match self.points {
            Some((pw, ph)) if pw > 0 && ph > 0 => {
                Some(QemuCommand::initial_resolution_for((pw as f64, ph as f64), w / pw as f64))
            }
            _ if w > 0.0 && h > 0.0 => Some(QemuCommand::initial_resolution_for((w, h), 1.0)),
            _ => None,
        }
    }
}

static SCREEN_OVERRIDE: Mutex<Option<Screen>> = Mutex::new(None);
static PROFILED_SCREEN: OnceLock<Option<Screen>> = OnceLock::new();

/// The main screen's size in pixels (e.g. NSScreen.main's frame × backingScaleFactor), for the initial size of QEMU
/// windows. Process-wide; the API server calls it from `initialize` with what the app passes. A later call replaces
/// it; 0 × 0 means "no screen" (QEMU picks its default size, `system_profiler` is not asked).
pub fn set_main_screen_resolution(width: u32, height: u32) {
    *SCREEN_OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Screen { pixels: (width, height), points: None });
}

fn screen_override() -> Option<Screen> {
    *SCREEN_OVERRIDE.lock().unwrap_or_else(|e| e.into_inner())
}

/// macOS: the main display from `system_profiler SPDisplaysDataType -json` (asked once per process)
fn profiled_screen() -> Option<Screen> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let r = Shell::run("/usr/sbin/system_profiler", &["SPDisplaysDataType", "-json"], &RunOptions::default()).ok()?;
    if r.status != 0 {
        return None;
    }
    main_display(r.stdout.as_bytes())
}

/// The main display ("spdisplays_main": "spdisplays_yes", else the first one) of `system_profiler
/// SPDisplaysDataType -json`: "_spdisplays_pixels" ("3024 x 1964") and "_spdisplays_resolution" ("1512 x 982 @
/// 120.00Hz", the size in points). OPEN: these keys are system_profiler's private output format (checked on
/// macOS 27), not an API.
pub(crate) fn main_display(json: &[u8]) -> Option<Screen> {
    fn size(v: &Value) -> Option<(u32, u32)> {
        let text = v.as_str()?;
        let mut parts = text.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty());
        Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
    }
    let root: Value = serde_json::from_slice(json).ok()?;
    let displays: Vec<&Value> = root
        .get("SPDisplaysDataType")?
        .as_array()?
        .iter()
        .filter_map(|gpu| gpu.get("spdisplays_ndrvs").and_then(Value::as_array))
        .flatten()
        .filter(|d| d.get("_spdisplays_pixels").is_some())
        .collect();
    let main = displays
        .iter()
        .find(|d| d.get("spdisplays_main").and_then(Value::as_str) == Some("spdisplays_yes"))
        .or(displays.first())?;
    Some(Screen {
        pixels: size(main.get("_spdisplays_pixels")?)?,
        points: main.get("_spdisplays_resolution").and_then(size),
    })
}

/// The UEFI variable store for a firmware that needs a formatted one (x86_64's OVMF, plan B124): a copy of the
/// firmware's template, writable, unless the instance has one of that size already (its stored boot entries stay). A
/// new instance's or a reset's blank 64 MiB store is replaced.
pub(crate) fn prepare_efivars(efivars: &Path, template: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let wanted = std::fs::metadata(template).with_path(template)?.len();
    if std::fs::metadata(efivars).is_ok_and(|m| m.len() == wanted) {
        return Ok(());
    }
    std::fs::copy(template, efivars).with_path(efivars)?;
    // Copied from the Nix store it is read-only; QEMU writes the variables
    std::fs::set_permissions(efivars, std::fs::Permissions::from_mode(0o644)).with_path(efivars)?;
    Ok(())
}

/// Last lines of a text file ("" when it cannot be read).
/// The app icon QEMU's window shows in the Dock (a copy from omaflake/brand's `copy.py` in the crate's `assets/`, so
/// the crate's package carries it – plan B192)
pub(crate) const DOCK_ICON: &[u8] = include_bytes!("../assets/omaflake-icon-512.png");

/// What QEMU's 3D window shows until the guest draws: the first frame of the guests' boot splash
/// (a copy from omaflake/brand in the crate's `assets/`, as above; patch qemu-cocoa-loading-image)
pub(crate) const LOADING_IMAGE: &[u8] = include_bytes!("../assets/omaflake-loading.png");

/// Writes `data` (an embedded image) to `file` unless it is there already with these bytes; false when it cannot be
/// written
pub(crate) fn write_asset(file: &Path, data: &[u8]) -> bool {
    if std::fs::read(file).is_ok_and(|d| d == data) {
        return true;
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    crate::file_format::write_atomic(file, data).is_ok()
}

pub fn tail(path: &Path, lines: usize) -> String {
    let Ok(text) = std::fs::read_to_string(path) else { return String::new() };
    let all: Vec<&str> = text.split('\n').collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// An exclusive, non-blocking flock on `file` (created 0644, O_CLOEXEC: processes started meanwhile – QEMU, the
/// runner, nix, a shell – must not inherit the descriptor; a flock lasts while any process still has the file open,
/// plan B104). The descriptor is owned only once the lock is held, so a refused lock closes nothing twice.
fn lock_file(file: &Path, busy: Error) -> Result<File> {
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o644)
        .custom_flags(libc::O_CLOEXEC)
        .open(file)
        .map_err(|_| vm_err!("Cannot create lock file: {}", file.display()))?;
    // SAFETY: flock on a descriptor owned by `f`, which stays open while the lock is held
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = std::io::Error::last_os_error();
        // Busy only when someone holds the lock; anything else is an error of its own (not "busy")
        if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
            return Err(busy);
        }
        return Err(vm_err!("Cannot lock {}: {}", file.display(), os_text(&e)));
    }
    Ok(f)
}

/// Exclusive lock per instance (CLI and app at the same time, plan §6). Released when dropped or the process exits.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn new(paths: &InstancePaths) -> Result<Self> {
        let lock = paths.lock_file();
        if let Some(dir) = lock.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Ok(InstanceLock { _file: lock_file(&lock, vm_err!(codes::IN_USE, "Instance is currently busy (locked)"))? })
    }
}

/// Exclusive lock on a file (flock), released when it is dropped or the process exits – also across app and CLI.
#[derive(Debug)]
pub struct FileLock {
    /// Held for the lock: closing it releases the lock
    _file: File,
    path: PathBuf,
    /// Removes the lock file when released – for per-build locks whose names are never reused (plan B84)
    remove_when_done: bool,
}

impl FileLock {
    /// `busy`: the error when someone else holds the lock (made with code `in-use`)
    pub fn new(path: &Path, busy: Error, remove_when_done: bool) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| Error::from(e).context(format!("{}: ", dir.display())))?;
        }
        let file = lock_file(path, busy)?;
        Ok(FileLock { _file: file, path: path.to_path_buf(), remove_when_done })
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // Unlink while still holding the lock: no one can take a file that is going away
        if self.remove_when_done {
            let _ = std::fs::remove_file(&self.path);
        }
        // `self._file` closes after this, releasing the lock
    }
}

/// The bridge's arguments. omaf-runner (macOS) gets the old ports' sockets with `--clipboard`/`--camera` (images
/// before plan B106 use them); `omaf bridge` (Linux) speaks only the agent and takes them as switches. MIDI (plan B161)
/// is the same on both hosts: `--midi --vm-name <name>`
fn bridge_arguments(
    ip: &InstancePaths,
    linux: bool,
    clipboard: bool,
    camera: bool,
    test_pattern: bool,
    midi: Option<&str>,
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "bridge".into(),
        "--agent".into(),
        ip.agent_socket().to_string_lossy().into_owned(),
        "--agent-state".into(),
        ip.agent_state().to_string_lossy().into_owned(),
        // The control socket on both hosts (plan B162): the core's diagnosis reaches the agent through it
        "--control".into(),
        ip.bridge_socket().to_string_lossy().into_owned(),
    ];
    if clipboard {
        args.push("--clipboard".into());
        if !linux {
            args.push(ip.clip_socket().to_string_lossy().into_owned());
        }
    }
    if camera {
        args.push("--camera".into());
        if !linux {
            args.push(ip.camera_socket().to_string_lossy().into_owned());
        }
        if test_pattern {
            args.push("--camera-test-pattern".into());
        }
    }
    if let Some(name) = midi {
        args.extend(["--midi".into(), "--vm-name".into(), name.into()]);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_protocol::AgentStateFile;
    use crate::testing::temp_paths;
    use std::time::Instant;

    #[test]
    fn bridge_arguments_per_host() {
        let (_dir, paths) = temp_paths();
        let ip = paths.instance("t1");
        let ip_agent = ip.agent_socket().to_string_lossy().into_owned();
        let ip_state = ip.agent_state().to_string_lossy().into_owned();
        let ip_control = ip.bridge_socket().to_string_lossy().into_owned();
        let head = vec![
            "bridge".to_string(),
            "--agent".into(),
            ip_agent,
            "--agent-state".into(),
            ip_state,
            "--control".into(),
            ip_control,
        ];
        assert_eq!(
            bridge_arguments(&ip, true, false, false, true, None),
            head,
            "the agent always, the pattern only with the camera"
        );
        let mut mac = head.clone();
        mac.extend(["--clipboard".into(), ip.clip_socket().to_string_lossy().into_owned()]);
        mac.extend([
            "--camera".into(),
            ip.camera_socket().to_string_lossy().into_owned(),
            "--camera-test-pattern".into(),
        ]);
        assert_eq!(bridge_arguments(&ip, false, true, true, true, None), mac, "omaf-runner: the old ports' sockets");
        let mut linux = head.clone();
        linux.extend(["--clipboard".into(), "--camera".into()]);
        assert_eq!(bridge_arguments(&ip, true, true, true, false, None), linux, "omaf bridge: switches");
        // MIDI (plan B161): the same on both hosts, with the VM's name for the host's "omaflake <VM>" pair
        let midi = ["--midi".to_string(), "--vm-name".into(), "t1".into()];
        for linux in [true, false] {
            let mut want = head.clone();
            want.extend(midi.clone());
            assert_eq!(bridge_arguments(&ip, linux, false, false, false, Some("t1")), want, "linux: {linux}");
        }
        let mut both = linux.clone();
        both.extend(midi);
        assert_eq!(bridge_arguments(&ip, true, true, true, false, Some("t1")), both, "after the other switches");
    }

    #[test]
    fn the_window_images_are_written_once() {
        let (_dir, paths) = temp_paths();
        for (file, data) in [(paths.dock_icon(), DOCK_ICON), (paths.loading_image(), LOADING_IMAGE)] {
            assert!(data.starts_with(b"\x89PNG"));
            assert!(write_asset(&file, data));
            assert_eq!(std::fs::read(&file).unwrap(), data);
            std::fs::write(&file, b"old").unwrap();
            assert!(write_asset(&file, data));
            assert_eq!(std::fs::read(&file).unwrap(), data);
        }
    }

    #[test]
    fn second_build_of_the_same_image_is_refused() {
        let (_t, p) = temp_paths();
        let file = p.images().join(".build-x.lock");
        {
            let first = FileLock::new(&file, vm_err!(codes::IN_USE, "busy"), false).unwrap();
            let refused = FileLock::new(&file, vm_err!(codes::IN_USE, "busy"), false).unwrap_err();
            assert_eq!((refused.message(), refused.code()), ("busy", Some(codes::IN_USE)));
            drop(first);
        }
        // Free again after the first is gone – within a moment (a process another test starts at the same time may
        // hold a copy of the descriptor until its exec closes it, plan B106)
        let deadline = Instant::now() + Duration::from_secs(1);
        let again = loop {
            match FileLock::new(&file, vm_err!(codes::IN_USE, "busy"), false) {
                Ok(l) => break l,
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => panic!("{e}"),
            }
        };
        drop(again);
    }

    /// A refused lock must not touch the holder's lock file (plan B104: its deinit used to unlink it)
    #[test]
    fn refused_lock_keeps_the_holders_file() {
        let (_t, p) = temp_paths();
        let file = p.images().join(".build-y.lock");
        let holder = FileLock::new(&file, vm_err!(codes::IN_USE, "busy"), true).unwrap();
        assert!(FileLock::new(&file, vm_err!(codes::IN_USE, "busy"), true).is_err());
        assert!(file.exists());
        drop(holder);
        assert!(!file.exists());
    }

    use omaflake_core::testing::config;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    /// A fake QEMU installation for this host's architecture: bin/qemu-system-<arch> (a script answering `-device help`),
    /// bin/qemu-img and share/qemu/edk2-<arch>-code.fd (x86_64: and edk2-i386-vars.fd)
    fn fake_qemu(root: &Path, guest_owner: bool, firmware: bool) -> PathBuf {
        let arch = QemuRuntime::host_arch();
        let bin = root.join("qemu/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let qemu = bin.join(arch.qemu_binary());
        let marker = if guest_owner { "# guest_owner_uid" } else { "" };
        std::fs::write(&qemu, format!("#!/bin/sh\necho 'name \"virtio-gpu-gl-pci\", bus PCI'\n{marker}\n")).unwrap();
        std::fs::set_permissions(&qemu, std::fs::Permissions::from_mode(0o755)).unwrap();
        let img = bin.join("qemu-img");
        std::fs::write(&img, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&img, std::fs::Permissions::from_mode(0o755)).unwrap();
        if firmware {
            let share = root.join("qemu/share/qemu");
            std::fs::create_dir_all(&share).unwrap();
            std::fs::write(share.join(format!("edk2-{}-code.fd", arch.as_str())), "").unwrap();
            std::fs::write(share.join("edk2-i386-vars.fd"), "vars").unwrap();
        }
        qemu
    }

    #[test]
    fn locates_qemu_firmware_and_qemu_img() {
        if std::env::var("VM_QEMU").is_ok() {
            return; // the environment wins over config.json
        }
        let (_t, p) = temp_paths();
        let qemu = fake_qemu(&p.root, false, true);
        Settings { qemu: Some(qemu.to_string_lossy().into_owned()), ..Default::default() }.save(&p).unwrap();
        let (rt, img) = QemuRuntime::locate(&p).unwrap();
        assert_eq!(rt.qemu, qemu.to_string_lossy());
        let bin = resolve_symlinks(&qemu).parent().unwrap().to_path_buf();
        assert_eq!(img, bin.join("qemu-img").to_string_lossy());
        let share = bin.parent().unwrap().join("share/qemu");
        let arch = QemuRuntime::host_arch();
        assert_eq!(rt.firmware, share.join(format!("edk2-{}-code.fd", arch.as_str())).to_string_lossy());
        // x86_64's OVMF comes with the template of its variable store; aarch64's edk2 takes a blank one
        let vars = (arch == Arch::X86_64).then(|| share.join("edk2-i386-vars.fd").to_string_lossy().into_owned());
        assert_eq!(rt.firmware_vars, vars);

        let (_t, p) = temp_paths();
        let qemu = fake_qemu(&p.root, false, false);
        Settings { qemu: Some(qemu.to_string_lossy().into_owned()), ..Default::default() }.save(&p).unwrap();
        let e = QemuRuntime::locate(&p).unwrap_err();
        assert!(e.message().starts_with("UEFI firmware not found: "), "{e}");
        assert_eq!(e.code(), Some(codes::PREREQUISITE));
    }

    /// x86_64's variable store is the firmware's template; a new instance's blank one is replaced, a used one kept
    #[test]
    fn efivars_from_the_template() {
        let d = tempfile::tempdir().unwrap();
        let template = d.path().join("edk2-i386-vars.fd");
        std::fs::write(&template, b"OVMF vars").unwrap();
        std::fs::set_permissions(&template, std::fs::Permissions::from_mode(0o444)).unwrap();
        let efivars = d.path().join("efivars.fd");
        std::fs::File::create(&efivars).unwrap().set_len(64 << 20).unwrap();
        prepare_efivars(&efivars, &template).unwrap();
        assert_eq!(std::fs::read(&efivars).unwrap(), b"OVMF vars");
        assert_eq!(std::fs::metadata(&efivars).unwrap().permissions().mode() & 0o777, 0o644);
        // what the firmware stored stays
        std::fs::write(&efivars, b"OVMF VARS").unwrap();
        prepare_efivars(&efivars, &template).unwrap();
        assert_eq!(std::fs::read(&efivars).unwrap(), b"OVMF VARS");
    }

    #[test]
    fn mac_target_is_fixed() {
        let (_t, p) = temp_paths();
        let rt = QemuRuntime::new(p, "/nonexistent/qemu-system-aarch64", "/fw.fd");
        if cfg!(target_os = "macos") {
            assert_eq!(rt.target("aarch64-linux"), Target::MAC);
        } else {
            let t = rt.target("x86_64-linux");
            assert_eq!((t.arch, t.ui), (Arch::X86_64, crate::qemu_command::Ui::Gtk));
            assert_eq!(t.audio, None, "no QEMU, so no sound driver");
        }
    }

    /// Without a chosen QEMU the first with 3D wins (omaflake's in the Nix profile over Homebrew's earlier on PATH)
    #[test]
    fn the_qemu_with_3d_wins() {
        let found =
            ["/opt/homebrew/bin/qemu-system-aarch64".to_string(), "/u/.nix-profile/bin/qemu-system-aarch64".into()];
        let gl = |q: &str| q.contains(".nix-profile");
        assert_eq!(QemuRuntime::choose(&found, &gl).unwrap(), found[1]);
        assert_eq!(QemuRuntime::choose(&found, &|_| false).unwrap(), found[0], "none with 3D: the first");
        assert_eq!(QemuRuntime::choose(&[], &gl), None);
    }

    #[test]
    fn capabilities_of_the_binary() {
        let (_t, p) = temp_paths();
        let with = fake_qemu(&p.root, true, true);
        let caps = QemuRuntime::new(p.clone(), &with.to_string_lossy(), "/fw.fd").capabilities();
        assert_eq!(caps, QemuCapabilities { gl: true, guest_owner: true, loading_image: false, displays: false });
        let (_t, p) = temp_paths();
        let without = fake_qemu(&p.root, false, true);
        let caps = QemuRuntime::new(p.clone(), &without.to_string_lossy(), "/fw.fd").capabilities();
        assert_eq!(caps, QemuCapabilities { gl: true, guest_owner: false, loading_image: false, displays: false });
        let caps = QemuRuntime::new(p.clone(), "/nonexistent/qemu", "/fw.fd").capabilities();
        assert_eq!(caps, QemuCapabilities::default());
    }

    /// The Doctor tells an omaflake QEMU from before patchset 6 (no loading image) and offers its update (plan B155)
    #[cfg(target_os = "macos")]
    #[test]
    fn doctor_offers_an_update_of_an_older_omaflake_qemu() {
        if std::env::var("VM_QEMU").is_ok() {
            return; // the environment wins over config.json
        }
        let (_t, p) = temp_paths();
        let qemu = fake_qemu(&p.root, true, true);
        Settings { qemu: Some(qemu.to_string_lossy().into_owned()), ..Default::default() }.save(&p).unwrap();
        let old = Prerequisites::new(p.clone()).qemu();
        assert_eq!(old.status, omaflake_core::models::PrerequisiteStatus::Limited);
        assert!(old.detail.ends_with("(3D, older patchset)"), "{}", old.detail);
        assert_eq!(old.install.as_deref(), Some(crate::prerequisites::Prerequisites::UPGRADE_QEMU));
        assert!(crate::prerequisites::Prerequisites::UPGRADE_QEMU.contains(concat!(
            "omaflake/v",
            env!("CARGO_PKG_VERSION"),
            "#qemu"
        )));

        let mut text = std::fs::read_to_string(&qemu).unwrap();
        text.push_str("# OMAFLAKE_LOADING_IMAGE\n");
        std::fs::write(&qemu, &text).unwrap();
        assert!(QemuRuntime::new(p.clone(), &qemu.to_string_lossy(), "/fw.fd").capabilities().loading_image);
        // Patchset 6: the loading image, but no display windows (plan B171) – still an update
        let six = Prerequisites::new(p.clone()).qemu();
        assert_eq!(six.status, omaflake_core::models::PrerequisiteStatus::Limited);
        assert!(six.detail.ends_with("(3D, older patchset)"), "{}", six.detail);
        assert!(six.hint.contains("further displays"), "{}", six.hint);

        text.push_str("# cocoa-display-gl\n");
        std::fs::write(&qemu, text).unwrap();
        assert!(QemuRuntime::new(p.clone(), &qemu.to_string_lossy(), "/fw.fd").capabilities().displays);
        let current = Prerequisites::new(p).qemu();
        assert_eq!((current.status, current.install), (omaflake_core::models::PrerequisiteStatus::Ok, None));
        assert!(current.detail.ends_with(" (3D)"), "{}", current.detail);
    }

    /// A pid file of a process that is not QEMU (this test) counts as stopped (PID reuse)
    #[test]
    fn status_needs_a_qemu_process() {
        let (_t, p) = temp_paths();
        let rt = QemuRuntime::new(p.clone(), "qemu-system-aarch64", "/fw.fd");
        assert_eq!(rt.status("t1"), VmStatus::Stopped);
        let ip = p.instance("t1");
        std::fs::create_dir_all(&ip.run).unwrap();
        std::fs::write(ip.pid_file(), format!("{}\n", std::process::id())).unwrap();
        assert_eq!(rt.pid("t1"), None);
        assert_eq!(rt.status("t1"), VmStatus::Stopped);
        assert_eq!(rt.stop("t1", Duration::from_secs(1)).unwrap(), StopResult::AlreadyStopped);
        // The agent's report counts only while the VM runs
        AgentState::default().save(&ip.agent_state()).unwrap();
        assert_eq!(rt.agent_state("t1"), None);
        let mut c = config("t1");
        c.network = NetworkMode::None;
        assert_eq!(rt.wait_for_ready(&c, Duration::from_secs(5)), None);
    }

    #[test]
    fn ssh_banner_means_ready() {
        let (_t, p) = temp_paths();
        let rt = QemuRuntime::new(p.clone(), "qemu-system-aarch64", "/fw.fd");
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = config("t1");
        c.ssh_port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut conn, _) = l.accept().unwrap();
                let _ = conn.write_all(b"SSH-2.0-OpenSSH_10.0\r\n");
            }
        });
        assert!(rt.wait_for_ssh(&c, Duration::from_secs(5)));
        assert_eq!(rt.wait_for_ready(&c, Duration::from_secs(5)), Some(Readiness::Ssh));
        t.join().unwrap();
    }

    #[test]
    fn main_display_from_system_profiler() {
        let json = br#"{"SPDisplaysDataType":[{"_name":"Apple M1 Max","spdisplays_ndrvs":[
            {"_name":"Color LCD","_spdisplays_pixels":"3024 x 1964","_spdisplays_resolution":"1512 x 982 @ 120.00Hz"},
            {"_name":"5K","_spdisplays_pixels":"5120 x 2880","_spdisplays_resolution":"2560 x 1440 @ 60.00Hz",
             "spdisplays_main":"spdisplays_yes"}]}]}"#;
        let screen = main_display(json).unwrap();
        assert_eq!(screen, Screen { pixels: (5120, 2880), points: Some((2560, 1440)) });
        assert_eq!(screen.initial_resolution(), Some((3840, 2160)));
        // Without a main display the first one; its Retina factor gives Swift's result
        let first = main_display(&String::from_utf8_lossy(json).replace("spdisplays_main", "x").into_bytes()).unwrap();
        assert_eq!(first.initial_resolution(), Some((2240, 1260)));
        assert_eq!(main_display(br#"{"SPDisplaysDataType":[{"_name":"no display"}]}"#), None);
        assert_eq!(main_display(b"not json"), None);
    }

    #[test]
    fn screen_size_from_the_ui() {
        // Pixels only: computed on whole pixels
        let s = Screen { pixels: (3840, 2160), points: None };
        assert_eq!(s.initial_resolution(), Some((2880, 1620)));
        assert_eq!(Screen { pixels: (0, 0), points: None }.initial_resolution(), None);
        set_main_screen_resolution(3840, 2160);
        assert_eq!(QemuRuntime::main_screen_resolution(), Some((2880, 1620)));
        set_main_screen_resolution(0, 0);
        assert_eq!(QemuRuntime::main_screen_resolution(), None);
    }

    #[test]
    fn instance_lock_and_tail() {
        let (_t, p) = temp_paths();
        let ip = p.instance("a");
        let l = InstanceLock::new(&ip).unwrap();
        assert_eq!(InstanceLock::new(&ip).unwrap_err().message(), "Instance is currently busy (locked)");
        drop(l);
        let log = p.root.join("x.log");
        std::fs::write(&log, "1\n2\n3\n").unwrap();
        assert_eq!(tail(&log, 2), "3\n");
        assert_eq!(tail(&log, 10), "1\n2\n3\n");
        assert_eq!(tail(&p.root.join("missing"), 3), "");
    }
}
