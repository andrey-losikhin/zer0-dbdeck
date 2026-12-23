//! Selected connections in a separate file with its own password.
use crate::settings::{
    ConnectionProfile, SettingsStore, TlsFiles, TlsMode, Transport, decrypt_with_aad, derive_key,
    encrypt_with_aad, hex_decode, hex_encode, validate_profile, write_secure_file,
};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, io::Read, path::Path};
use zeroize::{Zeroize, Zeroizing};

const FORMAT: &str = "zer0-dbdeck connections";
const VERSION: u32 = 1;
const AAD: &[u8] = b"zer0-dbdeck connection transfer v1";
const MAX_SIZE: u64 = 16 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Envelope {
    format: String,
    version: u32,
    salt: String,
    nonce: String,
    ciphertext: String,
}

#[derive(Serialize, Deserialize)]
struct Payload {
    connections: Vec<Transfer>,
}

/// One connection in the file. Paths of this computer are left out.
#[derive(Clone, Serialize, Deserialize)]
pub struct Transfer {
    pub profile: ConnectionProfile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    /// Key or certificate files must be chosen again on the other computer.
    #[serde(default)]
    pub needs_files: bool,
}

impl Drop for Transfer {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

impl Transfer {
    /// `password` replaces a gopass reference as well.
    pub fn new(mut profile: ConnectionProfile, password: Option<&str>) -> Self {
        let password = password.filter(|password| !password.is_empty());
        if password.is_some() {
            profile.gopass_entry = None;
        }
        profile.password_saved = password.is_some() || profile.gopass_entry.is_some();
        let needs_files = remove_paths(&mut profile);
        Self {
            profile,
            password: password.map(str::to_owned),
            needs_files,
        }
    }

    pub fn has_password(&self) -> bool {
        self.password.is_some()
    }
}

/// Returns true when the connection cannot work without the removed files.
fn remove_paths(profile: &mut ConnectionProfile) -> bool {
    let mut needed = !profile.tls_files.is_empty();
    profile.tls_files = TlsFiles::default();
    profile.native_tools_dir = None;
    if let Transport::Ssh {
        identity_file,
        known_hosts,
        ..
    } = &mut profile.transport
    {
        needed |= identity_file.take().is_some();
        needed |= known_hosts.take().is_some();
    }
    needed
}

/// A replaced connection keeps the files already chosen on this computer.
fn keep_paths(profile: &mut ConnectionProfile, local: &ConnectionProfile) {
    if !matches!(profile.tls_mode, TlsMode::Disabled) {
        profile.tls_files = local.tls_files.clone();
    }
    profile.native_tools_dir = local.native_tools_dir.clone();
    if let (
        Transport::Ssh {
            identity_file,
            known_hosts,
            ..
        },
        Transport::Ssh {
            identity_file: local_identity,
            known_hosts: local_hosts,
            ..
        },
    ) = (&mut profile.transport, &local.transport)
    {
        identity_file.clone_from(local_identity);
        known_hosts.clone_from(local_hosts);
    }
}

pub fn write(path: &Path, connections: Vec<Transfer>, password: &str) -> Result<(), String> {
    let mut salt = [0_u8; 16];
    let mut nonce = [0_u8; 12];
    let random = SystemRandom::new();
    random
        .fill(&mut salt)
        .and_then(|()| random.fill(&mut nonce))
        .map_err(|_| "Не удалось получить случайные данные для шифрования")?;
    let plaintext = Zeroizing::new(
        serde_json::to_vec(&Payload { connections })
            .map_err(|_| "Не удалось собрать файл подключений")?,
    );
    let key = derive_key(password, &salt)?;
    let envelope = Envelope {
        format: FORMAT.into(),
        version: VERSION,
        salt: hex_encode(&salt),
        nonce: hex_encode(&nonce),
        ciphertext: hex_encode(&encrypt_with_aad(&key, &nonce, &plaintext, AAD)?),
    };
    let data =
        serde_json::to_vec_pretty(&envelope).map_err(|_| "Не удалось собрать файл подключений")?;
    write_secure_file(&path.to_path_buf(), &data)
}

/// Decrypts and checks the file; changes nothing.
pub fn read(path: &Path, password: &str) -> Result<Vec<Transfer>, String> {
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_SIZE + 1).read_to_end(&mut data))
        .map_err(|_| "Не удалось прочитать файл подключений")?;
    if data.len() as u64 > MAX_SIZE {
        return Err("Файл подключений слишком большой".into());
    }
    let envelope: Envelope = serde_json::from_slice(&data).map_err(
        |_| "Это не файл подключений DBDeck. Полная резервная копия импортируется в Настройках.",
    )?;
    if envelope.format != FORMAT {
        return Err("Это не файл подключений DBDeck".into());
    }
    if envelope.version != VERSION {
        return Err("Файл создан более новой версией DBDeck".into());
    }
    let salt: [u8; 16] = hex_decode(&envelope.salt)?
        .try_into()
        .map_err(|_| "Файл подключений повреждён")?;
    let nonce: [u8; 12] = hex_decode(&envelope.nonce)?
        .try_into()
        .map_err(|_| "Файл подключений повреждён")?;
    let key = derive_key(password, &salt)?;
    let plaintext = Zeroizing::new(
        decrypt_with_aad(&key, &nonce, &hex_decode(&envelope.ciphertext)?, AAD)
            .map_err(|_| "Неверный пароль или повреждён файл")?,
    );
    let mut payload: Payload =
        serde_json::from_slice(&plaintext).map_err(|_| "Файл подключений повреждён")?;
    let mut ids = HashSet::new();
    for item in &mut payload.connections {
        validate_profile(&item.profile)?;
        if !ids.insert(item.profile.id.clone()) {
            return Err("В файле повторяется ID подключения".into());
        }
        // The file never decides which local files are opened.
        item.needs_files |= remove_paths(&mut item.profile);
        if item.password.is_some() {
            item.profile.gopass_entry = None;
        }
        item.profile.password_saved =
            item.password.is_some() || item.profile.gopass_entry.is_some();
    }
    Ok(payload.connections)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Skip,
    /// Adds a new connection or replaces the one with the same ID.
    Import,
    Copy,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub added: usize,
    pub replaced: usize,
    pub skipped: usize,
    /// Names of the connections whose key or certificate files must be chosen.
    pub needs_files: Vec<String>,
}

/// Applies all choices with one write of the storage, or none of them.
pub fn import(
    store: &mut SettingsStore,
    connections: Vec<(Transfer, Choice)>,
) -> Result<Summary, String> {
    let mut summary = Summary::default();
    let mut changes = Vec::new();
    for (item, choice) in connections {
        let mut profile = item.profile.clone();
        let local = store.profiles.iter().find(|p| p.id == profile.id);
        match (choice, local) {
            (Choice::Skip, _) => {
                summary.skipped += 1;
                continue;
            }
            (Choice::Import, Some(local)) => {
                keep_paths(&mut profile, local);
                summary.replaced += 1;
            }
            (Choice::Import, None) => summary.added += 1,
            (Choice::Copy, _) => {
                profile.id = uuid::Uuid::new_v4().to_string();
                profile.name = format!("{} (копия)", profile.name);
                summary.added += 1;
            }
        }
        if item.needs_files && profile_has_no_files(&profile) {
            summary.needs_files.push(profile.name.clone());
        }
        changes.push((profile, item.password.clone().map(Zeroizing::new)));
    }
    if !changes.is_empty() {
        store.merge_connections(changes)?;
    }
    Ok(summary)
}

fn profile_has_no_files(profile: &ConnectionProfile) -> bool {
    let identity = matches!(
        &profile.transport,
        Transport::Ssh {
            identity_file: Some(_),
            ..
        } | Transport::Ssh {
            known_hosts: Some(_),
            ..
        }
    );
    profile.tls_files.is_empty() && !identity
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{DatabaseKind, EnvironmentTag};
    use std::{os::unix::fs::PermissionsExt, path::PathBuf};

    const PASSWORD: &str = "synthetic transfer password";

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("dbdeck-transfer-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn store(&self, name: &str) -> SettingsStore {
            let mut store = SettingsStore::isolated(&self.0.join(name));
            store
                .unlock_or_create_vault("synthetic storage key")
                .unwrap();
            store
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn profile(id: &str) -> ConnectionProfile {
        ConnectionProfile {
            id: id.into(),
            name: format!("Server {id}"),
            kind: DatabaseKind::PostgreSql,
            host: "private.example.test".into(),
            port: 5432,
            database: "private_db".into(),
            username: "synthetic-user".into(),
            environment: EnvironmentTag::Local,
            color: "#4f8fe8".into(),
            read_only: false,
            tls_mode: TlsMode::VerifyFull,
            password_saved: false,
            gopass_entry: None,
            tls_files: Default::default(),
            native_tools_dir: None,
            transport: Default::default(),
        }
    }

    #[test]
    fn file_moves_connections_to_a_clean_storage_without_plain_text() {
        let directory = Directory::new();
        let mut ssh = profile("ssh");
        ssh.transport = Transport::Ssh {
            host: "gate.example.test".into(),
            port: 22,
            username: "tunnel".into(),
            identity_file: Some("/home/synthetic/.ssh/id".into()),
            known_hosts: None,
        };
        ssh.native_tools_dir = Some("/opt/synthetic".into());
        let mut linked = profile("linked");
        linked.gopass_entry = Some("db/synthetic".into());
        let path = directory.0.join("connections.json");
        write(
            &path,
            vec![
                Transfer::new(ssh, Some("db-password")),
                Transfer::new(linked.clone(), None),
                Transfer::new(linked, Some("from-gopass")).renamed("unlinked"),
            ],
            PASSWORD,
        )
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        for secret in [
            "db-password",
            "from-gopass",
            "example.test",
            "synthetic-user",
            PASSWORD,
        ] {
            assert!(!text.contains(secret), "{secret} is readable in the file");
        }
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);

        let error = read(&path, "another password").err().unwrap();
        assert!(error.contains("Неверный пароль"), "{error}");
        let items = read(&path, PASSWORD).unwrap();
        assert!(items[0].needs_files && !items[1].needs_files);
        assert!(items[0].has_password() && !items[1].has_password());

        let mut store = directory.store("clean");
        let all = items
            .into_iter()
            .map(|item| (item, Choice::Import))
            .collect();
        let summary = import(&mut store, all).unwrap();
        assert_eq!((summary.added, summary.replaced), (3, 0));
        assert_eq!(summary.needs_files, ["Server ssh"]);
        assert_eq!(store.password("ssh").unwrap(), "db-password");
        assert_eq!(store.password("unlinked").unwrap(), "from-gopass");
        let saved = |id: &str| store.profiles.iter().find(|p| p.id == id).unwrap();
        assert_eq!(
            saved("linked").gopass_entry.as_deref(),
            Some("db/synthetic")
        );
        assert!(saved("unlinked").gopass_entry.is_none());
        assert!(saved("ssh").native_tools_dir.is_none());
        assert!(matches!(
            &saved("ssh").transport,
            Transport::Ssh { identity_file: None, host, .. } if host == "gate.example.test"
        ));
    }

    #[test]
    fn same_id_is_skipped_replaced_or_copied() {
        let directory = Directory::new();
        let mut store = directory.store("busy");
        let mut local = profile("same");
        local.name = "Local".into();
        local.tls_files.ca = Some("/etc/synthetic-ca.pem".into());
        store.save_profile(local, "local-password").unwrap();
        let mut remote = profile("same");
        remote.host = "new.example.test".into();
        let item = || Transfer::new(remote.clone(), Some("remote-password"));

        let skipped = import(&mut store, vec![(item(), Choice::Skip)]).unwrap();
        assert_eq!(skipped.skipped, 1);
        assert_eq!(store.password("same").unwrap(), "local-password");

        let copied = import(&mut store, vec![(item(), Choice::Copy)]).unwrap();
        assert_eq!((copied.added, store.profiles.len()), (1, 2));
        let copy = store.profiles[1].clone();
        assert_ne!(copy.id, "same");
        assert_eq!(copy.name, "Server same (копия)");
        assert_eq!(store.password(&copy.id).unwrap(), "remote-password");
        assert_eq!(store.password("same").unwrap(), "local-password");

        let replaced = import(&mut store, vec![(item(), Choice::Import)]).unwrap();
        assert_eq!((replaced.replaced, store.profiles.len()), (1, 2));
        assert_eq!(store.profiles[0].host, "new.example.test");
        assert_eq!(store.password("same").unwrap(), "remote-password");
        // The certificate chosen on this computer stays.
        assert!(store.profiles[0].tls_files.ca.is_some());

        // Without a password in the file the old one must not go to the new server.
        let bare = Transfer::new(remote.clone(), None);
        import(&mut store, vec![(bare, Choice::Import)]).unwrap();
        assert_eq!(store.password("same").unwrap(), "");
        assert!(!store.profiles[0].password_saved);
    }

    #[test]
    fn other_files_are_rejected() {
        let directory = Directory::new();
        let store = directory.store("source");
        let backup = directory.0.join("backup.json");
        store.export_backup(&backup).unwrap();
        let error = read(&backup, "synthetic storage key").err().unwrap();
        assert!(error.contains("Полная резервная копия"), "{error}");

        let path = directory.0.join("twice.json");
        let item = || Transfer::new(profile("twice"), None);
        write(&path, vec![item(), item()], PASSWORD).unwrap();
        assert!(read(&path, PASSWORD).err().unwrap().contains("повторяется"));
        // A transfer file is not a full backup either.
        let mut target = directory.store("target");
        assert!(target.import_backup(&path, PASSWORD).is_err());
        assert!(target.profiles.is_empty());
    }

    impl Transfer {
        fn renamed(mut self, id: &str) -> Self {
            self.profile.id = id.into();
            self
        }
    }
}
