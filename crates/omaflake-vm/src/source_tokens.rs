// SPDX-License-Identifier: AGPL-3.0-or-later
//! Fine-grained GitHub tokens of private recipe sources (RecipeSources.swift `SourceTokens`) – never in config.json.
//!
//! - **macOS:** the login Keychain (`security-framework`, generic password, service `SourceTokens::SERVICE`, account =
//!   `RecipeSource::id`, label "omaflake recipe source <name>").
//! - **Linux:** the Secret Service over D-Bus (GNOME Keyring, KWallet, KeePassXC …; `kernoid-crypt`)
//!   with the same service and account as attributes and the same label. When none is reachable – a server, an SSH
//!   session without a desktop – the token goes to `$XDG_CONFIG_HOME/omaflake/tokens.json` (default `~/.config`; the
//!   file 0600, its folder 0700), **unencrypted**; where it was put is returned, so the caller can say so.
//!
//! The system store is a trait (`SecretStore`), so tests run against a fake and a temporary file, never the user's
//! Keychain or keyring.

use crate::file_format::FormatFiles;
use crate::recipe_sources::LocalSource;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use omaflake_core::codes;
use omaflake_core::error::{Error, IoContext, Result};
use omaflake_core::file_format::{FileFormat, Step};
use omaflake_core::recipe_sources::RecipeSource;
use omaflake_core::vm_err;

/// Where a token was put
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenPlace {
    /// The login Keychain (macOS)
    Keychain,
    /// The desktop's keyring through the Secret Service (Linux)
    Keyring,
    /// tokens.json – no keyring was reachable
    File(PathBuf),
}

impl TokenPlace {
    /// What to tell the user beside "added": only the file needs a word
    pub fn note(&self) -> Option<String> {
        match self {
            TokenPlace::File(path) => {
                Some(format!("The token is stored unencrypted in {} – no keyring", path.display()))
            }
            _ => None,
        }
    }
}

/// Why a system store could not do something
#[derive(Debug)]
pub enum StoreError {
    /// No store reachable (no session bus, no Secret Service, no answer): the file takes over
    Unavailable,
    /// It is locked and stayed so, or the person refused
    Locked,
    /// The store answered with another error
    Failed(Error),
}

/// What to do about a secret that is there but cannot be read now
fn locked() -> Error {
    if cfg!(target_os = "macos") {
        vm_err!(
            codes::PREREQUISITE,
            "The Keychain is locked, or omaflake may not read its item – unlock it or allow it in the dialog, then try again"
        )
    } else {
        vm_err!(codes::PREREQUISITE, "The keyring is locked – unlock it, then try again")
    }
}

/// The same about one that was to be removed: it is still there
fn not_removed() -> Error {
    if cfg!(target_os = "macos") {
        vm_err!(
            codes::PREREQUISITE,
            "Not removed – the Keychain is locked, or omaflake may not change its item. Unlock it or allow it in the dialog, then try again"
        )
    } else {
        vm_err!(codes::PREREQUISITE, "Not removed – the keyring is locked. Unlock it, then try again")
    }
}

/// A system store for secrets – the Keychain or the Secret Service (a fake in tests)
pub trait SecretStore {
    /// Where a token stored here is
    fn place(&self) -> TokenPlace;
    fn get(&self, account: &str) -> std::result::Result<Option<String>, StoreError>;
    /// Whether there is an item – without reading the secret (no prompt)
    fn has(&self, account: &str) -> std::result::Result<bool, StoreError>;
    fn set(&self, account: &str, label: &str, token: &str) -> std::result::Result<(), StoreError>;
    fn delete(&self, account: &str) -> std::result::Result<(), StoreError>;
}

// MARK: The file

static TOKENS_STEPS: [Step; 1] = [|_| Ok(())];

/// tokens.json: `{"$schema": …/tokens/v1.json, "tokens": {"<source id>": "<token>"}}`
#[derive(Debug, Default, Serialize, Deserialize)]
struct TokensFile {
    #[serde(default)]
    tokens: BTreeMap<String, String>,
}

/// The file tokens go to without a keyring
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenFile {
    pub path: PathBuf,
}

impl TokenFile {
    /// Schema `tokens` (plan B114); version 1 is the first
    pub const FILE_FORMAT: FileFormat = FileFormat::new("tokens", "tokens.json", 1, &TOKENS_STEPS);

    /// `$XDG_CONFIG_HOME/omaflake/tokens.json`, `~/.config/…` without it (a relative one is ignored, as the XDG spec says)
    pub fn standard() -> TokenFile {
        Self::under(std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from), &crate::platform::home_dir())
    }

    pub fn under(config_home: Option<PathBuf>, home: &Path) -> TokenFile {
        let config = config_home.filter(|c| c.is_absolute()).unwrap_or_else(|| home.join(".config"));
        TokenFile { path: config.join("omaflake").join("tokens.json") }
    }

    fn load(&self) -> Result<BTreeMap<String, String>> {
        let Ok(data) = std::fs::read(&self.path) else { return Ok(BTreeMap::new()) };
        let (file, _): (TokensFile, bool) = Self::FILE_FORMAT.decode(&data)?;
        Ok(file.tokens)
    }

    fn save(&self, tokens: BTreeMap<String, String>) -> Result<()> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        Self::FILE_FORMAT.check_writable(&self.path)?;
        let dir = self.path.parent().unwrap_or_else(|| Path::new("."));
        if !dir.exists() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).with_path(dir)?;
        }
        let data = Self::FILE_FORMAT.encode(&TokensFile { tokens })?;
        // Written 0600 from the start (a temporary file next to it, then renamed)
        let tmp = dir.join(format!(".tokens.json.tmp-{}", std::process::id()));
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let _ = std::fs::remove_file(&tmp);
            let mut f =
                std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).with_path(&tmp)?;
            f.write_all(&data).with_path(&tmp)?;
        }
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).with_path(&tmp)?;
        std::fs::rename(&tmp, &self.path).with_path(&self.path)
    }

    pub fn get(&self, account: &str) -> Option<String> {
        self.load().ok()?.remove(account).filter(|t| !t.is_empty())
    }

    pub fn has(&self, account: &str) -> bool {
        self.get(account).is_some()
    }

    pub fn set(&self, account: &str, token: &str) -> Result<()> {
        let mut tokens = self.load()?;
        tokens.insert(account.to_string(), token.to_string());
        self.save(tokens)
    }

    /// Removes the account's token; the file goes once it holds none
    pub fn delete(&self, account: &str) -> Result<()> {
        if !self.path.exists() {
            return Ok(());
        }
        let mut tokens = self.load()?;
        if tokens.remove(account).is_none() {
            return Ok(());
        }
        if tokens.is_empty() {
            return std::fs::remove_file(&self.path).with_path(&self.path);
        }
        self.save(tokens)
    }
}

// MARK: Store and file together

/// A system store, with the file as the fallback where there is one (Linux)
pub struct Tokens {
    pub store: Box<dyn SecretStore>,
    pub file: Option<TokenFile>,
}

impl Tokens {
    /// This computer's: the Keychain on macOS; the Secret Service, else tokens.json, on Linux
    pub fn system() -> Tokens {
        #[cfg(target_os = "macos")]
        {
            Tokens { store: Box::new(keychain::Keychain), file: None }
        }
        #[cfg(target_os = "linux")]
        {
            Tokens { store: Box::new(secret_service_store::SecretServiceStore), file: Some(TokenFile::standard()) }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            Tokens { store: Box::new(NoStore), file: Some(TokenFile::standard()) }
        }
    }

    pub fn token(&self, source: &RecipeSource) -> Result<Option<String>> {
        self.get_account(&source.id())
    }

    pub fn has(&self, source: &RecipeSource) -> bool {
        self.has_account(&source.id())
    }

    /// Stores the token (None or "" removes it) and says where it went (None: removed), see `set_account`
    pub fn set(&self, token: Option<&str>, source: &RecipeSource) -> Result<Option<TokenPlace>> {
        self.set_account(&source.id(), &format!("omaflake recipe source {}", source.display_name()), token)
    }

    /// Any secret by its account (a source's ID, `credential:<id>` – plan B137). None: there is none; one in a store that
    /// stayed locked is an error that says what to do.
    pub fn get_account(&self, account: &str) -> Result<Option<String>> {
        let kept = self.store.get(account);
        if let Ok(Some(token)) = kept {
            return Ok(Some(token));
        }
        if let Some(token) = self.file.as_ref().and_then(|f| f.get(account)) {
            return Ok(Some(token));
        }
        match kept {
            Err(StoreError::Locked) => Err(locked()),
            Err(StoreError::Failed(e)) => Err(e),
            Ok(_) | Err(StoreError::Unavailable) => Ok(None),
        }
    }

    pub fn has_account(&self, account: &str) -> bool {
        matches!(self.store.has(account), Ok(true)) || self.file.as_ref().is_some_and(|f| f.has(account))
    }

    /// Stores a secret under `account` (None or "" removes it: an error means it is still there). An older one is
    /// replaced where the new one goes and removed from the other place only once that one is kept – when storing fails,
    /// the old one still counts.
    pub fn set_account(&self, account: &str, label: &str, token: Option<&str>) -> Result<Option<TokenPlace>> {
        let Some(token) = token.filter(|t| !t.is_empty()) else {
            self.delete_kept(account)?;
            if let Some(file) = &self.file {
                file.delete(account)?;
            }
            return Ok(None);
        };
        match self.store.set(account, label, token) {
            Ok(()) => {
                if let Some(file) = &self.file {
                    file.delete(account)?;
                }
                Ok(Some(self.store.place()))
            }
            Err(StoreError::Locked) => Err(vm_err!("The keyring was not unlocked – the token was not stored")),
            Err(StoreError::Failed(e)) => Err(e),
            Err(StoreError::Unavailable) => {
                let file = self.file.as_ref().ok_or_else(|| Error::unsupported("Storing a token (no keychain)"))?;
                file.set(account, token)?;
                // One in the store would be read before the file's
                self.delete_kept(account)?;
                Ok(Some(TokenPlace::File(file.path.clone())))
            }
        }
    }

    /// Removes the store's secret; without a store there is none
    fn delete_kept(&self, account: &str) -> Result<()> {
        match self.store.delete(account) {
            Ok(()) | Err(StoreError::Unavailable) => Ok(()),
            Err(StoreError::Locked) => Err(not_removed()),
            Err(StoreError::Failed(e)) => Err(e),
        }
    }
}

/// No system store (neither macOS nor Linux): every token goes to the file
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
struct NoStore;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
impl SecretStore for NoStore {
    fn place(&self) -> TokenPlace {
        TokenPlace::Keyring
    }
    fn get(&self, _: &str) -> std::result::Result<Option<String>, StoreError> {
        Err(StoreError::Unavailable)
    }
    fn has(&self, _: &str) -> std::result::Result<bool, StoreError> {
        Err(StoreError::Unavailable)
    }
    fn set(&self, _: &str, _: &str, _: &str) -> std::result::Result<(), StoreError> {
        Err(StoreError::Unavailable)
    }
    fn delete(&self, _: &str) -> std::result::Result<(), StoreError> {
        Err(StoreError::Unavailable)
    }
}

/// The tokens of this computer's store – what the CLI and the core API use
pub enum SourceTokens {}

impl SourceTokens {
    pub const SERVICE: &'static str = "app.omaflake.recipe-source";

    /// The stored token; None: there is none. A store that stayed locked is an error.
    pub fn token(source: &RecipeSource) -> Result<Option<String>> {
        Tokens::system().token(source)
    }

    /// A token is stored for this source. Reads only the item's attributes, not the secret: no Keychain prompt, also
    /// for an item another program (an older omaflake) wrote.
    pub fn has(source: &RecipeSource) -> bool {
        Tokens::system().has(source)
    }

    /// Stores the token (None or "" removes it); where it went (`TokenPlace::note` says when it is a file)
    pub fn set(token: Option<&str>, source: &RecipeSource) -> Result<Option<TokenPlace>> {
        Tokens::system().set(token, source)
    }
}

// MARK: macOS

/// Plan B204: a newly built omaf (ad hoc signed: a new signature) reading a Keychain item makes macOS ask in a dialog
/// whether it may – until someone answers, the read waits and nothing says why. A read that takes longer than
/// `KEYCHAIN_PATIENCE` says so: through the hook the service sets (a message in every client), else on standard error.
#[cfg(target_os = "macos")]
pub mod keychain_wait {
    use std::sync::Mutex;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Duration;

    pub const KEYCHAIN_PATIENCE: Duration = Duration::from_secs(3);
    pub const WAITING: &str =
        "Waiting for the Keychain – macOS asks whether omaflake may read its item; answer its dialog";

    type Hook = Box<dyn Fn() + Send + Sync>;
    static HOOK: Mutex<Option<Hook>> = Mutex::new(None);

    /// What says that a read waits (the service: a message to its clients)
    pub fn set_hook(hook: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut h) = HOOK.lock() {
            *h = Some(Box::new(hook));
        }
    }

    fn say() {
        match HOOK.lock().ok().as_ref().and_then(|h| h.as_ref()) {
            Some(hook) => hook(),
            None => eprintln!("omaf: {WAITING}"),
        }
    }

    /// Runs `read`; when it takes longer than `KEYCHAIN_PATIENCE`, says why it waits
    pub fn watch<T>(read: impl FnOnce() -> T) -> T {
        let (done, wait) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            if matches!(wait.recv_timeout(KEYCHAIN_PATIENCE), Err(RecvTimeoutError::Timeout)) {
                say();
            }
        });
        let result = read();
        let _ = done.send(());
        result
    }
}

#[cfg(target_os = "macos")]
mod keychain {
    use super::{SecretStore, SourceTokens, StoreError, TokenPlace};
    use omaflake_core::vm_err;

    pub struct Keychain;

    /// errSecItemNotFound
    const NOT_FOUND: i32 = -25300;
    /// errSecNotAvailable, errSecNoSuchKeychain, errSecNoDefaultKeychain
    const NO_KEYCHAIN: [i32; 3] = [-25291, -25294, -25307];
    /// errSecUserCanceled, errSecAuthFailed, errSecInteractionNotAllowed (over SSH), errSecInteractionRequired
    const REFUSED: [i32; 4] = [-128, -25293, -25308, -25315];

    /// Why an item was not read or removed; None: there is no such item
    fn refusal(code: i32) -> Option<StoreError> {
        match code {
            NOT_FOUND => None,
            code if NO_KEYCHAIN.contains(&code) => Some(StoreError::Unavailable),
            code if REFUSED.contains(&code) => Some(StoreError::Locked),
            code => Some(StoreError::Failed(vm_err!("The Keychain answered with an error ({})", code))),
        }
    }

    #[cfg(test)]
    #[test]
    fn a_locked_keychain_is_not_an_empty_one() {
        assert!(refusal(-25300).is_none());
        assert!(matches!(refusal(-25307), Some(StoreError::Unavailable)));
        for code in REFUSED {
            assert!(matches!(refusal(code), Some(StoreError::Locked)), "{code}");
        }
        assert!(matches!(refusal(-50), Some(StoreError::Failed(e)) if e.message().contains("-50")));
    }

    impl SecretStore for Keychain {
        fn place(&self) -> TokenPlace {
            TokenPlace::Keychain
        }

        fn get(&self, account: &str) -> Result<Option<String>, StoreError> {
            let read = super::keychain_wait::watch(|| {
                security_framework::passwords::get_generic_password(SourceTokens::SERVICE, account)
            });
            match read {
                Ok(data) => Ok(String::from_utf8(data).ok()),
                Err(e) => refusal(e.code()).map_or(Ok(None), Err),
            }
        }

        fn has(&self, account: &str) -> Result<bool, StoreError> {
            use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
            Ok(ItemSearchOptions::new()
                .class(ItemClass::generic_password())
                .service(SourceTokens::SERVICE)
                .account(account)
                .load_attributes(true)
                .limit(Limit::Max(1))
                .search()
                .is_ok_and(|found| !found.is_empty()))
        }

        fn set(&self, account: &str, label: &str, token: &str) -> Result<(), StoreError> {
            use security_framework::item::{ItemClass, ItemSearchOptions, ItemUpdateOptions, update_item};
            super::keychain_wait::watch(|| {
                security_framework::passwords::set_generic_password(SourceTokens::SERVICE, account, token.as_bytes())
            })
            .map_err(|e| match refusal(e.code()) {
                Some(StoreError::Locked) => StoreError::Locked,
                _ => StoreError::Failed(vm_err!("Cannot store the token in the Keychain ({})", e.code())),
            })?;
            // Its name in Keychain Access, apart: with the password it would be what an older item is looked for by, and
            // one that had another name would not be found. The password is stored whatever comes of it.
            let mut item = ItemSearchOptions::new();
            item.class(ItemClass::generic_password()).service(SourceTokens::SERVICE).account(account);
            let _ = update_item(&item, ItemUpdateOptions::new().set_label(label));
            Ok(())
        }

        fn delete(&self, account: &str) -> Result<(), StoreError> {
            super::keychain_wait::watch(|| {
                security_framework::passwords::delete_generic_password(SourceTokens::SERVICE, account)
            })
            .or_else(|e| refusal(e.code()).map_or(Ok(()), Err))
        }
    }
}

// MARK: Linux

#[cfg(target_os = "linux")]
mod secret_service_store {
    use std::collections::BTreeMap;
    use std::sync::mpsc;
    use std::time::Duration;

    use kernoid_crypt::keystore::{Error as KeyringError, secret_service::Secrets};

    use super::{SecretStore, SourceTokens, StoreError, TokenPlace};

    /// The Secret Service of the session bus. Every call runs on its own thread with a time limit: a keyring that never
    /// answers is treated as none.
    pub struct SecretServiceStore;

    /// Reading: a few seconds; storing may wait for the user to unlock the keyring – longer than a service that does not
    /// answer takes to be given up (30 s), so past it the user was asked
    const READ: Duration = Duration::from_secs(5);
    const WRITE: Duration = Duration::from_secs(60);

    /// What omaflake's items are found by – not `keystore::get`'s, whose account is `username`: items kept since 0.4
    /// have to stay readable
    fn attributes(account: &str) -> BTreeMap<String, String> {
        let pairs = [("service", SourceTokens::SERVICE), ("account", account)];
        pairs.into_iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    /// A session bus can be there at all: an address, or the systemd user bus socket
    fn session_bus() -> bool {
        std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|a| !a.is_empty())
            || std::env::var_os("XDG_RUNTIME_DIR")
                .is_some_and(|d| !d.is_empty() && std::path::Path::new(&d).join("bus").exists())
    }

    /// A keyring that stayed locked or refused is an answer: the token must not go to the file instead. Anything else – no
    /// service, no session, no collection – is as if there were no keyring.
    pub(super) fn mapped(e: KeyringError) -> StoreError {
        match e {
            KeyringError::Refused(_) => StoreError::Locked,
            _ => StoreError::Unavailable,
        }
    }

    fn run<T: Send + 'static>(
        limit: Duration,
        f: impl FnOnce(&mut Secrets) -> Result<T, KeyringError> + Send + 'static,
    ) -> Result<T, StoreError> {
        if !session_bus() {
            return Err(StoreError::Unavailable);
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = Secrets::open().and_then(|mut secrets| f(&mut secrets));
            let _ = tx.send(result);
        });
        match rx.recv_timeout(limit) {
            Ok(result) => result.map_err(mapped),
            Err(_) if limit == WRITE => Err(StoreError::Locked),
            Err(_) => Err(StoreError::Unavailable),
        }
    }

    impl SecretStore for SecretServiceStore {
        fn place(&self) -> TokenPlace {
            TokenPlace::Keyring
        }

        fn get(&self, account: &str) -> Result<Option<String>, StoreError> {
            let item = attributes(account);
            match run(READ, move |secrets| secrets.get(&item)) {
                Ok(secret) => Ok(secret.and_then(|s| String::from_utf8(s).ok())),
                // No answer in time, but it is there: the desktop still asks to unlock it
                Err(StoreError::Unavailable) if matches!(self.has(account), Ok(true)) => Err(StoreError::Locked),
                Err(e) => Err(e),
            }
        }

        fn has(&self, account: &str) -> Result<bool, StoreError> {
            let item = attributes(account);
            run(READ, move |secrets| secrets.has(&item))
        }

        fn set(&self, account: &str, label: &str, token: &str) -> Result<(), StoreError> {
            let (item, label, token) = (attributes(account), label.to_string(), token.to_string());
            run(WRITE, move |secrets| secrets.set(&label, &item, token.as_bytes()))
        }

        fn delete(&self, account: &str) -> Result<(), StoreError> {
            let item = attributes(account);
            // May ask to unlock it, as storing does
            match run(WRITE, move |secrets| secrets.delete(&item)) {
                Err(StoreError::Unavailable) if matches!(self.has(account), Ok(true)) => Err(StoreError::Locked),
                done => done,
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn only_a_refusal_is_an_answer() {
        assert!(matches!(mapped(KeyringError::Refused("locked".into())), StoreError::Locked));
        assert!(matches!(mapped(KeyringError::Unreachable("no bus".into())), StoreError::Unavailable));
        assert!(matches!(mapped(KeyringError::Other("no collection".into())), StoreError::Unavailable));
    }
}

/// The JSON object of tokens.json, for the schema test
#[cfg(test)]
pub(crate) fn sample_file() -> Vec<u8> {
    let mut tokens = BTreeMap::new();
    tokens.insert("github:o/r".to_string(), "t".to_string());
    TokenFile::FILE_FORMAT.encode(&TokensFile { tokens }).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;

    /// A keyring in memory; `reachable` false = no Secret Service, `locked` = the user does not unlock it
    struct Fake {
        reachable: bool,
        locked: bool,
        items: RefCell<HashMap<String, (String, String)>>,
    }

    impl Fake {
        fn new(reachable: bool) -> Fake {
            Fake { reachable, locked: false, items: RefCell::new(HashMap::new()) }
        }
        fn up(&self) -> std::result::Result<(), StoreError> {
            if self.reachable { Ok(()) } else { Err(StoreError::Unavailable) }
        }
    }

    impl SecretStore for std::rc::Rc<Fake> {
        fn place(&self) -> TokenPlace {
            TokenPlace::Keyring
        }
        fn get(&self, account: &str) -> std::result::Result<Option<String>, StoreError> {
            self.up()?;
            match self.items.borrow().get(account) {
                Some(_) if self.locked => Err(StoreError::Locked),
                item => Ok(item.map(|i| i.1.clone())),
            }
        }
        fn has(&self, account: &str) -> std::result::Result<bool, StoreError> {
            self.up()?;
            Ok(self.items.borrow().contains_key(account))
        }
        fn set(&self, account: &str, label: &str, token: &str) -> std::result::Result<(), StoreError> {
            self.up()?;
            if self.locked {
                return Err(StoreError::Locked);
            }
            self.items.borrow_mut().insert(account.into(), (label.into(), token.into()));
            Ok(())
        }
        fn delete(&self, account: &str) -> std::result::Result<(), StoreError> {
            self.up()?;
            if self.locked && self.items.borrow().contains_key(account) {
                return Err(StoreError::Locked);
            }
            self.items.borrow_mut().remove(account);
            Ok(())
        }
    }

    fn source() -> RecipeSource {
        RecipeSource::parse("https://github.com/someone/private-recipes", true).unwrap()
    }

    fn tokens(fake: &std::rc::Rc<Fake>, dir: &Path) -> Tokens {
        Tokens { store: Box::new(fake.clone()), file: Some(TokenFile::under(Some(dir.to_path_buf()), dir)) }
    }

    #[test]
    fn the_keyring_first() {
        let dir = tempfile::tempdir().unwrap();
        let fake = std::rc::Rc::new(Fake::new(true));
        let t = tokens(&fake, dir.path());
        let s = source();
        assert!(!t.has(&s) && t.token(&s).unwrap().is_none());
        assert_eq!(t.set(Some("ghp_x"), &s).unwrap(), Some(TokenPlace::Keyring));
        assert!(t.has(&s));
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("ghp_x"));
        let items = fake.items.borrow();
        let (label, _) = &items[&s.id()];
        assert_eq!(label, &format!("omaflake recipe source {}", s.display_name()));
        drop(items);
        assert!(!dir.path().join("omaflake/tokens.json").exists());
        assert_eq!(t.set(None, &s).unwrap(), None);
        assert!(!t.has(&s) && fake.items.borrow().is_empty());
    }

    #[test]
    fn without_a_keyring_a_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let fake = std::rc::Rc::new(Fake::new(false));
        let t = tokens(&fake, dir.path());
        let s = source();
        let file = dir.path().join("omaflake/tokens.json");
        let place = t.set(Some("ghp_y"), &s).unwrap().unwrap();
        assert_eq!(place, TokenPlace::File(file.clone()));
        assert!(place.note().unwrap().contains("unencrypted"), "{:?}", place.note());
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(file.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(t.has(&s));
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("ghp_y"));
        let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["$schema"], "https://omaflake.dev/schema/tokens/v1.json");
        assert_eq!(written["tokens"][s.id()], "ghp_y");
        // another source's token stays when one is removed; the file goes with the last
        let other = RecipeSource::parse("https://github.com/someone/more", true).unwrap();
        t.set(Some("ghp_z"), &other).unwrap();
        t.set(None, &s).unwrap();
        assert!(!t.has(&s) && t.has(&other));
        t.set(None, &other).unwrap();
        assert!(!file.exists());
    }

    /// Who does not unlock the keyring has not agreed to a token anyone can read in a file
    #[test]
    fn a_locked_keyring_writes_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let fake = std::rc::Rc::new(Fake { locked: true, ..Fake::new(true) });
        let t = tokens(&fake, dir.path());
        let s = source();
        let error = t.set(Some("ghp_x"), &s).unwrap_err();
        assert!(error.message().contains("not unlocked"), "{error}");
        assert!(!t.has(&s) && t.token(&s).unwrap().is_none());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// "None stored" would send the user to set a password that is there
    #[test]
    fn a_locked_keyring_is_not_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, other) = (source(), RecipeSource::parse("https://github.com/someone/more", true).unwrap());
        let items = RefCell::new(HashMap::from([(kept.id(), (String::new(), "ghp_x".to_string()))]));
        let fake = std::rc::Rc::new(Fake { locked: true, items, ..Fake::new(true) });
        let t = tokens(&fake, dir.path());
        assert!(t.has(&kept));
        let error = t.token(&kept).unwrap_err();
        assert!(error.message().contains("is locked") && error.message().contains("unlock it"), "{error}");
        assert_eq!(error.code(), Some(codes::PREREQUISITE));
        assert_eq!(t.token(&other).unwrap(), None);
        // One in the file is read all the same
        t.file.as_ref().unwrap().set(&kept.id(), "ghp_file").unwrap();
        assert_eq!(t.token(&kept).unwrap().as_deref(), Some("ghp_file"));
    }

    /// "Removed" is said only of what is gone; once unlocked, it goes
    #[test]
    fn a_locked_keyring_keeps_what_was_to_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        let s = source();
        let items = || RefCell::new(HashMap::from([(source().id(), (String::new(), "ghp_x".to_string()))]));
        let locked = std::rc::Rc::new(Fake { locked: true, items: items(), ..Fake::new(true) });
        let error = tokens(&locked, dir.path()).set(None, &s).unwrap_err();
        assert!(error.message().starts_with("Not removed") && error.message().contains("try again"), "{error}");
        assert!(tokens(&locked, dir.path()).has(&s));
        // What is not there needs no unlocking
        let other = RecipeSource::parse("https://github.com/someone/more", true).unwrap();
        tokens(&locked, dir.path()).set(None, &other).unwrap();
        let open = std::rc::Rc::new(Fake { items: items(), ..Fake::new(true) });
        let t = tokens(&open, dir.path());
        t.set(None, &s).unwrap();
        assert!(!t.has(&s));
    }

    /// The old one counts until the new one is kept
    #[test]
    fn a_token_that_is_not_stored_leaves_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let s = source();
        tokens(&std::rc::Rc::new(Fake::new(false)), dir.path()).set(Some("old"), &s).unwrap();
        let locked = std::rc::Rc::new(Fake { locked: true, ..Fake::new(true) });
        let t = tokens(&locked, dir.path());
        assert!(t.set(Some("new"), &s).is_err());
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("old"));
    }

    /// A token moves out of the file once the keyring is there (stored again)
    #[test]
    fn never_in_both() {
        let dir = tempfile::tempdir().unwrap();
        let s = source();
        let off = std::rc::Rc::new(Fake::new(false));
        tokens(&off, dir.path()).set(Some("old"), &s).unwrap();
        let on = std::rc::Rc::new(Fake::new(true));
        let t = tokens(&on, dir.path());
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("old"));
        assert_eq!(t.set(Some("new"), &s).unwrap(), Some(TokenPlace::Keyring));
        assert!(!dir.path().join("omaflake/tokens.json").exists());
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("new"));
    }

    #[test]
    fn the_files_place() {
        let home = Path::new("/home/u");
        assert_eq!(TokenFile::under(None, home).path, Path::new("/home/u/.config/omaflake/tokens.json"));
        assert_eq!(TokenFile::under(Some("rel".into()), home).path, Path::new("/home/u/.config/omaflake/tokens.json"));
        assert_eq!(TokenFile::under(Some("/x".into()), home).path, Path::new("/x/omaflake/tokens.json"));
    }

    /// A newer tokens.json (a newer omaflake's) is not overwritten
    #[test]
    fn a_newer_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let file = TokenFile::under(Some(dir.path().to_path_buf()), dir.path());
        std::fs::create_dir_all(file.path.parent().unwrap()).unwrap();
        std::fs::write(&file.path, br#"{"$schema":"https://omaflake.dev/schema/tokens/v9.json","tokens":{}}"#).unwrap();
        assert!(file.set("a", "b").is_err());
    }
}
