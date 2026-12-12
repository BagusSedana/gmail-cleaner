use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Mutex;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

pub const SERVICE_NAME: &str = "com.bagussedana.gmail-cleaner";
const CLIENT_KEY: &str = "oauth_client";
const TOKEN_KEY: &str = "oauth_token";
const MAX_CRED_BLOB_BYTES: usize = 2560;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_secret: String,
}

impl fmt::Debug for OAuthClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthClient")
            .field("client_id", &self.client_id)
            .field("client_secret", &"[REDACTED]")
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct StoredToken {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: i64,
}

impl fmt::Debug for StoredToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredToken")
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

pub trait SecretStore: Send + Sync {
    fn load_client(&self) -> Result<Option<OAuthClient>, AppError>;
    fn save_client(&self, client: &OAuthClient) -> Result<(), AppError>;
    fn delete_client(&self) -> Result<(), AppError>;
    fn load_token(&self) -> Result<Option<StoredToken>, AppError>;
    fn save_token(&self, token: &StoredToken) -> Result<(), AppError>;
    fn delete_token(&self) -> Result<(), AppError>;
}

pub struct KeyringSecretStore;

impl KeyringSecretStore {
    pub fn encode_secret_blob<T: Serialize>(value: &T) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let bytes = Zeroizing::new(
            serde_json::to_vec(value)
                .map_err(|_| AppError::internal("Gagal menyiapkan data kredensial."))?,
        );
        if bytes.len() > MAX_CRED_BLOB_BYTES {
            return Err(AppError::bad_request(
                "Data kredensial melebihi batas ukuran Windows Credential Manager (2560 byte).",
            ));
        }
        Ok(bytes)
    }

    pub fn decode_secret_blob<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, AppError> {
        serde_json::from_slice(bytes)
            .map_err(|_| AppError::internal("Data kredensial tersimpan rusak. Coba import ulang."))
    }

    fn entry(key: &str) -> Result<keyring::Entry, AppError> {
        keyring::Entry::new(SERVICE_NAME, key)
            .map_err(|_| AppError::internal("Gagal mengakses Windows Credential Manager."))
    }

    fn load_json<T: for<'de> Deserialize<'de>>(key: &str) -> Result<Option<T>, AppError> {
        let entry = Self::entry(key)?;
        match entry.get_secret() {
            Ok(bytes) => {
                let guarded = Zeroizing::new(bytes);
                Self::decode_secret_blob(&guarded).map(Some)
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(AppError::internal(
                "Gagal membaca kredensial dari Windows Credential Manager.",
            )),
        }
    }

    fn save_json<T: Serialize>(key: &str, value: &T) -> Result<(), AppError> {
        let bytes = Self::encode_secret_blob(value)?;
        Self::entry(key)?.set_secret(&bytes).map_err(|_| {
            AppError::internal("Gagal menyimpan kredensial ke Windows Credential Manager.")
        })
    }

    fn delete_key(key: &str) -> Result<(), AppError> {
        match Self::entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(AppError::internal(
                "Gagal menghapus kredensial dari Windows Credential Manager.",
            )),
        }
    }
}

impl SecretStore for KeyringSecretStore {
    fn load_client(&self) -> Result<Option<OAuthClient>, AppError> {
        Self::load_json(CLIENT_KEY)
    }

    fn save_client(&self, client: &OAuthClient) -> Result<(), AppError> {
        Self::save_json(CLIENT_KEY, client)
    }

    fn delete_client(&self) -> Result<(), AppError> {
        Self::delete_key(CLIENT_KEY)
    }

    fn load_token(&self) -> Result<Option<StoredToken>, AppError> {
        Self::load_json(TOKEN_KEY)
    }

    fn save_token(&self, token: &StoredToken) -> Result<(), AppError> {
        Self::save_json(TOKEN_KEY, token)
    }

    fn delete_token(&self) -> Result<(), AppError> {
        Self::delete_key(TOKEN_KEY)
    }
}

#[derive(Default)]
pub struct MemSecretStore {
    inner: Mutex<(Option<OAuthClient>, Option<StoredToken>)>,
}

impl SecretStore for MemSecretStore {
    fn load_client(&self) -> Result<Option<OAuthClient>, AppError> {
        Ok(self.inner.lock().unwrap().0.clone())
    }

    fn save_client(&self, client: &OAuthClient) -> Result<(), AppError> {
        self.inner.lock().unwrap().0 = Some(client.clone());
        Ok(())
    }

    fn delete_client(&self) -> Result<(), AppError> {
        self.inner.lock().unwrap().0 = None;
        Ok(())
    }

    fn load_token(&self) -> Result<Option<StoredToken>, AppError> {
        Ok(self.inner.lock().unwrap().1.clone())
    }

    fn save_token(&self, token: &StoredToken) -> Result<(), AppError> {
        self.inner.lock().unwrap().1 = Some(token.clone());
        Ok(())
    }

    fn delete_token(&self) -> Result<(), AppError> {
        self.inner.lock().unwrap().1 = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mem_store_roundtrips_and_deletes_client_and_token() {
        let store = MemSecretStore::default();
        assert_eq!(store.load_client().unwrap(), None);
        assert_eq!(store.load_token().unwrap(), None);

        let client = OAuthClient {
            client_id: "id-123.apps.googleusercontent.com".into(),
            client_secret: "secret-xyz".into(),
        };
        store.save_client(&client).unwrap();
        assert_eq!(store.load_client().unwrap(), Some(client));

        let token = StoredToken {
            access_token: "ya29.access".into(),
            refresh_token: Some("1//refresh".into()),
            expires_at: 1_900_000_000_000,
        };
        store.save_token(&token).unwrap();
        assert_eq!(store.load_token().unwrap(), Some(token));

        store.delete_token().unwrap();
        assert_eq!(store.load_token().unwrap(), None);
        store.delete_client().unwrap();
        assert_eq!(store.load_client().unwrap(), None);
    }

    #[test]
    fn stored_client_and_token_stay_under_windows_blob_limit() {
        let client = OAuthClient {
            client_id: format!("{}.apps.googleusercontent.com", "a".repeat(80)),
            client_secret: format!("GOCSPX-{}", "b".repeat(40)),
        };
        let token = StoredToken {
            access_token: format!("ya29.{}", "c".repeat(250)),
            refresh_token: Some(format!("1//{}", "d".repeat(120))),
            expires_at: 1_900_000_000_000,
        };
        assert!(serde_json::to_string(&client).unwrap().len() < 2000);
        assert!(serde_json::to_string(&token).unwrap().len() < 2000);
    }

    #[test]
    fn debug_output_redacts_secrets() {
        let client = OAuthClient {
            client_id: "cid-visible".into(),
            client_secret: "super-secret-value".into(),
        };
        let token = StoredToken {
            access_token: "ya29.super-secret-access".into(),
            refresh_token: Some("1//super-secret-refresh".into()),
            expires_at: 12345,
        };
        let c_dbg = format!("{client:?}");
        let t_dbg = format!("{token:?}");
        assert!(!c_dbg.contains("super-secret-value"));
        assert!(!t_dbg.contains("super-secret-access"));
        assert!(!t_dbg.contains("super-secret-refresh"));
    }

    #[test]
    fn raw_secret_blob_supports_over_1280_ascii_bytes_and_rejects_over_2560_bytes() {
        // Long Google access tokens (~1800 bytes) must fit when stored as raw UTF-8 bytes
        // (unlike UTF-16LE set_password which halves Windows' 2560-byte blob limit to 1280 chars).
        let long_token = StoredToken {
            access_token: format!("ya29.{}", "x".repeat(1700)),
            refresh_token: Some(format!("1//{}", "y".repeat(120))),
            expires_at: 1_900_000_000_000,
        };
        let encoded = KeyringSecretStore::encode_secret_blob(&long_token).unwrap();
        assert!(encoded.len() > 1280 && encoded.len() <= 2560);
        let decoded: StoredToken = KeyringSecretStore::decode_secret_blob(&encoded).unwrap();
        assert_eq!(decoded, long_token);

        let too_big = StoredToken {
            access_token: "z".repeat(2600),
            refresh_token: None,
            expires_at: 0,
        };
        assert!(KeyringSecretStore::encode_secret_blob(&too_big).is_err());
    }
}
