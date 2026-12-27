// SPDX-License-Identifier: AGPL-3.0-or-later
//! `omaf serve --socket` and `omaf service …` (plan B120, docs/api.md §1, docs/cli.md): the core service as a user
//! agent (macOS: launchd, `~/Library/LaunchAgents/app.omaflake.serve.plist`; Linux: systemd, `~/.config/systemd/user/
//! omaflake.service`), and how a client finds it – started on demand when it does not run.
//!
//! On demand: the installed agent is started (`launchctl kickstart`, `systemctl --user start`); without one – or with
//! `VM_HOME` set, which the agent does not serve – `omaf serve --socket --idle-exit 300` is started on its own (its own
//! session, setsid), and it ends five minutes after its last client and job. Updating: a client newer than the
//! service asks it to restart (`service.restart`, it ends once no job runs) and starts the new one, when that start
//! would run this omaf (no agent, or an agent of this omaf).

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use omaflake_client::client::Client;
use omaflake_client::types::{CoreIdentity, InitializeResult, JobDto};
use omaflake_core::{Error, Result};
use omaflake_service::core_identity;
use omaflake_service::service::{self, Options, is_newer, socket_path};
use omaflake_vm::Paths;
use omaflake_vm::platform::home_dir;
use serde_json::{Value, json};

use crate::cli::{Serve, ServiceCommand};
use crate::tty::Interrupts;
use crate::util::Outcome;

/// launchd's label of the agent
pub const LABEL: &str = "app.omaflake.serve";
/// systemd's name of the unit
pub const UNIT: &str = "omaflake.service";
/// A service started on demand ends this long after its last client and job
pub const IDLE_EXIT: u64 = 300;
/// How long a client waits for a service it started
const START_WAIT: Duration = Duration::from_secs(10);
/// How long a restart (`service.restart` without jobs) may take
const STOP_WAIT: Duration = Duration::from_secs(10);
/// How long a client waits for an outdated service to finish its jobs before it uses it as it is (plan B165)
const HANDOVER_WAIT: Duration = Duration::from_secs(60);

/// `omaf serve [--socket[=<path>]] [--idle-exit <secs>]`
pub fn serve(a: &Serve) -> Outcome {
    let Some(socket) = &a.socket else {
        return Ok(omaflake_service::serve_stdio()?);
    };
    let options = Options { socket: socket.clone(), idle_exit: a.idle_exit.map(Duration::from_secs) };
    match service::serve_socket(options) {
        Ok(_) => Ok(()),
        // Another service has the socket: nothing to do (exit 0 – launchd/systemd must not try again and again)
        Err(e) if service::already_running(&e) => {
            eprintln!("omaf serve: {e}");
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

pub fn run(command: &ServiceCommand) -> Outcome {
    let paths = Paths::standard();
    match command {
        ServiceCommand::Install => install(&paths),
        ServiceCommand::Uninstall => uninstall(),
        ServiceCommand::Status { json } => status(&paths, *json),
        ServiceCommand::Start { json } => {
            let running = ensure_running(&paths)?;
            if *json {
                println!("{}", running.json());
            } else if running.started {
                println!("Service started on {} (omaf {})", running.socket.display(), running.version);
            } else {
                println!("Service runs on {} (omaf {})", running.socket.display(), running.version);
            }
            Ok(())
        }
        ServiceCommand::Stop => stop(&paths),
    }
}

// MARK: Finding and starting the service

/// A service that answers
pub struct Running {
    pub client: Client,
    pub socket: PathBuf,
    pub version: String,
    /// This call started it
    pub started: bool,
}

impl Running {
    fn json(&self) -> Value {
        json!({"socket": self.socket, "version": self.version, "started": self.started})
    }
}

/// Connects and initializes when the service runs; None when it does not
pub fn connect(socket: &Path) -> Option<(Client, InitializeResult)> {
    let client = Client::connect(socket).ok()?;
    let init = client.initialize("omaf").ok()?;
    Some((client, init))
}

/// Why a running service should give way to this omaf: it is older (api.md §1), or another core of a version that is
/// not newer (plan B165: an app replaced in place keeps its version) – None when it stays. A service newer than this
/// omaf stays (an old `omaf` must not take an update back); so does one whose restart would not bring this omaf.
fn replaced_because(init: &InitializeResult, this: Option<&CoreIdentity>) -> Option<Replace> {
    if is_newer(omaflake_vm::VERSION, &init.omaf_version) {
        return Some(Replace::Older);
    }
    let other_core = matches!((&init.core, this), (Some(theirs), Some(ours)) if theirs != ours);
    (other_core && !is_newer(&init.omaf_version, omaflake_vm::VERSION)).then_some(Replace::OtherCore)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Replace {
    Older,
    OtherCore,
}

/// The service of `paths`, started when it does not run; one that `replaced_because` names is asked to end
/// (`service.restart`) and replaced once it did (waiting up to a minute for its jobs) – when the restart brings
/// this omaf
pub fn ensure_running(paths: &Paths) -> Result<Running> {
    let socket = socket_path(paths);
    if let Some((client, init)) = connect(&socket) {
        let version = init.omaf_version.clone();
        let Some(why) =
            replaced_because(&init, core_identity::current().as_ref()).filter(|_| restart_brings_this_omaf())
        else {
            return Ok(Running { client, socket, version, started: false });
        };
        let jobs = client.call("service.restart", Value::Null).ok().and_then(|v| v["jobs"].as_u64()).unwrap_or(1);
        let wait = if jobs > 0 {
            match why {
                Replace::Older => eprintln!(
                    "omaf: the service (omaf {version}) finishes {jobs} job(s), then omaf {} takes over – waiting up to {} s",
                    omaflake_vm::VERSION,
                    HANDOVER_WAIT.as_secs()
                ),
                Replace::OtherCore => eprintln!(
                    "omaf: an older omaflake core is still running ({}) – it finishes {jobs} job(s), then this one takes \
                     over; waiting up to {} s",
                    init.core.as_ref().map(|c| c.executable.as_str()).unwrap_or("?"),
                    HANDOVER_WAIT.as_secs()
                ),
            }
            HANDOVER_WAIT
        } else {
            STOP_WAIT
        };
        drop(client);
        let end = Instant::now() + wait;
        while service::is_running(&socket) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
        }
        if service::is_running(&socket) {
            // Its jobs take longer: it is the one to use until they are done (it ends after them on its own)
            eprintln!("omaf: the running service is still busy – using it until its jobs are done");
            let (client, init) = connect(&socket).ok_or_else(|| Error::new("The service went away"))?;
            return Ok(Running { client, socket, version: init.omaf_version, started: false });
        }
    }
    start(paths)?;
    let end = Instant::now() + START_WAIT;
    loop {
        if let Some((client, init)) = connect(&socket) {
            return Ok(Running { client, socket, version: init.omaf_version, started: true });
        }
        if Instant::now() >= end {
            return Err(Error::new(format!(
                "The service did not start on {} – see {}",
                socket.display(),
                log_hint(paths).display()
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The service of `paths` when one runs – replaced first when `ensure_running` would replace it; None when none runs
pub fn connect_running(paths: &Paths) -> Option<Running> {
    let socket = socket_path(paths);
    let (client, init) = connect(&socket)?;
    if replaced_because(&init, core_identity::current().as_ref()).is_some() && restart_brings_this_omaf() {
        drop(client);
        return ensure_running(paths).ok();
    }
    Some(Running { client, socket, version: init.omaf_version, started: false })
}

/// A service on a socket of the caller's choice (`omaf call --socket=<path>`): used as it is – it is not ours to
/// restart –, with a warning when it runs another core (plan B165)
pub fn connect_at(socket: &Path) -> Option<Client> {
    let (client, init) = connect(socket)?;
    if replaced_because(&init, core_identity::current().as_ref()).is_some() {
        eprintln!(
            "omaf: the service on {} runs another omaflake core ({}, omaf {}) – `omaf service stop` ends it once its \
             jobs are done",
            socket.display(),
            init.core.as_ref().map(|c| c.executable.as_str()).unwrap_or("?"),
            init.omaf_version
        );
    }
    Some(client)
}

/// The installed agent serves the standard data folder – not one of `VM_HOME`
fn agent_usable() -> bool {
    std::env::var_os("VM_HOME").is_none_or(|v| v.is_empty()) && agent_file().exists()
}

/// A restart starts this omaf again: no agent (this omaf starts it), or the agent runs this omaf
fn restart_brings_this_omaf() -> bool {
    if !agent_usable() {
        return true;
    }
    let installed = std::fs::read_to_string(agent_file()).ok().and_then(|text| installed_program(&text));
    installed.is_some_and(|p| Some(p) == this_omaf().ok())
}

/// Starts the service: the agent if installed (and usable), else `omaf serve --socket --idle-exit 300` on its own
fn start(paths: &Paths) -> Result<()> {
    if agent_usable() {
        let ok = if cfg!(target_os = "macos") {
            quiet("launchctl", &["kickstart", &format!("gui/{}/{LABEL}", uid())])
        } else {
            quiet("systemctl", &["--user", "start", UNIT])
        };
        if ok {
            return Ok(());
        }
        eprintln!("omaf: the installed service did not start – starting one on its own");
    }
    let log = paths.logs().join("service.log");
    let _ = std::fs::create_dir_all(paths.logs());
    let err = std::fs::OpenOptions::new().create(true).append(true).open(&log)?;
    let mut cmd = Command::new(this_omaf()?);
    cmd.args(["serve", "--socket", "--idle-exit", &IDLE_EXIT.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(err);
    // SAFETY: setsid is async-signal-safe; the child leaves this terminal's session (Ctrl-C here does not reach it)
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().map_err(|e| Error::from(e).context("omaf serve --socket: "))?;
    Ok(())
}

fn log_hint(paths: &Paths) -> PathBuf {
    if agent_usable() && cfg!(target_os = "macos") { launchd_log() } else { paths.logs().join("service.log") }
}

/// This omaf (the agent and a service started on demand run it)
fn this_omaf() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    Ok(exe.canonicalize().unwrap_or(exe))
}

fn uid() -> u32 {
    // SAFETY: getuid cannot fail
    unsafe { libc::getuid() }
}

/// Runs a tool, its output thrown away; true when it succeeded
fn quiet(tool: &str, args: &[&str]) -> bool {
    Command::new(tool)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Runs a tool; its error output is the error
fn checked(tool: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(tool).args(args).stdin(Stdio::null()).output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(Error::new(format!("{tool} {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim())))
}

/// Follows a job of the service until it ended: its log lines go to `on_lines`; Ctrl-C cancels it (`jobs.cancel`)
/// and waits for its end
pub fn follow(client: &Client, job: &Value, on_lines: &mut dyn FnMut(&[String])) -> Result<JobDto> {
    let id = job["id"].as_str().ok_or_else(|| Error::new("The service answered without a job"))?.to_string();
    let interrupted = Arc::new(AtomicBool::new(false));
    let interrupts = {
        let flag = interrupted.clone();
        let cancellable = job["cancellable"] != json!(false);
        Interrupts::handle(move || {
            // The job's log says "Cancelling …" itself – one that cannot be stopped midway (an import, an export, an
            // install) goes on in the service, and this command waits for it
            if !cancellable && !flag.load(Ordering::SeqCst) {
                eprintln!("omaf: this cannot be cancelled midway – waiting for it to end");
            }
            flag.store(true, Ordering::SeqCst)
        })?
    };
    let flag = interrupted.clone();
    let ended = client.follow_job(&id, 0, on_lines, &move || flag.load(Ordering::SeqCst));
    drop(interrupts);
    Ok(ended?)
}

/// Is this answer a job (the methods of api.md §5 answer with one)?
pub fn is_job(v: &Value) -> bool {
    v["id"].is_string() && v["kind"].is_string() && v["state"].is_string() && v.get("logLines").is_some()
}

// MARK: How the commands change state

/// This process's connection to the service of the standard data folder (the one of `VM_HOME` when that is set),
/// made at the first call – the service is started when it does not run
fn client() -> Result<&'static Client> {
    static CLIENT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = ensure_running(&Paths::standard())?.client;
    Ok(CLIENT.get_or_init(|| client))
}

/// One request to the core service – how every command changes state (docs/cli.md): the same write path as the app
/// and `omaf ui`, under the service's locks. The service is started when it does not run.
pub fn rpc(method: &str, params: Value) -> Result<Value> {
    Ok(client()?.call(method, params)?)
}

/// `rpc` with the answer as one of the API's types (omaflake-core)
pub fn rpc_as<T: serde::de::DeserializeOwned>(method: &str, params: Value) -> Result<T> {
    serde_json::from_value(rpc(method, params)?)
        .map_err(|e| Error::new(format!("The service's answer to {method}: {e}")))
}

/// `rpc` for a method that removes something, then `done`; what the service has to say beside it goes to stderr
pub fn remove(method: &str, params: Value, done: &str) -> Result<()> {
    let answer = rpc(method, params)?;
    println!("{done}");
    if let Some(note) = answer["note"].as_str() {
        eprintln!("{note}");
    }
    Ok(())
}

/// `rpc` for a method that starts a job: followed to its end, its log lines given to `on_lines` as they come;
/// Ctrl-C cancels the job and waits for its end. The ended job is the answer – `finished` reads it.
pub fn rpc_job(method: &str, params: Value, on_lines: &mut dyn FnMut(&[String])) -> Result<JobDto> {
    let client = client()?;
    // The jobs' events wake the follower at once (without them it looks twice a second)
    static SUBSCRIBED: std::sync::Once = std::sync::Once::new();
    SUBSCRIBED.call_once(|| {
        let _ = client.call("events.subscribe", json!({"topics": ["jobs"]}));
    });
    let job = client.call(method, params)?;
    follow(client, &job, on_lines)
}

/// An ended job's result – or why there is none: cancelled ("<what> cancelled"), or its error ("<what> failed"
/// when it gave none)
pub fn finished(job: JobDto, what: &str) -> Result<Value> {
    match job.state {
        omaflake_client::types::JobState::Finished => Ok(job.result.unwrap_or_default()),
        omaflake_client::types::JobState::Cancelled => {
            Err(Error::with_code(omaflake_client::codes::CANCELLED, format!("{what} cancelled")))
        }
        _ => Err(Error::new(job.error.unwrap_or_else(|| format!("{what} failed")))),
    }
}

/// `finished` with the result as one of the API's types
pub fn finished_as<T: serde::de::DeserializeOwned>(job: JobDto, what: &str) -> Result<T> {
    serde_json::from_value(finished(job, what)?).map_err(|e| Error::new(format!("The service's result: {e}")))
}

/// A job's log lines on stdout (what the command printed itself before)
pub fn to_stdout(lines: &[String]) {
    for line in lines {
        println!("{line}");
    }
    let _ = std::io::stdout().flush();
}

/// A job's log lines on stderr
pub fn to_stderr(lines: &[String]) {
    for line in lines {
        eprintln!("{line}");
    }
}

/// A job's log lines left out: the command says itself what was done
pub fn quiet_lines(_: &[String]) {}

// MARK: The agent

/// The agent's file: the launchd plist (macOS) or the systemd unit (Linux)
pub fn agent_file() -> PathBuf {
    if cfg!(target_os = "macos") {
        home_dir().join("Library/LaunchAgents").join(format!("{LABEL}.plist"))
    } else {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|c| !c.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".config"));
        config.join("systemd/user").join(UNIT)
    }
}

/// Where launchd writes the agent's diagnostics (outside the data folder, which may move)
fn launchd_log() -> PathBuf {
    home_dir().join("Library/Logs/omaflake/service.log")
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The launchd agent: started at login, again after a crash (not after a clean end – `service.restart`, `omaf
/// service stop`; then the next client starts it)
pub fn plist(omaf: &Path, log: &Path) -> String {
    let omaf = xml(&omaf.to_string_lossy());
    let log = xml(&log.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{omaf}</string>
		<string>serve</string>
		<string>--socket</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ProcessType</key>
	<string>Standard</string>
	<key>StandardErrorPath</key>
	<string>{log}</string>
</dict>
</plist>
"#
    )
}

/// systemd's quoting of one word of ExecStart (`%` and `$` are specifiers there)
fn systemd_word(s: &str) -> String {
    let s = s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$");
    format!("\"{s}\"")
}

/// The systemd user unit: started at login (default.target), again after a crash
pub fn unit(omaf: &Path) -> String {
    format!(
        "# Written by omaf service install – the omaflake core service (docs/api.md)\n\
         [Unit]\n\
         Description=omaflake core service (omaf serve --socket)\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={} serve --socket\n\
         Restart=on-failure\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        systemd_word(&omaf.to_string_lossy())
    )
}

/// The omaf an agent file runs (its first program argument)
fn installed_program(text: &str) -> Option<PathBuf> {
    if let Some(rest) = text.split("<key>ProgramArguments</key>").nth(1) {
        let start = rest.find("<string>")? + "<string>".len();
        let end = rest[start..].find("</string>")? + start;
        let raw = &rest[start..end];
        let path = raw.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
        return Some(PathBuf::from(path));
    }
    let line = text.lines().find_map(|l| l.strip_prefix("ExecStart="))?;
    let word = line.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(chars.next()?),
            '"' => break,
            _ => out.push(c),
        }
    }
    Some(PathBuf::from(out.replace("%%", "%").replace("$$", "$")))
}

fn install(paths: &Paths) -> Outcome {
    if std::env::var_os("VM_HOME").is_some_and(|v| !v.is_empty()) {
        return Err(
            Error::new("VM_HOME is set – the user agent serves the standard data folder; unset it to install").into()
        );
    }
    let omaf = this_omaf()?;
    let file = agent_file();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(Error::from)?;
    }
    // A service started on demand holds the socket: it hands over once its jobs are done
    let socket = socket_path(paths);
    if let Some((client, _)) = connect(&socket) {
        let jobs = client.call("service.restart", Value::Null).ok().and_then(|v| v["jobs"].as_u64()).unwrap_or(0);
        if jobs > 0 {
            println!(
                "The running service ends after its {jobs} job(s); the agent takes over then (at the next start)."
            );
        }
        drop(client);
        let end = Instant::now() + STOP_WAIT;
        while jobs == 0 && service::is_running(&socket) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    if cfg!(target_os = "macos") {
        std::fs::create_dir_all(launchd_log().parent().expect("a folder")).map_err(Error::from)?;
        write_file(&file, &plist(&omaf, &launchd_log()))?;
        let domain = format!("gui/{}", uid());
        // Loaded already (an older install): out first
        quiet("launchctl", &["bootout", &format!("{domain}/{LABEL}")]);
        checked("launchctl", &["bootstrap", &domain, &file.to_string_lossy()])?;
    } else {
        write_file(&file, &unit(&omaf))?;
        checked("systemctl", &["--user", "daemon-reload"])?;
        checked("systemctl", &["--user", "enable", "--now", UNIT])?;
    }
    println!("Installed {} – the service starts at login and runs {}", file.display(), omaf.display());
    Ok(())
}

fn write_file(file: &Path, text: &str) -> Result<()> {
    let mut f = std::fs::File::create(file).map_err(|e| Error::from(e).context(format!("{}: ", file.display())))?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

fn uninstall() -> Outcome {
    let file = agent_file();
    if !file.exists() {
        println!("Not installed ({} does not exist)", file.display());
        return Ok(());
    }
    if cfg!(target_os = "macos") {
        // Stops it too; jobs still running are cancelled
        quiet("launchctl", &["bootout", &format!("gui/{}/{LABEL}", uid())]);
    } else {
        quiet("systemctl", &["--user", "disable", "--now", UNIT]);
    }
    std::fs::remove_file(&file).map_err(|e| Error::from(e).context(format!("{}: ", file.display())))?;
    if !cfg!(target_os = "macos") {
        quiet("systemctl", &["--user", "daemon-reload"]);
    }
    println!("Removed {} – clients start the service on their own when they need it", file.display());
    Ok(())
}

fn status(paths: &Paths, as_json: bool) -> Outcome {
    let socket = socket_path(paths);
    let file = agent_file();
    let installed = file.exists();
    let running = connect(&socket);
    let jobs = running.as_ref().and_then(|(c, _)| c.call("jobs.list", Value::Null).ok()).map(|list| {
        list.as_array()
            .map(|a| {
                a.iter().filter(|j| matches!(j["state"].as_str(), Some("queued" | "checking" | "running"))).count()
            })
            .unwrap_or(0)
    });
    if as_json {
        let v = json!({
            "installed": installed,
            "agentFile": file,
            "socket": socket,
            "running": running.is_some(),
            "version": running.as_ref().map(|(_, init)| init.omaf_version.clone()),
            "jobs": jobs,
        });
        println!("{}", super::pretty(&v));
        return Ok(());
    }
    println!("Agent:   {}", if installed { format!("installed ({})", file.display()) } else { "not installed".into() });
    println!("Socket:  {}", socket.display());
    match running {
        Some((_, init)) => {
            println!("Running: yes – omaf {}, {} job(s) waiting or running", init.omaf_version, jobs.unwrap_or(0));
            if let Some(core) = &init.core {
                println!("Core:    {}", core.executable);
            }
        }
        None => println!("Running: no"),
    }
    Ok(())
}

fn stop(paths: &Paths) -> Outcome {
    let socket = socket_path(paths);
    let Some((client, _)) = connect(&socket) else {
        println!("The service does not run");
        return Ok(());
    };
    let jobs = client.call("service.restart", Value::Null).map_err(Error::from)?["jobs"].as_u64().unwrap_or(0);
    drop(client);
    if jobs > 0 {
        println!("The service ends once its {jobs} job(s) are done");
        return Ok(());
    }
    let end = Instant::now() + STOP_WAIT;
    while service::is_running(&socket) {
        if Instant::now() >= end {
            return Err(Error::new("The service did not end").into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("Stopped");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init(version: &str, core: Option<CoreIdentity>) -> InitializeResult {
        InitializeResult {
            api_version: 1,
            omaf_version: version.into(),
            host: omaflake_client::types::Host { system: "aarch64-darwin".into(), os: "macOS".into() },
            data_folder: "/d".into(),
            config_file: "/d/config.json".into(),
            core,
        }
    }

    #[test]
    fn another_core_of_the_same_version_is_replaced() {
        let ours = core_identity::current().expect("this test's executable");
        let v = omaflake_vm::VERSION;
        assert_eq!(replaced_because(&init(v, Some(ours.clone())), Some(&ours)), None);
        let mut theirs = ours.clone();
        theirs.size += 1;
        assert_eq!(replaced_because(&init(v, Some(theirs.clone())), Some(&ours)), Some(Replace::OtherCore));
        // A service without `core` (older than B165) is replaced only for its version
        assert_eq!(replaced_because(&init(v, None), Some(&ours)), None);
        assert_eq!(replaced_because(&init("0.0.1", None), Some(&ours)), Some(Replace::Older));
        // A newer service stays, whatever its core
        assert_eq!(replaced_because(&init("999.0.0", Some(theirs)), Some(&ours)), None);
    }

    #[test]
    fn the_plist_runs_omaf_serve_on_the_socket() {
        let text = plist(Path::new("/Applications/omaflake & co.app/Contents/MacOS/omaf"), Path::new("/l/service.log"));
        assert!(text.contains("<string>app.omaflake.serve</string>"));
        assert!(text.contains("<string>/Applications/omaflake &amp; co.app/Contents/MacOS/omaf</string>"));
        assert!(text.contains("<string>serve</string>\n\t\t<string>--socket</string>"));
        assert!(text.contains("<key>SuccessfulExit</key>\n\t\t<false/>"));
        assert_eq!(
            installed_program(&text),
            Some(PathBuf::from("/Applications/omaflake & co.app/Contents/MacOS/omaf"))
        );
        // The system's own check, where there is one
        if Path::new("/usr/bin/plutil").exists() {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("app.omaflake.serve.plist");
            std::fs::write(&file, &text).unwrap();
            let out = Command::new("/usr/bin/plutil").arg("-lint").arg(&file).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        }
    }

    #[test]
    fn the_unit_runs_omaf_serve_on_the_socket() {
        let text = unit(Path::new("/opt/my omaf/100%/omaf"));
        assert!(text.contains("ExecStart=\"/opt/my omaf/100%%/omaf\" serve --socket\n"));
        assert!(text.contains("Restart=on-failure") && text.contains("WantedBy=default.target"));
        assert_eq!(installed_program(&text), Some(PathBuf::from("/opt/my omaf/100%/omaf")));
        assert_eq!(installed_program("nothing"), None);
    }

    #[test]
    fn the_agent_file_has_its_place() {
        let file = agent_file();
        if cfg!(target_os = "macos") {
            assert!(file.ends_with("Library/LaunchAgents/app.omaflake.serve.plist"));
        } else {
            assert!(file.ends_with("systemd/user/omaflake.service"));
        }
    }
}
