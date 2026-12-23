//! Ed25519 keys (RFC 8032) and where they come from.
//!
//! A signing key is the 32-byte RFC 8032 private key (the seed); a public key is the
//! 32-byte compressed point. Signing is deterministic and needs no random numbers.
//!
//! # Text form
//!
//! Whether it comes from a key file or from the environment, a key is exactly 64
//! hexadecimal digits (`0-9`, `a-f`, `A-F`), most significant digit of each byte
//! first, in the byte order of RFC 8032. ASCII whitespace after the last digit is ignored, so a file may end
//! with a newline. Nothing may come before the first digit or between digits: no `0x`,
//! no PEM armour, no comments. A key file is read up to [`MAX_KEY_TEXT_BYTES`].
//!
//! # Key files
//!
//! A key file must be a regular file. On Unix a signing-key file must also be closed to
//! its group and to everyone else (no bit of mode `077` set); a public-key file has no
//! such rule. A symbolic link is followed and the file it points to is the one judged.
//! Both checks look at the path before the file is opened, so they do not defend
//! against someone who can swap the file in between. Other platforms check only that
//! it is a regular file.
//!
//! # Handling of key material
//!
//! No error and no `Debug` output of a signing key carries any part of a key. Wiping
//! is best effort: the held secret is wiped on drop by `ed25519-compact`; copies made
//! on the stack, the environment value and the caller's text are not. Prefer a file to
//! the environment.

use std::fmt;
use std::io::Read as _;
use std::path::Path;

/// Longest key file that is read: the 64 digits and generous room for line endings.
pub const MAX_KEY_TEXT_BYTES: usize = 256;

/// Why a key was not accepted. No variant carries any part of the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// The key file could not be read.
    #[error("key file could not be read: {0}")]
    Read(std::io::ErrorKind),
    /// The path is not a regular file (a directory, a FIFO, a device).
    #[error("key file is not a regular file")]
    NotRegularFile,
    /// The signing-key file can be accessed by its group or by everyone.
    #[error("signing key file is accessible to group or others")]
    TooPermissive,
    /// The key file is longer than [`MAX_KEY_TEXT_BYTES`].
    #[error("key file is longer than {MAX_KEY_TEXT_BYTES} bytes")]
    TooLong,
    /// The environment variable is not set.
    #[error("key environment variable is not set")]
    EnvUnset,
    /// Not exactly 64 hexadecimal digits followed by optional whitespace.
    #[error("key is not 64 hexadecimal digits")]
    Malformed,
    /// An all-zero seed, or a public key that is not a canonical point or has small
    /// order (such a key accepts forged signatures).
    #[error("key is not a valid Ed25519 key")]
    Invalid,
}

/// Decodes the text form of a 32-byte key.
fn decode(text: &[u8]) -> Result<[u8; 32], KeyError> {
    let (pairs, rest) = text.trim_ascii_end().as_chunks::<2>();
    if pairs.len() != 32 || !rest.is_empty() {
        return Err(KeyError::Malformed);
    }
    let nibble = |digit: u8| {
        char::from(digit)
            .to_digit(16)
            .map(|value| value as u8)
            .ok_or(KeyError::Malformed)
    };
    let mut bytes = [0_u8; 32];
    for (byte, [high, low]) in bytes.iter_mut().zip(pairs) {
        *byte = (nibble(*high)? << 4) | nibble(*low)?;
    }
    Ok(bytes)
}

/// Reads a key file, never more than the bound. `private` is set for a signing key.
fn read_file(path: &Path, private: bool) -> Result<Vec<u8>, KeyError> {
    // Judged by path before opening, because opening a FIFO can block for ever.
    let metadata = std::fs::metadata(path).map_err(|error| KeyError::Read(error.kind()))?;
    if !metadata.is_file() {
        return Err(KeyError::NotRegularFile);
    }
    #[cfg(unix)]
    if private && std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o077 != 0 {
        return Err(KeyError::TooPermissive);
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut text = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take(MAX_KEY_TEXT_BYTES as u64 + 1)
                .read_to_end(&mut text)
        })
        .map_err(|error| KeyError::Read(error.kind()))?;
    if text.len() > MAX_KEY_TEXT_BYTES {
        text.fill(0);
        return Err(KeyError::TooLong);
    }
    Ok(text)
}

/// Reads a variable. A value that is not Unicode cannot be hex digits either.
fn read_env(name: &str) -> Result<String, KeyError> {
    std::env::var(name).map_err(|error| match error {
        std::env::VarError::NotPresent => KeyError::EnvUnset,
        std::env::VarError::NotUnicode(_) => KeyError::Malformed,
    })
}

/// The private half: signs records.
pub struct SigningKey(ed25519_compact::KeyPair);

impl SigningKey {
    /// From the 32-byte RFC 8032 private key.
    pub fn from_seed(seed: [u8; 32]) -> Result<Self, KeyError> {
        let mut seed = ed25519_compact::Seed::new(seed);
        let pair = ed25519_compact::KeyPair::try_from_seed(seed);
        seed.wipe_mut();
        pair.map(Self).map_err(|_| KeyError::Invalid)
    }

    /// From the text form (see the module documentation).
    pub fn from_hex(text: &str) -> Result<Self, KeyError> {
        Self::from_seed(decode(text.as_bytes())?)
    }

    /// From a file holding the text form.
    pub fn from_file(path: &Path) -> Result<Self, KeyError> {
        let mut text = read_file(path, true)?;
        let seed = decode(&text);
        text.fill(0);
        Self::from_seed(seed?)
    }

    /// From an environment variable holding the text form.
    pub fn from_env(name: &str) -> Result<Self, KeyError> {
        Self::from_hex(&read_env(name)?)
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

    /// From the text form (see the module documentation).
    pub fn from_hex(text: &str) -> Result<Self, KeyError> {
        Self::from_bytes(decode(text.as_bytes())?)
    }

    /// From a file holding the text form.
    pub fn from_file(path: &Path) -> Result<Self, KeyError> {
        Self::from_bytes(decode(&read_file(path, false)?)?)
    }

    /// From an environment variable holding the text form.
    pub fn from_env(name: &str) -> Result<Self, KeyError> {
        Self::from_hex(&read_env(name)?)
    }

    /// The 32-byte compressed point.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Whether `signature` is this key's signature of `message`. A signature of the
    /// wrong length, with a non-canonical scalar, or with a small-order point is not.
    ///
    /// This is the cofactored check: the signer can make more than one valid signature
    /// for a record, and two verifiers may disagree on such edge-case signatures, but
    /// no third party can alter a signature.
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
        unhex_any(text).try_into().unwrap()
    }

    fn unhex_any(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
            .collect()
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
            let message = unhex_any(message);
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
    fn keys_load_from_text() {
        let [seed, public, ..] = RFC8032[0];
        for text in [
            seed.to_owned(),
            seed.to_uppercase(),
            format!("{seed}\n"),
            format!("{seed}\r\n \t"),
        ] {
            let key = SigningKey::from_hex(&text).unwrap();
            assert_eq!(key.public_key().to_string(), public);
        }
        let key = PublicKey::from_hex(&format!("{}\n", public.to_uppercase())).unwrap();
        assert_eq!(key, test_key(0).public_key());
        // The text form of a public key is what `Display` writes.
        assert_eq!(PublicKey::from_hex(&key.to_string()), Ok(key));
    }

    /// Text that is not a key, each built around real key digits.
    fn malformed() -> Vec<String> {
        let seed = RFC8032[0][0];
        vec![
            String::new(),
            "\n".to_owned(),
            seed[..63].to_owned(),
            seed[..62].to_owned(),
            format!("{seed}0"),
            format!("{seed}{seed}"),
            format!(" {seed}"),
            format!("0x{seed}"),
            format!("0x{}", &seed[2..]),
            format!("{}\n{}", &seed[..32], &seed[32..]),
            format!("{}g", &seed[..63]),
            format!("+{}", &seed[1..]),
            format!("{}\u{e9}", &seed[..62]),
            format!("{seed}\n# comment"),
        ]
    }

    #[test]
    fn malformed_text_is_refused() {
        for text in malformed() {
            assert_eq!(
                SigningKey::from_hex(&text).err(),
                Some(KeyError::Malformed),
                "{text:?}"
            );
            assert_eq!(
                PublicKey::from_hex(&text),
                Err(KeyError::Malformed),
                "{text:?}"
            );
        }
        assert_eq!(
            SigningKey::from_hex(&"0".repeat(64)).err(),
            Some(KeyError::Invalid)
        );
        assert_eq!(PublicKey::from_hex(&"0".repeat(64)), Err(KeyError::Invalid));
    }

    /// A fresh directory under the system temporary directory, removed on drop.
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("veryn-attest-test-{label}-{}", std::process::id()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str, contents: &str) -> std::path::PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, contents).unwrap();
            #[cfg(unix)]
            set_mode(&path, 0o600);
            path
        }
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn keys_load_from_files() {
        let dir = TempDir::new("load");
        let [seed, public, ..] = RFC8032[0];
        let key = SigningKey::from_file(&dir.file("seed", &format!("{seed}\n"))).unwrap();
        assert_eq!(key.public_key().to_string(), public);
        let key = PublicKey::from_file(&dir.file("public", public)).unwrap();
        assert_eq!(key, test_key(0).public_key());

        // Whitespace up to the bound is read; one byte more is not.
        let padding = " ".repeat(MAX_KEY_TEXT_BYTES - 64);
        let full = dir.file("full", &format!("{seed}{padding}"));
        assert!(SigningKey::from_file(&full).is_ok());
        let over = dir.file("over", &format!("{seed}{padding} "));
        assert_eq!(SigningKey::from_file(&over).err(), Some(KeyError::TooLong));
        assert_eq!(PublicKey::from_file(&over), Err(KeyError::TooLong));
    }

    #[test]
    fn unreadable_and_malformed_key_files_are_refused() {
        let dir = TempDir::new("refuse");
        let missing = dir.0.join("missing");
        assert_eq!(
            SigningKey::from_file(&missing).err(),
            Some(KeyError::Read(std::io::ErrorKind::NotFound))
        );
        assert_eq!(
            PublicKey::from_file(&missing),
            Err(KeyError::Read(std::io::ErrorKind::NotFound))
        );
        assert_eq!(
            SigningKey::from_file(&dir.0).err(),
            Some(KeyError::NotRegularFile)
        );
        assert_eq!(PublicKey::from_file(&dir.0), Err(KeyError::NotRegularFile));
        for (index, text) in malformed().iter().enumerate() {
            let path = dir.file(&format!("bad-{index}"), text);
            assert_eq!(
                SigningKey::from_file(&path).err(),
                Some(KeyError::Malformed),
                "{text:?}"
            );
            assert_eq!(
                PublicKey::from_file(&path),
                Err(KeyError::Malformed),
                "{text:?}"
            );
        }
        let zero = dir.file("zero", &"0".repeat(64));
        assert_eq!(SigningKey::from_file(&zero).err(), Some(KeyError::Invalid));
        // Bytes that are not UTF-8.
        std::fs::write(dir.0.join("binary"), [0xff_u8; 64]).unwrap();
        assert_eq!(
            PublicKey::from_file(&dir.0.join("binary")),
            Err(KeyError::Malformed)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_signing_key_file_must_be_private() {
        let dir = TempDir::new("mode");
        let [seed, public, ..] = RFC8032[0];
        let path = dir.file("seed", seed);
        for mode in [0o640, 0o604, 0o610, 0o601, 0o644, 0o777] {
            set_mode(&path, mode);
            assert_eq!(
                SigningKey::from_file(&path).err(),
                Some(KeyError::TooPermissive),
                "{mode:o}"
            );
        }
        for mode in [0o600, 0o400] {
            set_mode(&path, mode);
            assert!(SigningKey::from_file(&path).is_ok(), "{mode:o}");
        }
        // A public key is not a secret: its file may be readable by anyone.
        let path = dir.file("public", public);
        set_mode(&path, 0o644);
        assert!(PublicKey::from_file(&path).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_key_file_must_be_a_regular_file() {
        let dir = TempDir::new("kind");
        // Opening a FIFO with no writer would block: it must be refused unopened.
        let fifo = dir.0.join("fifo");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        set_mode(&fifo, 0o600);
        assert_eq!(
            SigningKey::from_file(&fifo).err(),
            Some(KeyError::NotRegularFile)
        );
        assert_eq!(PublicKey::from_file(&fifo), Err(KeyError::NotRegularFile));

        // A symlink is followed, and the file it points to is the one judged.
        let target = dir.file("seed", RFC8032[0][0]);
        let link = dir.0.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(SigningKey::from_file(&link).is_ok());
        set_mode(&target, 0o644);
        assert_eq!(
            SigningKey::from_file(&link).err(),
            Some(KeyError::TooPermissive)
        );
        std::os::unix::fs::symlink(&dir.0, dir.0.join("to-directory")).unwrap();
        assert_eq!(
            SigningKey::from_file(&dir.0.join("to-directory")).err(),
            Some(KeyError::NotRegularFile)
        );
    }

    #[test]
    fn keys_load_from_the_environment() {
        const SEED: &str = "VERYN_ATTEST_TEST_SEED";
        const PUBLIC: &str = "VERYN_ATTEST_TEST_PUBLIC";
        const BAD: &str = "VERYN_ATTEST_TEST_BAD";
        const NOT_UNICODE: &str = "VERYN_ATTEST_TEST_NOT_UNICODE";
        let [seed, public, ..] = RFC8032[0];

        // Setting a variable in a running process is `unsafe`, which this workspace
        // forbids, so the test runs itself once more with the variables set.
        if std::env::var_os(SEED).is_none() {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", "key::tests::keys_load_from_the_environment"])
                .env(SEED, format!("{seed}\n"))
                .env(PUBLIC, public)
                .env(BAD, &seed[..63]);
            #[cfg(unix)]
            child.env(
                NOT_UNICODE,
                <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&[0xff; 64]),
            );
            let child = child.output().unwrap();
            assert!(child.status.success(), "{child:?}");
            assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
            return;
        }
        let key = SigningKey::from_env(SEED).unwrap();
        assert_eq!(key.public_key().to_string(), public);
        assert_eq!(PublicKey::from_env(PUBLIC), Ok(key.public_key()));
        assert_eq!(SigningKey::from_env(BAD).err(), Some(KeyError::Malformed));
        assert_eq!(PublicKey::from_env(BAD), Err(KeyError::Malformed));
        #[cfg(unix)]
        {
            let error = SigningKey::from_env(NOT_UNICODE).err();
            assert_eq!(error, Some(KeyError::Malformed));
            assert_eq!(PublicKey::from_env(NOT_UNICODE), Err(KeyError::Malformed));
        }
    }

    #[test]
    fn an_unset_or_unnameable_variable_is_refused() {
        for name in ["VERYN_ATTEST_TEST_NEVER_SET", "", "A=B", "A\0B"] {
            assert_eq!(SigningKey::from_env(name).err(), Some(KeyError::EnvUnset));
            assert_eq!(PublicKey::from_env(name), Err(KeyError::EnvUnset));
        }
    }

    #[test]
    fn no_error_or_debug_output_carries_key_bytes() {
        let seed = RFC8032[0][0];
        let dir = TempDir::new("leak");
        let mut shown = vec![format!("{:?}", test_key(0))];
        for text in malformed() {
            let path = dir.file("key", &text);
            for error in [
                SigningKey::from_hex(&text).unwrap_err(),
                SigningKey::from_file(&path).unwrap_err(),
            ] {
                shown.push(format!("{error} {error:?}"));
            }
        }
        let long = dir.file("key", &format!("{seed}{}", " ".repeat(MAX_KEY_TEXT_BYTES)));
        let error = SigningKey::from_file(&long).unwrap_err();
        shown.push(format!("{error} {error:?}"));

        // Neither the hex digits nor the bytes in the form `Debug` gives a byte array.
        let bytes = format!("{:?}", unhex::<32>(seed));
        for text in shown {
            for start in 0..seed.len() - 8 {
                assert!(!text.contains(&seed[start..start + 8]), "{text}");
            }
            assert!(!text.contains(&bytes[1..12]), "{text}");
        }
    }
}
