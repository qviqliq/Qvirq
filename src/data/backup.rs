//! Резервная копия паролей, закладок и ярлыков в одном файле под паролем.
//! Шифрование не привязано к Windows, поэтому файл открывается и после переустановки.

use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce, aead::Aead};
use anyhow::{anyhow, bail};
use serde::{Deserialize, Serialize};
use windows::Win32::Security::Cryptography::{BCRYPT_HMAC_SHA256_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptDeriveKeyPBKDF2, BCryptGenRandom};

use crate::store::{Bookmark, Login, Shortcut};

const MARK: &[u8] = b"QVBK1";
const ROUNDS: u64 = 600_000;
pub const MIN_PASSWORD: usize = 8;

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Backup {
    pub logins: Vec<Login>,
    pub bookmarks: Vec<Bookmark>,
    pub shortcuts: Vec<Shortcut>,
}

fn key(password: &str, salt: &[u8]) -> anyhow::Result<[u8; 32]> {
    let mut key = [0u8; 32];
    unsafe {
        BCryptDeriveKeyPBKDF2(BCRYPT_HMAC_SHA256_ALG_HANDLE, Some(password.as_bytes()), Some(salt), ROUNDS, &mut key, 0).ok()?;
    }
    Ok(key)
}

pub fn pack(data: &Backup, password: &str) -> anyhow::Result<Vec<u8>> {
    if password.chars().count() < MIN_PASSWORD {
        bail!("Пароль копии должен быть не короче {MIN_PASSWORD} символов");
    }
    let mut random = [0u8; 28];
    unsafe { BCryptGenRandom(None, &mut random, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? };
    let (salt, nonce) = random.split_at(16);
    let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(key(password, salt)?));
    let sealed = cipher.encrypt(&Nonce::try_from(nonce)?, serde_json::to_vec(data)?.as_slice()).map_err(|_| anyhow!("не удалось зашифровать"))?;
    Ok([MARK, &random, &sealed].concat())
}

pub fn unpack(file: &[u8], password: &str) -> anyhow::Result<Backup> {
    let body = file.strip_prefix(MARK).filter(|b| b.len() > 28).ok_or_else(|| anyhow!("Это не файл резервной копии Qvirq"))?;
    let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(key(password, &body[..16])?));
    let open = cipher
        .decrypt(&Nonce::try_from(&body[16..28])?, &body[28..])
        .map_err(|_| anyhow!("Пароль не подходит или файл повреждён"))?;
    Ok(serde_json::from_slice(&open)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_roundtrip_needs_password() {
        let data = Backup {
            logins: vec![Login { origin: "https://a.test".into(), username: "u".into(), password: "sekret-123".into() }],
            ..Default::default()
        };
        assert!(pack(&data, "short").is_err());
        let file = pack(&data, "long enough").unwrap();
        assert!(!file.windows(10).any(|w| w == b"sekret-123"));
        assert_eq!(unpack(&file, "long enough").unwrap().logins, data.logins);
        assert!(unpack(&file, "wrong password").is_err());
    }
}
