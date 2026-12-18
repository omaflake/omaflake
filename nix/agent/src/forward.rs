// SPDX-License-Identifier: AGPL-3.0-or-later
//! Tunnels in the guest (plan B180, B224). The Mac's welcome lists
//! - `forwards` – `{"port": 5432, "to": "10.231.1.10:5432"}`: the agent listens on 127.0.0.1:<port> and passes each
//!   connection on to its target in one of omaflake's networks (a port of another VM on this VM's localhost);
//! - `relays` – `{"address": "10.231.1.10", "port": 5432}`: the agent listens on <address>:<port> and passes each
//!   connection on to 127.0.0.1:<port>, so a service that listens on localhost only is reached from the network (or,
//!   on the NAT address, from the Mac). A port something else already holds there is left to it: then the service
//!   listens on that address itself (Docker's published ports, a server on 0.0.0.0).
//!
//! A later welcome replaces both lists: listeners of ports no longer in them close, new ones open; a port that could
//! not be bound is tried again with the next welcome.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Forward {
    pub port: u16,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Relay {
    pub address: String,
    pub port: u16,
}

/// Where a listener is bound: (address, port)
type Bound = (String, u16);

/// The listeners, with their targets now
#[derive(Default)]
pub struct Forwards {
    targets: Arc<Mutex<HashMap<Bound, String>>>,
    listening: HashMap<Bound, Arc<AtomicBool>>,
}

impl Forwards {
    /// Takes the welcome's lists: new ports get a listener, removed ones close, every port its target now
    pub fn set(&mut self, forwards: &[Forward], relays: &[Relay], log: fn(&str)) {
        let mut wanted: HashMap<Bound, String> = HashMap::new();
        for f in forwards {
            wanted.insert(("127.0.0.1".into(), f.port), f.to.clone());
        }
        for r in relays {
            wanted.insert((r.address.clone(), r.port), format!("127.0.0.1:{}", r.port));
        }
        *self.targets.lock().unwrap_or_else(|e| e.into_inner()) = wanted.clone();
        let gone: Vec<Bound> = self.listening.keys().filter(|b| !wanted.contains_key(*b)).cloned().collect();
        for bound in gone {
            if let Some(stop) = self.listening.remove(&bound) {
                stop.store(true, Ordering::SeqCst);
                // Wakes its accept: the listener sees the flag and ends, which closes the port
                let _ = TcpStream::connect_timeout(
                    &match format!("{}:{}", bound.0, bound.1).parse() {
                        Ok(a) => a,
                        Err(_) => continue,
                    },
                    Duration::from_secs(1),
                );
                log(&format!("{}:{} closed", bound.0, bound.1));
            }
        }
        let mut new: Vec<(&Bound, &String)> = wanted.iter().filter(|(b, _)| !self.listening.contains_key(*b)).collect();
        new.sort();
        for (bound, to) in new {
            match TcpListener::bind((bound.0.as_str(), bound.1)) {
                Ok(listener) => {
                    let stop = Arc::new(AtomicBool::new(false));
                    self.listening.insert(bound.clone(), stop.clone());
                    log(&format!("{}:{} → {to}", bound.0, bound.1));
                    let targets = self.targets.clone();
                    let bound = bound.clone();
                    std::thread::spawn(move || serve(listener, bound, targets, stop, log));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && bound.0 != "127.0.0.1" => {
                    log(&format!("{}:{} is served there already – not relayed", bound.0, bound.1))
                }
                Err(e) => log(&format!("{}:{}: {e} – not forwarded", bound.0, bound.1)),
            }
        }
    }

    /// The ports listened on now, sorted (tests)
    #[cfg(test)]
    fn bound(&self) -> Vec<Bound> {
        let mut b: Vec<Bound> = self.listening.keys().cloned().collect();
        b.sort();
        b
    }
}

fn serve(
    listener: TcpListener,
    bound: Bound,
    targets: Arc<Mutex<HashMap<Bound, String>>>,
    stop: Arc<AtomicBool>,
    log: fn(&str),
) {
    for client in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(client) = client else { continue };
        let to = targets.lock().unwrap_or_else(|e| e.into_inner()).get(&bound).cloned();
        let Some(to) = to else {
            let _ = client.shutdown(Shutdown::Both);
            continue;
        };
        let port = bound.1;
        std::thread::spawn(move || {
            if let Err(e) = pass(client, &to) {
                log(&format!("port {port} → {to}: {e}"));
            }
        });
    }
}

/// Waits between tries to reach a target (plan B193): about 8 s in all
pub(crate) const RETRIES: [Duration; 5] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

/// Connects to a target, trying again while it cannot be reached (plan B193): right after a VM's start its network
/// card has no address yet ("No route to host"), a target VM may still be booting ("Connection refused"), and in macOS
/// guests a connection was seen refused once and then not – the client waits a little instead of failing at once
pub(crate) fn connect(to: &str, waits: &[Duration]) -> std::io::Result<TcpStream> {
    let mut last = None;
    for wait in std::iter::once(Duration::ZERO).chain(waits.iter().copied()) {
        std::thread::sleep(wait);
        let addr = match to.to_socket_addrs().map(|mut a| a.next()) {
            Ok(Some(a)) => a,
            Ok(None) => return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no address")),
            Err(e) => return Err(e),
        };
        match TcpStream::connect_timeout(&addr, Duration::from_secs(5)) {
            // Linux: a local target that is not listening can be "reached" by the socket itself, when its ephemeral
            // port happens to be the target's (TCP simultaneous open) – that is no target, and it holds the port
            Ok(s) if s.local_addr().ok() == Some(addr) => {
                last = Some(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
            }
            Ok(s) => return Ok(s),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("not reached")))
}

/// One connection to its target and back, until either side ends
fn pass(client: TcpStream, to: &str) -> std::io::Result<()> {
    // macOS guests: the connect daemon makes it (plan B193 – local network privacy refuses the agent's own)
    let local = to.starts_with("127.0.0.1:");
    let server = match if local { None } else { crate::connector::connect_via_daemon(to) } {
        Some(made) => made?,
        None => connect(to, &RETRIES)?,
    };
    let _ = client.set_nodelay(true);
    let _ = server.set_nodelay(true);
    let (c2, s2) = (client.try_clone()?, server.try_clone()?);
    let up = std::thread::spawn(move || copy(c2, s2));
    copy(server, client);
    let _ = up.join();
    Ok(())
}

fn copy(mut from: TcpStream, mut to: TcpStream) {
    let mut buf = [0u8; 65536];
    loop {
        match from.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if to.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
        }
    }
    let _ = to.shutdown(Shutdown::Write);
    let _ = from.shutdown(Shutdown::Read);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet(_: &str) {}

    /// A target that is not there yet is tried again until it is (plan B193); one that never comes fails
    #[test]
    fn a_late_target_is_reached() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let to = format!("127.0.0.1:{port}");
        let late = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            // another test's socket may hold the port for a moment
            let l = (0..50)
                .find_map(|_| {
                    TcpListener::bind(("127.0.0.1", port)).ok().or_else(|| {
                        std::thread::sleep(Duration::from_millis(20));
                        None
                    })
                })
                .expect("the port stays taken");
            let _ = l.accept();
        });
        let waits = [Duration::from_millis(200); 10];
        assert!(connect(&to, &waits).is_ok());
        late.join().unwrap();
        let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(connect(&format!("127.0.0.1:{gone}"), &[Duration::from_millis(10)]).is_err());
    }

    /// An echo server; its address
    fn echo() -> String {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        let to = target.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            for mut s in target.incoming().flatten() {
                let mut b = [0u8; 5];
                if s.read_exact(&mut b).is_ok() {
                    let _ = s.write_all(&[b"echo:" as &[u8], &b].concat());
                }
            }
        });
        to
    }

    fn ask(port: u16) -> Vec<u8> {
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        c.write_all(b"hello").unwrap();
        let mut back = vec![0u8; 10];
        match c.read_exact(&mut back) {
            Ok(()) => back,
            Err(_) => vec![],
        }
    }

    fn free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    /// A port on localhost reaches its target, both ways; a port taken out of the list closes
    #[test]
    fn localhost_reaches_the_target() {
        let to = echo();
        let port = free_port();
        let mut f = Forwards::default();
        f.set(&[Forward { port, to }], &[], quiet);
        assert_eq!(ask(port), b"echo:hello");
        f.set(&[], &[], quiet);
        assert!(f.bound().is_empty());
        // The listener ends: a new connection is refused (or, while it ends, closed at once)
        std::thread::sleep(Duration::from_millis(200));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err() || ask(port).is_empty());
        // And the port can be asked for again
        let to = echo();
        f.set(&[Forward { port, to }], &[], quiet);
        assert_eq!(ask(port), b"echo:hello");
    }

    /// A relay passes on to the same port on localhost; a port already served on that address is left alone
    #[test]
    fn relays_reach_localhost_and_leave_taken_ports() {
        // A service on 127.0.0.1:<port>, relayed from 127.0.0.2 isn't portable (macOS has no 127.0.0.2): from the
        // wildcard address's listener on another port to localhost instead
        let to = echo();
        let port: u16 = to.rsplit(':').next().unwrap().parse().unwrap();
        let mut f = Forwards::default();
        f.set(&[], &[Relay { address: "127.0.0.1".into(), port }], quiet);
        // 127.0.0.1:<port> is the service itself: in use, not relayed (and only logged)
        assert!(f.bound().is_empty());
        assert_eq!(ask(port), b"echo:hello");
    }
}
