use std::sync::Arc;

#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use cyder_domain::auth::normalize_password;
#[cfg(test)]
use cyder_domain::portable_config::v1::validate_manifest;
use cyder_domain::portable_config::{
    MAX_PACKAGE_BYTES, MAX_RESOURCE_BYTES, V1Manifest, canonical_json_bytes,
    v1::{RESOURCE_SCHEMA_VERSION as V1_RESOURCE_SCHEMA_VERSION, validate_manifest_detailed},
    v2::{RESOURCE_SCHEMA_VERSION as V2_RESOURCE_SCHEMA_VERSION, V2Manifest, ValidatedV2Manifest},
};
use cyder_tools::log::warn;
use rand::{Rng, rng};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use super::codec::{
    CodecError, MAGIC, encode_metadata_for_manifest, encode_metadata_for_v2_manifest,
    format_package_digest, parse_outer, validate_metadata_against_manifest,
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

#[derive(Clone)]
pub struct PortableConfigCrypto {
    permit: Arc<Semaphore>,
    kdf_calls: KdfCallCounter,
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

    /// Deterministic material is intentionally explicit and is used only by
    /// tests and the checked-in V1 compatibility vector.
    #[cfg(test)]
    async fn encrypt_with_material(
        &self,
        passphrase: &str,
        manifest: V1Manifest,
        salt: [u8; ARGON2_SALT_LEN],
        nonce: [u8; NONCE_LEN],
    ) -> Result<Vec<u8>, CryptoError> {
        validate_manifest(&manifest).map_err(|_| CryptoError::ManifestInvalid)?;
        self.encrypt_resource_with_material(
            passphrase,
            PortableConfigManifest::V1(manifest),
            salt,
            nonce,
        )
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
        self.encrypt_resource_with_material(
            passphrase,
            PortableConfigManifest::V2(manifest),
            salt,
            nonce,
        )
        .await
    }

    async fn encrypt_resource_with_material(
        &self,
        passphrase: &str,
        manifest: PortableConfigManifest,
        salt: [u8; ARGON2_SALT_LEN],
        nonce: [u8; NONCE_LEN],
    ) -> Result<Vec<u8>, CryptoError> {
        let normalized = normalize_passphrase(passphrase)?;
        let permit = self.try_permit()?;
        let kdf_calls = self.kdf_calls.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            encrypt_blocking(normalized, manifest, salt, nonce, kdf_calls)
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
pub enum PortableConfigManifest {
    V1(V1Manifest),
    V2(V2Manifest),
}

impl PortableConfigManifest {
    pub fn manifest_id(&self) -> &str {
        match self {
            Self::V1(manifest) => &manifest.manifest_id,
            Self::V2(manifest) => &manifest.manifest_id,
        }
    }

    pub const fn resource_schema_version(&self) -> u16 {
        match self {
            Self::V1(_) => V1_RESOURCE_SCHEMA_VERSION,
            Self::V2(_) => V2_RESOURCE_SCHEMA_VERSION,
        }
    }
}

impl std::fmt::Debug for PortableConfigManifest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PortableConfigManifest")
            .field("resource_schema_version", &self.resource_schema_version())
            .field("manifest_id", &self.manifest_id())
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigDecoded {
    pub manifest: PortableConfigManifest,
    pub package_digest: String,
    pub transport_digest: [u8; 32],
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
    manifest: PortableConfigManifest,
    salt: [u8; ARGON2_SALT_LEN],
    nonce: [u8; NONCE_LEN],
    kdf_calls: KdfCallCounter,
) -> Result<Vec<u8>, CryptoError> {
    let resource = Zeroizing::new(match &manifest {
        PortableConfigManifest::V1(manifest) => {
            canonical_json_bytes(manifest).map_err(|_| CryptoError::ManifestInvalid)?
        }
        PortableConfigManifest::V2(manifest) => {
            canonical_json_bytes(manifest).map_err(|_| CryptoError::ManifestInvalid)?
        }
    });
    if resource.len() > MAX_RESOURCE_BYTES {
        return Err(CryptoError::TooLarge);
    }
    let key = derive_key(passphrase, &salt, &kdf_calls)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| CryptoError::Runtime)?;
    let ciphertext_len = resource
        .len()
        .checked_add(16)
        .ok_or(CryptoError::TooLarge)?;
    let metadata = match &manifest {
        PortableConfigManifest::V1(manifest) => {
            encode_metadata_for_manifest(manifest, &salt, &nonce, ciphertext_len)
        }
        PortableConfigManifest::V2(manifest) => {
            encode_metadata_for_v2_manifest(manifest, &salt, &nonce, ciphertext_len)
        }
    }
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
    let key = derive_key(passphrase, &salt, &kdf_calls)?;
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
    let manifest = match metadata.resource_schema_version {
        V1_RESOURCE_SCHEMA_VERSION => {
            let manifest: V1Manifest =
                serde_json::from_slice(resource.as_slice()).map_err(|_| {
                    warn!(
                        "portable_config.v1_manifest_rejected stage=json_decode category=manifest"
                    );
                    CryptoError::ManifestInvalid
                })?;
            validate_manifest_detailed(&manifest).map_err(|failure| {
                warn!(
                    "portable_config.v1_manifest_rejected stage={} category={:?} reason={}",
                    failure.stage.as_str(),
                    failure.error.category(),
                    failure.error
                );
                CryptoError::ManifestInvalid
            })?;
            validate_metadata_against_manifest(&metadata, &manifest).map_err(|_| {
                warn!(
                    "portable_config.v1_manifest_rejected stage=metadata_match category=manifest"
                );
                CryptoError::ManifestInvalid
            })?;
            PortableConfigManifest::V1(manifest)
        }
        V2_RESOURCE_SCHEMA_VERSION => {
            let manifest: V2Manifest = serde_json::from_slice(resource.as_slice())
                .map_err(|_| CryptoError::ManifestInvalid)?;
            ValidatedV2Manifest::try_new(manifest.clone())
                .map_err(|_| CryptoError::ManifestInvalid)?;
            validate_metadata_against_v2_manifest(&metadata, &manifest)
                .map_err(|_| CryptoError::ManifestInvalid)?;
            PortableConfigManifest::V2(manifest)
        }
        _ => return Err(CryptoError::Codec(CodecError::UnsupportedVersion)),
    };
    let canonical_resource = Zeroizing::new(match &manifest {
        PortableConfigManifest::V1(manifest) => {
            canonical_json_bytes(manifest).map_err(|_| CryptoError::ManifestInvalid)?
        }
        PortableConfigManifest::V2(manifest) => {
            canonical_json_bytes(manifest).map_err(|_| CryptoError::ManifestInvalid)?
        }
    });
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
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    #[cfg(test)]
    _kdf_calls.fetch_add(1, Ordering::SeqCst);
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

    fn fixture_manifest() -> V1Manifest {
        serde_json::from_str(include_str!(
            "../../../../../crates/domain/src/portable_config/v1/fixtures/r9_4_v1_manifest.json"
        ))
        .expect("committed manifest fixture should parse")
    }

    fn fixture_v2_manifest() -> V2Manifest {
        serde_json::from_str(include_str!(
            "../../../../../crates/domain/src/portable_config/v2/fixtures/r9_9_v2_manifest.json"
        ))
        .expect("committed V2 manifest fixture should parse")
    }

    async fn deterministic_package() -> Vec<u8> {
        PortableConfigCrypto::new()
            .encrypt_with_material(
                PASSPHRASE,
                fixture_manifest(),
                [1_u8; ARGON2_SALT_LEN],
                [2_u8; NONCE_LEN],
            )
            .await
            .expect("deterministic fixture package should encrypt")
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

    fn golden_package() -> Vec<u8> {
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
        assert_eq!(
            decoded.manifest,
            PortableConfigManifest::V2(fixture_v2_manifest())
        );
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
        let package = deterministic_package().await;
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
        let package = deterministic_package().await;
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
    async fn deterministic_material_is_stable_and_normal_encoder_is_randomized() {
        let _guard = TEST_LOCK.lock().unwrap();
        let crypto = PortableConfigCrypto::new();
        let first = deterministic_package().await;
        let second = deterministic_package().await;
        assert_eq!(first, second);
        assert_eq!(first, golden_package());
        assert_eq!(
            parse_outer(&golden_package())
                .unwrap()
                .metadata
                .ciphertext_len,
            3_523
        );
        let first_v2 = deterministic_v2_package().await;
        let second_v2 = deterministic_v2_package().await;
        assert_eq!(first_v2, second_v2);
        assert_eq!(first_v2, golden_v2_package());
        assert_eq!(
            crypto
                .decrypt(PASSPHRASE, &golden_v2_package())
                .await
                .unwrap()
                .manifest,
            PortableConfigManifest::V2(fixture_v2_manifest())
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
        assert_ne!(randomized, first);
    }

    #[tokio::test]
    async fn decrypt_rejects_noncanonical_inner_json_and_metadata_count_mismatch() {
        let _guard = TEST_LOCK.lock().unwrap();
        let manifest = fixture_manifest();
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
        manifest: &V1Manifest,
        resource: &[u8],
        mutate_metadata: impl FnOnce(&mut PortableConfigMetadata),
    ) -> Vec<u8> {
        let salt = [1_u8; ARGON2_SALT_LEN];
        let nonce = [2_u8; NONCE_LEN];
        let kdf_calls = Arc::new(AtomicUsize::new(0));
        let key = derive_key(normalize_passphrase(PASSPHRASE).unwrap(), &salt, &kdf_calls).unwrap();
        let cipher = XChaCha20Poly1305::new_from_slice(&key).unwrap();
        let mut metadata: PortableConfigMetadata = serde_json::from_slice(
            &encode_metadata_for_manifest(manifest, &salt, &nonce, resource.len() + 16).unwrap(),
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
}
