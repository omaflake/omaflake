// SPDX-License-Identifier: AGPL-3.0-or-later
//! omaflake's client (plan B192): what every interface and every tool uses to talk to omaflake – the client of the
//! core service's socket (`omaf serve`, docs/api.md), the API's types, its errors and texts. It needs a running
//! omaflake: the app, or `omaf service start`.
//!
//! ```no_run
//! use omaflake_client::client::Client;
//!
//! let socket = std::path::Path::new("/Users/me/.omaflake/run/omaf.sock");
//! let omaf = Client::connect(socket)?;
//! let session = omaf.initialize("my-tool")?;
//! println!("omaflake {} on {}", session.omaf_version, session.host.os);
//! let vms = omaf.call("vms.list", serde_json::Value::Null)?;
//! # Ok::<(), omaflake_client::protocol::RpcError>(())
//! ```
//!
//! - [`client`]: the connection to the service – calls, events, following a job
//! - [`session`]: what an interface of the page models keeps and does – pages, actions with their questions, jobs, logs
//! - [`brand`]: omaflake's design tokens – colours, spacing, type – for interfaces of their own
//! - `types`, `views`, `protocol`, `text` and the others: the API's types, passed on from `omaflake-core`
//!
//! The service (`omaflake-service`) serves all of it; it changes only with the API's version (`apiVersion`).

#![forbid(unsafe_code)]

pub mod brand;
pub mod client;
pub mod session;

pub use omaflake_core::{codes, diagnostics, models, networks, protocol, text, time, types, views};

/// This crate's version – omaflake's
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
