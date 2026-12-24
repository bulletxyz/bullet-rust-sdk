//! Keypair functionality for the Trading SDK.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bullet_exchange_interface::address::Address;
use ed25519_dalek::{Signer, SigningKey};
use rand::rngs::OsRng;
use zeroize::Zeroize;

use crate::errors::{SDKError, SDKResult};

/// An Ed25519 keypair for signing transactions.
///
/// Wraps `ed25519_dalek::SigningKey` (zeroized on drop). The private key lives in memory; prefer a
/// hardware wallet or external signer for significant funds.
#[derive(Clone)]
pub struct Keypair {
    signing_key: SigningKey,
}

impl Keypair {
    /// Create a keypair from a 32-byte secret key.
    #[must_use]
    pub fn from_bytes(secret_key: [u8; 32]) -> Self {
        let mut secret_key = secret_key;
        let signing_key = SigningKey::from_bytes(&secret_key);
        secret_key.zeroize();
        Self { signing_key }
    }

    /// Create a keypair from a hex-encoded secret key.
    ///
    /// Accepts keys with or without "0x" prefix.
    pub fn from_hex(hex: &str) -> SDKResult<Self> {
        let hex = hex.strip_prefix("0x").unwrap_or(hex);
        let mut decoded =
            hex::decode(hex).map_err(|e| SDKError::InvalidPrivateKey(e.to_string()))?;
        if decoded.len() != 32 {
            decoded.zeroize();
            return Err(SDKError::InvalidPrivateKey("Expected 32 bytes".into()));
        }
        let mut bytes = [0u8; 32];
        bytes.copy_from_slice(&decoded);
        decoded.zeroize();
        let keypair = Self::from_bytes(bytes);
        bytes.zeroize();
        Ok(keypair)
    }

    /// Generate a new random keypair using the OS random number generator.
    #[must_use]
    pub fn generate() -> Self {
        let signing_key = SigningKey::generate(&mut OsRng);
        Self { signing_key }
    }

    /// Sign a message and return the 64-byte signature without heap allocation.
    #[must_use]
    pub fn sign_bytes(&self, message: &[u8]) -> [u8; 64] {
        self.signing_key.sign(message).to_bytes()
    }

    /// Sign a message and return the 64-byte signature.
    #[must_use]
    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.sign_bytes(message).to_vec()
    }

    /// Get the 32-byte public key without heap allocation.
    #[must_use]
    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing_key.verifying_key().to_bytes()
    }

    /// Get the 32-byte public key.
    #[must_use]
    pub fn public_key(&self) -> Vec<u8> {
        self.public_key_bytes().to_vec()
    }

    /// The on-chain address (base58-encoded public key).
    ///
    /// For the hex-encoded raw public key, see [`address_hex`](Self::address_hex).
    #[must_use]
    pub fn address(&self) -> String {
        Address(self.public_key_bytes()).to_string()
    }

    /// The public key as a hex string (32 bytes → 64 hex chars).
    #[must_use]
    pub fn address_hex(&self) -> String {
        hex::encode(self.public_key_bytes())
    }

    /// The public key as a hex string (32 bytes → 64 hex chars).
    #[must_use]
    pub fn public_key_hex(&self) -> String {
        self.address_hex()
    }

    /// Mint a short-lived self-signed API auth token (`<address>.<exp_unix_secs>.<sig_b64url>`)
    /// bound to `network` (`"mainnet"` or `"testnet"`).
    pub fn auth_token(&self, network: &str, expires_at_secs: i64) -> String {
        let message = format!("bullet-auth:v1:{network}:{expires_at_secs}");
        let signature = self.sign(message.as_bytes());
        format!(
            "{}.{expires_at_secs}.{}",
            self.address(),
            URL_SAFE_NO_PAD.encode(signature)
        )
    }

    /// Mint an `Authorization` header value (`Bullet <address>.<exp_unix_secs>.<sig_b64url>`).
    pub fn auth_header(&self, network: &str, expires_at_secs: i64) -> String {
        format!("Bullet {}", self.auth_token(network, expires_at_secs))
    }

    /// Write to a Solana-compatible JSON keystore file (`0o600` on Unix).
    ///
    /// Format: a JSON array of 64 integers — the 32-byte secret key followed
    /// by the 32-byte public key. Compatible with `solana-keygen` and Phantom.
    pub fn write_to_file(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let mut secret = self.signing_key.to_bytes();
        let public = self.public_key_bytes();
        let mut bytes = [0u8; 64];
        bytes[..32].copy_from_slice(&secret);
        bytes[32..].copy_from_slice(&public);
        secret.zeroize();

        let json_result = serde_json::to_string(&bytes.as_slice())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e));
        bytes.zeroize();
        let mut json = json_result?;

        let write_result = (|| -> io::Result<()> {
            let mut options = OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut file = options.open(path.as_ref())?;
            #[cfg(unix)]
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            file.write_all(json.as_bytes())
        })();
        json.zeroize();
        write_result
    }

    /// Read a Solana-compatible JSON keystore file.
    ///
    /// Accepts either a 64-byte array (secret + public) or a 32-byte array
    /// (secret only). Returns an error if the file is missing or malformed.
    pub fn read_from_file(path: impl AsRef<Path>) -> io::Result<Self> {
        let mut data = fs::read_to_string(path.as_ref())?;
        let parse_result: io::Result<Vec<u8>> =
            serde_json::from_str(&data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e));
        data.zeroize();
        let mut bytes = parse_result?;
        if bytes.len() < 32 {
            let len = bytes.len();
            bytes.zeroize();
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("keystore too short: {len} bytes (need ≥32)"),
            ));
        }
        let mut secret = [0u8; 32];
        secret.copy_from_slice(&bytes[..32]);
        bytes.zeroize();
        let keypair = Self::from_bytes(secret);
        secret.zeroize();
        Ok(keypair)
    }
}

impl fmt::Debug for Keypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keypair")
            .field("address", &self.address())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_and_sign() {
        let keypair = Keypair::generate();
        let message = b"test message";
        assert_eq!(keypair.sign(message).len(), 64);
        assert_eq!(
            keypair.sign_bytes(message).as_slice(),
            keypair.sign(message).as_slice()
        );
    }

    #[test]
    fn test_from_hex() {
        let hex = "0000000000000000000000000000000000000000000000000000000000000001";
        let keypair = Keypair::from_hex(hex).unwrap();
        assert_eq!(keypair.public_key().len(), 32);
        assert_eq!(
            keypair.public_key_bytes().as_slice(),
            keypair.public_key().as_slice()
        );
    }

    #[test]
    fn test_from_hex_with_prefix() {
        let hex = "0x0000000000000000000000000000000000000000000000000000000000000001";
        let keypair = Keypair::from_hex(hex).unwrap();
        assert_eq!(keypair.public_key_bytes().len(), 32);
    }

    #[cfg(unix)]
    #[test]
    fn write_to_file_sets_owner_only_permissions_and_round_trips() {
        let path = std::env::temp_dir().join(format!(
            "bullet-sdk-keypair-{}-{}.json",
            std::process::id(),
            Keypair::generate().address()
        ));
        let keypair = Keypair::generate();
        keypair.write_to_file(&path).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let loaded = Keypair::read_from_file(&path).unwrap();
        let _ = fs::remove_file(&path);

        assert_eq!(mode, 0o600);
        assert_eq!(loaded.public_key_bytes(), keypair.public_key_bytes());
    }

    #[cfg(unix)]
    #[test]
    fn write_to_file_tightens_existing_file_permissions() {
        let path = std::env::temp_dir().join(format!(
            "bullet-sdk-keypair-existing-{}-{}.json",
            std::process::id(),
            Keypair::generate().address()
        ));
        fs::write(&path, b"[]").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        let keypair = Keypair::generate();
        keypair.write_to_file(&path).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let _ = fs::remove_file(&path);

        assert_eq!(mode, 0o600);
    }

    #[test]
    fn test_auth_header_verifies_strict() {
        use ed25519_dalek::{Signature, VerifyingKey};

        let keypair = Keypair::from_bytes([42u8; 32]);
        let exp = 1_700_000_600;
        let header = keypair.auth_header("mainnet", exp);
        let token = header.strip_prefix("Bullet ").unwrap();
        let mut parts = token.split('.');
        assert_eq!(parts.next().unwrap(), keypair.address());
        assert_eq!(parts.next().unwrap(), exp.to_string());
        let sig_bytes = URL_SAFE_NO_PAD.decode(parts.next().unwrap()).unwrap();
        assert!(parts.next().is_none());

        let pk: [u8; 32] = keypair.public_key().try_into().unwrap();
        let vk = VerifyingKey::from_bytes(&pk).unwrap();
        let sig = Signature::from_slice(&sig_bytes).unwrap();
        vk.verify_strict(format!("bullet-auth:v1:mainnet:{exp}").as_bytes(), &sig)
            .unwrap();
    }
}
