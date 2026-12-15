//! Ed25519 keys (RFC 8032).
//!
//! A signing key is the 32-byte RFC 8032 private key (the seed); a public key is the
//! 32-byte compressed point. Signing is deterministic and needs no random numbers.
//!
//! Key material never appears in an error or in `Debug` output of a signing key. The
//! signing key held here is overwritten by `ed25519-compact` when it is dropped.

use std::fmt;

/// Why a key was not accepted. No variant carries any part of the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// An all-zero seed, or a public key that is not a canonical point or has small
    /// order (such a key accepts forged signatures).
    #[error("key is not a valid Ed25519 key")]
    Invalid,
}

/// The private half: signs records.
pub struct SigningKey(ed25519_compact::KeyPair);

impl SigningKey {
    /// From the 32-byte RFC 8032 private key.
    pub fn from_seed(seed: [u8; 32]) -> Result<Self, KeyError> {
        ed25519_compact::KeyPair::try_from_seed(ed25519_compact::Seed::new(seed))
            .map(Self)
            .map_err(|_| KeyError::Invalid)
    }

    /// The matching public key.
    pub fn public_key(&self) -> PublicKey {
        PublicKey(self.0.pk)
    }

    /// The 64-byte signature of `message`. No noise is mixed in: RFC 8032 signatures
    /// are a function of key and message alone, which keeps records byte-stable.
    pub(crate) fn sign(&self, message: &[u8]) -> [u8; 64] {
        *self.0.sk.sign(message, None)
    }
}

impl fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SigningKey(<redacted>)")
    }
}

/// The public half: verifies records.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PublicKey(ed25519_compact::PublicKey);

impl PublicKey {
    /// From the 32-byte compressed point.
    pub fn from_bytes(bytes: [u8; 32]) -> Result<Self, KeyError> {
        let key = ed25519_compact::PublicKey::new(bytes);
        key.validate().map_err(|_| KeyError::Invalid)?;
        Ok(Self(key))
    }

    /// The 32-byte compressed point.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Whether `signature` is this key's signature of `message`. A signature of the
    /// wrong length, with a non-canonical scalar, or with a small-order point is not.
    pub(crate) fn verifies(&self, message: &[u8], signature: &[u8]) -> bool {
        ed25519_compact::Signature::from_slice(signature)
            .and_then(|signature| self.0.verify(message, &signature))
            .is_ok()
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&crate::hex(self.as_bytes()))
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({self})")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn unhex<const N: usize>(text: &str) -> [u8; N] {
        assert_eq!(text.len(), 2 * N);
        std::array::from_fn(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
    }

    /// RFC 8032 section 7.1, TEST 1 to TEST 3: private key, public key, message,
    /// signature. These keys are published, so they protect nothing.
    pub(crate) const RFC8032: [[&str; 4]; 3] = [
        [
            "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
            "",
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155\
             5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
        ],
        [
            "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
            "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
            "72",
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da\
             085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        ],
        [
            "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
            "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
            "af82",
            "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac\
             18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
        ],
    ];

    pub(crate) fn test_key(index: usize) -> SigningKey {
        SigningKey::from_seed(unhex(RFC8032[index][0])).unwrap()
    }

    #[test]
    fn rfc8032_vectors_sign_and_verify() {
        for (index, [_, public, message, signature]) in RFC8032.into_iter().enumerate() {
            let key = test_key(index);
            let message = (0..message.len() / 2)
                .map(|i| u8::from_str_radix(&message[2 * i..2 * i + 2], 16).unwrap())
                .collect::<Vec<u8>>();
            assert_eq!(key.public_key().to_string(), public);
            assert_eq!(crate::hex(&key.sign(&message)), signature);

            // Verification needs only the public key.
            let public = PublicKey::from_bytes(unhex(public)).unwrap();
            assert_eq!(public, key.public_key());
            assert!(public.verifies(&message, &unhex::<64>(signature)));
        }
    }

    #[test]
    fn a_changed_message_signature_or_key_does_not_verify() {
        let [_, public, _, signature] = RFC8032[1];
        let public = PublicKey::from_bytes(unhex(public)).unwrap();
        let signature = unhex::<64>(signature);
        assert!(public.verifies(&[0x72], &signature));

        assert!(!public.verifies(&[0x73], &signature));
        assert!(!public.verifies(&[], &signature));
        assert!(!test_key(0).public_key().verifies(&[0x72], &signature));
        for bit in 0..512 {
            let mut changed = signature;
            changed[bit / 8] ^= 1 << (bit % 8);
            assert!(!public.verifies(&[0x72], &changed), "bit {bit}");
        }
        // Wrong lengths, including the empty signature.
        assert!(!public.verifies(&[0x72], &signature[..63]));
        assert!(!public.verifies(&[0x72], &[signature.as_slice(), &[0]].concat()));
        assert!(!public.verifies(&[0x72], &[]));
    }

    #[test]
    fn a_non_canonical_scalar_is_refused() {
        // S + L is the same scalar mod L; RFC 8032 section 5.1.7 requires S < L.
        // L = 2^252 + 27742317777372353535851937790883648493, little-endian.
        const L: [u8; 32] = [
            0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9,
            0xde, 0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
        ];
        let [_, public, _, signature] = RFC8032[0];
        let public = PublicKey::from_bytes(unhex(public)).unwrap();
        let mut signature = unhex::<64>(signature);
        let mut carry = 0_u16;
        for (byte, l) in signature[32..].iter_mut().zip(L) {
            let sum = u16::from(*byte) + u16::from(l) + carry;
            *byte = sum as u8;
            carry = sum >> 8;
        }
        assert_eq!(carry, 0, "S + L still fits in 32 bytes for this vector");
        assert!(!public.verifies(&[], &signature));
    }

    #[test]
    fn weak_keys_are_refused() {
        assert_eq!(
            SigningKey::from_seed([0; 32]).err(),
            Some(KeyError::Invalid)
        );
        // Small-order points: order 4 (y = 0), the identity (y = 1), order 2 (y = -1).
        let mut identity = [0_u8; 32];
        identity[0] = 1;
        let mut order_two = [0xff_u8; 32];
        order_two[0] = 0xec;
        order_two[31] = 0x7f;
        // y = p, a second encoding of y = 0: not canonical.
        let mut non_canonical = [0xff_u8; 32];
        non_canonical[0] = 0xed;
        non_canonical[31] = 0x7f;
        for bytes in [[0; 32], identity, order_two, non_canonical] {
            assert_eq!(PublicKey::from_bytes(bytes), Err(KeyError::Invalid));
        }
    }

    #[test]
    fn debug_of_a_signing_key_shows_no_key_bytes() {
        assert_eq!(format!("{:?}", test_key(0)), "SigningKey(<redacted>)");
    }
}
