//! Credential workflow and system-wallet protocol. Qt executes UI/thread effects only.
use crate::{
    crypto::{self, Secret},
    json::J,
    vault::Vault,
};
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
enum Task {
    Load(String),
    Save(String, Secret),
    Remove(String, bool),
    Startup,
}
impl Task {
    fn key(&self) -> &str {
        match self {
            Self::Load(k) | Self::Save(k, _) | Self::Remove(k, _) => k,
            Self::Startup => "",
        }
    }
}
pub struct Credentials {
    vault: Vault,
    key: String,
    wallet: String,
    wallet_entry: bool,
    rejected: BTreeSet<String>,
    busy: bool,
    stored: bool,
    deriving: bool,
    message: String,
    current: Option<Task>,
    queue: VecDeque<Task>,
    waiting_master: bool,
    creating: bool,
    serial: u64,
}
pub fn key_for(identity: &str) -> String {
    if identity.is_empty() {
        String::new()
    } else {
        format!("rdp:{}", crypto::hex(&crypto::sha256(identity.as_bytes())))
    }
}
impl Credentials {
    pub fn new(path: PathBuf) -> Self {
        Self {
            vault: Vault::new(path),
            key: String::new(),
            wallet: String::new(),
            wallet_entry: false,
            rejected: BTreeSet::new(),
            busy: false,
            stored: false,
            deriving: false,
            message: String::new(),
            current: None,
            queue: VecDeque::new(),
            waiting_master: false,
            creating: false,
            serial: 0,
        }
    }
    fn refresh(&mut self) {
        self.stored = !self.key.is_empty()
            && !self.rejected.contains(&self.key)
            && (self.vault.contains(&self.key) || self.wallet_entry);
    }
    fn view(&self, actions: Vec<J>) -> J {
        J::obj([
            ("key", self.key.clone().into()),
            ("wallet", self.wallet.clone().into()),
            ("busy", self.busy.into()),
            ("stored", self.stored.into()),
            ("deriving", self.deriving.into()),
            ("message", self.message.clone().into()),
            ("actions", J::Array(actions)),
        ])
    }
    fn finish(&mut self, ok: bool, message: String, actions: &mut Vec<J>) {
        self.current = None;
        self.waiting_master = false;
        self.busy = false;
        self.message = message;
        self.refresh();
        actions.push(J::obj([
            ("type", "finished".into()),
            ("success", ok.into()),
        ]));
        actions.push(J::obj([("type", "probe".into())]));
        if let Some(task) = self.queue.pop_front() {
            self.start(task, actions);
        }
    }
    fn start(&mut self, task: Task, actions: &mut Vec<J>) {
        if self.busy {
            self.queue.push_back(task);
            return;
        }
        self.busy = true;
        self.message.clear();
        let kind = match &task {
            Task::Load(_) => "load",
            Task::Save(_, _) => "save",
            Task::Remove(_, _) => "remove",
            Task::Startup => "",
        };
        let key = task.key().to_owned();
        let password = if let Task::Save(_, secret) = &task {
            secret.text().to_owned()
        } else {
            String::new()
        };
        let in_wallet =
            !self.wallet.is_empty() && (kind != "load" || (key == self.key && self.wallet_entry));
        self.current = Some(task);
        if in_wallet {
            actions.push(J::obj([
                ("type", "wallet".into()),
                ("kind", kind.into()),
                ("key", key.into()),
                ("password", password.into()),
            ]));
        } else {
            self.with_vault(actions);
        }
    }
    fn with_vault(&mut self, actions: &mut Vec<J>) {
        if let Some(Task::Load(key)) = &self.current {
            if !self.vault.contains(key) {
                self.finish(
                    false,
                    "Could not load the remembered password. Enter it for this session.".into(),
                    actions,
                );
                actions.push(J::obj([
                    ("type", "password".into()),
                    ("password", "".into()),
                    ("saved", false.into()),
                ]));
                return;
            }
        }
        if let Some(Task::Remove(key, native)) = &self.current {
            if !self.vault.contains(key) {
                let success = self.wallet.is_empty() || *native;
                self.finish(
                    success,
                    if success {
                        "Remembered password removed."
                    } else {
                        "Could not remove the remembered password."
                    }
                    .into(),
                    actions,
                );
                return;
            }
        }
        if self.vault.unlocked() {
            self.vault_action(true, actions);
            return;
        }
        self.creating = !self.vault.exists();
        match self.vault.prepare(self.creating) {
            Ok(()) => {
                self.waiting_master = true;
                self.serial = self.serial.wrapping_add(1);
                actions.push(J::obj([
                    ("type", "master".into()),
                    ("create", self.creating.into()),
                ]));
            }
            Err(e) => {
                self.message = e;
                self.vault_action(false, actions);
            }
        }
    }
    fn vault_action(&mut self, unlocked: bool, actions: &mut Vec<J>) {
        self.waiting_master = false;
        match self.current.take() {
            Some(Task::Load(key)) => {
                let password = if unlocked && key == self.key && !self.rejected.contains(&key) {
                    self.vault.read(&key).map(str::to_owned)
                } else {
                    None
                };
                let success = password.is_some();
                let message = if unlocked && !success {
                    "Connect again to load the selected account's password.".into()
                } else {
                    self.message.clone()
                };
                self.finish(success, message, actions);
                actions.push(J::obj([
                    ("type", "password".into()),
                    ("password", password.unwrap_or_default().into()),
                    ("saved", success.into()),
                ]));
            }
            Some(Task::Save(key, secret)) => {
                let result = if unlocked {
                    self.vault.write(&key, secret.text())
                } else {
                    Err(self.message.clone())
                };
                let success = result.is_ok();
                if success {
                    self.rejected.remove(&key);
                }
                self.finish(
                    success,
                    if success {
                        "Password remembered.".into()
                    } else {
                        result.err().unwrap_or_default()
                    },
                    actions,
                );
            }
            Some(Task::Remove(key, native)) => {
                let result = if unlocked {
                    self.vault.remove(&key)
                } else {
                    Err(self.message.clone())
                };
                let success = result.is_ok() && (self.wallet.is_empty() || native);
                self.finish(
                    success,
                    if success {
                        "Remembered password removed.".into()
                    } else {
                        result
                            .err()
                            .unwrap_or_else(|| "Could not remove the remembered password.".into())
                    },
                    actions,
                );
            }
            Some(Task::Startup) => {
                self.finish(
                    unlocked,
                    if unlocked {
                        String::new()
                    } else {
                        self.message.clone()
                    },
                    actions,
                );
            }
            None => {}
        }
    }
    pub fn call(&mut self, input: &J) -> J {
        let mut actions = Vec::new();
        let mut answer = None;
        match input["op"].str() {
            "view" => {}
            "native-refresh" if !self.busy => {
                let probe = crate::wallet::probe("", "");
                self.call(&J::obj([
                    ("op", "wallets".into()),
                    ("names", probe["names"].clone()),
                    ("preferred", probe["preferred"].clone()),
                ]));
                self.wallet_entry = crate::wallet::contains(&self.wallet, &self.key);
                self.refresh();
            }
            "native-contains" => {
                let key = key_for(input["identity"].str());
                answer = Some(
                    !key.is_empty()
                        && !self.rejected.contains(&key)
                        && (self.vault.contains(&key)
                            || (!self.busy && crate::wallet::contains(&self.wallet, &key))),
                );
            }
            "identity" => {
                let key = key_for(input["identity"].str());
                if key != self.key {
                    self.key = key;
                    self.wallet_entry = false;
                    self.stored = false;
                    self.message.clear();
                    actions.push(J::obj([("type", "probe".into())]));
                }
            }
            "wallets" => {
                let names = input["names"].arr();
                self.wallet = names
                    .iter()
                    .find(|n| n.str() == input["preferred"].str())
                    .or_else(|| names.first())
                    .map(J::text)
                    .unwrap_or_default();
            }
            "probe" if input["key"].str() == self.key => {
                self.wallet_entry = input["found"].bool();
                self.refresh();
            }
            "contains" => {
                let key = key_for(input["identity"].str());
                answer = Some(
                    !key.is_empty()
                        && !self.rejected.contains(&key)
                        && (self.vault.contains(&key) || input["walletFound"].bool()),
                );
            }
            "startup" if !self.busy && self.wallet.is_empty() && self.vault.has_passwords() => {
                self.start(Task::Startup, &mut actions);
            }
            "load" if !self.busy => {
                self.refresh();
                if self.stored {
                    self.start(Task::Load(self.key.clone()), &mut actions);
                } else {
                    actions.push(J::obj([
                        ("type", "password".into()),
                        ("password", "".into()),
                        ("saved", false.into()),
                    ]));
                }
            }
            "save" => {
                let key = key_for(input["identity"].str());
                if !key.is_empty() {
                    self.start(
                        Task::Save(key, Secret(input["password"].str().as_bytes().to_vec())),
                        &mut actions,
                    );
                }
            }
            "forget" if !self.key.is_empty() => {
                self.start(Task::Remove(self.key.clone(), false), &mut actions);
            }
            "reject" => {
                let key = key_for(input["identity"].str());
                if !key.is_empty() {
                    self.rejected.insert(key.clone());
                    self.refresh();
                    self.start(Task::Remove(key, false), &mut actions);
                }
            }
            "wallet-result" => {
                let success = input["success"].bool();
                match self.current.take() {
                    Some(Task::Load(key)) => {
                        if success {
                            let same = key == self.key && !self.rejected.contains(&key);
                            self.finish(same, String::new(), &mut actions);
                            actions.push(J::obj([
                                ("type", "password".into()),
                                (
                                    "password",
                                    if same {
                                        input["password"].clone()
                                    } else {
                                        "".into()
                                    },
                                ),
                                ("saved", same.into()),
                            ]));
                        } else {
                            self.current = Some(Task::Load(key));
                            self.with_vault(&mut actions);
                        }
                    }
                    Some(Task::Save(key, secret)) => {
                        if success {
                            if self.vault.unlocked() && self.vault.contains(&key) {
                                let _ = self.vault.remove(&key);
                            }
                            self.rejected.remove(&key);
                            self.finish(true, "Password remembered.".into(), &mut actions);
                        } else {
                            self.current = Some(Task::Save(key, secret));
                            self.with_vault(&mut actions);
                        }
                    }
                    Some(Task::Remove(key, _)) => {
                        self.current = Some(Task::Remove(key, success));
                        self.with_vault(&mut actions);
                    }
                    other => {
                        self.current = other;
                    }
                }
            }
            "master" if self.waiting_master && !self.deriving => {
                let master = input["password"].str();
                let length = master.encode_utf16().count();
                if master.is_empty() || (self.creating && length < 12) || length > 4096 {
                    actions.push(J::obj([
                        ("type", "master-finished".into()),
                        ("success", false.into()),
                        (
                            "message",
                            "Use a master password of at least 12 characters.".into(),
                        ),
                    ]));
                } else {
                    self.deriving = true;
                    actions.push(J::obj([
                        ("type", "derive".into()),
                        ("serial", (self.serial as i64).into()),
                        ("salt", crypto::base64(self.vault.salt()).into()),
                        ("password", master.into()),
                    ]));
                }
            }
            "derived" => {
                self.deriving = false;
                if input["serial"].int() as u64 == self.serial && self.waiting_master {
                    let result = crypto::unbase64(input["key"].str())
                        .and_then(|key| self.vault.unlock(Secret(key), self.creating));
                    let success = result.is_ok();
                    actions.push(J::obj([
                        ("type", "master-finished".into()),
                        ("success", success.into()),
                        ("message", result.err().unwrap_or_default().into()),
                    ]));
                    if success {
                        self.vault_action(true, &mut actions);
                    }
                }
            }
            "cancel" if self.waiting_master => {
                self.serial = self.serial.wrapping_add(1);
                self.message.clear();
                self.vault_action(false, &mut actions);
            }
            _ => {}
        }
        let mut view = self.view(actions).map();
        if let Some(value) = answer {
            view.insert("contains".into(), value.into());
        }
        J::Object(view)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn event(op: &str) -> J {
        J::obj([("op", op.into())])
    }
    #[test]
    fn cancelled_derivation_cannot_create_vault() {
        let dir = std::env::temp_dir().join(format!(
            "fnrdp-policy-{}-{}",
            std::process::id(),
            crypto::hex(&crypto::random::<8>().unwrap())
        ));
        let path = dir.join("credentials.vault");
        let mut c = Credentials::new(path.clone());
        c.call(&J::obj([
            ("op", "identity".into()),
            ("identity", "account".into()),
        ]));
        let saved = c.call(&J::obj([
            ("op", "save".into()),
            ("identity", "account".into()),
            ("password", "test".into()),
        ]));
        assert_eq!(saved["actions"].arr()[0]["type"].str(), "master");
        let kdf = c.call(&J::obj([
            ("op", "master".into()),
            ("password", "a long master password".into()),
        ]));
        let job = &kdf["actions"].arr()[0];
        let key = crypto::derive(
            job["password"].str().as_bytes(),
            &crypto::unbase64(job["salt"].str()).unwrap(),
        );
        c.call(&event("cancel"));
        c.call(&J::obj([
            ("op", "derived".into()),
            ("serial", job["serial"].clone()),
            ("key", crypto::base64(&key).into()),
        ]));
        assert!(!path.exists());
        assert!(!c.busy);
    }
    #[test]
    fn rejected_wallet_password_is_never_returned_and_retry_waits() {
        let mut c = Credentials::new(PathBuf::from("/unused/test.vault"));
        c.call(&J::obj([
            ("op", "identity".into()),
            ("identity", "account".into()),
        ]));
        c.call(&J::obj([
            ("op", "wallets".into()),
            ("names", J::Array(vec!["wallet".into()])),
            ("preferred", "wallet".into()),
        ]));
        c.call(&J::obj([
            ("op", "probe".into()),
            ("key", key_for("account").into()),
            ("found", true.into()),
        ]));
        c.call(&event("load"));
        c.call(&J::obj([
            ("op", "reject".into()),
            ("identity", "account".into()),
        ]));
        c.call(&J::obj([
            ("op", "save".into()),
            ("identity", "account".into()),
            ("password", "corrected".into()),
        ]));
        let done = c.call(&J::obj([
            ("op", "wallet-result".into()),
            ("success", true.into()),
            ("password", "wrong".into()),
        ]));
        assert!(!done["stored"].bool());
        assert!(
            !done["actions"]
                .arr()
                .iter()
                .any(|a| a["type"].str() == "password" && a["saved"].bool())
        );
        let removed = c.call(&J::obj([
            ("op", "wallet-result".into()),
            ("success", true.into()),
        ]));
        assert!(
            removed["actions"]
                .arr()
                .iter()
                .any(|a| a["kind"].str() == "save" && a["password"].str() == "corrected")
        );
    }
}
