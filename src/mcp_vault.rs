use super::Config;
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, OsRng, rand_core::RngCore},
};
use anyhow::{Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
fn key(create: bool) -> Result<Aes256Gcm> {
    let vault = keyring::Entry::new("Hermes Desktop Lite", "desktop-mcp-v1")?;
    let key = match vault.get_password() {
        Ok(s) => STANDARD.decode(s)?,
        Err(keyring::Error::NoEntry) if create => {
            let mut bytes = vec![0; 32];
            OsRng.fill_bytes(&mut bytes);
            vault.set_password(&STANDARD.encode(&bytes))?;
            ensure!(
                vault.get_password()? == STANDARD.encode(&bytes),
                "Credential store unavailable"
            );
            bytes
        }
        Err(e) => return Err(e.into()),
    };
    Aes256Gcm::new_from_slice(&key).map_err(|_| anyhow!("Credential store unavailable"))
}
pub(super) fn encode(cfg: &Config) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec(cfg)?;
    if cfg.is_empty() {
        return Ok(bytes);
    }
    let mut nonce = [0; 12];
    OsRng.fill_bytes(&mut nonce);
    let cipher = key(true)?;
    let encrypted = cipher
        .encrypt(Nonce::from_slice(&nonce), bytes.as_slice())
        .map_err(|_| anyhow!("Encryption failed"))?;
    bytes.fill(0);
    Ok(serde_json::to_vec(
        &json!({"sealed-v1":STANDARD.encode([nonce.as_slice(),&encrypted].concat())}),
    )?)
}
pub(super) fn decode(data: &[u8]) -> Result<Config> {
    let value: Value = serde_json::from_slice(data)?;
    if let Some(s) = value["sealed-v1"].as_str() {
        let bytes = STANDARD.decode(s)?;
        ensure!(bytes.len() >= 28, "Incomplete MCP configuration");
        let plain = key(false)?
            .decrypt(Nonce::from_slice(&bytes[..12]), &bytes[12..])
            .map_err(|_| anyhow!("Credential store mismatch"))?;
        return Ok(serde_json::from_slice(&plain)?);
    }
    Ok(serde_json::from_value(value)?)
}
