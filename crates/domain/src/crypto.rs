use crate::{Error, Result};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

pub fn random_bytes<const N: usize>() -> [u8; N] {
    std::array::from_fn(|_| rand::random())
}
pub fn id() -> String {
    encode(&random_bytes::<32>())
}
pub fn encode(value: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(value)
}
pub fn decode(value: &str) -> Result<Vec<u8>> {
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| Error::Unauthorized)?;
    if encode(&bytes) != value {
        return Err(Error::Unauthorized);
    }
    Ok(bytes)
}
pub fn fixed<const N: usize>(value: &str) -> Result<[u8; N]> {
    let out: [u8; N] = decode(value)?.try_into().map_err(|_| Error::Unauthorized)?;
    if out.iter().all(|v| *v == 0) {
        return Err(Error::Unauthorized);
    }
    Ok(out)
}
pub fn hash(value: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(value))
}
pub fn challenge(value: &str) -> String {
    encode(&Sha256::digest(value.as_bytes()))
}
pub fn sign(key: &SigningKey, message: &[u8]) -> String {
    encode(&key.sign(message).to_bytes())
}
pub fn verify(key: &str, message: &[u8], signature: &str) -> Result<()> {
    let key = VerifyingKey::from_bytes(&fixed::<32>(key)?).map_err(|_| Error::Unauthorized)?;
    let signature = Signature::from_bytes(&fixed::<64>(signature)?);
    key.verify_strict(message, &signature)
        .map_err(|_| Error::Unauthorized)
}
pub fn request_message(
    method: &str,
    path: &str,
    stamp: &str,
    nonce: &str,
    body: &[u8],
    token: &str,
) -> String {
    format!(
        "{method}\n{path}\n{stamp}\n{nonce}\n{}\n{}",
        hash(body),
        hash(token)
    )
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Sealed {
    pub nonce: String,
    pub ciphertext: String,
}
pub fn seal(secret: &[u8], plaintext: &[u8]) -> Result<Sealed> {
    use aes_gcm::{
        Aes256Gcm,
        aead::{Aead, KeyInit, Payload},
    };
    let key = Sha256::digest(secret);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| Error::Unauthorized)?;
    let nonce = aes_gcm::Nonce::from(random_bytes::<12>());
    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad: b"NetGo sealed response v1",
            },
        )
        .map_err(|_| Error::Unauthorized)?;
    Ok(Sealed {
        nonce: encode(&nonce),
        ciphertext: encode(&ciphertext),
    })
}
pub fn unseal(secret: &[u8], sealed: &Sealed) -> Result<Vec<u8>> {
    use aes_gcm::{
        Aes256Gcm,
        aead::{Aead, KeyInit, Payload},
    };
    let key = Sha256::digest(secret);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| Error::Unauthorized)?;
    let nonce = aes_gcm::Nonce::from(fixed::<12>(&sealed.nonce)?);
    cipher
        .decrypt(
            &nonce,
            Payload {
                msg: &decode(&sealed.ciphertext)?,
                aad: b"NetGo sealed response v1",
            },
        )
        .map_err(|_| Error::Unauthorized)
}
