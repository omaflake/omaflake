// SPDX-License-Identifier: AGPL-3.0-or-later
//! A Docker VM's published ports (feature "docker", plan B224): where Docker runs (`/run/docker.sock`), a thread asks
//! the Engine API for the running containers every few seconds and keeps their published TCP ports; the agent reports
//! them to the Mac in a `ports` message whenever they change. omaflake makes them tunnels to the other members of the
//! VM's networks.
//!
//! Asked again, not followed through `/events`: a few small requests on a local socket, and nothing to miss when the
//! daemon restarts.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const SOCKET: &str = "/run/docker.sock";
const LOOK: Duration = Duration::from_secs(5);

/// One published TCP port, as the Mac reads it (`AgentPort`)
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Port {
    pub port: u16,
    pub address: String,
    pub container: String,
}

/// Docker runs here
pub fn available() -> bool {
    cfg!(target_os = "linux") && Path::new(SOCKET).exists()
}

/// The ports as last seen; None until the first answer
#[derive(Clone, Default)]
pub struct Watch(Arc<Mutex<Option<Vec<Port>>>>);

impl Watch {
    /// Starts asking (once)
    pub fn start(log: fn(&str)) -> Watch {
        let w = Watch::default();
        let mine = w.clone();
        std::thread::spawn(move || {
            let mut said = false;
            loop {
                match containers(SOCKET) {
                    Ok(body) => {
                        *mine.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(published(&body));
                        said = false;
                    }
                    Err(e) if !said => {
                        log(&format!("docker: {e}"));
                        said = true;
                    }
                    Err(_) => {}
                }
                std::thread::sleep(LOOK);
            }
        });
        w
    }

    pub fn now(&self) -> Option<Vec<Port>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// GET /containers/json over the socket (HTTP/1.0: the answer ends with the connection, no chunks)
fn containers(socket: &str) -> std::io::Result<Vec<u8>> {
    let mut s = UnixStream::connect(socket)?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    s.write_all(b"GET /containers/json HTTP/1.0\r\nHost: docker\r\n\r\n")?;
    let mut all = Vec::new();
    s.take(8 << 20).read_to_end(&mut all)?;
    let at = all.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| std::io::Error::other("no HTTP answer"))?;
    let head = String::from_utf8_lossy(&all[..at]);
    if !head.starts_with("HTTP/1.0 200") && !head.starts_with("HTTP/1.1 200") {
        return Err(std::io::Error::other(head.lines().next().unwrap_or("?").to_string()));
    }
    Ok(all[at + 4..].to_vec())
}

#[derive(Deserialize)]
struct Container {
    #[serde(rename = "Names", default)]
    names: Vec<String>,
    #[serde(rename = "Ports", default)]
    ports: Vec<ContainerPort>,
}

#[derive(Deserialize)]
struct ContainerPort {
    #[serde(rename = "IP", default)]
    ip: String,
    #[serde(rename = "PublicPort")]
    public: Option<u16>,
    #[serde(rename = "Type", default)]
    kind: String,
}

/// The published TCP ports of `/containers/json`, one per port (IPv4 before IPv6: Docker lists both)
fn published(body: &[u8]) -> Vec<Port> {
    let containers: Vec<Container> = serde_json::from_slice(body).unwrap_or_default();
    let mut out: BTreeMap<u16, Port> = BTreeMap::new();
    for c in containers {
        let name = c.names.first().map(|n| n.trim_start_matches('/').to_string()).unwrap_or_default();
        for p in c.ports {
            let Some(port) = p.public.filter(|p| *p > 0) else { continue };
            if p.kind != "tcp" {
                continue;
            }
            let address = if p.ip.is_empty() { "0.0.0.0".to_string() } else { p.ip };
            let entry = Port { port, address, container: name.clone() };
            match out.get(&port) {
                Some(have) if !have.address.contains(':') || entry.address.contains(':') => {}
                _ => {
                    out.insert(port, entry);
                }
            }
        }
    }
    out.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_tcp_ports_once_each() {
        let body = br#"[
            {"Names": ["/web"], "Ports": [
                {"IP": "::", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp"},
                {"IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp"},
                {"PrivatePort": 443, "Type": "tcp"}]},
            {"Names": ["/db"], "Ports": [
                {"IP": "127.0.0.1", "PrivatePort": 5432, "PublicPort": 5432, "Type": "tcp"},
                {"IP": "0.0.0.0", "PrivatePort": 53, "PublicPort": 53, "Type": "udp"}]}
        ]"#;
        assert_eq!(
            published(body),
            vec![
                Port { port: 5432, address: "127.0.0.1".into(), container: "db".into() },
                Port { port: 8080, address: "0.0.0.0".into(), container: "web".into() },
            ]
        );
        assert!(published(b"not json").is_empty());
    }

    /// The Engine API over a socket: a fake daemon answers one request
    #[test]
    fn asks_the_socket() {
        let dir = std::env::temp_dir().join(format!("omaf-docker-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("d.sock");
        let _ = std::fs::remove_file(&path);
        let l = std::os::unix::net::UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut b = [0u8; 256];
            let _ = s.read(&mut b);
            s.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n[]").unwrap();
        });
        assert_eq!(containers(path.to_str().unwrap()).unwrap(), b"[]");
        let _ = std::fs::remove_file(&path);
    }
}
