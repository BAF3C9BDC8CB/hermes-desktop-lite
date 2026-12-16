use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, OsRng, Payload, rand_core::RngCore},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use data_encoding::BASE32_NOPAD;
use hkdf::Hkdf;
use serde_json::{Value, json};
use sha2_relay::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

pub(super) struct Identity {
    secret: StaticSecret,
    pub name: String,
}

impl Default for Identity {
    fn default() -> Self {
        let secret = StaticSecret::random_from_rng(OsRng);
        let name = format!(
            "lcua1-{}",
            BASE32_NOPAD
                .encode(PublicKey::from(&secret).as_bytes())
                .to_ascii_lowercase()
        );
        Self { secret, name }
    }
}

pub(super) struct ReplyKey(Aes256Gcm);

impl Identity {
    pub fn open(&self, session: &str, body: &Value) -> Option<(Value, ReplyKey)> {
        let sender = body["sender"].as_str()?;
        if body["target"] != self.name || sender.len() != 58 {
            return None;
        }
        let label = sender.strip_prefix("lcua1-")?;
        let bytes: [u8; 32] = BASE32_NOPAD
            .decode(label.to_ascii_uppercase().as_bytes())
            .ok()?
            .try_into()
            .ok()?;
        if BASE32_NOPAD.encode(&bytes).to_ascii_lowercase() != label {
            return None;
        }
        let exchange = self.secret.diffie_hellman(&PublicKey::from(bytes));
        if !exchange.was_contributory() {
            return None;
        }
        let mut peers = [sender, self.name.as_str()];
        peers.sort_unstable();
        let info = serde_json::to_vec(&json!([
            "litecua_relay",
            "mcp.call",
            session,
            self.name,
            peers
        ]))
        .ok()?;
        let mut key = [0; 32];
        Hkdf::<Sha256>::new(None, exchange.as_bytes())
            .expand(&info, &mut key)
            .ok()?;
        let cipher = Aes256Gcm::new_from_slice(&key).ok()?;
        let packet = body["box"].as_str()?;
        if !(40..=174808).contains(&packet.len()) {
            return None;
        }
        let data = STANDARD.decode(packet).ok()?;
        let (nonce, msg) = data.split_at_checked(12)?;
        let clear = cipher
            .decrypt(Nonce::from_slice(nonce), Payload { msg, aad: b"call" })
            .ok()?;
        Some((serde_json::from_slice(&clear).ok()?, ReplyKey(cipher)))
    }
}

impl ReplyKey {
    pub fn seal(self, result: &Value) -> Option<Value> {
        let mut nonce = [0; 12];
        OsRng.fill_bytes(&mut nonce);
        let msg = serde_json::to_vec(result).ok()?;
        if msg.len() > 4 * 1024 * 1024 {
            return None;
        }
        let data = self
            .0
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &msg,
                    aad: b"result",
                },
            )
            .ok()?;
        Some(json!({"ok":true,"value":STANDARD.encode([nonce.as_slice(),&data].concat())}))
    }
}
