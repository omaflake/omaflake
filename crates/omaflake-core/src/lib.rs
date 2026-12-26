// SPDX-License-Identifier: AGPL-3.0-or-later
//! omaflake's core: what the engine (`omaflake-vm`), the service (`omaflake-service`) and the client
//! (`omaflake-client`) share. It reads and writes no files, opens no connections and starts no processes.
//!
//! - [`types`]: the API's types (docs/api.md §2–§7), [`models`], [`networks`], [`diagnostics`]: the kinds they use
//! - [`views`]: the page models (§10) – what each page shows; an interface only draws them
//! - [`protocol`], [`codes`]: errors and their kinds; [`text`]: texts with their translation keys; [`time`]: dates
//! - the domain: [`recipes`], [`composition`], [`modules`], [`module_fields`], [`looks`], [`keymaps`], [`locales`],
//!   [`profiles`], [`catalog`], [`instances`], [`qemu_command`], [`agent_protocol`] – what they are, read from text and
//!   checked. Reading their files is the module of the same name in `omaflake-vm`.
//! - [`error`], [`file_format`], [`json`], [`encoding`], [`url`]: what these share
//!
//! The service builds and serves the API's types; they change only with the API's version (`apiVersion`).

#![forbid(unsafe_code)]

pub mod agent_protocol;
pub mod catalog;
pub mod codes;
pub mod composition;
pub mod diagnostics;
pub mod encoding;
pub mod error;
pub mod file_format;
pub mod github;
pub mod instance_paths;
pub mod instances;
pub mod json;
pub mod keymaps;
pub mod locales;
pub mod looks;
pub mod models;
pub mod module_fields;
pub mod modules;
pub mod needed_files;
pub mod networks;
pub mod omaflake_id;
pub mod parts;
pub mod platform;
pub mod profiles;
pub mod protocol;
pub mod qemu_command;
pub mod recipe_sources;
pub mod recipes;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod text;
pub mod time;
pub mod types;
pub mod url;
pub mod views;
pub mod word_list;

pub use error::{Error, Result};
