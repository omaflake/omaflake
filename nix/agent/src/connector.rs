// SPDX-License-Identifier: AGPL-3.0-or-later
//! The connect daemon (`omaflake-agent connect-daemon`, plan B193): in macOS guests the agent runs in the user's
//! session, started over SSH (B194), and macOS's local network privacy refuses its connections to the other VMs of
//! omaflake's networks ("No route to host") – it judges a program by its responsible process, which for the agent is
//! the ended SSH session, and a program without a bundle ID cannot be asked for. Daemons launchd starts as root are
//! not subject to it, so a launch daemon makes the connection and hands the connected socket to the agent over a Unix
//! socket (SCM_RIGHTS); the agent then passes the bytes itself, as before.
//!
//! The daemon connects only to addresses of omaflake's networks (10.231.0.0/16 – `omaf networks create`), nothing
//! else: it gives a local program no more than a route into those networks. Where its socket is missing (NixOS
//! guests, older images) the agent connects itself.

use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

/// The daemon's socket (root's /var/run; open to every local user – see `allowed`)
pub const SOCKET: &str = "/var/run/omaflake-connect.sock";

/// The longest request: "<host>:<port>\n"
const MAX_REQUEST: usize = 300;

fn log(msg: &str) {
    eprintln!("omaflake-agent connect-daemon: {msg}");
}

/// Addresses of omaflake's networks between VMs: 10.231.<n>.0/24
pub fn allowed(addr: &SocketAddr) -> bool {
    match addr.ip() {
        IpAddr::V4(v) => {
            let o = v.octets();
            o[0] == 10 && o[1] == 231
        }
        IpAddr::V6(_) => false,
    }
}

/// The daemon: serves SOCKET until it is stopped
pub fn run() {
    let _ = std::fs::remove_file(SOCKET);
    let listener = match UnixListener::bind(SOCKET) {
        Ok(l) => l,
        Err(e) => {
            log(&format!("{SOCKET}: {e}"));
            std::process::exit(1);
        }
    };
    if let Err(e) = std::fs::set_permissions(SOCKET, std::fs::Permissions::from_mode(0o666)) {
        log(&format!("{SOCKET}: {e}"));
    }
    log("listening");
    for client in listener.incoming().flatten() {
        std::thread::spawn(move || handle(client, allowed, &crate::forward::RETRIES));
    }
}

/// One request: reads "<host>:<port>\n", connects if `allow` says so and sends the socket back – or a line
/// "error: …" without one
fn handle(mut client: UnixStream, allow: fn(&SocketAddr) -> bool, waits: &[Duration]) {
    let _ = client.set_read_timeout(Some(Duration::from_secs(5)));
    let answer = request(&mut client).and_then(|to| {
        let addr = to.to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or_else(|| format!("{to}: no address"))?;
        if !allow(&addr) {
            return Err(format!("{to}: not an address of omaflake's networks"));
        }
        crate::forward::connect(&addr.to_string(), waits).map_err(|e| format!("{to}: {e}"))
    });
    let sent = match answer {
        Ok(stream) => send_fd(&client, stream.as_raw_fd()),
        Err(e) => client.write_all(format!("error: {e}\n").as_bytes()),
    };
    if let Err(e) = sent {
        log(&format!("answering: {e}"));
    }
}

fn request(client: &mut UnixStream) -> Result<String, String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while line.len() < MAX_REQUEST {
        match client.read(&mut byte) {
            Ok(0) => break,
            Ok(_) if byte[0] == b'\n' => return String::from_utf8(line).map_err(|_| "not UTF-8".to_string()),
            Ok(_) => line.push(byte[0]),
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("no request".to_string())
}

/// The agent's side: a connection to `to` made by the daemon – None when there is no daemon here
pub fn connect_via_daemon(to: &str) -> Option<io::Result<TcpStream>> {
    connect_via(SOCKET, to)
}

fn connect_via(socket: &str, to: &str) -> Option<io::Result<TcpStream>> {
    let mut s = UnixStream::connect(socket).ok()?;
    Some((|| {
        // The daemon tries a target for about 8 s (forward::RETRIES)
        s.set_read_timeout(Some(Duration::from_secs(30)))?;
        s.write_all(format!("{to}\n").as_bytes())?;
        recv_fd(&s).map(TcpStream::from)
    })())
}

/// Room for one descriptor's control message (CMSG_SPACE of an int is 16 bytes on macOS, 24 on Linux)
type ControlBuffer = [u64; 8];

fn control_space() -> usize {
    // SAFETY: CMSG_SPACE only computes a size
    unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) as usize }
}

/// Sends `fd` with one byte "o" (SCM_RIGHTS)
fn send_fd(socket: &UnixStream, fd: RawFd) -> io::Result<()> {
    let mut byte = *b"o";
    let mut iov = libc::iovec { iov_base: byte.as_mut_ptr().cast(), iov_len: 1 };
    let mut control: ControlBuffer = [0; 8];
    // SAFETY: an all-zero msghdr is valid; its pointers are set below to buffers that outlive sendmsg
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = control_space() as _;
    // SAFETY: the control buffer is large enough and aligned for one cmsghdr with an int (ControlBuffer); CMSG_DATA
    // points into it, written unaligned
    unsafe {
        let c = libc::CMSG_FIRSTHDR(&msg);
        if c.is_null() {
            return Err(io::Error::other("no room for the descriptor"));
        }
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as _;
        std::ptr::write_unaligned(libc::CMSG_DATA(c).cast::<RawFd>(), fd);
    }
    // SAFETY: msg and the buffers it points to are valid for the call
    if unsafe { libc::sendmsg(socket.as_raw_fd(), &msg, 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Receives a descriptor sent by `send_fd` – or the daemon's "error: …" line as the error
fn recv_fd(socket: &UnixStream) -> io::Result<OwnedFd> {
    let mut data = [0u8; 512];
    let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
    let mut control: ControlBuffer = [0; 8];
    // SAFETY: as in send_fd
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = control_space() as _;
    // SAFETY: msg and the buffers it points to are valid for the call
    let n = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut msg, 0) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CMSG_FIRSTHDR reads msg_control/msg_controllen as recvmsg left them; the data is read unaligned
    let fd = unsafe {
        let c = libc::CMSG_FIRSTHDR(&msg);
        (!c.is_null() && (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS)
            .then(|| std::ptr::read_unaligned(libc::CMSG_DATA(c).cast::<RawFd>()))
    };
    match fd {
        // SAFETY: the kernel made this descriptor for this process; nothing else owns it
        Some(fd) if fd >= 0 => Ok(unsafe { OwnedFd::from_raw_fd(fd) }),
        _ => {
            let text = String::from_utf8_lossy(&data[..n as usize]);
            let text = text.trim().trim_start_matches("error: ");
            Err(io::Error::other(if text.is_empty() { "the connect daemon gave no answer" } else { text }.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn only_omaflake_networks_are_allowed() {
        assert!(allowed(&"10.231.1.10:22".parse().unwrap()));
        assert!(!allowed(&"10.232.1.10:22".parse().unwrap()));
        assert!(!allowed(&"127.0.0.1:22".parse().unwrap()));
        assert!(!allowed(&"192.168.64.2:22".parse().unwrap()));
        assert!(!allowed(&"[::1]:22".parse().unwrap()));
    }

    fn daemon(allow: fn(&SocketAddr) -> bool) -> (tempdir::Dir, String) {
        let dir = tempdir::Dir::new();
        let socket = dir.0.join("connect.sock").to_string_lossy().into_owned();
        let listener = UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || {
            for c in listener.incoming().flatten() {
                std::thread::spawn(move || handle(c, allow, &[]));
            }
        });
        (dir, socket)
    }

    #[test]
    fn the_daemon_hands_over_a_connected_socket() {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = target.local_addr().unwrap().port();
        let (_dir, socket) = daemon(|_| true);
        let mut stream = connect_via(&socket, &format!("127.0.0.1:{port}")).unwrap().unwrap();
        stream.write_all(b"hello").unwrap();
        let (mut accepted, _) = target.accept().unwrap();
        let mut got = [0u8; 5];
        accepted.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"hello");
    }

    #[test]
    fn the_daemon_refuses_other_addresses() {
        let (_dir, socket) = daemon(allowed);
        let e = connect_via(&socket, "127.0.0.1:22").unwrap().unwrap_err();
        assert!(e.to_string().contains("not an address of omaflake's networks"), "{e}");
        assert!(connect_via("/nonexistent/connect.sock", "10.231.1.10:22").is_none());
    }

    /// A temporary folder, removed afterwards (no tempfile dependency in the agent)
    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                use std::sync::atomic::{AtomicUsize, Ordering};
                static N: AtomicUsize = AtomicUsize::new(0);
                let p = std::env::temp_dir().join(format!(
                    "omaf-connect-{}-{}",
                    std::process::id(),
                    N.fetch_add(1, Ordering::Relaxed)
                ));
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }
}
