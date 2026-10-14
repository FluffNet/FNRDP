//! Vault format, ownership, encryption and write conflicts are all Rust backend logic.
use crate::{
    crypto::{self, Secret},
    json::J,
    storage,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
const LIMIT: u64 = 4 * 1024 * 1024;
pub struct Vault {
    path: PathBuf,
    exists: bool,
    salt: Vec<u8>,
    key: Secret,
    revision: [u8; 32],
    envelope: J,
    entries: BTreeSet<String>,
    values: BTreeMap<String, Secret>,
    error: String,
}
impl Vault {
    pub fn new(path: PathBuf) -> Self {
        let mut v = Self {
            path,
            exists: false,
            salt: Vec::new(),
            key: Secret::default(),
            revision: [0; 32],
            envelope: J::Null,
            entries: BTreeSet::new(),
            values: BTreeMap::new(),
            error: String::new(),
        };
        if let Err(e) = v.load() {
            v.error = e;
        }
        v
    }
    pub fn exists(&self) -> bool {
        self.exists
    }
    pub fn unlocked(&self) -> bool {
        self.key.0.len() == 32
    }
    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains(key)
    }
    pub fn has_passwords(&self) -> bool {
        !self.entries.is_empty()
    }
    pub fn salt(&self) -> &[u8] {
        &self.salt
    }
    fn metadata(&self, entries: &BTreeSet<String>) -> J {
        J::obj([
            ("version", 1.into()),
            ("cipher", "AES-256-GCM".into()),
            ("kdf", "scrypt".into()),
            ("n", 32768.into()),
            ("r", 8.into()),
            ("p", 1.into()),
            ("salt", crypto::base64(&self.salt).into()),
            (
                "entries",
                J::Array(entries.iter().map(|s| s.clone().into()).collect()),
            ),
        ])
    }
    fn load(&mut self) -> Result<(), String> {
        self.error.clear();
        self.exists = self.path.exists();
        if !self.exists {
            return Ok(());
        }
        let bytes = storage::read(&self.path, LIMIT)
            .map_err(|_| "Could not read the encrypted password vault.")?;
        let doc = J::parse(&bytes)
            .map_err(|_| "The password vault is damaged or uses an unsupported format.")?;
        let salt = crypto::unbase64(doc["salt"].str())?;
        if doc["version"].int() != 1
            || doc["cipher"].str() != "AES-256-GCM"
            || doc["kdf"].str() != "scrypt"
            || doc["n"].int() != 32768
            || doc["r"].int() != 8
            || doc["p"].int() != 1
            || salt.len() != 16
            || crypto::unbase64(doc["nonce"].str())?.len() != 12
            || crypto::unbase64(doc["tag"].str())?.len() != 16
            || crypto::unbase64(doc["ciphertext"].str())?.len() < 2
            || !matches!(doc["entries"], J::Array(_))
        {
            return Err("The password vault is damaged or uses an unsupported format.".into());
        }
        let mut entries = BTreeSet::new();
        for value in doc["entries"].arr() {
            if !valid_key(value.str()) || !entries.insert(value.str().to_owned()) {
                return Err("The password vault is damaged.".into());
            }
        }
        self.salt = salt;
        self.entries = entries;
        self.envelope = doc;
        self.revision = crypto::sha256(&bytes);
        Ok(())
    }
    pub fn prepare(&mut self, create: bool) -> Result<(), String> {
        if self.unlocked() {
            return Ok(());
        }
        self.load()?;
        if create == self.exists {
            return Err("The password vault changed. Try again.".into());
        }
        if create {
            self.salt = crypto::random::<16>()?.to_vec();
        }
        Ok(())
    }
    pub fn unlock(&mut self, key: Secret, create: bool) -> Result<(), String> {
        if key.0.len() != 32 {
            return Err("Could not derive the encryption key.".into());
        }
        if create {
            self.key = key;
            if let Err(e) = self.save(&BTreeMap::new()) {
                self.key = Secret::default();
                return Err(e);
            }
            return Ok(());
        }
        let bytes = storage::read(&self.path, LIMIT)
            .map_err(|_| "The password vault changed. Try unlocking it again.")?;
        if crypto::sha256(&bytes) != self.revision {
            return Err("The password vault changed. Try unlocking it again.".into());
        }
        let cipher = crypto::unbase64(self.envelope["ciphertext"].str())?;
        let nonce = crypto::unbase64(self.envelope["nonce"].str())?;
        let tag = crypto::unbase64(self.envelope["tag"].str())?;
        let plain = crypto::decrypt(
            &key.0,
            &nonce,
            self.metadata(&self.entries).encode().as_bytes(),
            &cipher,
            &tag,
        )?;
        let doc = J::parse(&plain.0)?;
        let values = doc.map();
        if !matches!(doc, J::Object(_))
            || values.keys().cloned().collect::<BTreeSet<_>>() != self.entries
            || values.values().any(|v| !matches!(v, J::String(_)))
        {
            return Err("The password vault is damaged.".into());
        }
        self.values = values
            .into_iter()
            .map(|(k, v)| (k, Secret(v.text().into_bytes())))
            .collect();
        self.key = key;
        self.error.clear();
        Ok(())
    }
    pub fn read(&self, key: &str) -> Option<&str> {
        if self.unlocked() {
            self.values.get(key).map(Secret::text)
        } else {
            None
        }
    }
    fn save(&mut self, values: &BTreeMap<String, Secret>) -> Result<(), String> {
        let parent = self.path.parent().ok_or("Invalid vault path.")?;
        std::fs::create_dir_all(parent)
            .map_err(|_| "Could not create the password vault directory.")?;
        let _lock = storage::Lock::acquire(&self.path)?;
        if (self.exists
            && storage::read(&self.path, LIMIT)
                .map(|b| crypto::sha256(&b))
                .ok()
                != Some(self.revision))
            || (!self.exists && self.path.exists())
        {
            return Err("The password vault changed. Restart FNRDP before saving.".into());
        }
        if !self.unlocked() {
            return Err("Unlock saved passwords before saving.".into());
        }
        let entries = values.keys().cloned().collect::<BTreeSet<_>>();
        let meta = self.metadata(&entries);
        let plain = Secret(
            J::Object(
                values
                    .iter()
                    .map(|(k, v)| (k.clone(), v.text().into()))
                    .collect(),
            )
            .encode()
            .into_bytes(),
        );
        let nonce = crypto::random::<12>()?;
        let (cipher, tag) =
            crypto::encrypt(&self.key.0, &nonce, meta.encode().as_bytes(), &plain.0)?;
        let mut envelope = meta.map();
        envelope.insert("nonce".into(), crypto::base64(&nonce).into());
        envelope.insert("tag".into(), crypto::base64(&tag).into());
        envelope.insert("ciphertext".into(), crypto::base64(&cipher).into());
        let doc = J::Object(envelope);
        let bytes = doc.encode().into_bytes();
        if bytes.len() as u64 > LIMIT {
            return Err("Could not save the encrypted password vault.".into());
        }
        storage::atomic_write(&self.path, &bytes, true)
            .map_err(|_| "Could not save the encrypted password vault.")?;
        self.revision = crypto::sha256(&bytes);
        self.entries = entries;
        self.envelope = doc;
        self.exists = true;
        self.error.clear();
        Ok(())
    }
    pub fn write(&mut self, key: &str, password: &str) -> Result<(), String> {
        if !self.unlocked() || !valid_key(key) {
            return Err("Unlock saved passwords before saving.".into());
        }
        let mut values = self
            .values
            .iter()
            .map(|(k, v)| (k.clone(), Secret(v.0.clone())))
            .collect::<BTreeMap<_, _>>();
        values.insert(key.into(), Secret(password.as_bytes().to_vec()));
        self.save(&values)?;
        self.values = values;
        Ok(())
    }
    pub fn remove(&mut self, key: &str) -> Result<(), String> {
        if !self.unlocked() {
            return Err("Unlock saved passwords before removing them.".into());
        }
        let mut values = self
            .values
            .iter()
            .map(|(k, v)| (k.clone(), Secret(v.0.clone())))
            .collect::<BTreeMap<_, _>>();
        values.remove(key);
        self.save(&values)?;
        self.values = values;
        Ok(())
    }
    pub fn call(&mut self, input: &J) -> J {
        let mut password = J::Null;
        let result = match input["op"].str() {
            "prepare" => self.prepare(input["create"].bool()),
            "unlock" => crypto::unbase64(input["key"].str())
                .and_then(|key| self.unlock(Secret(key), input["create"].bool())),
            "write" => self.write(input["key"].str(), input["password"].str()),
            "remove" => self.remove(input["key"].str()),
            "read" => match self.read(input["key"].str()) {
                Some(p) => {
                    password = p.into();
                    Ok(())
                }
                None => Err("The remembered password is unavailable.".into()),
            },
            "state" => Ok(()),
            _ => Err("Unknown vault operation.".into()),
        };
        if let Err(e) = &result {
            self.error = e.clone();
        }
        J::obj([
            ("ok", result.is_ok().into()),
            ("error", self.error.clone().into()),
            ("exists", self.exists.into()),
            ("unlocked", self.unlocked().into()),
            ("hasPasswords", self.has_passwords().into()),
            ("contains", self.contains(input["key"].str()).into()),
            ("salt", crypto::base64(&self.salt).into()),
            ("password", password),
        ])
    }
}
pub fn valid_key(key: &str) -> bool {
    key.len() == 68
        && key.starts_with("rdp:")
        && key[4..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn existing_qt_vault_is_compatible() {
        let dir = std::env::temp_dir().join(format!(
            "fnrdp-legacy-vault-{}-{}",
            std::process::id(),
            crypto::hex(&crypto::random::<8>().unwrap())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("credentials.vault");
        std::fs::write(&path, include_bytes!("../tests/fixtures/legacy-vault.json")).unwrap();
        let mut vault = Vault::new(path);
        vault.prepare(false).unwrap();
        vault
            .unlock(
                Secret(crypto::derive(b"FNRDP legacy fixture master", vault.salt())),
                false,
            )
            .unwrap();
        assert_eq!(
            vault.read(&format!("rdp:{}", "a".repeat(64))),
            Some("fixture password 🐱\nline")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn persistence_conflicts_tampering_and_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "fnrdp-rust-vault-{}-{}",
            std::process::id(),
            crypto::hex(&crypto::random::<8>().unwrap())
        ));
        let path = dir.join("credentials.vault");
        let entry = format!("rdp:{}", "a".repeat(64));
        let mut first = Vault::new(path.clone());
        first.prepare(true).unwrap();
        let key = crypto::derive(b"test master password", first.salt());
        first.unlock(Secret(key.clone()), true).unwrap();
        first.write(&entry, "secret 🐱").unwrap();
        let original = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&original).contains("secret"));
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let mut next = Vault::new(path.clone());
        next.prepare(false).unwrap();
        assert!(
            next.unlock(Secret(crypto::derive(b"wrong", next.salt())), false)
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
        next.unlock(Secret(key.clone()), false).unwrap();
        assert_eq!(next.read(&entry), Some("secret 🐱"));
        next.write(&entry, "replacement").unwrap();
        assert!(first.write(&entry, "stale").is_err());
        let _lock = storage::Lock::acquire(&path).unwrap();
        assert!(next.write(&entry, "locked").is_err());
        drop(_lock);
        let updated = std::fs::read(&path).unwrap();
        let mut doc = J::parse(&updated).unwrap().map();
        doc.insert("entries".into(), J::Array(vec![]));
        std::fs::write(&path, J::Object(doc).encode()).unwrap();
        let mut tampered = Vault::new(path.clone());
        tampered.prepare(false).unwrap();
        assert!(tampered.unlock(Secret(key), false).is_err());
        std::fs::write(&path, &updated).unwrap();
        next.remove(&entry).unwrap();
        assert!(!Vault::new(path.clone()).contains(&entry));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
