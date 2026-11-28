//! Cryptographic operations (ChaCha20-Poly1305, HKDF-SHA256).
//!
//! Specifications from PROTOCOL.md:
//! - pairing_key: 32 random bytes, shown in PC app's QR code.
//! - Handshake frames: 0x01 | 12-byte random nonce | ciphertext+tag, key = pairing_key, AAD = 0x01
//! - Session key = HKDF-SHA256(ikm=pairing_key, salt=phone_salt||pc_salt, info="padly-session-v1", 32 bytes)
//! - Session frames: 0x02 | counter u32 LE | ciphertext+tag
//!   Nonce (12 bytes) = direction u8 (0 phone->PC, 1 PC->phone) | 0,0,0 | counter u32 LE | 0,0,0,0
//!   AAD = first 5 bytes of the frame (0x02 | counter u32 LE)
//!   Counter starts at 0 per session, increments per frame.
//!   Receiver drops any frame whose counter is not greater than the last accepted one.
//! - Zeroize keys on drop.

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce, Tag,
};
use hkdf::Hkdf;
use rand::RngCore;
use sha2::Sha256;
use thiserror::Error;
use zeroize::{Zeroize, ZeroizeOnDrop};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CryptoError {
    #[error("handshake packet too short: expected at least {expected} bytes, got {actual}")]
    PacketTooShort { expected: usize, actual: usize },

    #[error("invalid handshake frame marker: expected 0x01, got 0x{0:02x}")]
    InvalidMarker(u8),

    #[error("decryption failed or authentication tag mismatch")]
    DecryptionFailed,
}

/// Pairing key (32 bytes) with automatic zeroization on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop, PartialEq, Eq)]
pub struct PairingKey(pub [u8; 32]);

impl PairingKey {
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for PairingKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PairingKey([REDACTED])")
    }
}

/// Session key (32 bytes) with automatic zeroization on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SessionKey(pub [u8; 32]);

/// Seals a handshake frame (HELLO, HELLO_ACK).
/// Format: 0x01 | 12-byte random nonce | ciphertext+16-byte Poly1305 tag.
/// Key = pairing_key, AAD = [0x01].
pub fn seal_handshake(pairing_key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);

    let key = Key::from(*pairing_key);
    let cipher = ChaCha20Poly1305::new(&key);
    let payload = Payload {
        msg: plaintext,
        aad: &[0x01],
    };
    let nonce = Nonce::from(nonce_bytes);
    let ciphertext = cipher
        .encrypt(&nonce, payload)
        .map_err(|_| CryptoError::DecryptionFailed)?;

    let mut out = Vec::with_capacity(1 + 12 + ciphertext.len());
    out.push(0x01);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Opens a handshake frame.
/// Verifies 0x01 marker, decrypts with key = pairing_key and AAD = [0x01].
pub fn open_handshake(pairing_key: &[u8; 32], wire: &[u8]) -> Result<Vec<u8>, CryptoError> {
    // 0x01 (1) + nonce (12) + tag (16) = 29 bytes minimum
    if wire.len() < 29 {
        return Err(CryptoError::PacketTooShort {
            expected: 29,
            actual: wire.len(),
        });
    }
    if wire[0] != 0x01 {
        return Err(CryptoError::InvalidMarker(wire[0]));
    }
    let mut nonce_bytes = [0u8; 12];
    nonce_bytes.copy_from_slice(&wire[1..13]);
    let ciphertext = &wire[13..];

    let key = Key::from(*pairing_key);
    let cipher = ChaCha20Poly1305::new(&key);
    let payload = Payload {
        msg: ciphertext,
        aad: &[0x01],
    };
    let nonce = Nonce::from(nonce_bytes);
    cipher
        .decrypt(&nonce, payload)
        .map_err(|_| CryptoError::DecryptionFailed)
}

/// Derives 32-byte session key using HKDF-SHA256:
/// salt = phone_salt || pc_salt (16 bytes)
/// info = "padly-session-v1"
pub fn derive_session_key(
    pairing_key: &[u8; 32],
    phone_salt: &[u8; 8],
    pc_salt: &[u8; 8],
) -> [u8; 32] {
    let mut salt = [0u8; 16];
    salt[0..8].copy_from_slice(phone_salt);
    salt[8..16].copy_from_slice(pc_salt);

    let hk = Hkdf::<Sha256>::new(Some(&salt), pairing_key);
    let mut okm = [0u8; 32];
    hk.expand(b"padly-session-v1", &mut okm)
        .expect("32 bytes is valid length for HKDF-SHA256");
    okm
}

/// Session cipher tracking monotonically increasing frame counters.
pub struct SessionCipher {
    key: SessionKey,
    send_counter: u32,
    last_recv_counter: Option<u32>,
}

impl SessionCipher {
    pub fn new(key_bytes: [u8; 32]) -> Self {
        Self {
            key: SessionKey(key_bytes),
            send_counter: 0,
            last_recv_counter: None,
        }
    }

    pub fn send_counter(&self) -> u32 {
        self.send_counter
    }

    pub fn last_recv_counter(&self) -> Option<u32> {
        self.last_recv_counter
    }

    /// Seals an inner frame for direction PC->phone (direction byte 1).
    /// Format: 0x02 | counter u32 LE | ciphertext+tag
    /// Nonce (12 bytes) = 1 | 0,0,0 | counter u32 LE | 0,0,0,0
    /// AAD = first 5 bytes of the frame
    pub fn seal(&mut self, inner: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let counter = self.send_counter;
        let counter_bytes = counter.to_le_bytes();

        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[0] = 1; // direction PC->phone
        nonce_bytes[4..8].copy_from_slice(&counter_bytes);

        let mut aad = [0u8; 5];
        aad[0] = 0x02;
        aad[1..5].copy_from_slice(&counter_bytes);

        let key = Key::from(self.key.0);
        let cipher = ChaCha20Poly1305::new(&key);
        let payload = Payload {
            msg: inner,
            aad: &aad,
        };
        let nonce = Nonce::from(nonce_bytes);
        let ciphertext = cipher
            .encrypt(&nonce, payload)
            .map_err(|_| CryptoError::DecryptionFailed)?;

        self.send_counter = self.send_counter.wrapping_add(1);

        let mut out = Vec::with_capacity(5 + ciphertext.len());
        out.extend_from_slice(&aad);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    /// Opens an incoming frame for direction phone->PC (direction byte 0).
    /// Format: 0x02 | counter u32 LE | ciphertext+tag
    /// Nonce (12 bytes) = 0 | 0,0,0 | counter u32 LE | 0,0,0,0
    /// AAD = first 5 bytes of the frame
    /// Rejects any counter <= last accepted.
    /// Updates last_recv_counter ONLY after successful authentication.
    pub fn open(&mut self, wire: &[u8]) -> Option<Vec<u8>> {
        // 0x02 (1) + counter (4) + tag (16) = 21 bytes minimum
        if wire.len() < 21 || wire[0] != 0x02 {
            return None;
        }

        let counter = u32::from_le_bytes([wire[1], wire[2], wire[3], wire[4]]);

        if self.last_recv_counter.is_some_and(|last| counter <= last) {
            return None;
        }

        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[0] = 0; // direction phone->PC
        nonce_bytes[4..8].copy_from_slice(&wire[1..5]);

        let aad = &wire[0..5];
        let ciphertext = &wire[5..];

        let key = Key::from(self.key.0);
        let cipher = ChaCha20Poly1305::new(&key);
        let payload = Payload {
            msg: ciphertext,
            aad,
        };
        let nonce = Nonce::from(nonce_bytes);

        match cipher.decrypt(&nonce, payload) {
            Ok(plaintext) => {
                self.last_recv_counter = Some(counter);
                Some(plaintext)
            }
            Err(_) => None,
        }
    }

    /// In-place zero-allocation decryption of session frame.
    /// Modifies `wire` in place and returns a slice to the decrypted plaintext.
    #[allow(deprecated)]
    pub fn open_in_place<'a>(&mut self, wire: &'a mut [u8]) -> Option<&'a [u8]> {
        use chacha20poly1305::aead::AeadInPlace;

        if wire.len() < 21 || wire[0] != 0x02 {
            return None;
        }

        let counter = u32::from_le_bytes([wire[1], wire[2], wire[3], wire[4]]);

        if self.last_recv_counter.is_some_and(|last| counter <= last) {
            return None;
        }

        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[0] = 0; // direction phone->PC
        nonce_bytes[4..8].copy_from_slice(&wire[1..5]);

        let key = Key::from(self.key.0);
        let cipher = ChaCha20Poly1305::new(&key);
        let nonce = Nonce::from(nonce_bytes);

        let payload_len = wire.len() - 16;
        let (body, tag_slice) = wire.split_at_mut(payload_len);
        let tag = Tag::try_from(&*tag_slice).ok()?;
        let (aad, ciphertext) = body.split_at_mut(5);

        match cipher.decrypt_in_place_detached(&nonce, aad, ciphertext, &tag) {
            Ok(()) => {
                self.last_recv_counter = Some(counter);
                Some(&ciphertext[..])
            }
            Err(_) => None,
        }
    }
}

/// Symmetrical phone-side session cipher for testing and client emulation.
/// Encrypts in direction 0 (phone->PC) and decrypts in direction 1 (PC->phone).
pub struct PhoneSessionCipher {
    key: SessionKey,
    send_counter: u32,
    last_recv_counter: Option<u32>,
}

impl PhoneSessionCipher {
    pub fn new(key_bytes: [u8; 32]) -> Self {
        Self {
            key: SessionKey(key_bytes),
            send_counter: 0,
            last_recv_counter: None,
        }
    }

    pub fn seal(&mut self, inner: &[u8]) -> Vec<u8> {
        let counter = self.send_counter;
        let counter_bytes = counter.to_le_bytes();

        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[0] = 0; // direction phone->PC
        nonce_bytes[4..8].copy_from_slice(&counter_bytes);

        let mut aad = [0u8; 5];
        aad[0] = 0x02;
        aad[1..5].copy_from_slice(&counter_bytes);

        let key = Key::from(self.key.0);
        let cipher = ChaCha20Poly1305::new(&key);
        let payload = Payload {
            msg: inner,
            aad: &aad,
        };
        let nonce = Nonce::from(nonce_bytes);
        let ciphertext = cipher
            .encrypt(&nonce, payload)
            .expect("Phone session seal failed");

        self.send_counter = self.send_counter.wrapping_add(1);

        let mut out = Vec::with_capacity(5 + ciphertext.len());
        out.extend_from_slice(&aad);
        out.extend_from_slice(&ciphertext);
        out
    }

    pub fn open(&mut self, wire: &[u8]) -> Option<Vec<u8>> {
        if wire.len() < 21 || wire[0] != 0x02 {
            return None;
        }

        let counter = u32::from_le_bytes([wire[1], wire[2], wire[3], wire[4]]);

        if self.last_recv_counter.is_some_and(|last| counter <= last) {
            return None;
        }

        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[0] = 1; // direction PC->phone
        nonce_bytes[4..8].copy_from_slice(&wire[1..5]);

        let aad = &wire[0..5];
        let ciphertext = &wire[5..];

        let key = Key::from(self.key.0);
        let cipher = ChaCha20Poly1305::new(&key);
        let payload = Payload {
            msg: ciphertext,
            aad,
        };
        let nonce = Nonce::from(nonce_bytes);

        match cipher.decrypt(&nonce, payload) {
            Ok(plaintext) => {
                self.last_recv_counter = Some(counter);
                Some(plaintext)
            }
            Err(_) => None,
        }
    }

    /// In-place zero-allocation decryption of session frame.
    /// Modifies `wire` in place and returns a slice to the decrypted plaintext.
    #[allow(deprecated)]
    pub fn open_in_place<'a>(&mut self, wire: &'a mut [u8]) -> Option<&'a [u8]> {
        use chacha20poly1305::aead::AeadInPlace;

        if wire.len() < 21 || wire[0] != 0x02 {
            return None;
        }

        let counter = u32::from_le_bytes([wire[1], wire[2], wire[3], wire[4]]);

        if self.last_recv_counter.is_some_and(|last| counter <= last) {
            return None;
        }

        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[0] = 1; // direction PC->phone
        nonce_bytes[4..8].copy_from_slice(&wire[1..5]);

        let key = Key::from(self.key.0);
        let cipher = ChaCha20Poly1305::new(&key);
        let nonce = Nonce::from(nonce_bytes);

        let payload_len = wire.len() - 16;
        let (body, tag_slice) = wire.split_at_mut(payload_len);
        let tag = Tag::try_from(&*tag_slice).ok()?;
        let (aad, ciphertext) = body.split_at_mut(5);

        match cipher.decrypt_in_place_detached(&nonce, aad, ciphertext, &tag) {
            Ok(()) => {
                self.last_recv_counter = Some(counter);
                Some(&ciphertext[..])
            }
            Err(_) => None,
        }
    }
}
