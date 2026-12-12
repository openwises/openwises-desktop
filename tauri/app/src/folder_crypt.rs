//! 加密: per-folder end-to-end encryption keys. One random 256-bit key per folder in
//! the OS keychain (service com.openwises.desktop.folder-key, account = folder id);
//! where no keychain service exists, an owner-only file under the app data folder.
//! Keys never leave this computer. 0.3.65: turning encryption on makes a random
//! recovery code (shown once, never sent anywhere); the key is wrapped with Argon2id(code) +
//! XChaCha20-Poly1305 and the wrapped blob is kept next to the folder's cloud copy, so a new
//! computer can restore the key with the code. The server cannot unwrap it.

use crate::state::{AppState, CmdError, CmdResult};
use ow_sync::crypt::{new_key, new_recovery_code, parse_new_recovery, parse_recovery_code, parse_wrapped, recovery_group, unwrap_key, wrap_key, EncryptPolicy, REC_GROUPS};
use ow_sync::FolderView;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::State;

const SERVICE: &str = "com.openwises.desktop.folder-key";

/// Keychain-backed key store with an in-memory cache (looked up on every status view).
pub struct FolderKeys {
    dir: PathBuf,
    cache: Mutex<HashMap<String, Option<[u8; 32]>>>,
    /// 0.3.65: a key + recovery code made but not confirmed yet (folder id -> pending). Memory only.
    pending: Mutex<HashMap<String, Pending>>,
}

struct Pending { key: [u8; 32], code: String, group: usize }

fn valid_id(id: &str) -> bool { id.len() == 36 && uuid::Uuid::parse_str(id).is_ok() }

impl FolderKeys {
    pub fn new(data_dir: &std::path::Path) -> Arc<Self> { Arc::new(FolderKeys { dir: data_dir.join("folder-keys"), cache: Mutex::new(HashMap::new()), pending: Mutex::new(HashMap::new()) }) }
    fn file(&self, id: &str) -> PathBuf { self.dir.join(format!("{id}.key")) }
    pub fn get(&self, id: &str) -> Option<[u8; 32]> {
        if !valid_id(id) { return None; }
        if let Some(v) = self.cache.lock().unwrap().get(id) { return *v; }
        let from_keyring = keyring::Entry::new(SERVICE, id).ok().and_then(|e| e.get_password().ok());
        let text = from_keyring.or_else(|| std::fs::read_to_string(self.file(id)).ok());
        let key = text.and_then(|t| hex::decode(t.trim()).ok()).and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok());
        self.cache.lock().unwrap().insert(id.to_string(), key);
        key
    }
    pub fn set(&self, id: &str, key: &[u8; 32]) -> std::io::Result<()> {
        if !valid_id(id) { return Err(std::io::Error::other("bad folder id")); }
        let body = hex::encode(key);
        let stored = keyring::Entry::new(SERVICE, id).map(|e| e.set_password(&body).is_ok()).unwrap_or(false)
            && keyring::Entry::new(SERVICE, id).ok().and_then(|e| e.get_password().ok()).as_deref() == Some(body.as_str());
        if stored { let _ = std::fs::remove_file(self.file(id)); } else { crate::auth::write_private(&self.file(id), body.as_bytes())?; }
        self.cache.lock().unwrap().insert(id.to_string(), Some(*key));
        Ok(())
    }
}

fn err(state: &AppState, code: &str, zh: &str, en: &str) -> CmdError { CmdError::new(code, if state.lang() == "zh" { zh } else { en }) }

fn sync_err(state: &AppState, e: ow_sync::SyncError) -> CmdError {
    match e.code.as_str() {
        "NO_KEY" => err(state, "no_key", "这台电脑上没有这个文件夹的密钥。请用恢复码导入密钥。", "This computer does not have the key for this folder. Import it with the recovery code."),
        "BAD_POLICY" => err(state, "bad_policy", "加密规则无效，请检查文件名规则。", "The encryption rule is not valid. Check the file patterns."),
        _ => err(state, "failed", "操作没有完成，请重试。", "The action did not finish. Try again."),
    }
}

fn ecode(code: &str, msg: &str) -> CmdError { CmdError::new(code, msg) }

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prepared {
    /// The new recovery code, shown once on this computer (never sent anywhere).
    code: String,
    /// 1-based number of the group the user types back to confirm.
    group: usize,
}

/// Step 1 of turning encryption on (or of making a recovery code for a folder that is
/// already encrypted): makes the code (and the key, if this folder has none yet). Nothing is
/// stored until `crypt_enable` gets the confirm group right.
#[tauri::command]
pub fn crypt_prepare(state: State<'_, Arc<AppState>>, id: String) -> CmdResult<Prepared> {
    if !valid_id(&id) { return Err(ecode("UNKNOWN", "unknown folder")); }
    let keys = &state.folder_keys;
    let key = keys.get(&id).unwrap_or_else(new_key);
    let code = new_recovery_code();
    let group = { use rand::Rng; rand::thread_rng().gen_range(0..REC_GROUPS) };
    keys.pending.lock().unwrap().insert(id, Pending { key, code: code.clone(), group });
    Ok(Prepared { code, group: group + 1 })
}

/// Drops a code that was shown but not confirmed.
#[tauri::command]
pub fn crypt_cancel(state: State<'_, Arc<AppState>>, id: String) { state.folder_keys.pending.lock().unwrap().remove(&id); }

async fn wrap_blocking(key: [u8; 32], code: String, policy: EncryptPolicy) -> CmdResult<String> {
    tokio::task::spawn_blocking(move || wrap_key(&key, &code, &policy).ok().and_then(|w| serde_json::to_string(&w).ok()))
        .await.ok().flatten().ok_or_else(|| ecode("FAILED", "wrap failed"))
}

/// Turns on encryption ("all" or "globs") or changes its policy. A folder without a saved
/// recovery code needs `confirm` = the asked group of the code from `crypt_prepare`; then the
/// key goes into the keychain and its wrapped copy to the cloud, and only then is encryption on.
#[tauri::command]
pub async fn crypt_enable(state: State<'_, Arc<AppState>>, id: String, mode: String, globs: Option<Vec<String>>, confirm: Option<String>) -> CmdResult<FolderView> {
    let svc = crate::sync::service(&state)?;
    let keys = state.folder_keys.clone();
    let (f, _) = svc.folder_snapshot(&id).map_err(|e| sync_err(&state, e))?;
    let policy = if mode == "keep" { f.encrypt.clone().unwrap_or_else(EncryptPolicy::sensitive) } else if mode == "all" { EncryptPolicy::all() } else { EncryptPolicy { mode: "globs".into(), globs: globs.filter(|g| !g.is_empty()).unwrap_or_else(|| EncryptPolicy::sensitive().globs) } };
    if !policy.valid() { return Err(err(&state, "bad_policy", "加密规则无效，请检查文件名规则。", "The encryption rule is not valid. Check the file patterns.")); }
    let pending_here = keys.pending.lock().unwrap().contains_key(&id);
    if !pending_here {
        // Only a policy change of a folder that is already encrypted with its key here.
        if f.encrypt.is_none() || keys.get(&id).is_none() { return Err(ecode("NEED_CODE", "make a recovery code first")); }
        return svc.set_encryption(&id, Some(policy)).await.map_err(|e| sync_err(&state, e));
    }
    let typed: String = confirm.unwrap_or_default().trim().to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let (key, code) = {
        let p = keys.pending.lock().unwrap();
        let p = p.get(&id).ok_or_else(|| ecode("NEED_CODE", "make a recovery code first"))?;
        if recovery_group(&p.code, p.group).as_deref() != Some(typed.as_str()) { return Err(ecode("BAD_CONFIRM", "the typed group does not match")); }
        (p.key, p.code.clone())
    };
    let blob = wrap_blocking(key, code, policy.clone()).await?;
    keys.set(&id, &key).map_err(|_| ecode("KEY_STORE", "the key could not be saved"))?;
    keys.pending.lock().unwrap().remove(&id);
    svc.set_encryption_with(&id, Some(policy), Some(blob)).await.map_err(|e| sync_err(&state, e))
}

/// Turns encryption off: new uploads are plain; sealed cloud copies are rewritten
/// in clear by the next sync (the key stays on this computer to read them).
#[tauri::command]
pub async fn crypt_disable(state: State<'_, Arc<AppState>>, id: String) -> CmdResult<FolderView> {
    let svc = crate::sync::service(&state)?;
    svc.set_encryption(&id, None).await.map_err(|e| sync_err(&state, e))
}

/// Restores a folder key with its recovery code (made on another computer): unwraps the
/// key kept with the cloud copy and saves it in this computer's keychain. Old OW1 codes
/// (the key itself, before 0.3.65) still import.
#[tauri::command]
pub async fn crypt_import(state: State<'_, Arc<AppState>>, id: String, code: String) -> CmdResult<FolderView> {
    let svc = crate::sync::service(&state)?;
    let (f, _) = svc.folder_snapshot(&id).map_err(|e| sync_err(&state, e))?;
    let (key, policy, blob) = if parse_new_recovery(&code).is_some() {
        let text = svc.recovery_blob(&id).ok_or_else(|| ecode("NO_RECOVERY", "no recovery data for this folder yet"))?;
        let w = parse_wrapped(&text).ok_or_else(|| ecode("BAD_RECOVERY", "recovery data not valid"))?;
        let w2 = w.clone();
        let key = tokio::task::spawn_blocking(move || unwrap_key(&w2, &code)).await.map_err(|_| ecode("FAILED", "unwrap failed"))?
            .map_err(|e| ecode(if e.is("BAD_RECOVERY") { "BAD_RECOVERY" } else { "BAD_CODE" }, "wrong recovery code"))?;
        (key, f.encrypt.clone().unwrap_or(w.policy), Some(text))
    } else {
        let key = parse_recovery_code(&code).ok_or_else(|| ecode("BAD_CODE", "wrong recovery code"))?;
        (key, f.encrypt.clone().unwrap_or_else(EncryptPolicy::all), None)
    };
    state.folder_keys.set(&id, &key).map_err(|_| ecode("KEY_STORE", "the key could not be saved"))?;
    svc.set_encryption_with(&id, Some(policy), blob).await.map_err(|e| sync_err(&state, e))
}
