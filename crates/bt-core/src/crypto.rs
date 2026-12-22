//! Cryptographic primitives compatible with aaPanel/bt-client:
//! - AES-128-ECB with ZeroPadding + Base64 (`sqlite.js` `BTx:` fields & `panel_app.js`)
//! - AES-128-CBC with ZeroPadding + Base64 (`public.js` backup import/export)
//! - MD5 panel API request token signing (`panel_api.js`)
//! - Base64 `url|request_token|app_key|app_token` parser (`public.js:parse_token`)

use aes::Aes128;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use cipher::{
    BlockDecryptMut, BlockEncryptMut, KeyInit, KeyIvInit,
    block_padding::{NoPadding, ZeroPadding},
};
use md5::{Digest, Md5};

use crate::error::{BtError, Result};

type Aes128EcbEnc = ecb::Encryptor<Aes128>;
type Aes128EcbDec = ecb::Decryptor<Aes128>;
type Aes128CbcEnc = cbc::Encryptor<Aes128>;
type Aes128CbcDec = cbc::Decryptor<Aes128>;

pub const FIELD_ENCRYPT_PREFIX: &str = "BTx:";
// Public format-compatibility constant defined by upstream `aaPanel/bt-client`
// (`public.js:get_aes_key`) so exported/imported `panel_import.json` and
// `ssh_import.json` backups remain interoperable. Not a user or private secret;
// local credentials at rest are encrypted with the user's lock password (`BTx:`).
const DEFAULT_SRC_KEY: &str = "xwVZc1tz5RnRpQrU55wyMzRpgi4Qmf1G";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAppToken {
    pub url: String,
    pub request_token: String,
    pub app_key: String,
    pub app_token: String,
}

/// Computes lowercase hex MD5 digest.
pub fn md5_hex(input: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

/// Computes BT-Panel API signature: `md5(format!("{timestamp}{}", md5(token)))`.
pub fn panel_api_sign(api_token: &str, timestamp: i64) -> String {
    let token_md5 = md5_hex(api_token);
    md5_hex(&format!("{timestamp}{token_md5}"))
}

/// Derives the 16-byte DB encryption key from a 32-char password hash
/// by taking even-indexed characters, matching `sqlite.js:getAesKey`.
pub fn derive_db_aes_key(password_hash: &str) -> Option<String> {
    if password_hash.is_empty() {
        return None;
    }
    let key: String = password_hash
        .chars()
        .enumerate()
        .filter_map(|(i, c)| if i % 2 == 0 { Some(c) } else { None })
        .collect();
    if key.len() == 16 { Some(key) } else { None }
}

/// Derives the default import/export (key, iv) pair matching `public.js:get_aes_key`.
pub fn default_aes_key_iv() -> (String, String) {
    let mut key = String::with_capacity(16);
    let mut iv = String::with_capacity(16);
    for (i, ch) in DEFAULT_SRC_KEY.chars().enumerate() {
        if i % 2 == 1 {
            key.push(ch);
        } else {
            iv.push(ch);
        }
    }
    (key, iv)
}

/// AES-128-ECB with ZeroPadding -> Base64.
pub fn aes_ecb_encrypt_b64(plaintext: &str, key: &str) -> Result<String> {
    let key_bytes = key.as_bytes();
    if key_bytes.len() != 16 {
        return Err(BtError::Crypto(format!(
            "AES-128 key must be 16 bytes, got {}",
            key_bytes.len()
        )));
    }
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    let msg = plaintext.as_bytes();
    let padded_len = if msg.len() % 16 == 0 {
        msg.len()
    } else {
        ((msg.len() / 16) + 1) * 16
    };
    let mut buf = vec![0u8; padded_len];
    buf[..msg.len()].copy_from_slice(msg);

    let enc = Aes128EcbEnc::new_from_slice(key_bytes)
        .map_err(|e| BtError::Crypto(format!("invalid key: {e}")))?;
    let out = enc
        .encrypt_padded_mut::<ZeroPadding>(&mut buf, msg.len())
        .map_err(|e| BtError::Crypto(format!("ecb encrypt failed: {e}")))?;
    Ok(B64.encode(out))
}

/// Base64 -> AES-128-ECB with ZeroPadding -> UTF-8 string.
pub fn aes_ecb_decrypt_b64(ciphertext_b64: &str, key: &str) -> Result<String> {
    let key_bytes = key.as_bytes();
    if key_bytes.len() != 16 {
        return Err(BtError::Crypto(format!(
            "AES-128 key must be 16 bytes, got {}",
            key_bytes.len()
        )));
    }
    if ciphertext_b64.is_empty() {
        return Ok(String::new());
    }
    let mut buf = B64
        .decode(ciphertext_b64.trim())
        .map_err(|e| BtError::Crypto(format!("invalid base64: {e}")))?;
    if buf.is_empty() || buf.len() % 16 != 0 {
        return Err(BtError::Crypto(
            "ciphertext length must be a non-zero multiple of 16".into(),
        ));
    }
    let dec = Aes128EcbDec::new_from_slice(key_bytes)
        .map_err(|e| BtError::Crypto(format!("invalid key: {e}")))?;
    let pt = dec
        .decrypt_padded_mut::<NoPadding>(&mut buf)
        .map_err(|e| BtError::Crypto(format!("ecb decrypt failed: {e}")))?;
    let trimmed = trim_trailing_zeros(pt);
    String::from_utf8(trimmed.to_vec())
        .map_err(|e| BtError::Crypto(format!("decrypted bytes are not utf-8: {e}")))
}

/// AES-128-CBC with ZeroPadding -> Base64.
pub fn aes_cbc_encrypt_b64(plaintext: &str, key: &str, iv: &str) -> Result<String> {
    let key_bytes = key.as_bytes();
    let iv_bytes = iv.as_bytes();
    if key_bytes.len() != 16 || iv_bytes.len() != 16 {
        return Err(BtError::Crypto("AES-128-CBC requires 16-byte key and iv".into()));
    }
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    let msg = plaintext.as_bytes();
    let padded_len = if msg.len() % 16 == 0 {
        msg.len()
    } else {
        ((msg.len() / 16) + 1) * 16
    };
    let mut buf = vec![0u8; padded_len];
    buf[..msg.len()].copy_from_slice(msg);

    let enc = Aes128CbcEnc::new_from_slices(key_bytes, iv_bytes)
        .map_err(|e| BtError::Crypto(format!("invalid key/iv: {e}")))?;
    let out = enc
        .encrypt_padded_mut::<ZeroPadding>(&mut buf, msg.len())
        .map_err(|e| BtError::Crypto(format!("cbc encrypt failed: {e}")))?;
    Ok(B64.encode(out))
}

/// Base64 -> AES-128-CBC with ZeroPadding -> UTF-8 string.
pub fn aes_cbc_decrypt_b64(ciphertext_b64: &str, key: &str, iv: &str) -> Result<String> {
    let key_bytes = key.as_bytes();
    let iv_bytes = iv.as_bytes();
    if key_bytes.len() != 16 || iv_bytes.len() != 16 {
        return Err(BtError::Crypto("AES-128-CBC requires 16-byte key and iv".into()));
    }
    if ciphertext_b64.is_empty() {
        return Ok(String::new());
    }
    let mut buf = B64
        .decode(ciphertext_b64.trim())
        .map_err(|e| BtError::Crypto(format!("invalid base64: {e}")))?;
    if buf.is_empty() || buf.len() % 16 != 0 {
        return Err(BtError::Crypto(
            "ciphertext length must be a non-zero multiple of 16".into(),
        ));
    }
    let dec = Aes128CbcDec::new_from_slices(key_bytes, iv_bytes)
        .map_err(|e| BtError::Crypto(format!("invalid key/iv: {e}")))?;
    let pt = dec
        .decrypt_padded_mut::<NoPadding>(&mut buf)
        .map_err(|e| BtError::Crypto(format!("cbc decrypt failed: {e}")))?;
    let trimmed = trim_trailing_zeros(pt);
    String::from_utf8(trimmed.to_vec())
        .map_err(|e| BtError::Crypto(format!("decrypted bytes are not utf-8: {e}")))
}

pub fn default_import_export_encrypt(plaintext: &str) -> Result<String> {
    let (key, iv) = default_aes_key_iv();
    aes_cbc_encrypt_b64(plaintext, &key, &iv)
}

pub fn default_import_export_decrypt(ciphertext_b64: &str) -> Result<String> {
    let (key, iv) = default_aes_key_iv();
    aes_cbc_decrypt_b64(ciphertext_b64, &key, &iv)
}

/// Encrypts a sensitive database field with `BTx:` prefix if a master key is active.
pub fn encrypt_db_field(value: &str, key: Option<&str>) -> String {
    if value.is_empty() || value.starts_with(FIELD_ENCRYPT_PREFIX) {
        return value.to_string();
    }
    match key {
        Some(k) => match aes_ecb_encrypt_b64(value, k) {
            Ok(enc) => format!("{FIELD_ENCRYPT_PREFIX}{enc}"),
            Err(_) => value.to_string(),
        },
        None => value.to_string(),
    }
}

/// Decrypts a sensitive database field if it starts with `BTx:` and a master key is active.
pub fn decrypt_db_field(value: &str, key: Option<&str>) -> String {
    let Some(rest) = value.strip_prefix(FIELD_ENCRYPT_PREFIX) else {
        return value.to_string();
    };
    match key {
        Some(k) => aes_ecb_decrypt_b64(rest, k).unwrap_or_else(|_| value.to_string()),
        None => value.to_string(),
    }
}

/// Parses a BT-Panel App-Token (`base64("url|request_token|app_key|app_token")`).
pub fn parse_app_token(raw_b64: &str) -> Result<ParsedAppToken> {
    let bytes = B64
        .decode(raw_b64.trim())
        .map_err(|e| BtError::InvalidArgument(format!("invalid app token base64: {e}")))?;
    let decoded = String::from_utf8(bytes)
        .map_err(|e| BtError::InvalidArgument(format!("invalid app token utf-8: {e}")))?;
    let parts: Vec<&str> = decoded.split('|').collect();
    if parts.len() != 4 {
        return Err(BtError::InvalidArgument(format!(
            "expected 4 '|'-separated token segments, got {}",
            parts.len()
        )));
    }
    let mut url = parts[0].to_string();
    let colon_parts: Vec<&str> = url.split(':').collect();
    if colon_parts.len() > 3 {
        url = format!("{}:{}:{}", colon_parts[0], colon_parts[1], colon_parts[2]);
    }
    Ok(ParsedAppToken {
        url,
        request_token: parts[1].to_string(),
        app_key: parts[2].to_string(),
        app_token: parts[3].to_string(),
    })
}

fn trim_trailing_zeros(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == 0 {
        end -= 1;
    }
    &bytes[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecb_roundtrip_arbitrary_and_block_aligned() {
        let key = "1234567890123456";
        for sample in ["hello", "1234567890123456", "中文密码测试!@#", r#"{"status":true}"#] {
            let enc = aes_ecb_encrypt_b64(sample, key).unwrap();
            let dec = aes_ecb_decrypt_b64(&enc, key).unwrap();
            assert_eq!(dec, sample);
        }
    }

    #[test]
    fn cbc_default_export_roundtrip() {
        let json = r#"[{"group":{"group_id":0,"group_name":"默认"},"panel_list":[]}]"#;
        let enc = default_import_export_encrypt(json).unwrap();
        let dec = default_import_export_decrypt(&enc).unwrap();
        assert_eq!(dec, json);

        // Simulate CryptoJS ZeroPadding when plaintext length is an exact multiple of 16 bytes
        // (CryptoJS appends an extra 16 zero bytes block; our decryptor must strip it cleanly).
        let (key, iv) = default_aes_key_iv();
        let plain_32 = "[{\"group\":{\"group_id\":0}}]      "; // 32 bytes exact!
        assert_eq!(plain_32.len(), 32);
        let mut buf = plain_32.as_bytes().to_vec();
        buf.extend_from_slice(&[0u8; 16]); // extra CryptoJS zero block -> 48 bytes
        let enc_raw = Aes128CbcEnc::new_from_slices(key.as_bytes(), iv.as_bytes()).unwrap();
        let ct = enc_raw.encrypt_padded_mut::<NoPadding>(&mut buf, 48).unwrap();
        let b64 = B64.encode(ct);
        let dec2 = default_import_export_decrypt(&b64).unwrap();
        assert_eq!(dec2, plain_32);
    }

    #[test]
    fn field_prefix_encryption_and_decryption() {
        let hash = md5_hex("master-secret");
        let key = derive_db_aes_key(&hash).unwrap();
        assert_eq!(key.len(), 16);
        let enc = encrypt_db_field("root_password_123", Some(&key));
        assert!(enc.starts_with(FIELD_ENCRYPT_PREFIX));
        let dec = decrypt_db_field(&enc, Some(&key));
        assert_eq!(dec, "root_password_123");
    }

    #[test]
    fn parse_app_token_strips_extra_colon_segment() {
        let raw = B64.encode("https://192.0.2.10:8888:extra|req_tok|0123456789abcdef|bind_tok");
        let parsed = parse_app_token(&raw).unwrap();
        assert_eq!(parsed.url, "https://192.0.2.10:8888");
        assert_eq!(parsed.request_token, "req_tok");
        assert_eq!(parsed.app_key, "0123456789abcdef");
        assert_eq!(parsed.app_token, "bind_tok");
    }
}
