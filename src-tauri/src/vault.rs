//! Encrypted credential vault, stored inside the data folder so it travels with it.
//!
//! ```text
//! <root>/vault.edgevault   JSON: kdf params, data key wrapped by the master password (and by a recovery key),
//!                          and the secrets encrypted with that data key (XChaCha20-Poly1305)
//! ```
//!
//! Envelope encryption: a random 32-byte *data key* encrypts the secrets. The master password (Argon2id) only
//! wraps that data key, so changing the password never re-encrypts the secrets, and a recovery key can wrap the
//! same data key. "Remember on this device" keeps the data key in the OS keychain, scoped to this vault's folder id.
//! Secrets never leave Rust except through `reveal`, which asks for the master password again.

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chacha20poly1305::{
    aead::{Aead, Payload},
    KeyInit, XChaCha20Poly1305, XNonce,
};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::store::Store;

pub const VAULT_FILE: &str = "vault.edgevault";
const AAD_WRAP: &[u8] = b"edge-vault-v1-wrap";
const AAD_RECOVERY: &[u8] = b"edge-vault-v1-recovery";
const AAD_BODY: &[u8] = b"edge-vault-v1-body";
const KEYRING_SERVICE: &str = "EdgePane Vault";

type Key = Zeroizing<[u8; 32]>;
type Res<T> = Result<T, String>;

// -------------------------------------------------------------------- file format

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Kdf {
    alg: String,
    /// memory in KiB
    m: u32,
    t: u32,
    p: u32,
    salt: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Sealed {
    nonce: String,
    ct: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct VaultFile {
    v: u8,
    /// vault id: ties the keychain entry to this vault
    id: String,
    /// bumped on every write; lets a copy that was changed on another machine be noticed
    rev: u64,
    kdf: Kdf,
    wrapped: Sealed,
    recovery: Option<Sealed>,
    body: Sealed,
}

/// Everything saved for one server. Every field is optional.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Secret {
    pub password: Option<String>,
    /// full text of the private key (so it travels with the vault; a path would not)
    pub key_pem: Option<String>,
    pub passphrase: Option<String>,
    pub sudo: Option<String>,
    /// a Git host token (a connected account, not a server)
    pub token: Option<String>,
}

impl Secret {
    fn wipe(&mut self) {
        for s in [&mut self.password, &mut self.key_pem, &mut self.passphrase, &mut self.sudo, &mut self.token].into_iter().flatten() {
            s.zeroize();
        }
    }
    fn is_empty(&self) -> bool {
        self.password.is_none() && self.key_pem.is_none() && self.passphrase.is_none() && self.sudo.is_none() && self.token.is_none()
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Body {
    secrets: HashMap<String, Secret>,
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("system random source");
    b
}

fn derive(password: &str, kdf: &Kdf) -> Res<Key> {
    let salt = B64.decode(&kdf.salt).map_err(|_| "Vault file is damaged (salt)")?;
    let params = Params::new(kdf.m, kdf.t, kdf.p, Some(32)).map_err(|e| e.to_string())?;
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), &salt, &mut *out)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

fn seal(key: &[u8; 32], aad: &[u8], plain: &[u8]) -> Res<Sealed> {
    let nonce = random::<24>();
    let c = XChaCha20Poly1305::new_from_slice(key).map_err(|e| e.to_string())?;
    let n = XNonce::try_from(&nonce[..]).map_err(|_| "Encryption failed")?;
    let ct = c.encrypt(&n, Payload { msg: plain, aad }).map_err(|_| "Encryption failed")?;
    Ok(Sealed { nonce: B64.encode(nonce), ct: B64.encode(ct) })
}

fn open(key: &[u8; 32], aad: &[u8], s: &Sealed) -> Option<Zeroizing<Vec<u8>>> {
    let nonce = B64.decode(&s.nonce).ok().filter(|n| n.len() == 24)?;
    let ct = B64.decode(&s.ct).ok()?;
    let c = XChaCha20Poly1305::new_from_slice(key).ok()?;
    let n = XNonce::try_from(&nonce[..]).ok()?;
    c.decrypt(&n, Payload { msg: &ct, aad }).ok().map(Zeroizing::new)
}

fn key_from(bytes: &[u8]) -> Option<Key> {
    let a: [u8; 32] = bytes.try_into().ok()?;
    Some(Zeroizing::new(a))
}

/// 32 random bytes shown as groups of 4 letters/digits, e.g. `ABCD-EFGH-…` (base32, no padding).
fn recovery_text(k: &[u8; 32]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for b in k {
        buf = (buf << 8) | *b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(A[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(A[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-")
}

fn parse_recovery(text: &str) -> Option<Key> {
    let (mut buf, mut bits) = (0u32, 0u32);
    let mut out = Vec::new();
    for c in text.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        let v = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u32 - 'A' as u32,
            c @ '2'..='7' => c as u32 - '2' as u32 + 26,
            _ => return None,
        };
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    key_from(&out)
}

// -------------------------------------------------------------------- vault

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub exists: bool,
    pub unlocked: bool,
    /// this device holds the unlock key in its keychain
    pub remembered: bool,
    pub servers: usize,
}

struct Unlocked {
    dk: Key,
    secrets: HashMap<String, Secret>,
    last_used: Instant,
}

impl Drop for Unlocked {
    fn drop(&mut self) {
        self.secrets.values_mut().for_each(Secret::wipe);
    }
}

pub struct Vault {
    store: Arc<Store>,
    state: Mutex<Option<Unlocked>>,
    /// m, t, p for new vaults; tests lower these
    cost: Mutex<(u32, u32, u32)>,
    /// tried once per app run (and once per vault) so a manual Lock stays locked
    auto_tried: Mutex<Option<String>>,
}

impl Vault {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store, state: Mutex::new(None), cost: Mutex::new((65_536, 3, 1)), auto_tried: Mutex::new(None) }
    }

    fn path(&self) -> PathBuf {
        self.store.root().join(VAULT_FILE)
    }

    fn read_file(&self) -> Res<Option<VaultFile>> {
        match fs::read_to_string(self.path()) {
            Ok(s) => serde_json::from_str(&s).map(Some).map_err(|_| "The vault file is damaged".to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Atomic replace, keeping the previous version as `.bak`.
    fn write_file(&self, f: &VaultFile) -> Res<()> {
        let path = self.path();
        let tmp = path.with_extension("edgevault.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(f).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        if path.exists() {
            let _ = fs::copy(&path, path.with_extension("edgevault.bak"));
        }
        fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    fn keyring(id: &str) -> Option<keyring::Entry> {
        keyring::Entry::new(KEYRING_SERVICE, id).ok()
    }

    fn remembered_key(id: &str) -> Option<Key> {
        let text = Self::keyring(id)?.get_password().ok()?;
        key_from(&B64.decode(text).ok()?)
    }

    fn remember(id: &str, dk: &Key, on: bool) {
        if let Some(e) = Self::keyring(id) {
            if on {
                let _ = e.set_password(&B64.encode(**dk));
            } else {
                let _ = e.delete_credential();
            }
        }
    }

    fn load_body(dk: &Key, f: &VaultFile) -> Option<HashMap<String, Secret>> {
        let plain = open(dk, AAD_BODY, &f.body)?;
        serde_json::from_slice::<Body>(&plain).ok().map(|b| b.secrets)
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, Option<Unlocked>> {
        self.state.lock().unwrap()
    }

    fn set_unlocked(&self, dk: Key, secrets: HashMap<String, Secret>) {
        *self.lock_state() = Some(Unlocked { dk, secrets, last_used: Instant::now() });
    }

    /// On startup: unlock silently when this device remembers the vault's key.
    pub fn try_auto_unlock(&self) {
        let Ok(Some(f)) = self.read_file() else { return };
        {
            let mut tried = self.auto_tried.lock().unwrap();
            if tried.as_deref() == Some(f.id.as_str()) {
                return;
            }
            *tried = Some(f.id.clone());
        }
        if self.lock_state().is_some() {
            return;
        }
        if let Some(dk) = Self::remembered_key(&f.id) {
            if let Some(secrets) = Self::load_body(&dk, &f) {
                self.set_unlocked(dk, secrets);
            }
        }
    }

    pub fn status(&self) -> Status {
        let f = self.read_file().ok().flatten();
        let unlocked = self.lock_state().is_some();
        Status {
            exists: f.is_some(),
            unlocked,
            remembered: f.as_ref().is_some_and(|f| Self::remembered_key(&f.id).is_some()),
            servers: self.lock_state().as_ref().map(|u| u.secrets.keys().filter(|k| !k.starts_with("git:")).count()).unwrap_or(0),
        }
    }

    /// Lock when nothing has used the vault for `mins` minutes (0 = never).
    pub fn lock_if_idle(&self, mins: u32) {
        if mins == 0 {
            return;
        }
        let mut g = self.lock_state();
        if g.as_ref().is_some_and(|u| u.last_used.elapsed() > Duration::from_secs(mins as u64 * 60)) {
            *g = None;
        }
    }

    pub fn lock(&self) {
        *self.lock_state() = None;
    }

    /// Create a new vault. Returns the recovery key (shown once).
    pub fn create(&self, password: &str, remember: bool) -> Res<String> {
        if password.chars().count() < 8 {
            return Err("Use a master password of at least 8 characters".into());
        }
        if self.read_file()?.is_some() {
            return Err("A vault already exists in this data folder".into());
        }
        let (m, t, p) = *self.cost.lock().unwrap();
        let kdf = Kdf { alg: "argon2id".into(), m, t, p, salt: B64.encode(random::<16>()) };
        let mk = derive(password, &kdf)?;
        let dk: Key = Zeroizing::new(random::<32>());
        let rk: Key = Zeroizing::new(random::<32>());
        let secrets = HashMap::new();
        let f = VaultFile {
            v: 1,
            id: B64.encode(random::<12>()).replace(['/', '+', '='], "x"),
            rev: 1,
            kdf,
            wrapped: seal(&mk, AAD_WRAP, &*dk)?,
            recovery: Some(seal(&rk, AAD_RECOVERY, &*dk)?),
            body: seal(&dk, AAD_BODY, &serde_json::to_vec(&Body { secrets: secrets.clone() }).map_err(|e| e.to_string())?)?,
        };
        self.write_file(&f)?;
        *self.auto_tried.lock().unwrap() = Some(f.id.clone());
        Self::remember(&f.id, &dk, remember);
        self.set_unlocked(dk, secrets);
        Ok(recovery_text(&rk))
    }

    pub fn unlock(&self, password: &str, remember: bool) -> Res<()> {
        let f = self.read_file()?.ok_or("There is no vault yet")?;
        let dk = self.data_key(&f, password)?;
        let secrets = Self::load_body(&dk, &f).ok_or("The vault file is damaged")?;
        Self::remember(&f.id, &dk, remember);
        self.set_unlocked(dk, secrets);
        Ok(())
    }

    fn data_key(&self, f: &VaultFile, password: &str) -> Res<Key> {
        let mk = derive(password, &f.kdf)?;
        let plain = open(&mk, AAD_WRAP, &f.wrapped).ok_or("Wrong master password")?;
        key_from(&plain).ok_or_else(|| "The vault file is damaged".to_string())
    }

    /// Forgot the password: unlock with the recovery key and set a new password.
    pub fn recover(&self, recovery_key: &str, new_password: &str) -> Res<()> {
        if new_password.chars().count() < 8 {
            return Err("Use a master password of at least 8 characters".into());
        }
        let mut f = self.read_file()?.ok_or("There is no vault yet")?;
        let rk = parse_recovery(recovery_key).ok_or("That is not a valid recovery key")?;
        let sealed = f.recovery.clone().ok_or("This vault has no recovery key")?;
        let plain = open(&rk, AAD_RECOVERY, &sealed).ok_or("Wrong recovery key")?;
        let dk = key_from(&plain).ok_or("The vault file is damaged")?;
        let secrets = Self::load_body(&dk, &f).ok_or("The vault file is damaged")?;
        self.rewrap(&mut f, &dk, new_password)?;
        self.set_unlocked(dk, secrets);
        Ok(())
    }

    fn rewrap(&self, f: &mut VaultFile, dk: &Key, new_password: &str) -> Res<()> {
        let (m, t, p) = *self.cost.lock().unwrap();
        f.kdf = Kdf { alg: "argon2id".into(), m, t, p, salt: B64.encode(random::<16>()) };
        f.wrapped = seal(&*derive(new_password, &f.kdf)?, AAD_WRAP, &**dk)?;
        f.rev += 1;
        self.write_file(f)
    }

    pub fn change_password(&self, old: &str, new: &str) -> Res<()> {
        if new.chars().count() < 8 {
            return Err("Use a master password of at least 8 characters".into());
        }
        let mut f = self.read_file()?.ok_or("There is no vault yet")?;
        let dk = self.data_key(&f, old)?;
        self.rewrap(&mut f, &dk, new)
    }

    pub fn forget_device(&self) {
        if let Ok(Some(f)) = self.read_file() {
            if let Some(e) = Self::keyring(&f.id) {
                let _ = e.delete_credential();
            }
        }
    }

    /// Apply a change to the newest copy on disk (it may have been updated by a sync from another machine).
    fn mutate(&self, change: impl FnOnce(&mut HashMap<String, Secret>)) -> Res<()> {
        let mut g = self.lock_state();
        let u = g.as_mut().ok_or("VAULT_LOCKED")?;
        let mut f = self.read_file()?.ok_or("The vault file is missing")?;
        let mut latest = Self::load_body(&u.dk, &f).ok_or("The vault was replaced by a different one. Unlock it again.")?;
        change(&mut latest);
        f.rev += 1;
        f.body = seal(&u.dk, AAD_BODY, &serde_json::to_vec(&Body { secrets: latest.clone() }).map_err(|e| e.to_string())?)?;
        self.write_file(&f)?;
        u.secrets = latest;
        u.last_used = Instant::now();
        Ok(())
    }

    pub fn put(&self, id: &str, new: Secret) -> Res<()> {
        let id = id.to_string();
        self.mutate(|all| {
            if new.is_empty() {
                all.remove(&id);
            } else {
                all.insert(id, new);
            }
        })
    }

    /// Save several servers' secrets with one write (an import).
    pub fn put_many(&self, items: Vec<(String, Secret)>) -> Res<()> {
        self.mutate(|all| {
            for (id, s) in items {
                if !s.is_empty() {
                    all.insert(id, s);
                }
            }
        })
    }

    pub fn remove(&self, id: &str) -> Res<()> {
        if self.lock_state().is_none() {
            return Ok(());
        }
        self.mutate(|all| {
            all.remove(id);
        })
    }

    /// The secrets for one server, for connecting. `None` when nothing is saved for it.
    pub fn get(&self, id: &str) -> Res<Option<Secret>> {
        let mut g = self.lock_state();
        let u = g.as_mut().ok_or("VAULT_LOCKED")?;
        u.last_used = Instant::now();
        Ok(u.secrets.get(id).cloned())
    }

    /// Which servers have what saved, without exposing any value.
    pub fn summary(&self) -> Res<HashMap<String, Saved>> {
        let g = self.lock_state();
        let u = g.as_ref().ok_or("VAULT_LOCKED")?;
        Ok(u
            .secrets
            .iter()
            .map(|(k, s)| (k.clone(), Saved { password: s.password.is_some(), key: s.key_pem.is_some(), passphrase: s.passphrase.is_some(), sudo: s.sudo.is_some() }))
            .collect())
    }

    /// Show a saved secret again. Requires the master password even when the vault is already unlocked.
    pub fn reveal(&self, id: &str, master_password: &str) -> Res<Secret> {
        let f = self.read_file()?.ok_or("There is no vault yet")?;
        self.data_key(&f, master_password)?;
        self.get(id)?.ok_or_else(|| "Nothing is saved for this server".to_string())
    }

    #[cfg(test)]
    fn fast(&self) {
        *self.cost.lock().unwrap() = (64, 1, 1);
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Saved {
    pub password: bool,
    pub key: bool,
    pub passphrase: bool,
    pub sudo: bool,
}

/// Read a private key file for storing in the vault.
pub fn read_key_file(path: &str) -> Res<String> {
    if crate::ssh::is_network_path(path) {
        return Err("Key files on network shares are not used. Copy the key to this computer first.".into());
    }
    let p = crate::ssh::expand_home(path);
    let meta = fs::metadata(&p).map_err(|e| format!("Cannot read the key file: {e}"))?;
    if meta.len() > 64 * 1024 {
        return Err("That file is too large to be a private key".into());
    }
    let text = fs::read_to_string(&p).map_err(|e| format!("Cannot read the key file: {e}"))?;
    if !text.contains("PRIVATE KEY") {
        return Err("That file does not look like a private key".into());
    }
    Ok(text)
}

// ---------------------------------------------------------------- commands

use tauri::State;

use crate::commands::AppState;

fn note(state: &AppState, action: &str, target: &str, ok: bool) {
    state.store.audit(&crate::store::Audit { ts: crate::store::now(), server: "vault".into(), label: "Credential vault".into(), source: "ui".into(), category: "vault".into(), action: action.into(), target: target.into(), ok, ..Default::default() });
}

/// Vault work is deliberately slow (Argon2): keep it off the async runtime threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn vault_status(state: State<'_, AppState>) -> Res<Status> {
    Ok(state.vault.status())
}

/// Returns the recovery key: shown once, never stored in readable form.
#[tauri::command]
pub async fn vault_create(state: State<'_, AppState>, password: String, remember: bool) -> Res<String> {
    let v = state.vault.clone();
    let r = blocking(move || v.create(&password, remember)).await;
    note(&state, "Created the credential vault", "", r.is_ok());
    r
}

#[tauri::command]
pub async fn vault_unlock(state: State<'_, AppState>, password: String, remember: bool) -> Res<()> {
    let v = state.vault.clone();
    let r = blocking(move || v.unlock(&password, remember)).await;
    note(&state, "Unlocked the vault", "", r.is_ok());
    r
}

#[tauri::command]
pub async fn vault_recover(state: State<'_, AppState>, recovery_key: String, new_password: String) -> Res<()> {
    let v = state.vault.clone();
    let r = blocking(move || v.recover(&recovery_key, &new_password)).await;
    note(&state, "Unlocked the vault with the recovery key", "", r.is_ok());
    r
}

#[tauri::command]
pub async fn vault_lock(state: State<'_, AppState>) -> Res<()> {
    state.vault.lock();
    Ok(())
}

#[tauri::command]
pub async fn vault_change_password(state: State<'_, AppState>, old: String, new: String) -> Res<()> {
    let v = state.vault.clone();
    let r = blocking(move || v.change_password(&old, &new)).await;
    note(&state, "Changed the master password", "", r.is_ok());
    r
}

/// Stop this device from unlocking the vault without the master password.
#[tauri::command]
pub async fn vault_forget_device(state: State<'_, AppState>) -> Res<()> {
    state.vault.forget_device();
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
pub struct SecretIn {
    password: Option<String>,
    passphrase: Option<String>,
    sudo: Option<String>,
    /// path of a private key file to copy into the vault
    key_file: Option<String>,
}

/// Save (or replace) what is stored for a server.
#[tauri::command]
pub async fn vault_put(state: State<'_, AppState>, id: String, secret: SecretIn) -> Res<()> {
    let clean = |s: Option<String>| s.filter(|v| !v.is_empty());
    let key_pem = match clean(secret.key_file) {
        Some(path) => Some(read_key_file(&path)?),
        None => None,
    };
    let v = state.vault.clone();
    let new = Secret { password: clean(secret.password), key_pem, passphrase: clean(secret.passphrase), sudo: clean(secret.sudo), token: None };
    let r = blocking(move || v.put(&id, new)).await;
    note(&state, "Saved credentials for a server", "", r.is_ok());
    r
}

#[tauri::command]
pub async fn vault_delete(state: State<'_, AppState>, id: String) -> Res<()> {
    state.vault.remove(&id)
}

#[tauri::command]
pub async fn vault_saved(state: State<'_, AppState>) -> Res<HashMap<String, Saved>> {
    state.vault.summary()
}

/// Show what is saved for a server. Needs the master password every time.
#[tauri::command]
pub async fn vault_reveal(state: State<'_, AppState>, id: String, password: String) -> Res<Secret> {
    let v = state.vault.clone();
    let target = id.clone();
    let r = blocking(move || v.reveal(&id, &password)).await;
    note(&state, "Revealed saved credentials", &target, r.is_ok());
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(name: &str) -> (Vault, PathBuf) {
        let base = std::env::temp_dir().join(format!("edge-vault-{name}-{}", crate::store::now()));
        let _ = fs::remove_dir_all(&base);
        let store = Arc::new(Store::new(&base.join("app"), &base.join("home")));
        let v = Vault::new(store);
        v.fast();
        (v, base)
    }

    fn secret(pw: &str) -> Secret {
        Secret { password: Some(pw.into()), key_pem: Some("-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----".into()), ..Default::default() }
    }

    #[test]
    fn roundtrip_and_no_plaintext_on_disk() {
        let (v, base) = make("rt");
        v.create("correct horse", false).unwrap();
        v.put("s1", secret("hunter2-unique")).unwrap();
        let raw = fs::read_to_string(v.path()).unwrap();
        assert!(!raw.contains("hunter2-unique") && !raw.contains("PRIVATE KEY"));
        v.lock();
        assert_eq!(v.get("s1").unwrap_err(), "VAULT_LOCKED");
        assert_eq!(v.unlock("wrong password", false).unwrap_err(), "Wrong master password");
        v.unlock("correct horse", false).unwrap();
        assert_eq!(v.get("s1").unwrap().unwrap().password.as_deref(), Some("hunter2-unique"));
        assert!(v.summary().unwrap()["s1"].key);
        v.remove("s1").unwrap();
        assert!(v.get("s1").unwrap().is_none());
        let _ = fs::remove_dir_all(base);
    }

    /// The whole point: copy the folder elsewhere and everything is readable with the password alone.
    #[test]
    fn copied_folder_opens_on_another_machine() {
        let (v, base) = make("copy");
        v.create("correct horse", false).unwrap();
        v.put("s1", secret("pw-1")).unwrap();
        let other = std::env::temp_dir().join(format!("edge-vault-copy2-{}", crate::store::now()));
        let _ = fs::remove_dir_all(&other);
        fs::create_dir_all(&other).unwrap();
        fs::copy(v.path(), other.join(VAULT_FILE)).unwrap();
        let store2 = Arc::new(Store::new(&other.join("app"), &other.join("home")));
        let v2 = Vault::new(store2.clone());
        // point the second vault at the copied file
        fs::copy(other.join(VAULT_FILE), store2.root().join(VAULT_FILE)).unwrap();
        assert!(v2.status().exists && !v2.status().unlocked);
        v2.unlock("correct horse", false).unwrap();
        assert_eq!(v2.get("s1").unwrap().unwrap().password.as_deref(), Some("pw-1"));
        let _ = fs::remove_dir_all(base);
        let _ = fs::remove_dir_all(other);
    }

    #[test]
    fn password_change_and_recovery() {
        let (v, base) = make("rec");
        let rk = v.create("first password", false).unwrap();
        v.put("s1", secret("pw")).unwrap();
        v.change_password("first password", "second password").unwrap();
        v.lock();
        assert!(v.unlock("first password", false).is_err());
        v.unlock("second password", false).unwrap();
        assert!(v.get("s1").unwrap().is_some());
        v.lock();
        assert!(v.recover("AAAA-BBBB", "third password").is_err());
        v.recover(&rk.to_lowercase(), "third password").unwrap();
        v.lock();
        v.unlock("third password", false).unwrap();
        assert_eq!(v.get("s1").unwrap().unwrap().password.as_deref(), Some("pw"));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn reveal_requires_master_password() {
        let (v, base) = make("rev");
        v.create("master-pass", false).unwrap();
        v.put("s1", secret("pw")).unwrap();
        assert!(v.reveal("s1", "nope-nope").is_err());
        assert_eq!(v.reveal("s1", "master-pass").unwrap().password.as_deref(), Some("pw"));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn tampering_is_detected_and_synced_changes_are_kept() {
        let (v, base) = make("tamper");
        v.create("master-pass", false).unwrap();
        v.put("a", secret("pw-a")).unwrap();
        // another machine added "b" to the same file while this one was open
        let mut f = v.read_file().unwrap().unwrap();
        let dk = v.lock_state().as_ref().unwrap().dk.clone();
        let mut body = Vault::load_body(&dk, &f).unwrap();
        body.insert("b".into(), secret("pw-b"));
        f.rev += 1;
        f.body = seal(&dk, AAD_BODY, &serde_json::to_vec(&Body { secrets: body }).unwrap()).unwrap();
        v.write_file(&f).unwrap();
        v.put("c", secret("pw-c")).unwrap();
        let s = v.summary().unwrap();
        assert!(s.contains_key("a") && s.contains_key("b") && s.contains_key("c"));
        // flip a byte of the ciphertext
        let mut f = v.read_file().unwrap().unwrap();
        let mut ct = B64.decode(&f.body.ct).unwrap();
        ct[0] ^= 1;
        f.body.ct = B64.encode(ct);
        v.write_file(&f).unwrap();
        v.lock();
        assert!(v.unlock("master-pass", false).is_err());
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn recovery_text_roundtrips() {
        let k = random::<32>();
        assert_eq!(*parse_recovery(&recovery_text(&k)).unwrap(), k);
    }
}
