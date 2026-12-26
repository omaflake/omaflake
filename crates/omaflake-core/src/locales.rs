// SPDX-License-Identifier: AGPL-3.0-or-later
//! Locales (plan B141): where a guest lives – one system language with region, one time zone and one or more keyboards
//! (the first is the default; Super+Space switches on NixOS). Which ones there are is `omaflake_vm::locales`.

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::vm_err;

/// One locale in config.json
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestLocale {
    /// Stable ID ("l-…"), what images name
    pub id: String,
    /// The user's own name for it ("German", "Work US")
    pub name: String,
    /// The system language and region: "de_DE.UTF-8"
    pub locale: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    /// XKB names ("de", "ru"); the first is the default
    pub keyboards: Vec<String>,
}

/// What a locale's fields are changed to: None leaves a field as it is
#[derive(Debug, Clone, Default)]
pub struct LocaleChange {
    pub name: Option<String>,
    pub locale: Option<String>,
    pub time_zone: Option<String>,
    pub keyboards: Option<Vec<String>>,
}

impl GuestLocale {
    /// At most this many keyboards in one guest
    pub const MAX_KEYBOARDS: usize = 3;

    /// What it needs to be kept
    pub fn check(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(vm_err!("A locale needs a name"));
        }
        if self.locale.trim().is_empty() || self.time_zone.trim().is_empty() {
            return Err(vm_err!("A locale needs a language and a time zone"));
        }
        if self.keyboards.is_empty() || self.keyboards.len() > Self::MAX_KEYBOARDS {
            return Err(vm_err!("A locale has one to three keyboards"));
        }
        let mut seen = Vec::new();
        for k in &self.keyboards {
            if seen.contains(k) {
                return Err(vm_err!("The keyboard {} is there twice", k));
            }
            seen.push(k.clone());
        }
        Ok(())
    }

    /// Takes the changed fields
    pub fn apply(&mut self, c: &LocaleChange) {
        if let Some(v) = &c.name {
            self.name = v.trim().to_string();
        }
        if let Some(v) = &c.locale {
            self.locale = v.trim().to_string();
        }
        if let Some(v) = &c.time_zone {
            self.time_zone = v.trim().to_string();
        }
        if let Some(v) = &c.keyboards {
            self.keyboards = v.iter().map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect();
        }
    }

    /// `change` sets more than its name anew (images carry these values)
    pub fn differs(&self, change: &LocaleChange) -> bool {
        change.locale.as_ref().is_some_and(|v| v.trim() != self.locale)
            || change.time_zone.as_ref().is_some_and(|v| v.trim() != self.time_zone)
            || change.keyboards.as_ref().is_some_and(|v| {
                v.iter().map(|k| k.trim()).filter(|k| !k.is_empty()).collect::<Vec<_>>()
                    != self.keyboards.iter().map(String::as_str).collect::<Vec<_>>()
            })
    }
}
