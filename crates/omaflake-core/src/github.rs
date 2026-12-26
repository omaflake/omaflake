// SPDX-License-Identifier: AGPL-3.0-or-later
//! GitHub organisations and the runners of a VM by name (plan B212). Talking to GitHub is `omaflake_vm::github`.

use crate::error::Result;
use crate::vm_err;

/// The most runners per organisation a VM gets (the form's limit)
pub const MAX_RUNNERS: i64 = 8;

/// An organisation's name as GitHub allows it (letters, digits, "-") – it goes into a URL path
pub fn check_org(org: &str) -> Result<()> {
    let ok = !org.is_empty()
        && org.len() <= 39
        && org.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !org.starts_with('-');
    if ok { Ok(()) } else { Err(vm_err!("Not a GitHub organisation: {}", org)) }
}

/// The runners' names: `<vm>@<host>-<org>` for the first, `-<n>` after it for the others (the guest's
/// `github-runner-setup` names them so)
pub fn runner_name(vm: &str, host: &str, org: &str, n: usize) -> String {
    let base = if host.is_empty() { format!("{vm}-{org}") } else { format!("{vm}@{host}-{org}") };
    if n <= 1 { base } else { format!("{base}-{n}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn organisations_and_runners() {
        assert_eq!(runner_name("ci", "mac", "falkoss", 1), "ci@mac-falkoss");
        assert_eq!(runner_name("ci", "mac", "falkoss", 3), "ci@mac-falkoss-3");
        assert!(check_org("falk-oss").is_ok());
        assert!(check_org("a/b").is_err() && check_org("").is_err() && check_org("-x").is_err());
    }
}
