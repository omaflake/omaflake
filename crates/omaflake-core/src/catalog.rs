// SPDX-License-Identifier: AGPL-3.0-or-later
//! A source's catalog.json.

use serde::{Deserialize, Serialize};

/// One file of a recipe in catalog.json
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}
