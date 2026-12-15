//! The secrets an install keeps on a server with no Keychain, each sealed with the install's key.
//!
//! A Linux server has no login Keychain and no desktop session for the Secret Service, so a webmail install keeps
//! what MailMind would keep there (a person's database key, an account's password, the AI key) in the data
//! directory's `sealed` folder, one file for each item, named by the item. Each file is ChaCha20-Poly1305 under the
//! install's key, with the item's name as the associated data, so a file copied under another item's name doesn't
//! open. The install's key comes from a file the service manager hands the program (a systemd credential, a
//! container's secret): `MAILMIND_INSTALL_KEY_FILE` names it. It is 64 hex digits, and a file that others than its
//! owner and its group can read, or anyone but its owner can write, is refused. The customer's admin holds the only
//! other copy: nobody else can open a sealed item or the backups it keys.
//!
//! A webmail person's own App keeps its secrets apart from every other's (`open_for`): in their own folder, under a
//! key derived from the install's for them alone (HKDF-SHA256, the person's id in its info), so an item sealed for one
//! person doesn't open for another, even copied into their folder.
//!
//! What it says on failure is the seam's `KeychainProblem`, which names nothing it was asked or holds. An item's file
//! is written whole beside it first and then put in its place, so a crash leaves the old item or the new one, never
//! part of either. `put_new` puts it in place only where none is, so of two processes keeping one at once, the first's
//! is kept.

use std::fmt;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mm_kernel::seams::{Keychain, KeychainProblem, Outside, Secret, keepable_name, keepable_secret};
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::hkdf;
use zeroize::Zeroizing;

/// The folder in the data directory that holds the sealed items.
pub const FOLDER: &str = "sealed";
/// The first byte of every sealed item: how the rest is written.
const FORMAT: u8 = 1;
/// What the associated data starts with, before the item's name.
const CONTEXT: &[u8] = b"mailmind sealed item\0";
/// What a person's key's HKDF info starts with, before the person's id.
const PERSON: &[u8] = b"mailmind person\0";

/// Why an install's sealed secrets can't be opened, as the server says it on starting.
const NOT_READ: &str = "the install key file can't be read";
const NOT_A_KEY: &str = "the install key file doesn't hold a key: 64 hex digits";
const TOO_OPEN: &str = "the install key file can be read by other users, or written by anyone but its owner";
const NO_FOLDER: &str = "the data directory's sealed folder can't be made";
const NO_PERSON: &str = "a person's key can't be derived from the install's";

pub struct SealedKeychain {
    folder: PathBuf,
    key: LessSafeKey,
    outside: Arc<dyn Outside>,
}

impl fmt::Debug for SealedKeychain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealedKeychain").field("folder", &self.folder).finish_non_exhaustive()
    }
}

impl SealedKeychain {
    /// The sealed items in `home`'s `sealed` folder, which is made if there is none, under the key `key_file` holds.
    pub fn open(key_file: &Path, home: &Path, outside: Arc<dyn Outside>) -> Result<SealedKeychain, String> {
        let install = install_key(key_file, &*outside)?;
        let key = UnboundKey::new(&CHACHA20_POLY1305, &install[..]).map_err(|_| NOT_A_KEY)?;
        SealedKeychain::at(home.join(FOLDER), key, outside)
    }

    /// A webmail person's sealed items, in `folder` (their `people/<id>/sealed`, made if there is none, in a folder
    /// that must be there), under a key derived from the install's for `person` alone: HKDF-SHA256 of the install's
    /// key, with no salt and the info `mailmind person\0` and the person's id.
    pub fn open_for(
        key_file: &Path,
        folder: &Path,
        person: &[u8],
        outside: Arc<dyn Outside>,
    ) -> Result<SealedKeychain, String> {
        let install = install_key(key_file, &*outside)?;
        let info = [PERSON, person].concat();
        let info = [info.as_slice()];
        let pseudorandom = hkdf::Salt::new(hkdf::HKDF_SHA256, &[]).extract(&install[..]);
        let derived = pseudorandom.expand(&info, &CHACHA20_POLY1305).map_err(|_| NO_PERSON)?;
        SealedKeychain::at(folder.to_path_buf(), UnboundKey::from(derived), outside)
    }

    /// The sealed items in `folder`, made if there is none, under `key`.
    fn at(folder: PathBuf, key: UnboundKey, outside: Arc<dyn Outside>) -> Result<SealedKeychain, String> {
        outside.open(&folder).map_err(|_| NO_FOLDER)?;
        make_private_folder(&folder).map_err(|_| NO_FOLDER)?;
        Ok(SealedKeychain { folder, key: LessSafeKey::new(key), outside })
    }

    fn path(&self, item: &str) -> Result<PathBuf, KeychainProblem> {
        if !keepable_name(item) {
            return Err(KeychainProblem);
        }
        let path = self.folder.join(item);
        self.outside.open(&path).map_err(|_| KeychainProblem)?;
        Ok(path)
    }

    fn seal(&self, item: &str, secret: &Secret) -> Result<Vec<u8>, KeychainProblem> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|_| KeychainProblem)?;
        // Room for the tag first, so appending it moves nothing and leaves no copy of the secret behind.
        let mut sealed = Vec::with_capacity(secret.expose().len() + CHACHA20_POLY1305.tag_len());
        sealed.extend_from_slice(secret.expose().as_bytes());
        self.key
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(aad(item)), &mut sealed)
            .map_err(|_| KeychainProblem)?;
        let mut file = Vec::with_capacity(1 + NONCE_LEN + sealed.len());
        file.push(FORMAT);
        file.extend_from_slice(&nonce);
        file.extend_from_slice(&sealed);
        Ok(file)
    }

    fn unseal(&self, item: &str, file: Vec<u8>) -> Result<Secret, KeychainProblem> {
        let (Some(&FORMAT), Some(nonce)) = (file.first(), file.get(1..=NONCE_LEN)) else {
            return Err(KeychainProblem);
        };
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| KeychainProblem)?;
        let mut sealed = file;
        sealed.drain(..=NONCE_LEN);
        let open = self.key.open_in_place(nonce, Aad::from(aad(item)), &mut sealed).map_err(|_| KeychainProblem)?;
        let length = open.len();
        sealed.truncate(length);
        String::from_utf8(sealed).map(Secret::new).map_err(|_| KeychainProblem)
    }

    /// `item`'s sealed `secret` written whole to a file of its own beside where it goes, which `place` then puts
    /// there. The file left behind when `place` doesn't is taken away.
    fn keep(
        &self,
        item: &str,
        secret: &Secret,
        place: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    ) -> Result<(), KeychainProblem> {
        if !keepable_secret(secret.expose()) {
            return Err(KeychainProblem);
        }
        let path = self.path(item)?;
        let sealed = self.seal(item, secret)?;
        let mut drawn = [0u8; 8];
        getrandom::fill(&mut drawn).map_err(|_| KeychainProblem)?;
        let beside = self.folder.join(format!(".{item}.{}", u64::from_le_bytes(drawn)));
        let placed = write_private(&beside, &sealed).and_then(|()| place(&beside, &path));
        let _ = fs::remove_file(&beside);
        placed.map_err(|_| KeychainProblem)
    }
}

impl Keychain for SealedKeychain {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        let path = self.path(item)?;
        match fs::read(&path) {
            Ok(file) => self.unseal(item, file).map(Some),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(_) => Err(KeychainProblem),
        }
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        self.keep(item, secret, |beside, path| fs::rename(beside, path))
    }

    /// A hard link puts the item in place only where no file is, as one step, so a second keep finds the first's.
    fn put_new(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        self.keep(item, secret, |beside, path| match fs::hard_link(beside, path) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
            linked => linked,
        })
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        match fs::remove_file(self.path(item)?) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
            Err(_) => Err(KeychainProblem),
        }
    }
}

/// The install's key, which `key_file` holds as 64 hex digits, in a file only its owner can write and only its
/// owner and group read.
fn install_key(key_file: &Path, outside: &dyn Outside) -> Result<Zeroizing<[u8; 32]>, String> {
    outside.open(key_file).map_err(|_| NOT_READ)?;
    refuse_open_to_others(key_file)?;
    let text = Zeroizing::new(fs::read(key_file).map_err(|_| NOT_READ)?);
    Ok(key_bytes(&text).ok_or(NOT_A_KEY)?)
}

fn aad(item: &str) -> Vec<u8> {
    [CONTEXT, item.as_bytes()].concat()
}

/// The 32 bytes `text` writes as 64 hex digits, with whitespace around them.
fn key_bytes(text: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
    let text = text.trim_ascii();
    if text.len() != 64 {
        return None;
    }
    let mut key = Zeroizing::new([0u8; 32]);
    let (pairs, _) = text.as_chunks::<2>();
    for (byte, [high, low]) in key.iter_mut().zip(pairs) {
        let digit = |c: u8| char::from(c).to_digit(16).and_then(|d| u8::try_from(d).ok());
        *byte = (digit(*high)? << 4) | digit(*low)?;
    }
    Some(key)
}

#[cfg(unix)]
fn refuse_open_to_others(key_file: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(key_file).map_err(|_| NOT_READ)?.permissions().mode();
    if mode & 0o026 != 0 {
        return Err(TOO_OPEN.into());
    }
    Ok(())
}

#[cfg(not(unix))]
fn refuse_open_to_others(_key_file: &Path) -> Result<(), String> {
    Ok(())
}

/// `folder`, made readable by its owner alone if there is none; one already there is kept as it is.
#[cfg(unix)]
pub(crate) fn make_private_folder(folder: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    match fs::DirBuilder::new().mode(0o700).create(folder) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists && folder.is_dir() => Ok(()),
        made => made,
    }
}

#[cfg(not(unix))]
pub(crate) fn make_private_folder(folder: &Path) -> std::io::Result<()> {
    fs::create_dir_all(folder)
}

/// A new file at `path` holding `bytes`, readable by its owner alone, on the disk before this returns.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
