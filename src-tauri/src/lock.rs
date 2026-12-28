//! Locks the database, so a copy of the file is useless to anyone else. The key lives in the password store of the
//! system, and the crypto is the one that comes with the system too.
use anyhow::{Context, Result, bail};
use rusqlite::Connection;
use std::ffi::{c_char, c_int, c_uchar, c_void};
use std::path::{Path, PathBuf};

/// Where the key comes from.
#[derive(Clone, Debug)]
pub enum Key {
    /// The password store of the system, under the name of this data folder
    System(String),
    /// For tests, which must not fill the password store
    Fixed(String),
}

impl Key {
    pub fn of(data: &Path) -> Self {
        let place = data.to_string_lossy();
        // The same folder can be written in two ways, and a second key would lose everything
        Self::System(if cfg!(windows) { place.replace('/', "\\") } else { place.into_owned() })
    }

    pub fn for_tests() -> Self {
        Self::Fixed("ab".repeat(32))
    }

    /// Makes one if there is none yet.
    fn get(&self, may_make: bool) -> Result<String> {
        let place = match self {
            Self::Fixed(key) => return Ok(key.clone()),
            Self::System(place) => place,
        };
        match store::read(place).context("The key for your data could not be read")? {
            Some(key) => Ok(key),
            None if may_make => {
                let key = new_key()?;
                store::write(place, &key).context("The key for your data could not be stored safely")?;
                // Losing it would lose everything, so better know now
                if store::read(place)?.as_ref() != Some(&key) {
                    bail!("The key for your data could not be stored safely");
                }
                Ok(key)
            }
            None => bail!("The key for your data is gone"),
        }
    }
}

/// Where the keys are kept. It still has the old name of the app, because the keys of everyone are under it.
const SHELF: &str = "Ardent";

#[cfg(windows)]
mod store {
    use super::SHELF;
    use anyhow::Result;
    use keyring::{Entry, Error};

    pub fn read(place: &str) -> Result<Option<String>> {
        match Entry::new(SHELF, place)?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(Error::NoEntry) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn write(place: &str, key: &str) -> Result<()> {
        Ok(Entry::new(SHELF, place)?.set_password(key)?)
    }
}

/// The keychain, through the tool that comes with every Mac. It remembers which program stored a key, and for a program
/// without a certificate from Apple every update is a new one, so the user would have to type their password each time.
#[cfg(target_os = "macos")]
mod store {
    use super::SHELF;
    use anyhow::{Result, bail};
    use std::io::Write;
    use std::process::{Command, Stdio};

    const TOOL: &str = "/usr/bin/security";

    pub fn read(place: &str) -> Result<Option<String>> {
        const NOT_THERE: i32 = 44;
        let said = Command::new(TOOL).args(["find-generic-password", "-s", SHELF, "-a", &name(place), "-w"]).output()?;
        match said.status.code() {
            Some(0) => Ok(Some(String::from_utf8(said.stdout)?.trim().to_string())),
            Some(NOT_THERE) => Ok(None),
            _ => bail!("{}", String::from_utf8_lossy(&said.stderr).trim()),
        }
    }

    pub fn write(place: &str, key: &str) -> Result<()> {
        // Everyone can see what a program was started with, so the key goes in another way
        let mut tool = Command::new(TOOL).arg("-i").stdin(Stdio::piped()).stdout(Stdio::null()).spawn()?;
        let order = format!("add-generic-password -U -s {SHELF} -a \"{}\" -w {key}\n", name(place));
        tool.stdin.take().expect("it was asked for").write_all(order.as_bytes())?;
        if !tool.wait()?.success() {
            bail!("The keychain said no");
        }
        Ok(())
    }

    fn name(place: &str) -> String {
        place.replace(['"', '\\', '\n'], "_")
    }
}

pub fn new_key() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("No random numbers ({e})"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Opens the database with its key. One from before there was a lock gets locked first.
pub fn open(path: &Path, key: &Key) -> Result<Connection> {
    if path == Path::new(":memory:") {
        return Ok(Connection::open(path)?);
    }
    let is_there = path.metadata().is_ok_and(|m| m.len() > 0);
    if is_there && is_plain(path)? {
        let key = key.get(true)?;
        lock_up(path, &key)?;
        return unlock(path, &key);
    }
    let found = key.get(!is_there);
    if !is_there {
        return unlock(path, &found?);
    }
    match found.and_then(|key| unlock(path, &key)) {
        Ok(connection) => Ok(connection),
        // Nobody can open it anymore. It is put aside, and the files are read again.
        Err(error) if is_unreadable(&error) => {
            let aside = path.with_extension("lost.db");
            std::fs::rename(path, &aside)?;
            remove_with(path, &["-wal", "-shm"]);
            unlock(path, &key.get(true)?)
        }
        Err(error) => Err(error),
    }
}

fn is_unreadable(error: &anyhow::Error) -> bool {
    let is_other_key = error
        .downcast_ref::<rusqlite::Error>()
        .is_some_and(|e| e.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase));
    is_other_key || error.to_string() == "The key for your data is gone"
}

fn unlock(path: &Path, key: &str) -> Result<Connection> {
    let connection = Connection::open(path)?;
    connection.pragma_update(None, "key", format!("x'{key}'"))?;
    connection.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))?;
    Ok(connection)
}

/// Every database that is not locked starts with the same words.
fn is_plain(path: &Path) -> Result<bool> {
    use std::io::Read;
    let mut start = Vec::new();
    std::fs::File::open(path)?.take(16).read_to_end(&mut start)?;
    Ok(start == b"SQLite format 3\0")
}

/// Copies everything into a locked file, checks it, and only then lets go of the open one.
fn lock_up(path: &Path, key: &str) -> Result<()> {
    let locked = beside(path, ".locked");
    remove_with(&locked, &["", "-wal", "-shm", "-journal"]);
    let count = |c: &Connection| -> Result<Vec<(String, i64)>> {
        let mut names = c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?;
        let names: Vec<String> = names.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        let rows = |name: String| {
            let rows = c.query_row(&format!("SELECT count(*) FROM \"{name}\""), [], |r| r.get(0))?;
            Ok((name, rows))
        };
        names.into_iter().map(rows).collect()
    };
    let (before, version) = {
        let open = Connection::open(path)?;
        open.execute("ATTACH DATABASE ?1 AS locked KEY ?2", [&*locked.to_string_lossy(), &format!("x'{key}'")])?;
        open.query_row("SELECT sqlcipher_export('locked')", [], |_| Ok(()))?;
        let version: i64 = open.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        open.pragma_update(Some("locked"), "user_version", version)?;
        let before = count(&open)?;
        open.execute("DETACH DATABASE locked", [])?;
        // Moves what is still in the side file into the main one, so nothing is left lying around
        let _ = open.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        (before, version)
    };
    {
        let check = unlock(&locked, key)?;
        let healthy: String = check.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        let same_version = check.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == version;
        if healthy != "ok" || !same_version || count(&check)? != before {
            bail!("Your data could not be locked, so it was left as it is");
        }
    }
    let old = beside(path, ".old");
    remove_with(&old, &[""]);
    std::fs::rename(path, &old)?;
    if let Err(error) = std::fs::rename(&locked, path) {
        std::fs::rename(&old, path)?;
        return Err(error.into());
    }
    remove_with(path, &["-wal", "-shm"]);
    remove_with(&old, &[""]);
    Ok(())
}

fn beside(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(ending);
    name.into()
}

fn remove_with(path: &Path, endings: &[&str]) {
    for ending in endings {
        let _ = std::fs::remove_file(beside(path, ending));
    }
}

/// The functions SQLCipher asks for, in its order.
#[repr(C)]
pub struct Provider {
    init: Option<extern "C" fn() -> c_int>,
    shutdown: Option<extern "C" fn()>,
    name: extern "C" fn(*mut c_void) -> *const c_char,
    add_random: extern "C" fn(*mut c_void, *const c_void, c_int) -> c_int,
    random: extern "C" fn(*mut c_void, *mut c_void, c_int) -> c_int,
    #[allow(clippy::type_complexity)]
    hmac: extern "C" fn(
        *mut c_void,
        c_int,
        *const c_uchar,
        c_int,
        *const c_uchar,
        c_int,
        *const c_uchar,
        c_int,
        *mut c_uchar,
    ) -> c_int,
    #[allow(clippy::type_complexity)]
    kdf: extern "C" fn(
        *mut c_void,
        c_int,
        *const c_uchar,
        c_int,
        *const c_uchar,
        c_int,
        c_int,
        c_int,
        *mut c_uchar,
    ) -> c_int,
    cipher: extern "C" fn(
        *mut c_void,
        c_int,
        *const c_uchar,
        c_int,
        *const c_uchar,
        *const c_uchar,
        c_int,
        *mut c_uchar,
    ) -> c_int,
    cipher_name: extern "C" fn(*mut c_void) -> *const c_char,
    key_size: extern "C" fn(*mut c_void) -> c_int,
    iv_size: extern "C" fn(*mut c_void) -> c_int,
    block_size: extern "C" fn(*mut c_void) -> c_int,
    hmac_size: extern "C" fn(*mut c_void, c_int) -> c_int,
    start: extern "C" fn(*mut *mut c_void) -> c_int,
    end: extern "C" fn(*mut *mut c_void) -> c_int,
    fips: extern "C" fn(*mut c_void) -> c_int,
    version: extern "C" fn(*mut c_void) -> *const c_char,
    next: *mut Provider,
}

const OK: c_int = 0;
const FAILED: c_int = 1;

fn done(worked: bool) -> c_int {
    if worked { OK } else { FAILED }
}

/// SQLCipher calls this once, before the first database is opened.
///
/// # Safety
/// `provider` has to point to a provider that can be written to.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn entopia_crypto(provider: *mut Provider) -> c_int {
    // `next` belongs to SQLCipher
    unsafe {
        (*provider).init = None;
        (*provider).shutdown = None;
        (*provider).name = name;
        (*provider).add_random = add_random;
        (*provider).random = random;
        (*provider).hmac = hmac;
        (*provider).kdf = kdf;
        (*provider).cipher = cipher;
        (*provider).cipher_name = cipher_name;
        (*provider).key_size = key_size;
        (*provider).iv_size = block_size;
        (*provider).block_size = block_size;
        (*provider).hmac_size = hmac_size;
        (*provider).start = nothing;
        (*provider).end = nothing;
        (*provider).fips = fips;
        (*provider).version = name;
    }
    OK
}

extern "C" fn name(_: *mut c_void) -> *const c_char {
    c"system".as_ptr()
}

extern "C" fn cipher_name(_: *mut c_void) -> *const c_char {
    c"aes-256-cbc".as_ptr()
}

extern "C" fn key_size(_: *mut c_void) -> c_int {
    32
}

extern "C" fn block_size(_: *mut c_void) -> c_int {
    16
}

extern "C" fn hmac_size(_: *mut c_void, kind: c_int) -> c_int {
    match kind {
        0 => 20,
        1 => 32,
        2 => 64,
        _ => 0,
    }
}

extern "C" fn nothing(_: *mut *mut c_void) -> c_int {
    OK
}

extern "C" fn fips(_: *mut c_void) -> c_int {
    0
}

extern "C" fn add_random(_: *mut c_void, _: *const c_void, _: c_int) -> c_int {
    OK
}

extern "C" fn random(_: *mut c_void, out: *mut c_void, size: c_int) -> c_int {
    let out = unsafe { std::slice::from_raw_parts_mut(out as *mut u8, size as usize) };
    done(getrandom::fill(out).is_ok())
}

unsafe fn bytes<'a>(from: *const c_uchar, size: c_int) -> &'a [u8] {
    if from.is_null() || size <= 0 { &[] } else { unsafe { std::slice::from_raw_parts(from, size as usize) } }
}

extern "C" fn hmac(
    _: *mut c_void,
    kind: c_int,
    key: *const c_uchar,
    key_size: c_int,
    first: *const c_uchar,
    first_size: c_int,
    second: *const c_uchar,
    second_size: c_int,
    out: *mut c_uchar,
) -> c_int {
    if first.is_null() {
        return FAILED;
    }
    unsafe {
        let whole = [bytes(first, first_size), bytes(second, second_size)].concat();
        let out = std::slice::from_raw_parts_mut(out, hmac_size(std::ptr::null_mut(), kind) as usize);
        done(system::hmac(kind, bytes(key, key_size), &whole, out))
    }
}

extern "C" fn kdf(
    _: *mut c_void,
    kind: c_int,
    pass: *const c_uchar,
    pass_size: c_int,
    salt: *const c_uchar,
    salt_size: c_int,
    rounds: c_int,
    key_size: c_int,
    key: *mut c_uchar,
) -> c_int {
    unsafe {
        let key = std::slice::from_raw_parts_mut(key, key_size as usize);
        done(system::kdf(kind, bytes(pass, pass_size), bytes(salt, salt_size), rounds as u32, key))
    }
}

extern "C" fn cipher(
    _: *mut c_void,
    mode: c_int,
    key: *const c_uchar,
    key_size: c_int,
    iv: *const c_uchar,
    from: *const c_uchar,
    size: c_int,
    out: *mut c_uchar,
) -> c_int {
    // It can write over what it reads, so nothing may hold on to either as a slice
    unsafe { done(system::cipher(mode == 1, bytes(key, key_size), bytes(iv, 16), from, size as usize, out)) }
}

#[cfg(windows)]
mod system {
    use windows::Win32::Security::Cryptography::{
        BCRYPT_AES_CBC_ALG_HANDLE, BCRYPT_ALG_HANDLE, BCRYPT_FLAGS, BCRYPT_HMAC_SHA1_ALG_HANDLE,
        BCRYPT_HMAC_SHA256_ALG_HANDLE, BCRYPT_HMAC_SHA512_ALG_HANDLE, BCRYPT_KEY_HANDLE, BCryptDecrypt,
        BCryptDeriveKeyPBKDF2, BCryptDestroyKey, BCryptEncrypt, BCryptGenerateSymmetricKey, BCryptHash,
    };

    fn hash(kind: i32) -> Option<BCRYPT_ALG_HANDLE> {
        [BCRYPT_HMAC_SHA1_ALG_HANDLE, BCRYPT_HMAC_SHA256_ALG_HANDLE, BCRYPT_HMAC_SHA512_ALG_HANDLE]
            .get(kind as usize)
            .copied()
    }

    pub fn hmac(kind: i32, key: &[u8], text: &[u8], out: &mut [u8]) -> bool {
        hash(kind).is_some_and(|hash| unsafe { BCryptHash(hash, Some(key), text, out) }.is_ok())
    }

    pub fn kdf(kind: i32, pass: &[u8], salt: &[u8], rounds: u32, key: &mut [u8]) -> bool {
        hash(kind).is_some_and(|hash| {
            unsafe { BCryptDeriveKeyPBKDF2(hash, Some(pass), Some(salt), rounds as u64, key, 0) }.is_ok()
        })
    }

    pub unsafe fn cipher(locks: bool, key: &[u8], iv: &[u8], from: *const u8, size: usize, out: *mut u8) -> bool {
        unsafe {
            let mut made = BCRYPT_KEY_HANDLE::default();
            if BCryptGenerateSymmetricKey(BCRYPT_AES_CBC_ALG_HANDLE, &mut made, None, key, 0).is_err() {
                return false;
            }
            let mut iv = iv.to_vec();
            let text = std::slice::from_raw_parts(from, size).to_vec();
            let out = std::slice::from_raw_parts_mut(out, size);
            let mut written = 0;
            let result = if locks {
                BCryptEncrypt(made, Some(&text), None, Some(&mut iv), Some(out), &mut written, BCRYPT_FLAGS(0))
            } else {
                BCryptDecrypt(made, Some(&text), None, Some(&mut iv), Some(out), &mut written, BCRYPT_FLAGS(0))
            };
            let _ = BCryptDestroyKey(made);
            result.is_ok() && written as usize == size
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::{c_char, c_int, c_void};

    // CommonCrypto is a part of the C library on every Mac
    unsafe extern "C" {
        fn CCHmac(kind: u32, key: *const c_void, key_size: usize, text: *const c_void, size: usize, out: *mut c_void);
        fn CCKeyDerivationPBKDF(
            algorithm: u32,
            pass: *const c_char,
            pass_size: usize,
            salt: *const u8,
            salt_size: usize,
            kind: u32,
            rounds: u32,
            key: *mut u8,
            key_size: usize,
        ) -> c_int;
        fn CCCrypt(
            operation: u32,
            algorithm: u32,
            options: u32,
            key: *const c_void,
            key_size: usize,
            iv: *const c_void,
            from: *const c_void,
            size: usize,
            out: *mut c_void,
            room: usize,
            written: *mut usize,
        ) -> i32;
    }

    pub fn hmac(kind: i32, key: &[u8], text: &[u8], out: &mut [u8]) -> bool {
        let Some(kind) = [0, 2, 4].get(kind as usize) else { return false };
        let (key_at, text_at, out) = (key.as_ptr() as _, text.as_ptr() as _, out.as_mut_ptr() as _);
        unsafe { CCHmac(*kind, key_at, key.len(), text_at, text.len(), out) };
        true
    }

    pub fn kdf(kind: i32, pass: &[u8], salt: &[u8], rounds: u32, key: &mut [u8]) -> bool {
        let Some(kind) = [1, 3, 5].get(kind as usize) else { return false };
        let (pass_at, salt_at) = (pass.as_ptr() as _, salt.as_ptr());
        let (key_at, size) = (key.as_mut_ptr(), key.len());
        unsafe { CCKeyDerivationPBKDF(2, pass_at, pass.len(), salt_at, salt.len(), *kind, rounds, key_at, size) == 0 }
    }

    pub unsafe fn cipher(locks: bool, key: &[u8], iv: &[u8], from: *const u8, size: usize, out: *mut u8) -> bool {
        let mut written = 0;
        unsafe {
            let text = std::slice::from_raw_parts(from, size).to_vec();
            let (key_at, iv, text) = (key.as_ptr() as _, iv.as_ptr() as _, text.as_ptr() as _);
            let result =
                CCCrypt(!locks as u32, 0, 0, key_at, key.len(), iv, text, size, out as _, size, &mut written);
            result == 0 && written == size
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("entopia-lock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn the_crypto_is_the_known_one() {
        // From RFC 4231, RFC 7914 and NIST SP 800-38A
        let mut out = [0u8; 64];
        assert!(system::hmac(2, b"Jefe", b"what do ya want for nothing?", &mut out));
        assert!(hex(&out).starts_with("164b7a7bfcf819e2e395fbe73b56e0a387bd64222e831fd610270cd7ea250554"));
        let mut key = [0u8; 64];
        assert!(system::kdf(1, b"passwd", b"salt", 1, &mut key));
        assert!(hex(&key).starts_with("55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc"));
        let key: Vec<u8> = (0..64)
            .step_by(2)
            .map(|i| {
                let all = "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";
                u8::from_str_radix(&all[i..i + 2], 16).unwrap()
            })
            .collect();
        let iv: Vec<u8> = (0..16).collect();
        let text = [
            0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93, 0x17, 0x2a,
        ];
        let mut locked = [0u8; 16];
        assert!(unsafe { system::cipher(true, &key, &iv, text.as_ptr(), 16, locked.as_mut_ptr()) });
        assert_eq!(hex(&locked), "f58c4c04d6e5f1ba779eabfb5f7bfbd6");
        let mut open = [0u8; 16];
        assert!(unsafe { system::cipher(false, &key, &iv, locked.as_ptr(), 16, open.as_mut_ptr()) });
        assert_eq!(open, text);
    }

    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "needs a Mac with a keychain"]
    fn on_a_mac_the_lock_key_is_kept() {
        let place = format!("/tmp/a try \"{}\"", std::process::id());
        assert_eq!(store::read(&place).unwrap(), None);
        let key = Key::System(place.clone()).get(true).unwrap();
        assert_eq!(key.len(), 64);
        assert_eq!(Key::System(place).get(false).unwrap(), key);
    }

    #[test]
    fn an_open_database_gets_locked_with_everything_in_it() {
        let path = folder("old").join("index.db");
        {
            let old = Connection::open(&path).unwrap();
            old.execute_batch(
                "PRAGMA journal_mode = WAL; PRAGMA user_version = 6; CREATE TABLE notes (text TEXT);
                 INSERT INTO notes VALUES ('the falcon lands at nine');
                 CREATE VIRTUAL TABLE words USING fts5(text); INSERT INTO words VALUES ('the falcon lands');",
            )
            .unwrap();
        }
        let key = Key::Fixed(new_key().unwrap());
        for _ in 0..2 {
            let db = open(&path, &key).unwrap();
            let text: String = db.query_row("SELECT text FROM notes", [], |r| r.get(0)).unwrap();
            assert_eq!(text, "the falcon lands at nine");
            let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(version, 6);
            let found: i64 =
                db.query_row("SELECT count(*) FROM words WHERE words MATCH 'falcon'", [], |r| r.get(0)).unwrap();
            assert_eq!(found, 1);
        }
        // Not a word of it is left in the whole folder
        for file in std::fs::read_dir(path.parent().unwrap()).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            assert!(!bytes.windows(6).any(|w| w == b"falcon"));
        }
    }

    #[test]
    fn a_database_without_its_key_is_put_aside() {
        let path = folder("lost").join("index.db");
        open(&path, &Key::Fixed(new_key().unwrap())).unwrap().execute_batch("CREATE TABLE a (b)").unwrap();
        let fresh = open(&path, &Key::Fixed(new_key().unwrap())).unwrap();
        let tables: i64 = fresh.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0)).unwrap();
        assert_eq!(tables, 0);
        assert!(path.with_extension("lost.db").exists());
    }
}
