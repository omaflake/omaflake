// SPDX-License-Identifier: AGPL-3.0-or-later
//! GitHub through omaflake's GitHub App (plan B212): sign in once with the app's device flow, then omaflake mints the
//! short-lived tokens self-hosted runners need – a registration token per organisation before a runner VM's setup
//! command runs, a removal token when runners go – and deregisters a removed VM's runners. The long-lived credential
//! never leaves this computer.
//!
//! - The app: public, owned by the organisation omaflake, one permission (organisation "Self-hosted runners: read and
//!   write"), device flow on, no webhook. Its client ID is public (`CLIENT_ID`); omaflake has no client secret and needs
//!   none: the device flow and refreshing a token it made take only the client ID (GitHub's docs, 2026-12-16).
//! - The user access token (8 hours) and its refresh token (6 months) live in the Keychain / Secret Service (`Tokens`,
//!   account `github-app`) as one JSON object; who is signed in and the organisations the app is installed in – nothing
//!   secret – in `github.json` beside the settings (schema github/v1).
//! - OPEN: whether `POST /orgs/<org>/actions/runners/registration-token` takes a GitHub App's user access token (the
//!   docs do not say; the first real sign-in shows it).

use crate::file_format::FormatFiles;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cancellation::Cancellation;
use crate::file_format::write_atomic;
use crate::paths::Paths;
use crate::source_tokens::Tokens;
use omaflake_core::codes;
use omaflake_core::error::Result;
use omaflake_core::file_format::{FileFormat, Step};
use omaflake_core::time::Date;
use omaflake_core::types::{GithubOrgDto, GithubPendingDto, GithubStatusDto};
use omaflake_core::vm_err;

/// omaflake's GitHub App's client ID – public, not a secret (the app "omaflake" of the organisation omaflake, created
/// 2026-12-16, plan B212); `OMAFLAKE_GITHUB_CLIENT_ID` sets another one for development.
pub const CLIENT_ID: &str = "Iv23liINTp47mlZ70MYL";
/// The app's page on GitHub, where it is installed in more organisations
pub const APP_PAGE: &str = "https://github.com/apps/omaflake";
/// Where the user types the device flow's code
pub const DEVICE_PAGE: &str = "https://github.com/login/device";

const DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const API: &str = "https://api.github.com";
/// The Keychain / Secret Service account of the tokens
pub const ACCOUNT: &str = "github-app";
const LABEL: &str = "omaflake – GitHub sign-in";
/// A token this close to its end is refreshed first
const REFRESH_BEFORE: i64 = 300;
/// The most runners per organisation a VM gets (the form's limit)
pub const MAX_RUNNERS: i64 = 8;

/// The client ID in use: `OMAFLAKE_GITHUB_CLIENT_ID`, else `CLIENT_ID`; None while there is none
pub fn client_id() -> Option<String> {
    let id = std::env::var("OMAFLAKE_GITHUB_CLIENT_ID").ok().filter(|s| !s.trim().is_empty());
    let id = id.unwrap_or_else(|| CLIENT_ID.to_string());
    let id = id.trim().to_string();
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')).then_some(id)
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

/// The tokens, as one secret
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Stored {
    access: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    refresh: String,
    /// Unix seconds; 0: does not expire (an app with expiry off)
    #[serde(default)]
    expires: i64,
    #[serde(default)]
    refresh_expires: i64,
}

/// `github.json`: who is signed in and where the app is installed – nothing secret
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub login: String,
    #[serde(default)]
    pub orgs: Vec<GithubOrgDto>,
    #[serde(with = "omaflake_core::time::iso8601")]
    pub checked: Date,
}

static ACCOUNT_STEPS: [Step; 1] = [|_| Ok(())];

/// A device flow under way: the code the user types, until it is typed or runs out
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires: Date,
    pub interval: u64,
}

/// The device flow the core waits on now (one at a time), for the settings page and `github.status`
static PENDING: Mutex<Option<GithubPendingDto>> = Mutex::new(None);

/// What GitHub answered: its status and body
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
}

/// The HTTP calls (a fake in tests)
pub trait Http: Send + Sync {
    /// A form POST to github.com (the device flow, tokens), JSON back
    fn form(&self, url: &str, form: &[(&str, &str)]) -> Result<Reply>;
    /// A call of GitHub's REST API with the user's token
    fn api(&self, method: &str, url: &str, token: &str) -> Result<Reply>;
}

/// The real one: ureq, 30 s, `User-Agent: omaflake/<version>`
pub struct Ureq;

impl Ureq {
    fn agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .build()
            .into()
    }

    fn read(mut r: ureq::http::Response<ureq::Body>) -> Result<Reply> {
        let status = r.status().as_u16();
        let data = r.body_mut().read_to_vec().map_err(|e| vm_err!(codes::NETWORK, "GitHub: {e}"))?;
        let body = if data.is_empty() { Value::Null } else { serde_json::from_slice(&data).unwrap_or(Value::Null) };
        Ok(Reply { status, body })
    }
}

fn agent_name() -> String {
    format!("omaflake/{}", env!("CARGO_PKG_VERSION"))
}

impl Http for Ureq {
    fn form(&self, url: &str, form: &[(&str, &str)]) -> Result<Reply> {
        let r = Self::agent()
            .post(url)
            .header("Accept", "application/json")
            .header("User-Agent", &agent_name())
            .send_form(form.iter().copied())
            .map_err(|e| vm_err!(codes::NETWORK, "GitHub: {e}"))?;
        Self::read(r)
    }

    fn api(&self, method: &str, url: &str, token: &str) -> Result<Reply> {
        let a = Self::agent();
        let auth = format!("Bearer {token}");
        let headers = |b: ureq::RequestBuilder<ureq::typestate::WithoutBody>| {
            b.header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .header("User-Agent", &agent_name())
                .header("Authorization", &auth)
        };
        let headers_body = |b: ureq::RequestBuilder<ureq::typestate::WithBody>| {
            b.header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .header("User-Agent", &agent_name())
                .header("Authorization", &auth)
        };
        let r = match method {
            "GET" => headers(a.get(url)).call(),
            "DELETE" => headers(a.delete(url)).call(),
            _ => headers_body(a.post(url)).send_empty(),
        }
        .map_err(|e| vm_err!(codes::NETWORK, "GitHub: {e}"))?;
        Self::read(r)
    }
}

/// GitHub's own words for a failed call: its `message`, else the status
fn message(r: &Reply) -> String {
    r.body.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("HTTP {}", r.status))
}

pub struct Github {
    paths: Paths,
    tokens: Tokens,
    http: Box<dyn Http>,
}

impl Github {
    pub const FILE: &'static str = "github.json";
    pub const FILE_FORMAT: FileFormat = FileFormat::new("github", "github.json", 1, &ACCOUNT_STEPS);

    pub fn new(paths: Paths) -> Github {
        Github { paths, tokens: Tokens::system(), http: Box::new(Ureq) }
    }

    pub fn with(paths: Paths, tokens: Tokens, http: Box<dyn Http>) -> Github {
        Github { paths, tokens, http }
    }

    /// Beside the settings file (the sign-in is the user's, not the data folder's)
    pub fn file(paths: &Paths) -> PathBuf {
        paths.config_file.with_file_name(Self::FILE)
    }

    /// Who is signed in, from `github.json` – no Keychain, no network
    pub fn account(paths: &Paths) -> Option<Account> {
        let data = std::fs::read(Self::file(paths)).ok()?;
        Self::FILE_FORMAT.decode::<Account>(&data).ok().map(|(a, _)| a)
    }

    fn write_account(&self, a: &Account) -> Result<()> {
        let file = Self::file(&self.paths);
        Self::FILE_FORMAT.check_intact(&file)?;
        write_atomic(&file, &Self::FILE_FORMAT.encode(a)?)
    }

    /// What the settings page and `github.status` show
    pub fn status(paths: &Paths) -> GithubStatusDto {
        let account = Self::account(paths);
        GithubStatusDto {
            available: client_id().is_some(),
            login: account.as_ref().map(|a| a.login.clone()),
            orgs: account.as_ref().map(|a| a.orgs.clone()).unwrap_or_default(),
            checked: account.map(|a| a.checked),
            pending: PENDING.lock().map(|p| p.clone()).unwrap_or_default(),
            install_url: APP_PAGE.to_string(),
        }
    }

    fn client(&self) -> Result<String> {
        client_id().ok_or_else(|| {
            vm_err!(codes::PREREQUISITE, "This omaflake has no GitHub App yet – sign-in is not available")
        })
    }

    // MARK: Signing in

    /// Starts the device flow: the code to type at GitHub
    pub fn start(&self) -> Result<DeviceCode> {
        let client = self.client()?;
        let r = self.http.form(DEVICE_CODE_URL, &[("client_id", &client)])?;
        let text = |k: &str| r.body.get(k).and_then(Value::as_str).map(str::to_string);
        let (Some(device_code), Some(user_code)) = (text("device_code"), text("user_code")) else {
            return Err(vm_err!(codes::NETWORK, "GitHub did not start the sign-in: {}", Self::oauth_error(&r)));
        };
        let expires_in = r.body.get("expires_in").and_then(Value::as_u64).unwrap_or(900);
        let code = DeviceCode {
            device_code,
            user_code,
            verification_uri: text("verification_uri").unwrap_or_else(|| DEVICE_PAGE.to_string()),
            expires: omaflake_core::time::now() + Duration::from_secs(expires_in),
            interval: r.body.get("interval").and_then(Value::as_u64).unwrap_or(5).max(1),
        };
        // Shown from now on (the settings page, `github.status`) – `finish` takes it away
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(GithubPendingDto {
            user_code: code.user_code.clone(),
            verification_uri: code.verification_uri.clone(),
            expires: code.expires,
        });
        Ok(code)
    }

    fn oauth_error(r: &Reply) -> String {
        match (r.body.get("error").and_then(Value::as_str), r.body.get("error_description").and_then(Value::as_str)) {
            (Some(e), Some(d)) => format!("{d} ({e})"),
            (Some(e), None) => e.to_string(),
            _ => message(r),
        }
    }

    /// Waits until the user typed the code (or it ran out, was refused, cancelled), then keeps the tokens and reads
    /// who signed in and where the app is installed
    pub fn finish(&self, code: &DeviceCode, cancel: &Cancellation) -> Result<Account> {
        let client = self.client()?;
        let result = self.wait(&client, code, cancel);
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let stored = result?;
        self.store(&stored)?;
        self.refresh_account()
    }

    fn wait(&self, client: &str, code: &DeviceCode, cancel: &Cancellation) -> Result<Stored> {
        let mut interval = code.interval;
        loop {
            for _ in 0..interval * 10 {
                if cancel.is_cancelled() {
                    return Err(vm_err!(codes::CANCELLED, "Sign-in cancelled"));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if omaflake_core::time::now() > code.expires {
                return Err(vm_err!("The code ran out – sign in again"));
            }
            let r = self.http.form(
                TOKEN_URL,
                &[
                    ("client_id", client),
                    ("device_code", &code.device_code),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ],
            )?;
            match r.body.get("error").and_then(Value::as_str) {
                None => return Self::stored_of(&r),
                Some("authorization_pending") => {}
                Some("slow_down") => {
                    interval = r.body.get("interval").and_then(Value::as_u64).unwrap_or(interval + 5);
                }
                Some("expired_token") => return Err(vm_err!("The code ran out – sign in again")),
                Some("access_denied") => return Err(vm_err!("The sign-in was refused on GitHub")),
                Some(_) => return Err(vm_err!("GitHub refused the sign-in: {}", Self::oauth_error(&r))),
            }
        }
    }

    /// The tokens of a token answer
    fn stored_of(r: &Reply) -> Result<Stored> {
        let text = |k: &str| r.body.get(k).and_then(Value::as_str).map(str::to_string);
        let num = |k: &str| r.body.get(k).and_then(Value::as_i64);
        let Some(access) = text("access_token") else {
            return Err(vm_err!("GitHub gave no token: {}", Self::oauth_error(r)));
        };
        let at = now();
        Ok(Stored {
            access,
            refresh: text("refresh_token").unwrap_or_default(),
            expires: num("expires_in").map(|s| at + s).unwrap_or(0),
            refresh_expires: num("refresh_token_expires_in").map(|s| at + s).unwrap_or(0),
        })
    }

    fn store(&self, s: &Stored) -> Result<()> {
        let json = serde_json::to_string(s).map_err(|e| vm_err!("{e}"))?;
        self.tokens.set_account(ACCOUNT, LABEL, Some(&json))?;
        Ok(())
    }

    fn stored(&self) -> Option<Stored> {
        self.tokens.get_account(ACCOUNT).and_then(|j| serde_json::from_str(&j).ok())
    }

    /// Signs out: the tokens and github.json go. (The app stays authorised on GitHub until the user revokes it there –
    /// revoking a grant needs the client secret omaflake does not have.)
    pub fn sign_out(&self) -> Result<()> {
        self.tokens.set_account(ACCOUNT, LABEL, None)?;
        let file = Self::file(&self.paths);
        if file.exists() {
            std::fs::remove_file(&file)
                .map_err(|e| vm_err!("{}: {}", file.display(), omaflake_core::error::os_text(&e)))?;
        }
        Ok(())
    }

    /// A user access token that is good for a while: refreshed first when it ends within five minutes
    pub fn access_token(&self) -> Result<String> {
        let signed_out = || vm_err!(codes::AUTH, "Not signed in to GitHub – Settings → GitHub, or omaf github login");
        let s = self.stored().ok_or_else(signed_out)?;
        if s.expires == 0 || s.expires - now() > REFRESH_BEFORE {
            return Ok(s.access);
        }
        let again = || vm_err!(codes::AUTH, "The GitHub sign-in ran out – sign in again (Settings → GitHub)");
        if s.refresh.is_empty() || (s.refresh_expires != 0 && s.refresh_expires <= now()) {
            return Err(again());
        }
        let client = self.client()?;
        // No client secret: "Required unless the user access token was generated using the device flow" (GitHub)
        let r = self.http.form(
            TOKEN_URL,
            &[("client_id", &client), ("grant_type", "refresh_token"), ("refresh_token", &s.refresh)],
        )?;
        if r.body.get("error").is_some() {
            return Err(again());
        }
        let fresh = Self::stored_of(&r)?;
        self.store(&fresh)?;
        Ok(fresh.access)
    }

    fn call(&self, method: &str, path: &str) -> Result<Reply> {
        let token = self.access_token()?;
        let r = self.http.api(method, &format!("{API}{path}"), &token)?;
        if r.status == 401 {
            return Err(vm_err!(codes::AUTH, "GitHub refused the sign-in – sign in again (Settings → GitHub)"));
        }
        Ok(r)
    }

    /// Reads who is signed in and the organisations the app is installed in (with their runner groups) again
    pub fn refresh_account(&self) -> Result<Account> {
        let user = self.call("GET", "/user")?;
        let login = user.body.get("login").and_then(Value::as_str).unwrap_or_default().to_string();
        if user.status != 200 || login.is_empty() {
            return Err(vm_err!(codes::NETWORK, "GitHub: {}", message(&user)));
        }
        let mut orgs = Vec::new();
        let mut page = 1;
        loop {
            let r = self.call("GET", &format!("/user/installations?per_page=100&page={page}"))?;
            if r.status != 200 {
                return Err(vm_err!(codes::NETWORK, "GitHub: {}", message(&r)));
            }
            let list = r.body.get("installations").and_then(Value::as_array).cloned().unwrap_or_default();
            for i in &list {
                let account = i.get("account");
                let name = account.and_then(|a| a.get("login")).and_then(Value::as_str).unwrap_or_default();
                let kind = i
                    .get("target_type")
                    .or_else(|| account.and_then(|a| a.get("type")))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                // Runners of a personal account are a repository's – only organisations
                if !name.is_empty() && kind == "Organization" {
                    orgs.push(GithubOrgDto { login: name.to_string(), groups: self.groups(name) });
                }
            }
            if list.len() < 100 {
                break;
            }
            page += 1;
        }
        orgs.sort_by_key(|o| o.login.to_lowercase());
        let account = Account { login, orgs, checked: omaflake_core::time::now() };
        self.write_account(&account)?;
        Ok(account)
    }

    /// An organisation's runner groups; just "Default" when they cannot be read (GitHub Free has no others)
    fn groups(&self, org: &str) -> Vec<String> {
        let mut groups: Vec<String> = self
            .call("GET", &format!("/orgs/{org}/actions/runner-groups?per_page=100"))
            .ok()
            .filter(|r| r.status == 200)
            .and_then(|r| r.body.get("runner_groups").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|g| g.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        if !groups.iter().any(|g| g == "Default") {
            groups.insert(0, "Default".into());
        }
        groups
    }

    // MARK: Runners

    fn runner_token(&self, org: &str, kind: &str) -> Result<String> {
        check_org(org)?;
        let r = self.call("POST", &format!("/orgs/{org}/actions/runners/{kind}"))?;
        match r.body.get("token").and_then(Value::as_str) {
            Some(t) if r.status == 201 || r.status == 200 => Ok(t.to_string()),
            _ => Err(vm_err!("GitHub gave no runner token for {}: {}", org, message(&r))),
        }
    }

    /// A registration token for the organisation's runners (an hour, used once)
    pub fn registration_token(&self, org: &str) -> Result<String> {
        self.runner_token(org, "registration-token")
    }

    /// A removal token for the organisation's runners
    pub fn remove_token(&self, org: &str) -> Result<String> {
        self.runner_token(org, "remove-token")
    }

    /// Deregisters on GitHub, from here, the organisation's runners of the VM `vm` on host `host` (when the VM is
    /// removed – it need not run). Returns the names removed.
    pub fn deregister(&self, org: &str, vm: &str, host: &str) -> Result<Vec<String>> {
        check_org(org)?;
        let mut removed = Vec::new();
        let mut page = 1;
        let mut mine = Vec::new();
        loop {
            let r = self.call("GET", &format!("/orgs/{org}/actions/runners?per_page=100&page={page}"))?;
            if r.status != 200 {
                return Err(vm_err!("GitHub: the runners of {}: {}", org, message(&r)));
            }
            let list = r.body.get("runners").and_then(Value::as_array).cloned().unwrap_or_default();
            for x in &list {
                let name = x.get("name").and_then(Value::as_str).unwrap_or_default();
                if let Some(id) = x.get("id").and_then(Value::as_i64)
                    && is_runner_of(name, vm, host, org)
                {
                    mine.push((id, name.to_string()));
                }
            }
            if list.len() < 100 {
                break;
            }
            page += 1;
        }
        for (id, name) in mine {
            let r = self.call("DELETE", &format!("/orgs/{org}/actions/runners/{id}"))?;
            if r.status == 204 || r.status == 404 {
                removed.push(name);
            } else {
                return Err(vm_err!("GitHub kept the runner {}: {}", name, message(&r)));
            }
        }
        Ok(removed)
    }
}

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

/// Is `name` one of the runners `runner_name` gives the VM for the organisation?
pub fn is_runner_of(name: &str, vm: &str, host: &str, org: &str) -> bool {
    let base = runner_name(vm, host, org, 1);
    let lower = name.to_lowercase();
    let base_lower = base.to_lowercase();
    lower == base_lower
        || lower
            .strip_prefix(&format!("{base_lower}-"))
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// The host's short name as runners are named after it: up to the first dot, only letters, digits, "_" and "-" (as
/// `module_fields::remote_line` hands it to the guest)
pub fn short_host(host: &str) -> String {
    host.split('.')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "_-".contains(*c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_tokens::{SecretStore, StoreError, TokenPlace};
    use crate::testing::temp_paths;
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Arc;

    #[derive(Default)]
    struct Memory(Mutex<BTreeMap<String, String>>);
    struct Store(Arc<Memory>);
    impl SecretStore for Store {
        fn place(&self) -> TokenPlace {
            TokenPlace::Keychain
        }
        fn get(&self, a: &str) -> std::result::Result<Option<String>, StoreError> {
            Ok(self.0.0.lock().unwrap().get(a).cloned())
        }
        fn has(&self, a: &str) -> std::result::Result<bool, StoreError> {
            Ok(self.0.0.lock().unwrap().contains_key(a))
        }
        fn set(&self, a: &str, _: &str, t: &str) -> std::result::Result<(), StoreError> {
            self.0.0.lock().unwrap().insert(a.into(), t.into());
            Ok(())
        }
        fn delete(&self, a: &str) -> std::result::Result<(), StoreError> {
            self.0.0.lock().unwrap().remove(a);
            Ok(())
        }
    }

    /// Answers in order; records what was asked (method, url, form or token)
    #[derive(Default)]
    struct Script {
        replies: Mutex<VecDeque<Reply>>,
        asked: Mutex<Vec<String>>,
    }
    struct Fake(Arc<Script>);
    impl Http for Fake {
        fn form(&self, url: &str, form: &[(&str, &str)]) -> Result<Reply> {
            let f: Vec<String> = form.iter().map(|(k, v)| format!("{k}={v}")).collect();
            self.0.asked.lock().unwrap().push(format!("POST {url} {}", f.join("&")));
            Ok(self.0.replies.lock().unwrap().pop_front().expect("a reply"))
        }
        fn api(&self, method: &str, url: &str, token: &str) -> Result<Reply> {
            self.0.asked.lock().unwrap().push(format!("{method} {url} {token}"));
            Ok(self.0.replies.lock().unwrap().pop_front().expect("a reply"))
        }
    }

    fn reply(status: u16, body: Value) -> Reply {
        Reply { status, body }
    }

    fn github(script: &Arc<Script>, memory: &Arc<Memory>) -> (Github, tempfile::TempDir) {
        let (dir, paths) = temp_paths();
        let tokens = Tokens { store: Box::new(Store(memory.clone())), file: None };
        (Github::with(paths, tokens, Box::new(Fake(script.clone()))), dir)
    }

    #[test]
    fn names_of_runners() {
        assert_eq!(runner_name("ci", "mac", "falkoss", 1), "ci@mac-falkoss");
        assert_eq!(runner_name("ci", "mac", "falkoss", 3), "ci@mac-falkoss-3");
        assert!(is_runner_of("ci@mac-falkoss", "ci", "mac", "falkoss"));
        assert!(is_runner_of("CI@Mac-falkoss-2", "ci", "mac", "falkoss"));
        assert!(!is_runner_of("ci@mac-falkoss-x", "ci", "mac", "falkoss"));
        assert!(!is_runner_of("ci@mac-falkoss2", "ci", "mac", "falkoss"));
        assert!(!is_runner_of("ci2@mac-falkoss", "ci", "mac", "falkoss"));
        assert_eq!(short_host("my-mac.local"), "my-mac");
        assert!(check_org("falk-oss").is_ok());
        assert!(check_org("a/b").is_err() && check_org("").is_err() && check_org("-x").is_err());
    }

    #[test]
    fn signing_in_keeps_tokens_secret_and_the_rest_in_github_json() {
        unsafe { std::env::set_var("OMAFLAKE_GITHUB_CLIENT_ID", "Iv23test") };
        let script = Arc::new(Script::default());
        let memory = Arc::new(Memory::default());
        let (gh, _dir) = github(&script, &memory);
        script.replies.lock().unwrap().extend([
            reply(200, json!({"device_code": "dc", "user_code": "ABCD-1234", "verification_uri": DEVICE_PAGE, "expires_in": 900, "interval": 1})),
            reply(200, json!({"error": "authorization_pending"})),
            reply(200, json!({"access_token": "ghu_a", "expires_in": 28800, "refresh_token": "ghr_r", "refresh_token_expires_in": 15897600})),
            reply(200, json!({"login": "octo"})),
            reply(200, json!({"installations": [
                {"account": {"login": "falkoss", "type": "Organization"}, "target_type": "Organization"},
                {"account": {"login": "octo", "type": "User"}, "target_type": "User"}
            ]})),
            reply(200, json!({"runner_groups": [{"name": "Default"}, {"name": "macos"}]})),
        ]);
        let code = gh.start().unwrap();
        assert_eq!(code.user_code, "ABCD-1234");
        let account = gh.finish(&code, &Cancellation::new()).unwrap();
        assert_eq!(account.login, "octo");
        assert_eq!(
            account.orgs,
            vec![GithubOrgDto { login: "falkoss".into(), groups: vec!["Default".into(), "macos".into()] }]
        );
        // The tokens only in the store; github.json has none
        let secret = memory.0.lock().unwrap().get(ACCOUNT).cloned().unwrap();
        assert!(secret.contains("ghu_a") && secret.contains("ghr_r"));
        let file = std::fs::read_to_string(Github::file(&gh.paths)).unwrap();
        assert!(file.contains("github/v1.json") && file.contains("falkoss") && !file.contains("ghu_"), "{file}");
        let asked = script.asked.lock().unwrap().clone();
        assert!(asked[0].starts_with("POST https://github.com/login/device/code client_id=Iv23test"), "{asked:?}");
        assert!(!asked.iter().any(|a| a.contains("client_secret")));
        assert!(asked[3].ends_with("/user ghu_a"), "{asked:?}");
        assert!(Github::status(&gh.paths).pending.is_none());

        // An ending token is refreshed with the client ID alone
        let mut s = gh.stored().unwrap();
        s.expires = now() + 10;
        gh.store(&s).unwrap();
        script.replies.lock().unwrap().extend([
            reply(200, json!({"access_token": "ghu_b", "expires_in": 28800, "refresh_token": "ghr_s", "refresh_token_expires_in": 15897600})),
            reply(201, json!({"token": "AREG", "expires_at": "2026-12-16T12:00:00Z"})),
        ]);
        assert_eq!(gh.registration_token("falkoss").unwrap(), "AREG");
        let asked = script.asked.lock().unwrap().clone();
        let refresh = &asked[asked.len() - 2];
        assert!(refresh.contains("grant_type=refresh_token") && refresh.contains("refresh_token=ghr_r"), "{refresh}");
        assert!(asked.last().unwrap().ends_with("/orgs/falkoss/actions/runners/registration-token ghu_b"));

        // A removed VM's runners go – only its own
        script.replies.lock().unwrap().extend([
            reply(200, json!({"runners": [
                {"id": 1, "name": "ci@mac-falkoss"}, {"id": 2, "name": "ci@mac-falkoss-2"}, {"id": 3, "name": "other@mac-falkoss"}
            ]})),
            reply(204, Value::Null),
            reply(204, Value::Null),
        ]);
        assert_eq!(gh.deregister("falkoss", "ci", "mac").unwrap(), vec!["ci@mac-falkoss", "ci@mac-falkoss-2"]);
        assert!(
            script
                .asked
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .starts_with("DELETE https://api.github.com/orgs/falkoss/actions/runners/2")
        );

        gh.sign_out().unwrap();
        assert!(memory.0.lock().unwrap().is_empty());
        assert!(Github::account(&gh.paths).is_none());
        assert!(matches!(gh.access_token(), Err(e) if e.code() == Some(codes::AUTH)));
    }

    use serde_json::json;
}
