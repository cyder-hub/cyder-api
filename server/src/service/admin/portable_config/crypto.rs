use std::sync::Arc;

#[cfg(test)]
use std::sync::{
    Barrier,
    atomic::{AtomicUsize, Ordering},
};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use cyder_domain::auth::normalize_password;
use cyder_domain::portable_config::{
    MAX_PACKAGE_BYTES, MAX_RESOURCE_BYTES, canonical_json_bytes,
    v2::{RESOURCE_SCHEMA_VERSION as V2_RESOURCE_SCHEMA_VERSION, V2Manifest, ValidatedV2Manifest},
};
use cyder_tools::log::warn;
use rand::{Rng, rng};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use super::codec::{
    CodecError, MAGIC, encode_metadata_for_v2_manifest, format_package_digest, parse_outer,
    validate_metadata_against_v2_manifest,
};

const ARGON2_MEMORY_KIB: u32 = 65_536;
const ARGON2_ITERATIONS: u32 = 3;
const ARGON2_LANES: u32 = 4;
const ARGON2_OUTPUT_LEN: usize = 32;
const ARGON2_SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;

#[cfg(test)]
type KdfCallCounter = Arc<AtomicUsize>;
#[cfg(not(test))]
type KdfCallCounter = ();

#[cfg(test)]
struct KdfTestGate {
    entered: Barrier,
    release: Barrier,
}

#[cfg(test)]
type KdfTestGateHandle = Option<Arc<KdfTestGate>>;
#[cfg(not(test))]
type KdfTestGateHandle = ();

#[derive(Clone)]
pub struct PortableConfigCrypto {
    permit: Arc<Semaphore>,
    kdf_calls: KdfCallCounter,
    kdf_test_gate: KdfTestGateHandle,
}

impl Default for PortableConfigCrypto {
    fn default() -> Self {
        Self::new()
    }
}

impl PortableConfigCrypto {
    pub fn new() -> Self {
        Self {
            permit: Arc::new(Semaphore::new(1)),
            #[cfg(test)]
            kdf_calls: Arc::new(AtomicUsize::new(0)),
            #[cfg(not(test))]
            kdf_calls: (),
            #[cfg(test)]
            kdf_test_gate: None,
            #[cfg(not(test))]
            kdf_test_gate: (),
        }
    }

    pub fn permit(&self) -> Arc<Semaphore> {
        Arc::clone(&self.permit)
    }

    pub async fn encrypt(
        &self,
        passphrase: &str,
        manifest: V2Manifest,
    ) -> Result<Vec<u8>, CryptoError> {
        let mut salt = [0_u8; ARGON2_SALT_LEN];
        let mut nonce = [0_u8; NONCE_LEN];
        rng().fill(&mut salt);
        rng().fill(&mut nonce);
        self.encrypt_v2_with_material(passphrase, manifest, salt, nonce)
            .await
    }

    async fn encrypt_v2_with_material(
        &self,
        passphrase: &str,
        manifest: V2Manifest,
        salt: [u8; ARGON2_SALT_LEN],
        nonce: [u8; NONCE_LEN],
    ) -> Result<Vec<u8>, CryptoError> {
        ValidatedV2Manifest::try_new(manifest.clone()).map_err(|_| CryptoError::ManifestInvalid)?;
        self.encrypt_resource_with_material(passphrase, manifest, salt, nonce)
            .await
    }

    async fn encrypt_resource_with_material(
        &self,
        passphrase: &str,
        manifest: V2Manifest,
        salt: [u8; ARGON2_SALT_LEN],
        nonce: [u8; NONCE_LEN],
    ) -> Result<Vec<u8>, CryptoError> {
        let normalized = normalize_passphrase(passphrase)?;
        let permit = self.try_permit()?;
        let kdf_calls = self.kdf_calls.clone();
        let kdf_test_gate = self.kdf_test_gate.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            encrypt_blocking(normalized, manifest, salt, nonce, kdf_calls, kdf_test_gate)
        })
        .await
        .map_err(|_| CryptoError::Runtime)?
    }

    pub async fn decrypt(
        &self,
        passphrase: &str,
        bytes: &[u8],
    ) -> Result<PortableConfigDecoded, CryptoError> {
        let outer = parse_outer(bytes).map_err(CryptoError::from)?;
        let normalized = normalize_passphrase(passphrase)?;
        let permit = self.try_permit()?;
        let ciphertext = outer.ciphertext.to_vec();
        let metadata_bytes = outer.metadata_bytes.to_vec();
        let metadata = outer.metadata.clone();
        let transport_digest = outer.transport_digest;
        let package_digest = format_package_digest(bytes);
        let kdf_calls = self.kdf_calls.clone();
        let kdf_test_gate = self.kdf_test_gate.clone();
        let task = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            decrypt_blocking(
                normalized,
                ciphertext,
                metadata_bytes,
                metadata,
                transport_digest,
                package_digest,
                kdf_calls,
                kdf_test_gate,
            )
        });
        task.await.map_err(|_| CryptoError::Runtime)?
    }

    fn try_permit(&self) -> Result<tokio::sync::OwnedSemaphorePermit, CryptoError> {
        self.permit
            .clone()
            .try_acquire_owned()
            .map_err(|_| CryptoError::Busy)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PortableConfigDecoded {
    pub manifest: V2Manifest,
    pub package_digest: String,
    pub transport_digest: [u8; 32],
}

impl std::fmt::Debug for PortableConfigDecoded {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PortableConfigDecoded")
            .field("resource_schema_version", &V2_RESOURCE_SCHEMA_VERSION)
            .field("manifest_id", &self.manifest.manifest_id)
            .field("package_digest", &self.package_digest)
            .field("transport_digest", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum CryptoError {
    #[error("portable config package is too large")]
    TooLarge,
    #[error("portable config codec rejected the package")]
    Codec(#[from] CodecError),
    #[error("portable config authentication failed")]
    AuthenticationFailed,
    #[error("portable config crypto executor is busy")]
    Busy,
    #[error("portable config passphrase is invalid")]
    InvalidPassphrase,
    #[error("portable config manifest is invalid")]
    ManifestInvalid,
    #[error("portable config crypto operation failed")]
    Runtime,
}

pub fn normalize_passphrase(value: &str) -> Result<Zeroizing<String>, CryptoError> {
    normalize_password(value).map_err(|_| CryptoError::InvalidPassphrase)
}

pub async fn encrypt_manifest(
    crypto: &PortableConfigCrypto,
    passphrase: &str,
    manifest: V2Manifest,
) -> Result<Vec<u8>, CryptoError> {
    crypto.encrypt(passphrase, manifest).await
}

pub async fn decrypt_manifest(
    crypto: &PortableConfigCrypto,
    passphrase: &str,
    bytes: &[u8],
) -> Result<PortableConfigDecoded, CryptoError> {
    crypto.decrypt(passphrase, bytes).await
}

fn configured_argon2() -> Argon2<'static> {
    let params = Params::new(
        ARGON2_MEMORY_KIB,
        ARGON2_ITERATIONS,
        ARGON2_LANES,
        Some(ARGON2_OUTPUT_LEN),
    )
    .expect("fixed portable config Argon2id parameters should be valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

fn encrypt_blocking(
    passphrase: Zeroizing<String>,
    manifest: V2Manifest,
    salt: [u8; ARGON2_SALT_LEN],
    nonce: [u8; NONCE_LEN],
    kdf_calls: KdfCallCounter,
    kdf_test_gate: KdfTestGateHandle,
) -> Result<Vec<u8>, CryptoError> {
    let resource =
        Zeroizing::new(canonical_json_bytes(&manifest).map_err(|_| CryptoError::ManifestInvalid)?);
    if resource.len() > MAX_RESOURCE_BYTES {
        return Err(CryptoError::TooLarge);
    }
    let key = derive_key(passphrase, &salt, &kdf_calls, &kdf_test_gate)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| CryptoError::Runtime)?;
    let ciphertext_len = resource
        .len()
        .checked_add(16)
        .ok_or(CryptoError::TooLarge)?;
    let metadata = encode_metadata_for_v2_manifest(&manifest, &salt, &nonce, ciphertext_len)
        .map_err(map_metadata_encode_error)?;
    let metadata_len = u32::try_from(metadata.len()).map_err(|_| CryptoError::TooLarge)?;
    let mut aad = Vec::with_capacity(MAGIC.len() + 4 + metadata.len());
    aad.extend_from_slice(MAGIC);
    aad.extend_from_slice(&metadata_len.to_be_bytes());
    aad.extend_from_slice(&metadata);
    let encrypted = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &resource,
                aad: &aad,
            },
        )
        .map_err(|_| CryptoError::Runtime)?;
    let mut package = Vec::with_capacity(MAGIC.len() + 4 + metadata.len() + encrypted.len() + 32);
    package.extend_from_slice(MAGIC);
    package.extend_from_slice(&metadata_len.to_be_bytes());
    package.extend_from_slice(&metadata);
    package.extend_from_slice(&encrypted);
    package.extend_from_slice(&Sha256::digest(&package));
    if package.len() > MAX_PACKAGE_BYTES {
        return Err(CryptoError::TooLarge);
    }
    Ok(package)
}

fn map_metadata_encode_error(error: CodecError) -> CryptoError {
    match error {
        CodecError::TooLarge => CryptoError::TooLarge,
        CodecError::ManifestInvalid => CryptoError::ManifestInvalid,
        other => CryptoError::Codec(other),
    }
}

fn decrypt_blocking(
    passphrase: Zeroizing<String>,
    ciphertext: Vec<u8>,
    metadata_bytes: Vec<u8>,
    metadata: super::codec::PortableConfigMetadata,
    transport_digest: [u8; 32],
    package_digest: String,
    kdf_calls: KdfCallCounter,
    kdf_test_gate: KdfTestGateHandle,
) -> Result<PortableConfigDecoded, CryptoError> {
    let salt = URL_SAFE_NO_PAD
        .decode(&metadata.kdf.salt_b64url)
        .map_err(|_| CryptoError::Codec(CodecError::UnsupportedCryptoParameters))?;
    let nonce = URL_SAFE_NO_PAD
        .decode(&metadata.aead.nonce_b64url)
        .map_err(|_| CryptoError::Codec(CodecError::UnsupportedCryptoParameters))?;
    let salt: [u8; ARGON2_SALT_LEN] = salt
        .try_into()
        .map_err(|_| CryptoError::Codec(CodecError::UnsupportedCryptoParameters))?;
    let nonce: [u8; NONCE_LEN] = nonce
        .try_into()
        .map_err(|_| CryptoError::Codec(CodecError::UnsupportedCryptoParameters))?;
    let key = derive_key(passphrase, &salt, &kdf_calls, &kdf_test_gate)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| CryptoError::Runtime)?;
    let metadata_len = u32::try_from(metadata_bytes.len()).map_err(|_| CryptoError::Runtime)?;
    let mut aad = Vec::with_capacity(MAGIC.len() + 4 + metadata_bytes.len());
    aad.extend_from_slice(MAGIC);
    aad.extend_from_slice(&metadata_len.to_be_bytes());
    aad.extend_from_slice(&metadata_bytes);
    let resource = Zeroizing::new(
        cipher
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| CryptoError::AuthenticationFailed)?,
    );
    if resource.len() > MAX_RESOURCE_BYTES {
        return Err(CryptoError::TooLarge);
    }
    debug_assert_eq!(metadata.resource_schema_version, V2_RESOURCE_SCHEMA_VERSION);
    let manifest: V2Manifest =
        serde_json::from_slice(resource.as_slice()).map_err(|_| CryptoError::ManifestInvalid)?;
    ValidatedV2Manifest::try_new(manifest.clone()).map_err(|_| CryptoError::ManifestInvalid)?;
    validate_metadata_against_v2_manifest(&metadata, &manifest)
        .map_err(|_| CryptoError::ManifestInvalid)?;
    let canonical_resource =
        Zeroizing::new(canonical_json_bytes(&manifest).map_err(|_| CryptoError::ManifestInvalid)?);
    if canonical_resource.as_slice() != resource.as_slice() {
        warn!(
            "portable_config.manifest_rejected stage=canonical_encoding category=manifest resource_schema_version={}",
            metadata.resource_schema_version
        );
        return Err(CryptoError::ManifestInvalid);
    }
    Ok(PortableConfigDecoded {
        manifest,
        package_digest,
        transport_digest,
    })
}

fn derive_key(
    passphrase: Zeroizing<String>,
    salt: &[u8; ARGON2_SALT_LEN],
    _kdf_calls: &KdfCallCounter,
    _kdf_test_gate: &KdfTestGateHandle,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    #[cfg(test)]
    {
        _kdf_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = _kdf_test_gate {
            gate.entered.wait();
            gate.release.wait();
        }
    }
    let mut key = Zeroizing::new(vec![0_u8; ARGON2_OUTPUT_LEN]);
    configured_argon2()
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|_| CryptoError::Runtime)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, atomic::AtomicUsize};

    use super::*;
    use crate::service::admin::portable_config::codec::{
        CodecError, PortableConfigMetadata, PortableConfigModuleMetadata, inspect_outer,
        parse_outer,
    };

    const PASSPHRASE: &str = "correct horse battery staple";
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn fixture_v2_manifest() -> V2Manifest {
        serde_json::from_str(include_str!(
            "../../../../../crates/domain/src/portable_config/v2/fixtures/r9_9_v2_manifest.json"
        ))
        .expect("committed V2 manifest fixture should parse")
    }

    async fn deterministic_v2_package() -> Vec<u8> {
        PortableConfigCrypto::new()
            .encrypt_v2_with_material(
                PASSPHRASE,
                fixture_v2_manifest(),
                [1_u8; ARGON2_SALT_LEN],
                [2_u8; NONCE_LEN],
            )
            .await
            .expect("deterministic V2 fixture package should encrypt")
    }

    fn recompute_transport_digest(package: &mut [u8]) {
        let digest_start = package.len() - 32;
        let digest = Sha256::digest(&package[..digest_start]);
        package[digest_start..].copy_from_slice(&digest);
    }

    fn legacy_v1_package() -> Vec<u8> {
        let encoded = include_str!("fixtures/r9_4_v1_package.hex").trim();
        assert_eq!(encoded.len() % 2, 0);
        encoded
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16)
                    .expect("golden package must be valid lowercase hex")
            })
            .collect()
    }

    fn golden_v2_package() -> Vec<u8> {
        let encoded = include_str!("fixtures/r9_9_v2_package.hex").trim();
        assert_eq!(encoded.len() % 2, 0);
        encoded
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16)
                    .expect("V2 golden package must be valid lowercase hex")
            })
            .collect()
    }

    #[tokio::test]
    async fn production_profile_roundtrips_and_wrong_password_is_authentication_failure() {
        let _guard = TEST_LOCK.lock().unwrap();
        let crypto = PortableConfigCrypto::new();
        let package = crypto
            .encrypt_v2_with_material(
                PASSPHRASE,
                fixture_v2_manifest(),
                [1_u8; ARGON2_SALT_LEN],
                [2_u8; NONCE_LEN],
            )
            .await
            .unwrap();
        crypto.kdf_calls.store(0, Ordering::SeqCst);
        let inspected = inspect_outer(&package).unwrap();
        assert_eq!(crypto.kdf_calls.load(Ordering::SeqCst), 0);
        assert_eq!(inspected.structure, "UNTRUSTED_METADATA");
        let decoded = crypto.decrypt(PASSPHRASE, &package).await.unwrap();
        assert!(decoded.manifest == fixture_v2_manifest());
        assert_eq!(crypto.kdf_calls.load(Ordering::SeqCst), 1);
        crypto.kdf_calls.store(0, Ordering::SeqCst);
        assert_eq!(
            crypto.decrypt("wrong horse battery staple", &package).await,
            Err(CryptoError::AuthenticationFailed)
        );
        assert_eq!(crypto.kdf_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn parser_rejects_digest_truncation_trailing_and_recomputed_metadata_tamper() {
        let _guard = TEST_LOCK.lock().unwrap();
        let crypto = PortableConfigCrypto::new();
        let package = deterministic_v2_package().await;
        let mut digest_tampered = package.clone();
        let last = digest_tampered.len() - 1;
        digest_tampered[last] ^= 1;
        assert_eq!(
            parse_outer(&digest_tampered),
            Err(CodecError::DigestMismatch)
        );
        assert_eq!(
            parse_outer(&package[..package.len() - 1]),
            Err(CodecError::InvalidLength)
        );
        let mut trailing = package.clone();
        trailing.push(0);
        assert_eq!(parse_outer(&trailing), Err(CodecError::InvalidLength));

        let mut metadata_tampered = package;
        let metadata_start = MAGIC.len() + 4;
        let marker = b"salt_b64url\":\"";
        let marker_start = metadata_tampered[metadata_start..]
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("salt marker should be present")
            + metadata_start
            + marker.len();
        metadata_tampered[marker_start] = if metadata_tampered[marker_start] == b'A' {
            b'B'
        } else {
            b'A'
        };
        recompute_transport_digest(&mut metadata_tampered);
        assert_eq!(
            crypto.decrypt(PASSPHRASE, &metadata_tampered).await,
            Err(CryptoError::AuthenticationFailed)
        );
    }

    #[tokio::test]
    async fn inspect_is_decrypt_free_and_crypto_permit_is_fail_fast() {
        let _guard = TEST_LOCK.lock().unwrap();
        let crypto = PortableConfigCrypto::new();
        let package = deterministic_v2_package().await;
        crypto.kdf_calls.store(0, Ordering::SeqCst);
        inspect_outer(&package).unwrap();
        assert_eq!(crypto.kdf_calls.load(Ordering::SeqCst), 0);
        let held = crypto.permit().try_acquire_owned().unwrap();
        assert_eq!(
            crypto.encrypt(PASSPHRASE, fixture_v2_manifest()).await,
            Err(CryptoError::Busy)
        );
        drop(held);
    }

    #[tokio::test]
    async fn r97_cancelled_crypto_request_keeps_permit_until_blocking_kdf_finishes() {
        let _guard = TEST_LOCK.lock().unwrap();
        let gate = Arc::new(KdfTestGate {
            entered: Barrier::new(2),
            release: Barrier::new(2),
        });
        let crypto = PortableConfigCrypto {
            permit: Arc::new(Semaphore::new(1)),
            kdf_calls: Arc::new(AtomicUsize::new(0)),
            kdf_test_gate: Some(Arc::clone(&gate)),
        };
        let package = golden_v2_package();
        let cancelled = tokio::spawn({
            let crypto = crypto.clone();
            async move { crypto.decrypt(PASSPHRASE, &package).await }
        });
        let entered = Arc::clone(&gate);
        tokio::task::spawn_blocking(move || entered.entered.wait())
            .await
            .expect("test gate should observe the blocking KDF");

        cancelled.abort();
        assert!(
            cancelled
                .await
                .expect_err("request should be cancelled")
                .is_cancelled()
        );
        assert_eq!(crypto.permit().available_permits(), 0);
        assert_eq!(
            crypto.decrypt(PASSPHRASE, &golden_v2_package()).await,
            Err(CryptoError::Busy),
            "cancelling the async request must not release its blocking KDF permit"
        );

        let release = Arc::clone(&gate);
        tokio::task::spawn_blocking(move || release.release.wait())
            .await
            .expect("test gate should release the blocking KDF");
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while crypto.permit().available_permits() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("blocking KDF should eventually finish and release its permit");
        assert_eq!(crypto.permit().available_permits(), 1);
    }

    #[tokio::test]
    async fn deterministic_material_is_stable_and_normal_encoder_is_randomized() {
        let _guard = TEST_LOCK.lock().unwrap();
        let crypto = PortableConfigCrypto::new();
        let first_v2 = deterministic_v2_package().await;
        let second_v2 = deterministic_v2_package().await;
        assert_eq!(first_v2, second_v2);
        assert_eq!(first_v2, golden_v2_package());
        assert!(
            crypto
                .decrypt(PASSPHRASE, &golden_v2_package())
                .await
                .unwrap()
                .manifest
                == fixture_v2_manifest()
        );
        assert_eq!(
            parse_outer(&golden_v2_package())
                .unwrap()
                .metadata
                .ciphertext_len,
            4_556
        );
        let randomized = crypto
            .encrypt(PASSPHRASE, fixture_v2_manifest())
            .await
            .unwrap();
        assert_ne!(randomized, first_v2);
    }

    #[tokio::test]
    async fn decrypt_rejects_noncanonical_inner_json_and_metadata_count_mismatch() {
        let _guard = TEST_LOCK.lock().unwrap();
        let manifest = fixture_v2_manifest();
        let canonical_resource = canonical_json_bytes(&manifest).unwrap();
        let mut noncanonical_resource = canonical_resource.clone();
        noncanonical_resource.push(b' ');
        let package = package_with_resource(&manifest, &noncanonical_resource, |_| {});
        assert_eq!(
            PortableConfigCrypto::new()
                .decrypt(PASSPHRASE, &package)
                .await,
            Err(CryptoError::ManifestInvalid)
        );

        for disguised_version in [1, 3] {
            let mut disguised = serde_json::to_value(&manifest).unwrap();
            disguised["resource_schema_version"] = disguised_version.into();
            let resource = serde_json::to_vec(&disguised).unwrap();
            let package = package_with_resource(&manifest, &resource, |_| {});
            assert_eq!(
                PortableConfigCrypto::new()
                    .decrypt(PASSPHRASE, &package)
                    .await,
                Err(CryptoError::ManifestInvalid)
            );
        }

        let package = package_with_resource(&manifest, &canonical_resource, |metadata| {
            if let PortableConfigModuleMetadata::ProviderConnectivity { providers, .. } =
                &mut metadata.modules[0]
            {
                *providers += 1;
            } else {
                panic!("first metadata module must be provider connectivity");
            }
        });
        assert_eq!(
            PortableConfigCrypto::new()
                .decrypt(PASSPHRASE, &package)
                .await,
            Err(CryptoError::ManifestInvalid)
        );
    }

    fn package_with_resource(
        manifest: &V2Manifest,
        resource: &[u8],
        mutate_metadata: impl FnOnce(&mut PortableConfigMetadata),
    ) -> Vec<u8> {
        let salt = [1_u8; ARGON2_SALT_LEN];
        let nonce = [2_u8; NONCE_LEN];
        let kdf_calls = Arc::new(AtomicUsize::new(0));
        let key = derive_key(
            normalize_passphrase(PASSPHRASE).unwrap(),
            &salt,
            &kdf_calls,
            &None,
        )
        .unwrap();
        let cipher = XChaCha20Poly1305::new_from_slice(&key).unwrap();
        let mut metadata: PortableConfigMetadata = serde_json::from_slice(
            &encode_metadata_for_v2_manifest(manifest, &salt, &nonce, resource.len() + 16).unwrap(),
        )
        .unwrap();
        mutate_metadata(&mut metadata);
        let metadata_bytes = canonical_json_bytes(&metadata).unwrap();
        let metadata_len = u32::try_from(metadata_bytes.len()).unwrap();
        let mut aad = Vec::with_capacity(MAGIC.len() + 4 + metadata_bytes.len());
        aad.extend_from_slice(MAGIC);
        aad.extend_from_slice(&metadata_len.to_be_bytes());
        aad.extend_from_slice(&metadata_bytes);
        let encrypted = cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: resource,
                    aad: &aad,
                },
            )
            .unwrap();
        let mut package =
            Vec::with_capacity(MAGIC.len() + 4 + metadata_bytes.len() + encrypted.len() + 32);
        package.extend_from_slice(MAGIC);
        package.extend_from_slice(&metadata_len.to_be_bytes());
        package.extend_from_slice(&metadata_bytes);
        package.extend_from_slice(&encrypted);
        package.extend_from_slice(&Sha256::digest(&package));
        package
    }

    #[tokio::test]
    async fn resource_v1_is_rejected_before_kdf_work() {
        let crypto = PortableConfigCrypto::new();
        crypto.kdf_calls.store(0, Ordering::SeqCst);
        assert_eq!(
            crypto.decrypt(PASSPHRASE, &legacy_v1_package()).await,
            Err(CryptoError::Codec(CodecError::UnsupportedVersion))
        );
        assert_eq!(crypto.kdf_calls.load(Ordering::SeqCst), 0);
    }
}
