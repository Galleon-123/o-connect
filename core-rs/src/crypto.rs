use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use rand::Rng;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const INVITATION_TTL: Duration = Duration::from_secs(120);

/// Local Ed25519 device identity (private key stays strictly on-device in local SQLite/storage).
#[derive(Clone)]
pub struct LocalIdentity {
    pub device_id: String,
    pub display_name: String,
    pub device_type: String,
    pub signing_key: SigningKey,
    pub public_key_hex: String,
}

impl LocalIdentity {
    pub fn generate(display_name: String, device_type: String) -> Self {
        let signing_key = SigningKey::generate(&mut OsRng);
        let verifying_key = signing_key.verifying_key();
        let pk_bytes = verifying_key.to_bytes();
        let public_key_hex = hex::encode(pk_bytes);
        let mut h = Sha256::new();
        h.update(pk_bytes);
        let digest = h.finalize();
        let device_id = format!("oc-{}", hex::encode(&digest[..8]));
        Self {
            device_id,
            display_name,
            device_type,
            signing_key,
            public_key_hex,
        }
    }

    pub fn from_secret_hex(
        device_id: String,
        display_name: String,
        device_type: String,
        secret_hex: &str,
    ) -> Result<Self, String> {
        let raw = hex::decode(secret_hex).map_err(|e| format!("bad secret hex: {e}"))?;
        let arr: [u8; 32] = raw
            .try_into()
            .map_err(|_| "secret key must be 32 bytes".to_string())?;
        let signing_key = SigningKey::from_bytes(&arr);
        let public_key_hex = hex::encode(signing_key.verifying_key().to_bytes());
        Ok(Self {
            device_id,
            display_name,
            device_type,
            signing_key,
            public_key_hex,
        })
    }

    pub fn secret_hex(&self) -> String {
        hex::encode(self.signing_key.to_bytes())
    }

    pub fn sign_hex(&self, msg: &[u8]) -> String {
        let sig: Signature = self.signing_key.sign(msg);
        hex::encode(sig.to_bytes())
    }
}

pub fn verify_sig_hex(public_key_hex: &str, msg: &[u8], sig_hex: &str) -> bool {
    let Ok(pk_bytes) = hex::decode(public_key_hex) else {
        return false;
    };
    let Ok(pk_arr): Result<[u8; 32], _> = pk_bytes.try_into() else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(&pk_arr) else {
        return false;
    };
    let Ok(sig_bytes) = hex::decode(sig_hex) else {
        return false;
    };
    let Ok(sig_arr): Result<[u8; 64], _> = sig_bytes.try_into() else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(msg, &sig).is_ok()
}

/// Derive a 6-digit Short Authentication String (SAS) from both public keys and both nonces.
/// Zero reliance on wall-clock timestamps across devices (clock-skew proof!).
pub fn derive_sas_code(pk_a: &str, pk_b: &str, nonce_a: &str, nonce_b: &str) -> String {
    let mut keys = [pk_a, pk_b];
    keys.sort();
    let mut nonces = [nonce_a, nonce_b];
    nonces.sort();
    let mut h = Sha256::new();
    h.update(b"O-CONNECT-SAS-V1|");
    h.update(keys[0].as_bytes());
    h.update(b"|");
    h.update(keys[1].as_bytes());
    h.update(b"|");
    h.update(nonces[0].as_bytes());
    h.update(b"|");
    h.update(nonces[1].as_bytes());
    let digest = h.finalize();
    let val = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 1_000_000;
    format!("{:03}-{:03}", val / 1000, val % 1000)
}

#[derive(Debug, Clone)]
pub struct PendingInvitation {
    pub invite_id: String,
    pub pin_code: String,
    pub host_nonce: String,
    pub created_at: Instant, // Monotonic clock — immune to wall-clock drift!
    pub used: bool,
    pub attempts: u32,
    pub peer_id: Option<String>,
    pub peer_name: Option<String>,
    pub peer_type: Option<String>,
    pub peer_public_key_hex: Option<String>,
    pub peer_nonce: Option<String>,
    pub sas_code: Option<String>,
    pub host_confirmed: bool,
    pub peer_confirmed: bool,
}

#[derive(Default)]
pub struct PairingManager {
    inner: Mutex<HashMap<String, PendingInvitation>>,
}

impl PairingManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_invitation(&self) -> PendingInvitation {
        let mut map = self.inner.lock().unwrap();
        // Prune expired entries
        map.retain(|_, v| v.created_at.elapsed() < INVITATION_TTL && !v.used);

        let mut rng = OsRng;
        let pin_num: u32 = rng.gen_range(100_000..999_999);
        let pin_code = format!("{:03}-{:03}", pin_num / 1000, pin_num % 1000);
        let nonce_bytes: [u8; 16] = rng.gen();
        let invite_id = uuid::Uuid::new_v4().to_string();

        let inv = PendingInvitation {
            invite_id: invite_id.clone(),
            pin_code: pin_code.clone(),
            host_nonce: hex::encode(nonce_bytes),
            created_at: Instant::now(),
            used: false,
            attempts: 0,
            peer_id: None,
            peer_name: None,
            peer_type: None,
            peer_public_key_hex: None,
            peer_nonce: None,
            sas_code: None,
            host_confirmed: false,
            peer_confirmed: false,
        };
        map.insert(pin_code.replace('-', ""), inv.clone());
        inv
    }

    pub fn get_active_invitation(&self) -> Option<(PendingInvitation, u64)> {
        let mut map = self.inner.lock().unwrap();
        map.retain(|_, v| v.created_at.elapsed() < INVITATION_TTL && !v.used);
        let best = map
            .values()
            .max_by_key(|v| v.created_at)
            .cloned()?;
        let remaining = INVITATION_TTL
            .saturating_sub(best.created_at.elapsed())
            .as_secs();
        Some((best, remaining))
    }

    pub fn start_handshake(
        &self,
        pin_input: &str,
        host_pk: &str,
        peer_id: String,
        peer_name: String,
        peer_type: String,
        peer_pk: String,
        peer_nonce: String,
    ) -> Result<PendingInvitation, String> {
        let key = pin_input.replace(['-', ' '], "");
        let mut map = self.inner.lock().unwrap();
        let inv = map
            .get_mut(&key)
            .ok_or_else(|| "Invitation not found or expired".to_string())?;
        if inv.created_at.elapsed() >= INVITATION_TTL {
            map.remove(&key);
            return Err("Invitation expired (2-minute monotonic TTL exceeded)".into());
        }
        if inv.used {
            return Err("Invitation already used".into());
        }
        inv.attempts += 1;
        if inv.attempts > 5 {
            map.remove(&key);
            return Err("Too many pairing attempts; generate a new PIN".into());
        }
        let sas = derive_sas_code(host_pk, &peer_pk, &inv.host_nonce, &peer_nonce);
        inv.peer_id = Some(peer_id);
        inv.peer_name = Some(peer_name);
        inv.peer_type = Some(peer_type);
        inv.peer_public_key_hex = Some(peer_pk);
        inv.peer_nonce = Some(peer_nonce);
        inv.sas_code = Some(sas);
        inv.peer_confirmed = true;
        Ok(inv.clone())
    }

    pub fn confirm_host(&self, pin_input: &str) -> Result<PendingInvitation, String> {
        let key = pin_input.replace(['-', ' '], "");
        let mut map = self.inner.lock().unwrap();
        let inv = map
            .get_mut(&key)
            .ok_or_else(|| "Invitation not found or expired".to_string())?;
        if inv.created_at.elapsed() >= INVITATION_TTL {
            map.remove(&key);
            return Err("Invitation expired".into());
        }
        if inv.peer_public_key_hex.is_none() {
            return Err("No peer has joined this invitation yet".into());
        }
        inv.host_confirmed = true;
        if inv.host_confirmed && inv.peer_confirmed {
            inv.used = true;
            let done = inv.clone();
            map.remove(&key);
            return Ok(done);
        }
        Ok(inv.clone())
    }

    pub fn cancel(&self, pin_input: &str) {
        let key = pin_input.replace(['-', ' '], "");
        let mut map = self.inner.lock().unwrap();
        map.remove(&key);
    }
}
