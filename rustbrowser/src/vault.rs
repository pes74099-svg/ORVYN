//! ORVYN PASSWORDS: локальное хранилище паролей.
//!
//! Записи лежат в `passwords.db` (SQLite, WAL) в каталоге профиля. Поля логина,
//! пароля и заметки шифруются по отдельности AES-256-GCM. Ключ данных случайный:
//! по умолчанию он защищён DPAPI текущего пользователя Windows, а при включённом
//! основном пароле — обёрнут ключом Argon2id. Основной пароль и ключ никогда не
//! пишутся на диск в открытом виде.
//!
//! Старый `vault.json` поддерживается только для чтения и однократной миграции.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rand::rngs::OsRng;
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use zeroize::{Zeroize, Zeroizing};

use crate::storage;

const DB_VERSION: i64 = 1;
const KEY_MAGIC: &[u8; 8] = b"ORVYNPW1";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const M_COST: u32 = 19_456;
const T_COST: u32 = 2;
const P_COST: u32 = 1;
const DPAPI_ENTROPY: &[u8] = b"ORVYN-passwords-v1";

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Credential {
    pub id: u64,
    pub origin: String,
    pub title: String,
    pub username: String,
    pub password: String,
    pub note: String,
    pub created: u64,
    pub updated: u64,
    pub last_used: u64,
}

impl Default for Credential {
    fn default() -> Self {
        Self {
            id: 0,
            origin: String::new(),
            title: String::new(),
            username: String::new(),
            password: String::new(),
            note: String::new(),
            created: 0,
            updated: 0,
            last_used: 0,
        }
    }
}

/// Ожидающее подтверждения сохранение пароля после отправки формы.
#[derive(Clone, Debug)]
pub struct SavePrompt {
    pub tab_id: usize,
    pub origin: String,
    pub username: String,
    pub password: String,
    pub title: String,
    /// Существующая запись при обновлении (0 — новая).
    pub id: u64,
    /// "save" — новая запись, "update" — изменился пароль.
    pub kind: String,
}

/// Открытое хранилище. Живёт в памяти только после разблокировки.
pub struct Vault {
    pub entries: Vec<Credential>,
    key: Zeroizing<[u8; 32]>,
    master: bool,
}

impl Drop for Vault {
    fn drop(&mut self) {
        for e in &mut self.entries {
            e.password.zeroize();
            e.username.zeroize();
            e.note.zeroize();
        }
        self.entries.clear();
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct MasterWrap {
    v: u32,
    salt: String,
    nonce: String,
    cipher: String,
    m: u32,
    t: u32,
    p: u32,
}

/// Каталог профиля: рядом с orvyn.db, чтобы у каждого профиля был свой сейф.
fn base_dir() -> PathBuf {
    crate::db::path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(storage::data_dir)
}

pub fn db_path() -> PathBuf {
    base_dir().join("passwords.db")
}

fn key_path() -> PathBuf {
    base_dir().join("passwords.key")
}

fn master_path() -> PathBuf {
    base_dir().join("passwords.master")
}

fn legacy_path() -> PathBuf {
    base_dir().join("vault.json")
}

pub fn exists() -> bool {
    db_path().exists() || key_path().exists() || master_path().exists() || legacy_path().exists()
}

pub fn has_master() -> bool {
    // Старый vault.json всегда открывался мастер-паролем.
    master_path().exists() || legacy_path().exists()
}

/// Создаёт новое пустое хранилище. Пустой master — защита только через DPAPI.
pub fn create(master: &str) -> Result<Vault, String> {
    if exists() {
        return Err("Хранилище паролей уже создано.".to_string());
    }
    let mut key = [0u8; 32];
    OsRng.fill_bytes(&mut key);
    if master.is_empty() {
        save_dpapi_key(&key)?;
    } else {
        check_master(master)?;
        save_master_wrap(&key, master)?;
    }
    init_db()?;
    Ok(Vault {
        entries: Vec::new(),
        key: Zeroizing::new(key),
        master: !master.is_empty(),
    })
}

/// Открывает хранилище. Для хранилища с основным паролем master обязателен.
pub fn open(master: &str) -> Result<Vault, String> {
    if master_path().exists() {
        if master.is_empty() {
            return Err("Введи основной пароль.".to_string());
        }
        let key = unwrap_master(master)?;
        let entries = load_entries(&key)?;
        return Ok(Vault {
            entries,
            key: Zeroizing::new(key),
            master: true,
        });
    }
    if key_path().exists() {
        let key = load_dpapi_key()?;
        let entries = load_entries(&key)?;
        return Ok(Vault {
            entries,
            key: Zeroizing::new(key),
            master: false,
        });
    }
    if legacy_path().exists() {
        return migrate_legacy(master);
    }
    Err("Хранилище паролей ещё не создано.".to_string())
}

/// Открывает хранилище без запроса пароля, если оно защищено только DPAPI.
pub fn open_auto() -> Result<Vault, String> {
    if master_path().exists() {
        return Err("Нужен основной пароль.".to_string());
    }
    open("")
}

pub fn remove() -> Result<(), String> {
    for p in [db_path(), key_path(), master_path()] {
        match std::fs::remove_file(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("не удалось удалить хранилище: {e}")),
        }
    }
    let _ = std::fs::remove_file(db_path().with_extension("db-wal"));
    let _ = std::fs::remove_file(db_path().with_extension("db-shm"));
    let _ = std::fs::remove_file(db_path().with_extension("db.bak"));
    Ok(())
}

impl Vault {
    pub fn is_master(&self) -> bool {
        self.master
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_at(&db_path())
    }

    /// Записывает все записи в указанную БД. Отдельный путь нужен тестам,
    /// чтобы проверять масштабирование, не трогая профиль пользователя.
    fn save_at(&self, path: &Path) -> Result<(), String> {
        let mut conn = open_db_with_backup(path)?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("не удалось начать запись паролей: {e}"))?;
        tx.execute("DELETE FROM entries", [])
            .map_err(|e| format!("не удалось очистить старые пароли: {e}"))?;
        for e in &self.entries {
            let user = self.encrypt(&e.username)?;
            let pass = self.encrypt(&e.password)?;
            let note = self.encrypt(&e.note)?;
            tx.execute(
                "INSERT INTO entries(id, origin, title, username, password, note, created, updated, last_used)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    e.id as i64,
                    e.origin,
                    e.title,
                    user,
                    pass,
                    note,
                    e.created as i64,
                    e.updated as i64,
                    e.last_used as i64
                ],
            )
            .map_err(|e| format!("не удалось сохранить пароль: {e}"))?;
        }
        tx.commit()
            .map_err(|e| format!("не удалось завершить запись паролей: {e}"))?;
        // Резервная копия на случай сбоя: сначала сбрасываем WAL в основной файл.
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        let bak = path.with_extension("db.bak");
        let _ = std::fs::copy(path, bak);
        Ok(())
    }

    pub fn upsert(&mut self, mut entry: Credential) -> u64 {
        let now = storage::now();
        if entry.id == 0 {
            entry.id = self.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        }
        if entry.created == 0 {
            entry.created = now;
        }
        entry.updated = now;
        let id = entry.id;
        if let Some(old) = self.entries.iter_mut().find(|e| e.id == id) {
            // Редактирование не должно обнулять дату создания и последнего
            // использования, если вызывающий код их не передал.
            if entry.created == 0 {
                entry.created = old.created;
            }
            if entry.last_used == 0 {
                entry.last_used = old.last_used;
            }
            *old = entry;
        } else {
            self.entries.push(entry);
        }
        id
    }

    /// Удаляет запись и возвращает её копию — для кнопки «Отменить».
    pub fn remove_credential(&mut self, id: u64) -> Option<Credential> {
        let pos = self.entries.iter().position(|e| e.id == id)?;
        Some(self.entries.remove(pos))
    }

    pub fn find(&self, id: u64) -> Option<&Credential> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Перечитывает записи с диска, не меняя ключ. Нужен после ошибки записи:
    /// память не должна показывать изменения, которых нет в passwords.db.
    pub fn reload(&mut self) -> Result<(), String> {
        let entries = load_entries(&self.key)?;
        for e in &mut self.entries {
            e.password.zeroize();
            e.username.zeroize();
            e.note.zeroize();
        }
        self.entries = entries;
        Ok(())
    }

    pub fn find_mut(&mut self, id: u64) -> Option<&mut Credential> {
        self.entries.iter_mut().find(|e| e.id == id)
    }

    pub fn matching(&self, origin: &str) -> Vec<&Credential> {
        self.entries
            .iter()
            .filter(|e| e.origin.eq_ignore_ascii_case(origin))
            .collect()
    }

    /// Записи с учётом правила поддоменов (по умолчанию только точный origin).
    pub fn matching_rule(&self, origin: &str, subdomains: bool) -> Vec<&Credential> {
        self.entries
            .iter()
            .filter(|e| origin_match(&e.origin, origin, subdomains))
            .collect()
    }

    pub fn touch(&mut self, id: u64) {
        if let Some(e) = self.find_mut(id) {
            e.last_used = storage::now();
        }
    }

    pub fn set_master(&mut self, master: &str, current: &str) -> Result<(), String> {
        check_master(master)?;
        if self.master {
            self.verify_master(current)?;
        }
        save_master_wrap(&self.key, master)?;
        let _ = std::fs::remove_file(key_path());
        self.master = true;
        Ok(())
    }

    pub fn change_master(&mut self, old: &str, new: &str) -> Result<(), String> {
        check_master(new)?;
        self.verify_master(old)?;
        save_master_wrap(&self.key, new)?;
        let _ = std::fs::remove_file(key_path());
        self.master = true;
        Ok(())
    }

    pub fn remove_master(&mut self, current: &str) -> Result<(), String> {
        self.verify_master(current)?;
        save_dpapi_key(&self.key)?;
        let _ = std::fs::remove_file(master_path());
        self.master = false;
        Ok(())
    }

    pub fn verify_master(&self, master: &str) -> Result<(), String> {
        if !self.master {
            return Ok(());
        }
        let key = unwrap_master(master)?;
        if key != *self.key {
            return Err("Неверный основной пароль.".to_string());
        }
        Ok(())
    }

    fn encrypt(&self, plain: &str) -> Result<String, String> {
        let mut nonce = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce);
        let cipher = Aes256Gcm::new_from_slice(&*self.key)
            .map_err(|_| "ошибка шифрования паролей".to_string())?;
        let ct = cipher
            .encrypt(Nonce::from_slice(&nonce), plain.as_bytes())
            .map_err(|_| "не удалось зашифровать пароль".to_string())?;
        let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(STANDARD.encode(out))
    }

    fn decrypt(&self, blob: &str) -> Result<String, String> {
        let raw = STANDARD
            .decode(blob.as_bytes())
            .map_err(|_| "повреждена запись пароля".to_string())?;
        if raw.len() < NONCE_LEN + 16 {
            return Err("повреждена запись пароля".to_string());
        }
        let (nonce, ct) = raw.split_at(NONCE_LEN);
        let cipher = Aes256Gcm::new_from_slice(&*self.key)
            .map_err(|_| "ошибка шифрования паролей".to_string())?;
        let plain = cipher
            .decrypt(Nonce::from_slice(nonce), ct)
            .map_err(|_| "не удалось расшифровать пароль".to_string())?;
        String::from_utf8(plain).map_err(|_| "пароль повреждён".to_string())
    }
}

fn check_master(master: &str) -> Result<(), String> {
    if master.chars().count() < 8 {
        return Err("Основной пароль — минимум 8 символов.".to_string());
    }
    Ok(())
}

fn derive(master: &str, salt: &[u8], m: u32, t: u32, p: u32) -> Result<[u8; 32], String> {
    let params = Params::new(m, t, p, Some(32))
        .map_err(|_| "неверные параметры шифрования".to_string())?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; 32];
    argon
        .hash_password_into(master.as_bytes(), salt, &mut key)
        .map_err(|_| "не удалось получить ключ из основного пароля".to_string())?;
    Ok(key)
}

fn check_params(m: u32, t: u32, p: u32) -> Result<(), String> {
    if !(8_192..=262_144).contains(&m) || !(1..=10).contains(&t) || !(1..=4).contains(&p) {
        return Err("неверные параметры хранилища".to_string());
    }
    Ok(())
}

fn save_master_wrap(key: &[u8; 32], master: &str) -> Result<(), String> {
    save_master_wrap_at(&master_path(), key, master)
}

fn save_master_wrap_at(path: &Path, key: &[u8; 32], master: &str) -> Result<(), String> {
    let mut salt = [0u8; SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    let kek = derive(master, &salt, M_COST, T_COST, P_COST)?;
    let mut nonce = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    let cipher = Aes256Gcm::new_from_slice(&kek)
        .map_err(|_| "ошибка шифрования основного пароля".to_string())?;
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), key.as_slice())
        .map_err(|_| "не удалось защитить ключ паролей".to_string())?;
    let wrap = MasterWrap {
        v: 1,
        salt: STANDARD.encode(salt),
        nonce: STANDARD.encode(nonce),
        cipher: STANDARD.encode(ct),
        m: M_COST,
        t: T_COST,
        p: P_COST,
    };
    let text = serde_json::to_vec(&wrap)
        .map_err(|e| format!("не удалось сохранить основной пароль: {e}"))?;
    write_atomic(path, &text)
}

fn unwrap_master(master: &str) -> Result<[u8; 32], String> {
    unwrap_master_at(&master_path(), master)
}

fn unwrap_master_at(path: &Path, master: &str) -> Result<[u8; 32], String> {
    let raw = std::fs::read(path)
        .map_err(|e| format!("не удалось открыть хранилище: {e}"))?;
    let wrap: MasterWrap =
        serde_json::from_slice(&raw).map_err(|_| "файл основного пароля повреждён".to_string())?;
    if wrap.v != 1 {
        return Err("хранилище создано другой версией ORVYN".to_string());
    }
    check_params(wrap.m, wrap.t, wrap.p)?;
    let salt = STANDARD
        .decode(wrap.salt.as_bytes())
        .map_err(|_| "повреждён файл основного пароля".to_string())?;
    let nonce = STANDARD
        .decode(wrap.nonce.as_bytes())
        .map_err(|_| "повреждён файл основного пароля".to_string())?;
    let ct = STANDARD
        .decode(wrap.cipher.as_bytes())
        .map_err(|_| "повреждён файл основного пароля".to_string())?;
    if salt.len() < 8 || nonce.len() != NONCE_LEN || ct.len() < 16 {
        return Err("повреждён файл основного пароля".to_string());
    }
    let mut kek = derive(master, &salt, wrap.m, wrap.t, wrap.p)?;
    let cipher = Aes256Gcm::new_from_slice(&kek)
        .map_err(|_| "ошибка шифрования основного пароля".to_string())?;
    let plain = match cipher.decrypt(Nonce::from_slice(&nonce), ct.as_slice()) {
        Ok(v) => Zeroizing::new(v),
        Err(_) => {
            kek.zeroize();
            return Err("Неверный основной пароль.".to_string());
        }
    };
    if plain.len() != 32 {
        return Err("повреждён ключ паролей".to_string());
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&plain);
    Ok(key)
}

fn save_dpapi_key(key: &[u8; 32]) -> Result<(), String> {
    let blob = dpapi_protect(key)?;
    let mut out = Vec::with_capacity(12 + blob.len());
    out.extend_from_slice(KEY_MAGIC);
    out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
    out.extend_from_slice(&blob);
    write_atomic(&key_path(), &out)
}

fn load_dpapi_key() -> Result<[u8; 32], String> {
    let raw = std::fs::read(key_path())
        .map_err(|e| format!("не удалось открыть ключ паролей: {e}"))?;
    if raw.len() < 12 || &raw[..8] != KEY_MAGIC {
        return Err("файл ключа паролей повреждён".to_string());
    }
    let len = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]) as usize;
    if raw.len() < 12 + len {
        return Err("файл ключа паролей повреждён".to_string());
    }
    let plain = dpapi_unprotect(&raw[12..12 + len])?;
    if plain.len() != 32 {
        return Err("ключ паролей повреждён".to_string());
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&plain);
    Ok(key)
}

#[cfg(windows)]
fn dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: DPAPI_ENTROPY.len() as u32,
        pbData: DPAPI_ENTROPY.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &input,
            windows::core::w!("ORVYN passwords"),
            Some(&entropy),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .map_err(|e| format!("DPAPI: {e}"))?;
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out.pbData as *mut core::ffi::c_void,
        )));
        Ok(data)
    }
}

#[cfg(windows)]
fn dpapi_unprotect(blob: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: blob.len() as u32,
        pbData: blob.as_ptr() as *mut u8,
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: DPAPI_ENTROPY.len() as u32,
        pbData: DPAPI_ENTROPY.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            Some(&entropy),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .map_err(|_| "Windows не смогла расшифровать ключ паролей".to_string())?;
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out.pbData as *mut core::ffi::c_void,
        )));
        Ok(data)
    }
}

#[cfg(not(windows))]
fn dpapi_protect(_plain: &[u8]) -> Result<Vec<u8>, String> {
    Err("DPAPI доступен только в Windows".to_string())
}

#[cfg(not(windows))]
fn dpapi_unprotect(_blob: &[u8]) -> Result<Vec<u8>, String> {
    Err("DPAPI доступен только в Windows".to_string())
}

/// DPAPI без дополнительной энтропии. Нужен для чтения ключа Chromium
/// (`Local State` -> `os_crypt.encrypted_key`), который защищён именно так.
/// Это не обход защиты: расшифровать может только тот же пользователь Windows.
#[cfg(windows)]
pub(crate) fn dpapi_unprotect_raw(blob: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: blob.len() as u32,
        pbData: blob.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .map_err(|_| "Windows не смог расшифровать ключ браузера".to_string())?;
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out.pbData as *mut core::ffi::c_void,
        )));
        Ok(data)
    }
}

#[cfg(not(windows))]
pub(crate) fn dpapi_unprotect_raw(_blob: &[u8]) -> Result<Vec<u8>, String> {
    Err("DPAPI доступен только в Windows".to_string())
}

/// Подтверждение пользователя через Windows Hello / PIN. Возвращает понятную
/// ошибку, если проверка недоступна — тогда интерфейс предложит основной пароль.
pub fn confirm_user(reason: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::Security::Credentials::UI::{
            UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
        };

        let availability = UserConsentVerifier::CheckAvailabilityAsync()
            .map_err(|e| format!("Windows Hello недоступен: {e}"))
            .and_then(|op| wait_async(&op))
            .map_err(|e| format!("Windows Hello недоступен: {e}"))?;
        if availability != UserConsentVerifierAvailability::Available {
            return Err("Windows Hello не настроен на этом ПК.".to_string());
        }
        let result = UserConsentVerifier::RequestVerificationAsync(&windows::core::HSTRING::from(
            reason,
        ))
        .map_err(|e| format!("Windows Hello: {e}"))
        .and_then(|op| wait_async(&op))
        .map_err(|e| format!("Windows Hello: {e}"))?;
        if result == UserConsentVerificationResult::Verified {
            Ok(())
        } else {
            Err("Подтверждение отменено.".to_string())
        }
    }
    #[cfg(not(windows))]
    {
        let _ = reason;
        Err("Подтверждение доступно только в Windows".to_string())
    }
}

/// Проверка пароля учётной записи Windows через LogonUser.
///
/// Нужна там, где Windows Hello не настроен: Chrome в такой ситуации просит
/// пароль Windows. Пароль не сохраняется и не логируется.
#[cfg(windows)]
pub fn confirm_windows_password(password: &str) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Security::{
        LogonUserW, LOGON32_LOGON_NETWORK, LOGON32_PROVIDER_DEFAULT,
    };

    if password.is_empty() {
        return Err("Введи пароль Windows.".to_string());
    }
    let user = std::env::var("USERNAME").unwrap_or_default();
    if user.is_empty() {
        return Err("Не удалось определить учётную запись Windows.".to_string());
    }
    let user = HSTRING::from(user);
    let domain = HSTRING::from(".");
    let pass = HSTRING::from(password);
    let mut token = windows::Win32::Foundation::HANDLE::default();
    unsafe {
        LogonUserW(
            &user,
            &domain,
            &pass,
            LOGON32_LOGON_NETWORK,
            LOGON32_PROVIDER_DEFAULT,
            &mut token,
        )
        .map_err(|_| "Неверный пароль Windows.".to_string())?;
        let _ = CloseHandle(token);
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn confirm_windows_password(_password: &str) -> Result<(), String> {
    Err("Подтверждение доступно только в Windows".to_string())
}

/// Windows Hello, а при его отсутствии — пароль Windows.
pub fn confirm_action(reason: &str, windows_password: &str) -> Result<(), String> {
    match confirm_user(reason) {
        Ok(()) => Ok(()),
        Err(hello) => {
            if windows_password.trim().is_empty() {
                Err(format!("{hello} Введи пароль Windows в поле подтверждения."))
            } else {
                confirm_windows_password(windows_password)
            }
        }
    }
}

/// Заблокирован ли рабочий стол Windows (Win+L, Ctrl+Alt+Del, смена сеанса).
#[cfg(windows)]
pub fn session_locked() -> bool {
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_SWITCHDESKTOP,
    };
    unsafe {
        match OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_SWITCHDESKTOP) {
            Ok(h) => {
                let _ = CloseDesktop(h);
                false
            }
            Err(_) => true,
        }
    }
}

#[cfg(not(windows))]
pub fn session_locked() -> bool {
    false
}

/// Ждёт завершения WinRT-операции без блокирующего `join()` из приватного трейта.
#[cfg(windows)]
fn wait_async<T: windows::core::RuntimeType>(op: &windows_future::IAsyncOperation<T>) -> Result<T, String> {
    use std::time::Duration;
    for _ in 0..6000 {
        match op.Status() {
            Ok(s) if s == windows_future::AsyncStatus::Completed => {
                return op.GetResults().map_err(|e| e.to_string());
            }
            Ok(s) if s == windows_future::AsyncStatus::Canceled => {
                return Err("операция отменена".to_string());
            }
            Ok(s) if s == windows_future::AsyncStatus::Error => {
                return Err("ошибка Windows".to_string());
            }
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    Err("Windows не ответила вовремя".to_string())
}

fn init_db() -> Result<(), String> {
    let _ = open_db()?;
    Ok(())
}

fn open_db() -> Result<Connection, String> {
    open_db_with_backup(&db_path())
}

/// Открывает базу; при любой ошибке (не только при `Connection::open`)
/// пробует восстановиться из резервной копии.
fn open_db_with_backup(path: &Path) -> Result<Connection, String> {
    match open_db_at(path) {
        Ok(c) => Ok(c),
        Err(first) => {
            let bak = path.with_extension("db.bak");
            if !bak.exists() {
                return Err(first);
            }
            // Старые WAL/SHM относятся к повреждённому файлу и не должны
            // накладываться на восстановленную копию.
            let _ = std::fs::remove_file(path.with_extension("db-wal"));
            let _ = std::fs::remove_file(path.with_extension("db-shm"));
            std::fs::copy(&bak, path)
                .map_err(|e| format!("не удалось восстановить passwords.db из копии: {e}"))?;
            open_db_at(path).map_err(|e| {
                format!("открытие passwords.db: {e} (сбой: {first}, резервная копия тоже не открылась)")
            })
        }
    }
}

fn open_db_at(path: &Path) -> Result<Connection, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("каталог паролей: {e}"))?;
    }
    let conn = Connection::open(path).map_err(|e| format!("открытие passwords.db: {e}"))?;
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| format!("WAL паролей: {e}"))?;
    conn.pragma_update(None, "synchronous", "NORMAL")
        .map_err(|e| format!("sync паролей: {e}"))?;
    conn.pragma_update(None, "busy_timeout", 2000)
        .map_err(|e| format!("busy_timeout паролей: {e}"))?;
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap_or(0);
    if version < DB_VERSION {
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS entries (
                id INTEGER PRIMARY KEY,
                origin TEXT NOT NULL,
                title TEXT NOT NULL DEFAULT '',
                username TEXT NOT NULL,
                password TEXT NOT NULL,
                note TEXT NOT NULL DEFAULT '',
                created INTEGER NOT NULL DEFAULT 0,
                updated INTEGER NOT NULL DEFAULT 0,
                last_used INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_passwords_origin ON entries(origin);
            CREATE TABLE IF NOT EXISTS never (
                origin TEXT PRIMARY KEY
            );
            PRAGMA user_version = 1;
            "#,
        )
        .map_err(|e| format!("схема passwords.db: {e}"))?;
    }
    Ok(conn)
}

fn load_entries(key: &[u8; 32]) -> Result<Vec<Credential>, String> {
    load_entries_at(&db_path(), key)
}

fn load_entries_at(path: &Path, key: &[u8; 32]) -> Result<Vec<Credential>, String> {
    let conn = open_db_with_backup(path)?;
    let vault = Vault {
        entries: Vec::new(),
        key: Zeroizing::new(*key),
        master: false,
    };
    let mut stmt = conn
        .prepare(
            "SELECT id, origin, title, username, password, note, created, updated, last_used
             FROM entries ORDER BY id",
        )
        .map_err(|e| format!("чтение паролей: {e}"))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?,
            ))
        })
        .map_err(|e| format!("чтение паролей: {e}"))?;
    let mut out = Vec::new();
    for row in rows {
        let (id, origin, title, user, pass, note, created, updated, last_used) =
            row.map_err(|e| format!("чтение пароля: {e}"))?;
        out.push(Credential {
            id: id.max(0) as u64,
            origin,
            title,
            username: vault.decrypt(&user)?,
            password: vault.decrypt(&pass)?,
            note: vault.decrypt(&note)?,
            created: created.max(0) as u64,
            updated: updated.max(0) as u64,
            last_used: last_used.max(0) as u64,
        });
    }
    Ok(out)
}

pub fn never_list() -> Vec<String> {
    if !db_path().exists() {
        return Vec::new();
    }
    let Ok(conn) = open_db() else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare("SELECT origin FROM never ORDER BY origin") else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

pub fn never_add(origin: &str) -> Result<(), String> {
    if !db_path().exists() {
        return Err("Хранилище паролей ещё не создано.".to_string());
    }
    let conn = open_db()?;
    conn.execute(
        "INSERT OR IGNORE INTO never(origin) VALUES(?1)",
        params![origin],
    )
    .map_err(|e| format!("не удалось запомнить сайт: {e}"))?;
    Ok(())
}

pub fn never_remove(origin: &str) -> Result<(), String> {
    let conn = open_db()?;
    conn.execute("DELETE FROM never WHERE origin = ?1", params![origin])
        .map_err(|e| format!("не удалось убрать сайт: {e}"))?;
    Ok(())
}

pub fn is_never(origin: &str) -> bool {
    if !db_path().exists() {
        return false;
    }
    let Ok(conn) = open_db() else {
        return false;
    };
    conn.query_row(
        "SELECT 1 FROM never WHERE origin = ?1",
        params![origin],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// Совпадение сохранённого origin со страницей.
///
/// По умолчанию строго: схема, хост и порт должны совпадать. При включённом
/// правиле поддоменов запись для `example.com` работает и на
/// `login.example.com`, но не наоборот. IP-адреса и порты не расширяются.
pub fn origin_match(saved: &str, page: &str, subdomains: bool) -> bool {
    let saved = canon_origin(saved);
    let page = canon_origin(page);
    let (saved, page) = (saved.as_str(), page.as_str());
    if saved.eq_ignore_ascii_case(page) {
        return true;
    }
    if !subdomains {
        return false;
    }
    fn split(s: &str) -> Option<(&str, &str)> {
        let (scheme, rest) = s.split_once("://")?;
        let host = rest.split('/').next().unwrap_or(rest);
        if host.is_empty() {
            None
        } else {
            Some((scheme, host))
        }
    }
    let (Some((ss, sh)), Some((ps, ph))) = (split(saved), split(page)) else {
        return false;
    };
    if !ss.eq_ignore_ascii_case(ps) {
        return false;
    }
    let sh = sh.to_ascii_lowercase();
    let ph = ph.to_ascii_lowercase();
    if sh == ph {
        return true;
    }
    if sh.contains(':') || ph.contains(':') {
        return false;
    }
    if sh.parse::<std::net::IpAddr>().is_ok() || ph.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    ph.ends_with(&format!(".{sh}"))
}

/// Приводит введённый адрес к виду `scheme://host[:port]`.
pub fn normalize_origin(input: &str) -> String {
    let s = input.trim();
    if s.is_empty() {
        return String::new();
    }
    let with_scheme = if s.contains("://") {
        s.to_string()
    } else {
        format!("https://{s}")
    };
    canon_origin(&crate::security::origin_of(&with_scheme).unwrap_or_default())
}

/// Канонический origin: нижний регистр и без порта по умолчанию (80/443).
/// `location.origin` в браузере тоже опускает такой порт, поэтому
/// `https://example.com` и `https://example.com:443` — один и тот же сайт.
pub fn canon_origin(origin: &str) -> String {
    let s = origin.trim().to_ascii_lowercase();
    let strip = |prefix: &str, port: &str| -> Option<String> {
        let rest = s.strip_prefix(prefix)?;
        let host = rest.strip_suffix(port)?;
        Some(format!("{prefix}{host}"))
    };
    strip("https://", ":443")
        .or_else(|| strip("http://", ":80"))
        .unwrap_or(s)
}

/// Оценка пароля 0–4 и короткая причина.
pub fn strength(password: &str) -> (u8, String) {
    const COMMON: &[&str] = &[
        "password", "123456", "12345678", "qwerty", "111111", "123123", "abc123",
        "password1", "iloveyou", "admin", "welcome", "monkey", "dragon", "letmein",
        "qwerty123", "1q2w3e4r", "sunshine", "princess", "football", "charlie",
    ];
    let lower = password.to_ascii_lowercase();
    if password.is_empty() {
        return (0, "пусто".to_string());
    }
    if COMMON.contains(&lower.as_str()) {
        return (0, "очень распространённый".to_string());
    }
    let len = password.chars().count();
    let mut classes = 0;
    if password.chars().any(|c| c.is_ascii_lowercase()) {
        classes += 1;
    }
    if password.chars().any(|c| c.is_ascii_uppercase()) {
        classes += 1;
    }
    if password.chars().any(|c| c.is_ascii_digit()) {
        classes += 1;
    }
    if password.chars().any(|c| !c.is_ascii_alphanumeric()) {
        classes += 1;
    }
    let charset: f64 = if classes <= 1 {
        26.0
    } else if classes == 2 {
        52.0
    } else if classes == 3 {
        62.0
    } else {
        95.0
    };
    let entropy = len as f64 * charset.log2();
    let mut score = if len < 8 {
        0
    } else if entropy < 30.0 {
        1
    } else if entropy < 40.0 {
        2
    } else if entropy < 60.0 {
        3
    } else {
        4
    };
    let mut reason = match score {
        0 => "слишком короткий",
        1 => "слабый",
        2 => "средний",
        3 => "хороший",
        _ => "сильный",
    }
    .to_string();
    if len >= 8 && password.chars().all(|c| c.is_ascii_digit()) {
        score = score.min(1);
        reason = "только цифры".to_string();
    }
    if let Some(ch) = password.chars().next() {
        if password.chars().all(|c| c == ch) {
            score = 0;
            reason = "один повторяющийся символ".to_string();
        }
    }
    (score, reason)
}

fn write_atomic(file: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("каталог паролей: {e}"))?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("не удалось записать пароли: {e}"))?;
    if std::fs::rename(&tmp, file).is_err() {
        std::fs::copy(&tmp, file).map_err(|e| format!("не удалось записать пароли: {e}"))?;
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Старый vault.json: только чтение и миграция.
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct LegacyData {
    entries: Vec<LegacyCredential>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct LegacyCredential {
    id: u64,
    origin: String,
    title: String,
    username: String,
    password: String,
    updated: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct LegacyEnvelope {
    version: u32,
    salt: String,
    nonce: String,
    cipher: String,
    m: u32,
    t: u32,
    p: u32,
}

fn migrate_legacy(master: &str) -> Result<Vault, String> {
    if master.is_empty() {
        return Err("Старый сейф открывается основным паролем. Введи его.".to_string());
    }
    let raw = std::fs::read_to_string(legacy_path())
        .map_err(|e| format!("не удалось прочитать старый сейф: {e}"))?;
    let env: LegacyEnvelope =
        serde_json::from_str(&raw).map_err(|_| "это не файл сейфа ORVYN".to_string())?;
    if env.version != 1 {
        return Err("старый сейф создан другой версией ORVYN".to_string());
    }
    check_params(env.m, env.t, env.p)?;
    let salt = STANDARD
        .decode(env.salt.as_bytes())
        .map_err(|_| "повреждён старый сейф".to_string())?;
    let nonce = STANDARD
        .decode(env.nonce.as_bytes())
        .map_err(|_| "повреждён старый сейф".to_string())?;
    let ct = STANDARD
        .decode(env.cipher.as_bytes())
        .map_err(|_| "повреждён старый сейф".to_string())?;
    let key = derive(master, &salt, env.m, env.t, env.p)?;
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|_| "ошибка шифрования старого сейфа".to_string())?;
    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce), ct.as_slice())
        .map_err(|_| "Неверный основной пароль.".to_string())?;
    let data: LegacyData =
        serde_json::from_slice(&plain).map_err(|_| "старый сейф повреждён".to_string())?;

    let mut new_key = [0u8; 32];
    OsRng.fill_bytes(&mut new_key);
    save_master_wrap(&new_key, master)?;
    init_db()?;
    let mut vault = Vault {
        entries: Vec::new(),
        key: Zeroizing::new(new_key),
        master: true,
    };
    for e in data.entries {
        vault.upsert(Credential {
            id: e.id,
            origin: e.origin,
            title: e.title,
            username: e.username,
            password: e.password,
            note: String::new(),
            created: e.updated,
            updated: e.updated,
            last_used: 0,
        });
    }
    vault.save()?;
    let _ = std::fs::rename(legacy_path(), legacy_path().with_extension("json.migrated"));
    Ok(vault)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_vault(name: &str) -> Vault {
        let mut key = [7u8; 32];
        key[0] = name.len() as u8;
        Vault {
            entries: Vec::new(),
            key: Zeroizing::new(key),
            master: false,
        }
    }

    #[test]
    fn encryption_roundtrip_and_tamper() {
        let v = temp_vault("roundtrip");
        let blob = v.encrypt("s3cret-пароль").unwrap();
        assert!(!blob.contains("s3cret"));
        assert_eq!(v.decrypt(&blob).unwrap(), "s3cret-пароль");
        let mut broken = blob.into_bytes();
        let last = broken.len() - 2;
        broken[last] = if broken[last] == b'A' { b'B' } else { b'A' };
        assert!(v.decrypt(&String::from_utf8(broken).unwrap()).is_err());
    }

    #[test]
    fn origin_normalization() {
        assert_eq!(normalize_origin("example.com"), "https://example.com");
        assert_eq!(
            normalize_origin("http://Example.COM:8080/path?q=1"),
            "http://example.com:8080"
        );
        assert_eq!(
            normalize_origin("https://example.com:443/login"),
            "https://example.com"
        );
        assert_eq!(
            normalize_origin("http://example.com:80/login"),
            "http://example.com"
        );
        assert_eq!(normalize_origin("  "), "");
        assert_eq!(normalize_origin("file:///C:/x"), "");
    }

    #[test]
    fn password_strength() {
        assert_eq!(strength("").0, 0);
        assert_eq!(strength("password").0, 0);
        assert!(strength("Tr0ub4dor&3xample!").0 >= 3);
        assert_eq!(strength("11111111").0, 0);
    }

    #[test]
    fn origin_matching_rules() {
        assert!(origin_match(
            "https://example.com",
            "https://example.com",
            false
        ));
        assert!(origin_match(
            "https://example.com:443",
            "https://example.com",
            false
        ));
        assert!(!origin_match(
            "https://example.com",
            "https://login.example.com",
            false
        ));
        assert!(origin_match(
            "https://example.com",
            "https://login.example.com",
            true
        ));
        assert!(!origin_match(
            "https://example.com",
            "http://login.example.com",
            true
        ));
        assert!(!origin_match(
            "https://example.com",
            "https://example.com:8443",
            true
        ));
        assert!(!origin_match(
            "https://example.com",
            "https://badexample.com",
            true
        ));
        assert!(!origin_match(
            "https://1.2.3.4",
            "https://sub.1.2.3.4",
            true
        ));
    }

    #[test]
    fn master_wrap_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "orvyn-master-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("passwords.master");
        let key = [9u8; 32];
        save_master_wrap_at(&path, &key, "master-pass-123").unwrap();
        assert_eq!(unwrap_master_at(&path, "master-pass-123").unwrap(), key);
        assert!(unwrap_master_at(&path, "wrong-pass-123").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_recovers_corrupt_db() {
        let dir = std::env::temp_dir().join(format!(
            "orvyn-vault-bak-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("passwords.db");
        {
            let conn = open_db_at(&db).unwrap();
            conn.execute(
                "INSERT INTO never(origin) VALUES('https://example.com')",
                [],
            )
            .unwrap();
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        std::fs::copy(&db, db.with_extension("db.bak")).unwrap();
        std::fs::write(&db, b"not a sqlite database").unwrap();
        let conn = open_db_with_backup(&db).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM never", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn thousand_entries_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "orvyn-vault-1000-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("passwords.db");
        let mut v = temp_vault("thousand");
        for i in 0..1000u64 {
            v.upsert(Credential {
                id: 0,
                origin: format!("https://site{i}.example"),
                title: format!("Site {i}"),
                username: format!("user{i}"),
                password: format!("pass-{i}-!x"),
                note: String::new(),
                created: 0,
                updated: 0,
                last_used: 0,
            });
        }
        let started = std::time::Instant::now();
        v.save_at(&db).unwrap();
        let save_ms = started.elapsed().as_millis();
        let load_started = std::time::Instant::now();
        let loaded = load_entries_at(&db, &*v.key).unwrap();
        let load_ms = load_started.elapsed().as_millis();
        eprintln!("1000 entries: save {save_ms} ms, load {load_ms} ms");
        assert_eq!(loaded.len(), 1000);
        assert_eq!(loaded[0].origin, "https://site0.example");
        assert_eq!(loaded[999].password, "pass-999-!x");
        // 1000 записей должны сохраняться за разумное время даже на HDD.
        assert!(save_ms < 10_000, "save took {save_ms} ms");
        assert!(load_ms < 10_000, "load took {load_ms} ms");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
