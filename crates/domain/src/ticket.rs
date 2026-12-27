//! Canonical Ed25519 ticket codec shared by issuer, host and viewer.
use crate::{Error, Result, capabilities_valid};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
pub const MESSAGE_SIZE: usize = 104;
pub const TICKET_SIZE: usize = 168;
const MAGIC: &[u8; 8] = b"NGRMTK01";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claims {
    pub binding: [u8; 32],
    pub session: [u8; 16],
    pub generation: u64,
    pub policy_revision: u64,
    pub sequence: u64,
    pub issued_ms: u64,
    pub expires_ms: u64,
    pub capabilities: u32,
    pub consent: bool,
}
impl Claims {
    pub fn validate(&self) -> Result<()> {
        if self.binding == [0; 32]
            || self.session == [0; 16]
            || self.generation == 0
            || self.policy_revision == 0
            || self.sequence == 0
            || self.issued_ms == 0
            || self.expires_ms <= self.issued_ms
            || self.expires_ms - self.issued_ms > 30_000
            || !capabilities_valid(self.capabilities)
        {
            return Err(Error::Invalid("invalid_remote_ticket"));
        }
        Ok(())
    }
}
pub fn sign(key: &SigningKey, claims: &Claims) -> Result<[u8; TICKET_SIZE]> {
    claims.validate()?;
    let mut bytes = [0; TICKET_SIZE];
    bytes[..8].copy_from_slice(MAGIC);
    bytes[8..40].copy_from_slice(&claims.binding);
    bytes[40..56].copy_from_slice(&claims.session);
    for (i, value) in [
        claims.generation,
        claims.policy_revision,
        claims.sequence,
        claims.issued_ms,
        claims.expires_ms,
    ]
    .into_iter()
    .enumerate()
    {
        bytes[56 + i * 8..64 + i * 8].copy_from_slice(&value.to_be_bytes());
    }
    bytes[96..100].copy_from_slice(&claims.capabilities.to_be_bytes());
    bytes[100..104].copy_from_slice(&u32::from(claims.consent).to_be_bytes());
    let signature = key.sign(&bytes[..MESSAGE_SIZE]);
    bytes[MESSAGE_SIZE..].copy_from_slice(&signature.to_bytes());
    Ok(bytes)
}
pub fn verify(key: &VerifyingKey, bytes: &[u8]) -> Result<Claims> {
    if bytes.len() != TICKET_SIZE || &bytes[..8] != MAGIC {
        return Err(Error::Invalid("invalid_remote_ticket"));
    }
    let signature = Signature::from_bytes(
        &bytes[MESSAGE_SIZE..]
            .try_into()
            .map_err(|_| Error::Unauthorized)?,
    );
    key.verify_strict(&bytes[..MESSAGE_SIZE], &signature)
        .map_err(|_| Error::Unauthorized)?;
    let read =
        |offset| u64::from_be_bytes(bytes[offset..offset + 8].try_into().expect("checked size"));
    let consent = u32::from_be_bytes(bytes[100..104].try_into().expect("checked size"));
    if consent > 1 {
        return Err(Error::Invalid("invalid_remote_ticket"));
    }
    let claims = Claims {
        binding: bytes[8..40].try_into().expect("checked size"),
        session: bytes[40..56].try_into().expect("checked size"),
        generation: read(56),
        policy_revision: read(64),
        sequence: read(72),
        issued_ms: read(80),
        expires_ms: read(88),
        capabilities: u32::from_be_bytes(bytes[96..100].try_into().expect("checked size")),
        consent: consent == 1,
    };
    claims.validate()?;
    Ok(claims)
}
pub fn binding(fields: &[&[u8]]) -> Result<[u8; 32]> {
    if fields.len() != 8 || fields.iter().any(|v| v.is_empty()) {
        return Err(Error::Invalid("invalid_remote_binding"));
    }
    let mut digest = Sha256::new();
    digest.update(b"NetGo remote binding v1\0");
    for field in fields {
        digest.update((field.len() as u32).to_be_bytes());
        digest.update(field);
    }
    Ok(digest.finalize().into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_ticket_vectors() {
        let vectors = include_str!("../../../tests/contracts/remote/tickets.txt");
        let rows: std::collections::BTreeMap<_, _> = vectors
            .lines()
            .filter_map(|line| line.split_once(' '))
            .collect();
        let key =
            VerifyingKey::from_bytes(&hex::decode(rows["public_key"]).unwrap().try_into().unwrap())
                .unwrap();
        for (name, encoded) in &rows {
            if *name == "public_key" || *name == "binding" {
                continue;
            }
            let bytes = hex::decode(encoded).unwrap();
            if name.starts_with("invalid_") {
                assert!(verify(&key, &bytes).is_err(), "{name}");
            } else {
                assert!(verify(&key, &bytes).is_ok(), "{name}");
            }
        }
        let original = hex::decode(rows["begin"]).unwrap();
        let mut corrupt = original.clone();
        corrupt[64] ^= 1;
        assert!(verify(&key, &corrupt).is_err());
        assert!(verify(&key, &original[..original.len() - 1]).is_err());
    }
}
