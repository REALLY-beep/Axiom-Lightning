//! Only the public key is embedded. The release signing key stays with the publisher.
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use windows::Win32::Security::Cryptography::*;

const PUBLIC: Option<&str> = option_env!("LIGHTNING_UPDATE_PUBLIC_KEY");

pub fn configured() -> bool {
    PUBLIC.is_some_and(|key| key.len() == 128 && key.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn verify(exe: &[u8], version: &str, signature: &[u8], msi: bool) -> Result<()> {
    ensure!(configured(), "Нет публичного ключа издателя");
    ensure!(signature.len() == 64, "Неверный размер подписи");
    let key = PUBLIC.unwrap();
    let mut blob = [0u8; 72];
    blob[..4].copy_from_slice(&BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
    blob[4..8].copy_from_slice(&32u32.to_le_bytes());
    for (i, b) in blob[8..].iter_mut().enumerate() {
        *b = u8::from_str_radix(&key[2 * i..2 * i + 2], 16)?;
    }
    let domain: &[u8] = if msi {
        b"Axiom Lightning/windows-x64/msi-v1\0"
    } else {
        b"Axiom Lightning/windows-x64/update-v1\0"
    };
    let digest = Sha256::new()
        .chain_update(domain)
        .chain_update(version.as_bytes())
        .chain_update([0])
        .chain_update(exe)
        .finalize();
    let mut handle = BCRYPT_KEY_HANDLE::default();
    // SAFETY: the immutable buffers live through the calls. Only the imported
    // key is owned here, the algorithm pseudo-handle belongs to Windows.
    unsafe {
        BCryptImportKeyPair(
            BCRYPT_ECDSA_P256_ALG_HANDLE,
            None,
            BCRYPT_ECCPUBLIC_BLOB,
            &mut handle,
            &blob,
            0,
        )
        .ok()?;
        let status = BCryptVerifySignature(handle, None, &digest, signature, BCRYPT_FLAGS(0));
        BCryptDestroyKey(handle).ok()?;
        ensure!(status.0 == 0, "Подпись обновления не совпадает");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_invalid_signatures() {
        assert!(super::verify(b"invalid", "9.9.9", &[0; 64], false).is_err());
        assert!(super::verify(b"invalid", "9.9.9", &[], true).is_err());
    }
}
