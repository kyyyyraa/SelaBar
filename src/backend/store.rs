use crate::backend::logfile;
use crate::backend::vault::{Vault, VAULT_KEYS};
use crate::events::{UiEvent, UiSender};
use crate::state::Settings;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DAILY_BACKUPS_KEPT: usize = 7;
const DAMAGED_FILES_KEPT: usize = 3;
const RECENT_BACKUP_EVERY: Duration = Duration::from_secs(10 * 60);

/// Replaces `path` in one step: after a crash or power cut the file holds either the old
/// contents or the new ones, never half of each.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    let mut f = fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    // Antivirus and indexers briefly lock fresh files on Windows.
    let mut attempt = 0;
    loop {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) if attempt >= 5 => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
            Err(_) => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(20 * attempt));
            }
        }
    }
}

type Data = HashMap<String, Value>;

fn read_map(path: &Path) -> Result<Data, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn backups_dir(file_path: &Path) -> PathBuf {
    file_path.with_file_name("backups")
}

/// Files in `dir` whose name starts with `prefix`, newest name first (names carry the date).
fn list_newest_first(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with(prefix) && name.ends_with(".json")
        })
        .collect();
    v.sort();
    v.reverse();
    v
}

fn stamp(fmt: &str) -> String {
    chrono::Local::now().format(fmt).to_string()
}

/// Loads the store. A damaged file is set aside rather than overwritten, and the newest readable
/// backup takes its place. The second value describes the recovery for the user.
fn load_with_recovery(file_path: &Path) -> (Data, Option<String>) {
    if !file_path.exists() {
        return (Data::new(), None);
    }
    let mut result = read_map(file_path);
    for _ in 0..3 {
        if result.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(80));
        result = read_map(file_path);
    }
    let reason = match result {
        Ok(data) => return (data, None),
        Err(e) => e,
    };

    let dir = file_path.parent().unwrap_or(Path::new("."));
    let aside = dir.join(format!("store.corrupt-{}.json", stamp("%Y%m%d-%H%M%S")));
    let kept = fs::copy(file_path, &aside).is_ok();
    logfile::append(&format!(
        "[store] store.json rusak: {reason}; salinan {}",
        if kept { aside.display().to_string() } else { "GAGAL dibuat".to_string() }
    ));
    for old in list_newest_first(dir, "store.corrupt-").into_iter().skip(DAMAGED_FILES_KEPT) {
        let _ = fs::remove_file(old);
    }

    let mut candidates = vec![file_path.with_file_name("store.bak.json")];
    candidates.extend(list_newest_first(&backups_dir(file_path), "store-"));
    for c in candidates {
        match read_map(&c) {
            Ok(data) if !data.is_empty() => {
                let when = fs::metadata(&c)
                    .and_then(|m| m.modified())
                    .map(|t| {
                        chrono::DateTime::<chrono::Local>::from(t).format("%d/%m %H:%M").to_string()
                    })
                    .unwrap_or_else(|_| "?".to_string());
                logfile::append(&format!("[store] dipulihkan dari {}", c.display()));
                return (
                    data,
                    Some(format!("Data SelaBar sempat rusak dan sudah dipulihkan dari backup {when}.")),
                );
            }
            Ok(_) => {}
            Err(e) => logfile::append(&format!("[store] backup {} dilewati: {e}", c.display())),
        }
    }
    logfile::append("[store] tidak ada backup yang bisa dibaca, mulai dari data kosong");
    (
        Data::new(),
        Some("Data SelaBar rusak dan belum ada backup. File lamanya disimpan di folder SelaBar.".to_string()),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInfo {
    pub path: PathBuf,
    pub label: String,
}

#[derive(Clone)]
pub struct StoreManager {
    file_path: PathBuf,
    data: Arc<Mutex<Data>>,
    last_recent_backup: Arc<Mutex<Option<Instant>>>,
    recovery_note: Arc<Mutex<Option<String>>>,
    /// Vault keys that could not be encrypted yet and therefore still live in `store.json`.
    not_yet_moved: Arc<Mutex<HashSet<String>>>,
}

impl StoreManager {
    pub fn new() -> Self {
        let app_data = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
        let root = PathBuf::from(&app_data);
        let legacy = [
            root.join("DeskNotchNative").join("store.json"),
            root.join("DeskNotch").join("desknotch-store.json"),
            root.join("DeskNotch").join("store.json"),
        ];
        Self::open(&root.join("SelaBar"), &legacy)
    }

    fn open(dir: &Path, legacy_candidates: &[PathBuf]) -> Self {
        let _ = fs::create_dir_all(dir);
        let file_path = dir.join("store.json");
        let (mut data, note) = load_with_recovery(&file_path);
        let mut dirty = note.is_some() && !data.is_empty();
        if !file_path.exists() {
            if let Some(found) = legacy_candidates.iter().find(|p| p.exists()) {
                data = read_map(found).unwrap_or_default();
                dirty = !data.is_empty();
            }
        }

        let vault = Vault::new(dir);
        let mut not_yet_moved = HashSet::new();
        for key in VAULT_KEYS {
            let Some(mut old) = data.remove(*key) else {
                if let Some(v) = vault.load(key) {
                    data.insert(key.to_string(), v);
                }
                continue;
            };
            // Found in store.json, so this is the first run after the split (or after a downgrade).
            // It leaves the plain file only once the encrypted copy is proven readable.
            if let Some(list) = old.as_array_mut() {
                list.retain(|e| !(e["text"] == "" && e["image"] == ""));
            }
            if vault.save(key, &old).is_ok() && vault.load(key).as_ref() == Some(&old) {
                dirty = true;
                logfile::append(&format!("[store] {key} dipindah ke penyimpanan terenkripsi"));
            } else {
                not_yet_moved.insert(key.to_string());
                logfile::append(&format!("[store] {key} belum bisa dipindah, dicoba lagi nanti"));
            }
            data.insert(key.to_string(), old);
        }

        let mgr = Self::from_parts(file_path, data);
        *mgr.not_yet_moved.lock().unwrap_or_else(|e| e.into_inner()) = not_yet_moved;
        *mgr.recovery_note.lock().unwrap_or_else(|e| e.into_inner()) = note;
        if dirty {
            let guard = mgr.data.lock().unwrap_or_else(|e| e.into_inner());
            mgr.persist(&guard);
        }
        mgr
    }

    fn from_parts(file_path: PathBuf, data: Data) -> Self {
        Self {
            file_path,
            data: Arc::new(Mutex::new(data)),
            last_recent_backup: Arc::new(Mutex::new(None)),
            recovery_note: Arc::new(Mutex::new(None)),
            not_yet_moved: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// Message to show once after startup when the store had to be repaired.
    pub fn take_recovery_note(&self) -> Option<String> {
        self.recovery_note.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn vault(&self) -> Vault {
        Vault::new(&self.data_dir())
    }

    /// Writes everything except the vault keys, then refreshes the backups from the new file.
    fn persist(&self, data: &Data) -> bool {
        let not_moved = self.not_yet_moved.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let on_disk: HashMap<&String, &Value> = data
            .iter()
            .filter(|(k, _)| !VAULT_KEYS.contains(&k.as_str()) || not_moved.contains(*k))
            .collect();
        let json = match serde_json::to_string_pretty(&on_disk) {
            Ok(j) => j,
            Err(e) => {
                logfile::append(&format!("[store] gagal menyusun data: {e}"));
                return false;
            }
        };
        if let Err(e) = write_atomic(&self.file_path, json.as_bytes()) {
            logfile::append(&format!("[store] gagal menyimpan store.json: {e}"));
            return false;
        }

        let mut last = self.last_recent_backup.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < RECENT_BACKUP_EVERY) {
            return true;
        }
        *last = Some(Instant::now());
        let _ = write_atomic(&self.file_path.with_file_name("store.bak.json"), json.as_bytes());
        let dir = backups_dir(&self.file_path);
        let today = dir.join(format!("store-{}.json", stamp("%Y-%m-%d")));
        if !today.exists() && fs::create_dir_all(&dir).is_ok() {
            let _ = write_atomic(&today, json.as_bytes());
            for old in list_newest_first(&dir, "store-").into_iter().skip(DAILY_BACKUPS_KEPT) {
                let _ = fs::remove_file(old);
            }
        }
        true
    }

    /// Daily backups plus the state saved just before the last restore, newest first.
    pub fn list_backups(&self) -> Vec<BackupInfo> {
        let dir = backups_dir(&self.file_path);
        let mut out: Vec<BackupInfo> = list_newest_first(&dir, "store-")
            .into_iter()
            .filter_map(|path| {
                let day = path.file_stem()?.to_str()?.strip_prefix("store-")?.to_string();
                let d = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d").ok()?;
                Some(BackupInfo { path, label: d.format("%d/%m").to_string() })
            })
            .collect();
        let undo = dir.join("before-restore.json");
        if undo.exists() {
            out.insert(0, BackupInfo { path: undo, label: "Batalkan pemulihan".to_string() });
        }
        out
    }

    /// Rolls everything except the clipboard back to a backup. The current state is saved first,
    /// so a restore can itself be undone.
    pub fn restore_backup(&self, ui: Option<&UiSender>, path: &Path) -> Result<(), String> {
        let restored = read_map(path).map_err(|e| format!("Backup tidak bisa dibaca: {e}"))?;
        if restored.is_empty() {
            return Err("Backup kosong.".to_string());
        }
        let changed: Vec<(String, Value)> = {
            let mut guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
            let current: HashMap<&String, &Value> =
                guard.iter().filter(|(k, _)| !VAULT_KEYS.contains(&k.as_str())).collect();
            let json = serde_json::to_string_pretty(&current).map_err(|e| e.to_string())?;
            let dir = backups_dir(&self.file_path);
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            write_atomic(&dir.join("before-restore.json"), json.as_bytes())
                .map_err(|e| format!("Kondisi sekarang gagal dicadangkan: {e}"))?;

            let mut next: Data = restored;
            next.retain(|k, _| !VAULT_KEYS.contains(&k.as_str()));
            for key in VAULT_KEYS {
                if let Some(v) = guard.get(*key) {
                    next.insert(key.to_string(), v.clone());
                }
            }
            if !self.persist(&next) {
                return Err("Gagal menulis store.json.".to_string());
            }
            let mut changed: Vec<(String, Value)> = next
                .iter()
                .filter(|(k, v)| guard.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            for k in guard.keys().filter(|k| !next.contains_key(*k)) {
                changed.push((k.clone(), Value::Null));
            }
            *guard = next;
            changed
        };
        logfile::append(&format!("[store] dipulihkan manual dari {}", path.display()));
        if let Some(sender) = ui {
            for (key, value) in changed {
                sender.send(UiEvent::StoreChanged { key, value });
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn new_in_dir(dir: &Path) -> Self {
        let _ = fs::create_dir_all(dir);
        Self::from_parts(dir.join("store.json"), HashMap::new())
    }

    pub fn get(&self, key: &str) -> Value {
        let guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(key).cloned().unwrap_or(Value::Null)
    }

    pub fn set(&self, ui: Option<&UiSender>, key: impl Into<String>, value: Value) -> bool {
        let key = key.into();
        let mut guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let changed = match guard.get(&key) {
            Some(old_val) => old_val != &value,
            None => true,
        };

        if changed {
            guard.insert(key.clone(), value.clone());
            if VAULT_KEYS.contains(&key.as_str()) {
                match self.vault().save(&key, &value) {
                    Ok(()) => {
                        let mut left = self.not_yet_moved.lock().unwrap_or_else(|e| e.into_inner());
                        let was_plain = left.remove(&key);
                        drop(left);
                        if was_plain {
                            self.persist(&guard);
                        }
                    }
                    Err(e) => logfile::append(&format!("[vault] gagal menyimpan {key}: {e}")),
                }
            } else {
                self.persist(&guard);
            }
            if let Some(sender) = ui {
                sender.send(UiEvent::StoreChanged { key, value });
            }
        }
        true
    }

    pub fn get_settings(&self) -> Settings {
        Settings::from_value(&self.get("settings"))
    }

    /// Read-modify-write settings safely, preserving unknown keys in the raw JSON map.
    pub fn patch_settings(&self, ui: Option<&UiSender>, patch: Map<String, Value>) -> Settings {
        let mut guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let mut obj = match guard.get("settings").and_then(|v| v.as_object()) {
            Some(m) => m.clone(),
            None => match serde_json::to_value(Settings::default()) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(),
            },
        };
        for (k, v) in patch {
            if v.is_null() {
                obj.remove(&k);
            } else {
                obj.insert(k, v);
            }
        }
        for (sealed_k, plain_k) in [
            ("dnRouterKeySealed", "dnRouterKey"),
            ("dnGeminiKeySealed", "dnGeminiKey"),
            ("dnOpenaiKeySealed", "dnOpenaiKey"),
            ("gcalClientSecretSealed", "gcalClientSecret"),
            ("gcalAccessTokenSealed", "gcalAccessToken"),
            ("gcalRefreshTokenSealed", "gcalRefreshToken"),
            ("dexterApiKeySealed", "dexterApiKey"),
        ] {
            let has_sealed = obj
                .get(sealed_k)
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty());
            if has_sealed {
                obj.remove(plain_k);
            }
        }
        let val = Value::Object(obj);
        let changed = guard.get("settings").map(|old| old != &val).unwrap_or(true);
        if changed {
            guard.insert("settings".to_string(), val.clone());
            self.persist(&guard);
            if let Some(sender) = ui {
                sender.send(UiEvent::StoreChanged {
                    key: "settings".to_string(),
                    value: val.clone(),
                });
            }
        }
        Settings::from_value(&val)
    }

    pub fn save_settings(&self, ui: Option<&UiSender>, settings: &Settings) -> bool {
        let mut map = match self.get("settings").as_object() {
            Some(m) => m.clone(),
            None => Map::new(),
        };
        if let Ok(Value::Object(serialized)) = serde_json::to_value(settings) {
            for (k, v) in serialized {
                map.insert(k, v);
            }
        }
        self.set(ui, "settings", Value::Object(map))
    }

    fn read_sealed_api_key(
        &self,
        ui: Option<&UiSender>,
        sealed_key_name: &str,
        plain_key_name: &str,
    ) -> String {
        let raw_val = self.get("settings");
        let sealed = raw_val
            .get(sealed_key_name)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let plain_legacy = raw_val
            .get(plain_key_name)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if !sealed.is_empty() {
            return crate::backend::crypto::open_key(&sealed).unwrap_or_default();
        }
        if plain_legacy.is_empty() {
            return String::new();
        }
        if let Ok(plain) = crate::backend::crypto::open_key(&plain_legacy) {
            return plain;
        }
        if let Ok(new_sealed) = crate::backend::crypto::seal_key(&plain_legacy) {
            if !new_sealed.is_empty() {
                let mut patch = Map::new();
                patch.insert(sealed_key_name.to_string(), Value::String(new_sealed));
                self.patch_settings(ui, patch);
            }
        }
        plain_legacy
    }

    fn write_sealed_api_key(
        &self,
        ui: Option<&UiSender>,
        sealed_key_name: &str,
        plain_key_name: &str,
        api_key: &str,
    ) -> bool {
        let trimmed = api_key.trim();
        let mut patch = Map::new();
        if trimmed.is_empty() {
            patch.insert(sealed_key_name.to_string(), Value::Null);
            patch.insert(plain_key_name.to_string(), Value::Null);
            self.patch_settings(ui, patch);
            return false;
        }
        match crate::backend::crypto::seal_key(trimmed) {
            Ok(sealed) if !sealed.is_empty() => {
                patch.insert(sealed_key_name.to_string(), Value::String(sealed));
                patch.insert(plain_key_name.to_string(), Value::Null);
            }
            _ => {
                patch.insert(
                    plain_key_name.to_string(),
                    Value::String(trimmed.to_string()),
                );
            }
        }
        self.patch_settings(ui, patch);
        true
    }

    /// Reads the stored router API key, auto-migrating legacy plaintext keys into DPAPI.
    pub fn read_router_api_key(&self, ui: Option<&UiSender>) -> String {
        self.read_sealed_api_key(ui, "dnRouterKeySealed", "dnRouterKey")
    }

    pub fn write_router_api_key(&self, ui: Option<&UiSender>, api_key: &str) -> bool {
        self.write_sealed_api_key(ui, "dnRouterKeySealed", "dnRouterKey", api_key)
    }

    /// Reads the stored Google Gemini AI Studio API key (DPAPI-sealed).
    pub fn read_gemini_api_key(&self, ui: Option<&UiSender>) -> String {
        self.read_sealed_api_key(ui, "dnGeminiKeySealed", "dnGeminiKey")
    }

    pub fn write_gemini_api_key(&self, ui: Option<&UiSender>, api_key: &str) -> bool {
        self.write_sealed_api_key(ui, "dnGeminiKeySealed", "dnGeminiKey", api_key)
    }

    /// Reads the stored OpenAI-Compatible API key (DPAPI-sealed).
    pub fn read_openai_api_key(&self, ui: Option<&UiSender>) -> String {
        self.read_sealed_api_key(ui, "dnOpenaiKeySealed", "dnOpenaiKey")
    }

    pub fn write_openai_api_key(&self, ui: Option<&UiSender>, api_key: &str) -> bool {
        self.write_sealed_api_key(ui, "dnOpenaiKeySealed", "dnOpenaiKey", api_key)
    }

    /// Reads the stored Dexter server API key (DPAPI-sealed).
    pub fn read_dexter_api_key(&self, ui: Option<&UiSender>) -> String {
        self.read_sealed_api_key(ui, "dexterApiKeySealed", "dexterApiKey")
    }

    pub fn write_dexter_api_key(&self, ui: Option<&UiSender>, api_key: &str) -> bool {
        self.write_sealed_api_key(ui, "dexterApiKeySealed", "dexterApiKey", api_key)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.file_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn soul_md_path(&self) -> PathBuf {
        self.data_dir().join("SOUL.md")
    }

    pub fn read_soul_md(&self) -> String {
        let p = self.soul_md_path();
        std::fs::read_to_string(&p).unwrap_or_default()
    }

    pub fn write_soul_md(&self, content: &str) -> Result<PathBuf, String> {
        let p = self.soul_md_path();
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&p, content).map_err(|e| format!("Gagal menyimpan SOUL.md: {e}"))?;
        Ok(p)
    }

    /// Reads the stored OpenBot automation Bearer token (DPAPI-sealed).
    pub fn read_openbot_token(&self, ui: Option<&UiSender>) -> String {
        self.read_sealed_api_key(ui, "openbotTokenSealed", "openbotToken")
    }

    pub fn write_openbot_token(&self, ui: Option<&UiSender>, token: &str) -> bool {
        self.write_sealed_api_key(ui, "openbotTokenSealed", "openbotToken", token)
    }

    /// Reads the stored incoming SelaBar Local Bridge secret (DPAPI-sealed).
    pub fn read_bridge_secret(&self, ui: Option<&UiSender>) -> String {
        self.read_sealed_api_key(ui, "bridgeSecretSealed", "bridgeSecret")
    }

    pub fn write_bridge_secret(&self, ui: Option<&UiSender>, secret: &str) -> bool {
        self.write_sealed_api_key(ui, "bridgeSecretSealed", "bridgeSecret", secret)
    }

    /// Reads the stored Google Calendar OAuth client secret (DPAPI-sealed).
    pub fn read_gcal_client_secret(&self, ui: Option<&UiSender>) -> String {
        self.read_sealed_api_key(ui, "gcalClientSecretSealed", "gcalClientSecret")
    }

    pub fn write_gcal_client_secret(&self, ui: Option<&UiSender>, secret: &str) -> bool {
        self.write_sealed_api_key(ui, "gcalClientSecretSealed", "gcalClientSecret", secret)
    }

    /// Reads the stored Google Calendar OAuth access token (DPAPI-sealed).
    pub fn read_gcal_access_token(&self, ui: Option<&UiSender>) -> String {
        self.read_sealed_api_key(ui, "gcalAccessTokenSealed", "gcalAccessToken")
    }

    pub fn write_gcal_access_token(&self, ui: Option<&UiSender>, token: &str) -> bool {
        self.write_sealed_api_key(ui, "gcalAccessTokenSealed", "gcalAccessToken", token)
    }

    /// Reads the stored Google Calendar OAuth refresh token (DPAPI-sealed).
    pub fn read_gcal_refresh_token(&self, ui: Option<&UiSender>) -> String {
        self.read_sealed_api_key(ui, "gcalRefreshTokenSealed", "gcalRefreshToken")
    }

    pub fn write_gcal_refresh_token(&self, ui: Option<&UiSender>, token: &str) -> bool {
        self.write_sealed_api_key(ui, "gcalRefreshTokenSealed", "gcalRefreshToken", token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealing_router_key_scrubs_plaintext_key_and_persists_atomically() {
        let dir = std::env::temp_dir().join(format!("selabar-store-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("store.json");

        let mut initial = HashMap::new();
        initial.insert(
            "settings".to_string(),
            serde_json::json!({ "dnRouterKey": "sk-legacy-plain" }),
        );
        let mgr = StoreManager::from_parts(file_path.clone(), initial);
        let mut patch = Map::new();
        patch.insert(
            "dnRouterKeySealed".to_string(),
            Value::String("sealed-blob".to_string()),
        );
        mgr.patch_settings(None, patch);

        let on_disk: HashMap<String, Value> =
            serde_json::from_str(&fs::read_to_string(&file_path).unwrap()).unwrap();
        let st_obj = on_disk.get("settings").and_then(|v| v.as_object()).unwrap();
        assert_eq!(
            st_obj.get("dnRouterKeySealed").and_then(|v| v.as_str()),
            Some("sealed-blob")
        );
        assert!(!st_obj.contains_key("dnRouterKey"));
        let _ = fs::remove_dir_all(&dir);
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("selabar-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn damaged_store_is_set_aside_and_restored_from_backup() {
        let dir = temp("damaged");
        let file = dir.join("store.json");
        StoreManager::open(&dir, &[]).set(None, "todos", serde_json::json!(["beli kopi"]));

        for broken in ["", "{\"todos\": [\"beli", "\0\0\0\0"] {
            fs::write(&file, broken).unwrap();
            let s = StoreManager::open(&dir, &[]);
            assert_eq!(s.get("todos"), serde_json::json!(["beli kopi"]), "{broken:?}");
            assert!(s.take_recovery_note().is_some());
            assert!(s.take_recovery_note().is_none(), "shown only once");
            assert!(read_map(&file).is_ok(), "the repaired file is written back");
        }
        assert!(!list_newest_first(&dir, "store.corrupt-").is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_store_without_backup_keeps_the_original_bytes() {
        let dir = temp("nobackup");
        fs::write(dir.join("store.json"), "{\"todos\": [\"penting").unwrap();
        let s = StoreManager::open(&dir, &[]);
        s.set(None, "todos", serde_json::json!([]));
        let aside = list_newest_first(&dir, "store.corrupt-");
        assert_eq!(aside.len(), 1);
        assert_eq!(fs::read_to_string(&aside[0]).unwrap(), "{\"todos\": [\"penting");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clipboard_moves_out_of_store_json_and_survives_a_restart() {
        let dir = temp("split");
        let file = dir.join("store.json");
        let clips = serde_json::json!([
            { "text": "kata-sandi-ku", "image": "", "kind": "text", "at": 2, "read": false },
            { "text": "", "image": "data:image/png;base64,QUJD", "kind": "image", "at": 1, "read": false }
        ]);
        let old = serde_json::json!({ "clipboardHistory": clips, "pins": ["text:kata-sandi-ku"], "todos": [1] });
        fs::write(&file, old.to_string()).unwrap();

        for _ in 0..2 {
            let s = StoreManager::open(&dir, &[]);
            assert_eq!(s.get("clipboardHistory"), clips);
            assert_eq!(s.get("pins"), old["pins"]);
            assert_eq!(s.get("todos"), old["todos"]);
        }
        for f in [file.clone(), dir.join("store.bak.json")] {
            let text = fs::read_to_string(&f).unwrap();
            assert!(!text.contains("kata-sandi") && !text.contains("QUJD"), "{}", f.display());
        }

        let s = StoreManager::open(&dir, &[]);
        let before = fs::read_to_string(&file).unwrap();
        s.set(None, "clipboardHistory", serde_json::json!([]));
        assert_eq!(fs::read_to_string(&file).unwrap(), before, "copying must not rewrite store.json");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clipboard_stays_in_store_json_while_the_vault_is_unavailable() {
        let dir = temp("vaultfail");
        let file = dir.join("store.json");
        let clips = serde_json::json!([{ "text": "abc", "image": "" }]);
        fs::write(&file, serde_json::json!({ "clipboardHistory": clips }).to_string()).unwrap();
        // A plain file where the vault folder should be makes every vault write fail.
        fs::write(dir.join("clipboard"), "").unwrap();

        let s = StoreManager::open(&dir, &[]);
        s.set(None, "todos", serde_json::json!([1]));
        assert_eq!(read_map(&file).unwrap()["clipboardHistory"], clips);

        fs::remove_file(dir.join("clipboard")).unwrap();
        s.set(None, "clipboardHistory", serde_json::json!([{ "text": "def", "image": "" }]));
        assert!(!read_map(&file).unwrap().contains_key("clipboardHistory"));
        assert_eq!(StoreManager::open(&dir, &[]).get("clipboardHistory")[0]["text"], "def");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Migrates a copy of the real store. Run by hand with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn migrating_a_copy_of_the_real_store_loses_nothing() {
        let real = PathBuf::from(std::env::var("APPDATA").unwrap()).join("SelaBar").join("store.json");
        let dir = temp("realcopy");
        let file = dir.join("store.json");
        fs::copy(&real, &file).unwrap();
        let before = read_map(&file).unwrap();
        let size = |p: &Path| fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let size_before = size(&file);

        let t = Instant::now();
        let s = StoreManager::open(&dir, &[]);
        println!("migrasi {:?}, store.json {} -> {} byte", t.elapsed(), size_before, size(&file));
        let again = StoreManager::open(&dir, &[]);
        for (k, v) in &before {
            assert!(&s.get(k) == v && &again.get(k) == v, "{k} berubah");
        }
        let t = Instant::now();
        s.set(None, "todos", serde_json::json!([1]));
        println!("simpan todo {:?}", t.elapsed());
        let mut clips = s.get("clipboardHistory");
        clips.as_array_mut().unwrap().insert(0, serde_json::json!({ "text": "x", "image": "" }));
        let t = Instant::now();
        s.set(None, "clipboardHistory", clips);
        println!("simpan clip {:?}", t.elapsed());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_rolls_back_and_can_be_undone() {
        let dir = temp("restore");
        let s = StoreManager::open(&dir, &[]);
        s.set(None, "todos", serde_json::json!(["lama"]));
        s.set(None, "clipboardHistory", serde_json::json!([{ "text": "x", "image": "" }]));
        s.set(None, "todos", serde_json::json!(["baru"]));
        s.set(None, "shelf", serde_json::json!(["C:/a"]));

        let daily = s.list_backups();
        assert_eq!(daily.len(), 1);
        s.restore_backup(None, &daily[0].path).unwrap();
        assert_eq!(s.get("todos"), serde_json::json!(["lama"]));
        assert_eq!(s.get("shelf"), Value::Null);
        assert_eq!(s.get("clipboardHistory")[0]["text"], "x", "clipboard is left alone");

        let undo = s.list_backups().remove(0);
        s.restore_backup(None, &undo.path).unwrap();
        assert_eq!(StoreManager::open(&dir, &[]).get("todos"), serde_json::json!(["baru"]));

        let bad = dir.join("bad.json");
        fs::write(&bad, "{").unwrap();
        assert!(s.restore_backup(None, &bad).is_err());
        assert_eq!(s.get("todos"), serde_json::json!(["baru"]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gemini_and_openai_keys_round_trip_sealed_and_scrub_plaintext() {
        let dir = std::env::temp_dir().join(format!(
            "selabar-store-multi-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("store.json");

        let mgr = StoreManager::from_parts(file_path.clone(), HashMap::new());
        assert!(mgr.write_gemini_api_key(None, "AIzaTestKey12345"));
        assert!(mgr.write_openai_api_key(None, "sk-openai-test-999"));

        assert_eq!(mgr.read_gemini_api_key(None), "AIzaTestKey12345");
        assert_eq!(mgr.read_openai_api_key(None), "sk-openai-test-999");

        let on_disk: HashMap<String, Value> =
            serde_json::from_str(&fs::read_to_string(&file_path).unwrap()).unwrap();
        let st_obj = on_disk.get("settings").and_then(|v| v.as_object()).unwrap();
        assert!(!st_obj.contains_key("dnGeminiKey"));
        assert!(!st_obj.contains_key("dnOpenaiKey"));
        assert!(st_obj
            .get("dnGeminiKeySealed")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty()));
        assert!(st_obj
            .get("dnOpenaiKeySealed")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty()));

        mgr.write_gemini_api_key(None, "");
        assert_eq!(mgr.read_gemini_api_key(None), "");
        let _ = fs::remove_dir_all(&dir);
    }
}
