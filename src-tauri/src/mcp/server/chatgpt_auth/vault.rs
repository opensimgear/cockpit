use super::exchange::{Session, CANCELLED};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use osg_companion_service::persistence::{seal, unseal};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

const MAX_RECORD: usize = 128 * 1024;
const MAX_SEALED: usize = MAX_RECORD + 4096;
const UNAVAILABLE: &str = "Cockpit could not access protected ChatGPT account storage.";
const INVALID: &str = "Cockpit could not verify the saved ChatGPT account record.";
const CHANGED: &str = "The saved ChatGPT account changed. Start sign-in again.";

#[derive(Clone)]
pub(super) struct Vault {
    directory: PathBuf,
    host: Uuid,
}

/// Only the native vault serializes credentials. This type stays inside the vault.
#[derive(Deserialize, Serialize)]
struct Record {
    host: Uuid,
    revision: Uuid,
    #[serde(default)]
    authorization: Uuid,
    client_id: String,
    subject: String,
    email: Option<String>,
    #[serde(with = "secret")]
    access_token: Zeroizing<String>,
    #[serde(with = "secret")]
    refresh_token: Zeroizing<String>,
    #[serde(with = "secret")]
    id_token: Zeroizing<String>,
    expires_at: u64,
    scope: String,
    #[serde(default)]
    renewal_pending: bool,
    #[serde(default)]
    revocation_unconfirmed: bool,
}

pub(super) struct AccountStatus {
    pub(super) revision: Uuid,
    pub(super) authorization: Uuid,
    pub(super) has_session: bool,
    pub(super) revocation_unconfirmed: bool,
}

impl Record {
    fn clear_credentials(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.id_token.zeroize();
        self.expires_at = 0;
        self.scope.clear();
        self.renewal_pending = false;
    }
}

impl Vault {
    pub(super) fn for_host(host: Uuid) -> Result<Self, String> {
        Ok(Self {
            directory: crate::config_paths::try_config_path()?.with_file_name("chatgpt-accounts"),
            host,
        })
    }

    pub(super) fn revision(
        &self,
        client: &str,
        subject: &str,
    ) -> Result<Option<Uuid>, &'static str> {
        self.read(&self.path(client, subject), client, subject)
            .map(|record| record.map(|record| record.revision))
    }

    pub(super) fn status(
        &self,
        client: &str,
        subject: &str,
    ) -> Result<Option<AccountStatus>, &'static str> {
        Ok(self
            .read(&self.path(client, subject), client, subject)?
            .map(|record| AccountStatus {
                revision: record.revision,
                authorization: record.authorization,
                has_session: !record.refresh_token.is_empty() && !record.renewal_pending,
                revocation_unconfirmed: record.revocation_unconfirmed,
            }))
    }

    pub(super) fn save(
        &self,
        session: Session,
        expected: Option<Uuid>,
        cancellation: &CancellationToken,
    ) -> Result<Uuid, &'static str> {
        if cancellation.is_cancelled() {
            return Err(CANCELLED);
        }
        let revision = Uuid::new_v4();
        let record = Record {
            host: self.host,
            revision,
            authorization: revision,
            client_id: session.client_id,
            subject: session.identity.subject,
            email: session.identity.email,
            access_token: session.access_token,
            refresh_token: session.refresh_token,
            id_token: session.id_token,
            expires_at: session.expires_at,
            scope: session.scope,
            renewal_pending: false,
            revocation_unconfirmed: false,
        };
        let path = self.path(&record.client_id, &record.subject);
        let _lock = self.lock(&path)?;
        if self.revision(&record.client_id, &record.subject)? != expected {
            return Err(CHANGED);
        }
        self.persist(&path, &record, cancellation)?;
        Ok(record.revision)
    }

    fn lock(&self, path: &Path) -> Result<File, &'static str> {
        let lock_path = path.with_extension("lock");
        osg_persistence::check_path(&lock_path, true).map_err(|_| UNAVAILABLE)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lock = options.open(lock_path).map_err(|_| UNAVAILABLE)?;
        lock.lock().map_err(|_| UNAVAILABLE)?;
        Ok(lock)
    }

    fn persist(
        &self,
        path: &Path,
        record: &Record,
        cancellation: &CancellationToken,
    ) -> Result<(), &'static str> {
        let mut buffer = Zeroizing::new(vec![0; MAX_RECORD]);
        let mut output = Cursor::new(buffer.as_mut_slice());
        serde_json::to_writer(&mut output, record).map_err(|_| INVALID)?;
        let end = output.position() as usize;
        let encrypted = seal(&buffer[..end]).map_err(|_| UNAVAILABLE)?;
        if encrypted.len() > MAX_SEALED {
            return Err(INVALID);
        }
        let mut temporary =
            tempfile::NamedTempFile::new_in(&self.directory).map_err(|_| UNAVAILABLE)?;
        temporary
            .write_all(&encrypted)
            .and_then(|_| temporary.as_file().sync_all())
            .map_err(|_| UNAVAILABLE)?;
        if cancellation.is_cancelled() {
            return Err(CANCELLED);
        }
        temporary.persist(path).map_err(|_| UNAVAILABLE)?;
        Ok(())
    }

    fn path(&self, client: &str, subject: &str) -> PathBuf {
        let mut hash = Sha256::new();
        hash.update((client.len() as u64).to_be_bytes());
        hash.update(client);
        hash.update(subject);
        let account = URL_SAFE_NO_PAD.encode(hash.finalize());
        self.directory.join(format!("{account}.sealed"))
    }

    fn read(
        &self,
        path: &Path,
        client: &str,
        subject: &str,
    ) -> Result<Option<Record>, &'static str> {
        osg_persistence::check_path(path, false).map_err(|_| UNAVAILABLE)?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(UNAVAILABLE),
        };
        let mut encrypted = Vec::new();
        file.take((MAX_SEALED + 1) as u64)
            .read_to_end(&mut encrypted)
            .map_err(|_| UNAVAILABLE)?;
        if encrypted.is_empty() || encrypted.len() > MAX_SEALED {
            return Err(INVALID);
        }
        let bytes = Zeroizing::new(unseal(&encrypted).map_err(|_| INVALID)?);
        if bytes.len() > MAX_RECORD {
            return Err(INVALID);
        }
        let record: Record = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if record.host != self.host || record.client_id != client || record.subject != subject {
            return Err(INVALID);
        }
        Ok(Some(record))
    }
}

mod secret {
    use super::*;

    pub(super) fn serialize<S: Serializer>(
        secret: &Zeroizing<String>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(secret)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        value: D,
    ) -> Result<Zeroizing<String>, D::Error> {
        String::deserialize(value).map(Zeroizing::new)
    }
}

#[cfg(all(test, windows))]
#[path = "vault_tests.rs"]
mod tests;

#[path = "vault_renewal.rs"]
mod renewal;

#[path = "vault_sign_out.rs"]
mod sign_out;
pub(super) use sign_out::SignOut;
