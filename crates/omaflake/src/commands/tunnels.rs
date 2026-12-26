// SPDX-License-Identifier: AGPL-3.0-or-later
//! `omaf tunnels` (plan B224): a VM's port on the localhost of another VM or of this computer – made by hand, or a
//! Docker VM's published ports for every other member of its networks (switched on and off here).

use omaflake_client::types::TunnelDto;
use serde_json::json;

use super::service;
use crate::cli;
use crate::util::{Outcome, pad};

/// "5432" → (5432, 5432); "15432:5432" → (15432, 5432)
fn ports(text: &str) -> Option<(u16, u16)> {
    let (here, there) = text.split_once(':').unwrap_or((text, text));
    let (here, there): (u16, u16) = (here.trim().parse().ok()?, there.trim().parse().ok()?);
    (here > 0 && there > 0).then_some((here, there))
}

fn state(t: &TunnelDto) -> &'static str {
    match t.state.as_str() {
        "open" => "open",
        "off" => "off",
        "conflict" => "conflict – port taken",
        "noNetwork" => "no shared network",
        _ => "?",
    }
}

pub fn list() -> Outcome {
    let tunnels: Vec<TunnelDto> = service::rpc_as("tunnels.list", json!({}))?;
    for t in &tunnels {
        let from = if t.from == omaflake_client::networks::HOST { "this computer" } else { t.from.as_str() };
        let what = match &t.container {
            Some(c) => format!("{}:{} ({c})", t.to, t.to_port),
            None => format!("{}:{}", t.to, t.to_port),
        };
        println!("{}{}{}{}", pad(&t.id, 28), pad(&format!("{from}:{}", t.port), 24), pad(&what, 30), state(t));
    }
    if tunnels.is_empty() {
        println!("(no tunnels yet – omaf tunnels add <from> <to> <port>)");
    }
    Ok(())
}

pub fn add(a: &cli::TunnelAdd) -> Outcome {
    let Some((port, to_port)) = ports(&a.port) else {
        return Err(omaflake_core::vm_err!("\"{}\" is no port: <port> or <port here>:<its port>", a.port).into());
    };
    let t: omaflake_client::networks::Tunnel =
        service::rpc_as("tunnels.add", json!({"from": a.from, "to": a.to, "port": port, "toPort": to_port}))?;
    let from = if t.from == omaflake_client::networks::HOST { "this computer" } else { t.from.as_str() };
    println!("Tunnel {}: {}:{} on the localhost of {from} at {}.", t.id, t.to, t.to_port, t.port);
    Ok(())
}

pub fn remove(id: &str) -> Outcome {
    service::rpc("tunnels.remove", json!({"id": id}))?;
    println!("Tunnel {id} removed.");
    Ok(())
}

pub fn set(id: &str, on: bool) -> Outcome {
    service::rpc("tunnels.set", json!({"id": id, "on": on}))?;
    println!("Tunnel {id} {}.", if on { "on" } else { "off" });
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn ports_here_and_there() {
        assert_eq!(super::ports("5432"), Some((5432, 5432)));
        assert_eq!(super::ports("15432:5432"), Some((15432, 5432)));
        assert_eq!(super::ports("0"), None);
        assert_eq!(super::ports("x:1"), None);
    }
}
