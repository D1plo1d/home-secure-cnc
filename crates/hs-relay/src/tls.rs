// SPDX-License-Identifier: AGPL-3.0-or-later

//! TLS 1.2 with printers: `rustls`, with the cryptography that is in the firmware anyway, and
//! without I/O.
//!
//! **One of Prusa's** comes to this device ([`Shown`]), which shows a certificate that was made
//! for that printer alone, and that the printer got on a USB stick. It takes nothing else for
//! this device.
//!
//! **One of Bambu Lab's** is connected to ([`Trust`]). It shows a certificate that Bambu Lab has given it for its serial number. That is
//! what is checked, and nothing goes to anything else: not even the access code, which is all
//! that it takes to control the printer.
//!
//! Its file server wants every connection for a file to go on with the session of the one that
//! the code was said on, so there is one [`Trust`] for all connections to a printer.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::time::Duration;

use aes_gcm::aead::{AeadInOut, KeyInit, Tag};
use aes_gcm::{Aes128Gcm, Aes256Gcm};
use chacha20poly1305::ChaCha20Poly1305;
use hmac::Mac;
use hs_chain::{Anchors, Name, Scheme, leaf_key, verify_signed, verify_undated};
use p256::ecdh::EphemeralSecret;
use p256::ecdsa::signature::Signer as _;
use p256::elliptic_curve::Generate as _;
use p256::elliptic_curve::sec1::ToSec1Point as _;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{
    ClientConfig, ClientSessionStore, Resumption, Tls12ClientSessionValue, Tls13ClientSessionValue,
    UnbufferedClientConnection,
};
use rustls::crypto::cipher::{
    AeadKey, InboundOpaqueMessage, InboundPlainMessage, Iv, KeyBlockShape, MessageDecrypter,
    MessageEncrypter, Nonce, OutboundOpaqueMessage, OutboundPlainMessage, PrefixedPayload,
    Tls12AeadAlgorithm, UnsupportedOperationError, make_tls12_aad,
};
use rustls::crypto::tls12::PrfUsingHmac;
use rustls::crypto::{
    ActiveKeyExchange, CryptoProvider, GetRandomFailed, KeyExchangeAlgorithm, KeyProvider,
    SecureRandom, SharedSecret, SupportedKxGroup, WebPkiSupportedAlgorithms, hash,
    hmac as tls_hmac,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::{ClientHello, ResolvesServerCert, ServerConfig, UnbufferedServerConnection};
use rustls::sign::{CertifiedKey, SigningKey};
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::{ConnectionState, EncodeError, EncryptError, UnbufferedStatus};
use rustls::{
    CertificateError, CipherSuite, CipherSuiteCommon, ConnectionTrafficSecrets,
    DigitallySignedStruct, DistinguishedName, Error, NamedGroup, SignatureAlgorithm,
    SignatureScheme, SupportedCipherSuite, Tls12CipherSuite,
};
use sha2::digest::Digest;
use sha2::{Sha256, Sha384};

/// Bambu Lab's own authorities, as `hs_chain` has them: `anchors.py` makes it.
pub static BAMBU: &[u8] = include_bytes!("bambu.bin");

/// Fills bytes at random.
pub type Random = fn(&mut [u8]);

static RANDOM: spin::Once<Random> = spin::Once::new();

#[derive(Debug)]
struct FromDevice;

impl SecureRandom for FromDevice {
    fn fill(&self, out: &mut [u8]) -> Result<(), GetRandomFailed> {
        let random = RANDOM.get().ok_or(GetRandomFailed)?;
        random(out);
        Ok(())
    }
}

/// Those that it shows are not made from anything that `rustls` would have to read.
#[derive(Debug)]
struct NoKeys;

impl KeyProvider for NoKeys {
    fn load_private_key(&self, _: PrivateKeyDer<'static>) -> Result<Arc<dyn SigningKey>, Error> {
        Err(Error::General("no keys".into()))
    }
}

macro_rules! hashes {
    ($($name:ident $context:ident $hasher:ty, $len:literal, $algorithm:ident;)*) => {$(
        struct $name;
        struct $context($hasher);
        impl hash::Hash for $name {
            fn start(&self) -> Box<dyn hash::Context> {
                Box::new($context(<$hasher>::new()))
            }
            fn hash(&self, data: &[u8]) -> hash::Output {
                hash::Output::new(&<$hasher>::digest(data))
            }
            fn output_len(&self) -> usize {
                $len
            }
            fn algorithm(&self) -> hash::HashAlgorithm {
                hash::HashAlgorithm::$algorithm
            }
        }
        impl hash::Context for $context {
            fn fork_finish(&self) -> hash::Output {
                hash::Output::new(&self.0.clone().finalize())
            }
            fn fork(&self) -> Box<dyn hash::Context> {
                Box::new($context(self.0.clone()))
            }
            fn finish(self: Box<Self>) -> hash::Output {
                hash::Output::new(&self.0.finalize())
            }
            fn update(&mut self, data: &[u8]) {
                self.0.update(data);
            }
        }
        impl tls_hmac::Hmac for $name {
            fn with_key(&self, key: &[u8]) -> Box<dyn tls_hmac::Key> {
                let mac = hmac::Hmac::<$hasher>::new_from_slice(key);
                Box::new(MacKey(mac.expect("a key of any length")))
            }
            fn hash_output_len(&self) -> usize {
                $len
            }
        }
        impl tls_hmac::Key for MacKey<hmac::Hmac<$hasher>> {
            fn sign_concat(&self, first: &[u8], middle: &[&[u8]], last: &[u8]) -> tls_hmac::Tag {
                let mut mac = self.0.clone();
                mac.update(first);
                middle.iter().for_each(|part| mac.update(part));
                mac.update(last);
                tls_hmac::Tag::new(&mac.finalize().into_bytes())
            }
            fn tag_len(&self) -> usize {
                $len
            }
        }
    )*};
}

struct MacKey<M>(M);

hashes! {
    With256 Context256 Sha256, 32, SHA256;
    With384 Context384 Sha384, 48, SHA384;
}

#[derive(Debug)]
struct P256;

struct Agreeing {
    secret: EphemeralSecret,
    public: Vec<u8>,
}

/// The device's randomness, as the curve wants it.
struct Numbers;

impl p256::elliptic_curve::rand_core::TryRng for Numbers {
    type Error = core::convert::Infallible;
    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        let mut out = [0; 4];
        self.try_fill_bytes(&mut out)?;
        Ok(u32::from_le_bytes(out))
    }
    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        let mut out = [0; 8];
        self.try_fill_bytes(&mut out)?;
        Ok(u64::from_le_bytes(out))
    }
    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), Self::Error> {
        // There is no `Trust` without it.
        RANDOM.get().expect("randomness")(out);
        Ok(())
    }
}
impl p256::elliptic_curve::rand_core::TryCryptoRng for Numbers {}

impl SupportedKxGroup for P256 {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        if RANDOM.get().is_none() {
            return Err(Error::FailedToGetRandomBytes);
        }
        let secret = EphemeralSecret::generate_from_rng(&mut Numbers);
        let public = secret.public_key().to_sec1_point(false).as_bytes().to_vec();
        Ok(Box::new(Agreeing { secret, public }))
    }
    fn name(&self) -> NamedGroup {
        NamedGroup::secp256r1
    }
}

impl ActiveKeyExchange for Agreeing {
    fn complete(self: Box<Self>, theirs: &[u8]) -> Result<SharedSecret, Error> {
        let theirs = p256::PublicKey::from_sec1_bytes(theirs)
            .map_err(|_| Error::from(rustls::PeerMisbehaved::InvalidKeyShare))?;
        let shared = self.secret.diffie_hellman(&theirs);
        Ok(SharedSecret::from(&shared.raw_secret_bytes()[..]))
    }
    fn pub_key(&self) -> &[u8] {
        &self.public
    }
    fn group(&self) -> NamedGroup {
        NamedGroup::secp256r1
    }
}

/// AES-GCM as TLS 1.2 has it: half of each nonce goes along.
struct Gcm<const KEY: usize>;

const NONCE: usize = 8;
const TAG: usize = 16;

fn salted(salt: &[u8], rest: &[u8]) -> [u8; 12] {
    let mut nonce = [0; 12];
    nonce[..4].copy_from_slice(&salt[..4]);
    nonce[4..].copy_from_slice(&rest[..NONCE]);
    nonce
}

enum Cipher {
    Short(Box<Aes128Gcm>),
    Long(Box<Aes256Gcm>),
}

impl Cipher {
    fn new(key: &[u8]) -> Self {
        match key.len() {
            16 => Self::Short(Box::new(
                Aes128Gcm::new_from_slice(key).expect("its length"),
            )),
            _ => Self::Long(Box::new(
                Aes256Gcm::new_from_slice(key).expect("its length"),
            )),
        }
    }
    fn seal(&self, nonce: [u8; 12], aad: &[u8], text: &mut [u8]) -> Option<[u8; TAG]> {
        let nonce = &nonce.into();
        let tag = match self {
            Self::Short(aes) => aes.encrypt_inout_detached(nonce, aad, text.into()),
            Self::Long(aes) => aes.encrypt_inout_detached(nonce, aad, text.into()),
        };
        tag.ok().map(Into::into)
    }
    fn open(&self, nonce: [u8; 12], aad: &[u8], text: &mut [u8], tag: &[u8]) -> bool {
        let (nonce, tag) = (&nonce.into(), Tag::<Aes128Gcm>::try_from(tag));
        let Ok(tag) = tag else {
            return false;
        };
        match self {
            Self::Short(aes) => aes.decrypt_inout_detached(nonce, aad, text.into(), &tag),
            Self::Long(aes) => aes.decrypt_inout_detached(nonce, aad, text.into(), &tag),
        }
        .is_ok()
    }
}

struct Seals {
    cipher: Cipher,
    iv: Iv,
}

struct Opens {
    cipher: Cipher,
    salt: [u8; 4],
}

impl<const KEY: usize> Tls12AeadAlgorithm for Gcm<KEY> {
    fn encrypter(&self, key: AeadKey, salt: &[u8], rest: &[u8]) -> Box<dyn MessageEncrypter> {
        Box::new(Seals {
            cipher: Cipher::new(key.as_ref()),
            iv: Iv::new(salted(salt, rest)),
        })
    }
    fn decrypter(&self, key: AeadKey, salt: &[u8]) -> Box<dyn MessageDecrypter> {
        Box::new(Opens {
            cipher: Cipher::new(key.as_ref()),
            salt: salt.try_into().expect("four bytes"),
        })
    }
    fn key_block_shape(&self) -> KeyBlockShape {
        KeyBlockShape {
            enc_key_len: KEY,
            fixed_iv_len: 4,
            explicit_nonce_len: NONCE,
        }
    }
    fn extract_keys(
        &self,
        _: AeadKey,
        _: &[u8],
        _: &[u8],
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        Err(UnsupportedOperationError)
    }
}

impl MessageEncrypter for Seals {
    fn encrypt(
        &mut self,
        message: OutboundPlainMessage<'_>,
        number: u64,
    ) -> Result<OutboundOpaqueMessage, Error> {
        let len = message.payload.len();
        let mut out = PrefixedPayload::with_capacity(self.encrypted_payload_len(len));
        let nonce = Nonce::new(&self.iv, number).0;
        let aad = make_tls12_aad(number, message.typ, message.version, len);
        out.extend_from_slice(&nonce[4..]);
        out.extend_from_chunks(&message.payload);
        let tag = self.cipher.seal(nonce, &aad, &mut out.as_mut()[NONCE..]);
        out.extend_from_slice(&tag.ok_or(Error::EncryptError)?);
        Ok(OutboundOpaqueMessage::new(
            message.typ,
            message.version,
            out,
        ))
    }
    fn encrypted_payload_len(&self, len: usize) -> usize {
        NONCE + len + TAG
    }
}

impl MessageDecrypter for Opens {
    fn decrypt<'a>(
        &mut self,
        mut message: InboundOpaqueMessage<'a>,
        number: u64,
    ) -> Result<InboundPlainMessage<'a>, Error> {
        let (kind, version) = (message.typ, message.version);
        let sealed = &mut message.payload;
        let len = sealed.len().checked_sub(NONCE + TAG);
        let len = len.ok_or(Error::DecryptError)?;
        let nonce = salted(&self.salt, &sealed[..NONCE]);
        let aad = make_tls12_aad(number, kind, version, len);
        let (text, tag) = sealed[NONCE..].split_at_mut(len);
        if !self.cipher.open(nonce, &aad, text, tag) {
            return Err(Error::DecryptError);
        }
        // The most that one record holds.
        if len > 16_384 {
            return Err(Error::PeerSentOversizedRecord);
        }
        Ok(message.into_plain_message_range(NONCE..NONCE + len))
    }
}

/// ChaCha20-Poly1305 as TLS 1.2 has it: no part of a nonce goes along. Newer printers of
/// Prusa's take nothing else.
struct ChaCha;

struct Poly {
    cipher: Box<ChaCha20Poly1305>,
    iv: Iv,
}

impl Poly {
    fn new(key: &AeadKey, iv: &[u8]) -> Box<Self> {
        let cipher = ChaCha20Poly1305::new_from_slice(key.as_ref()).expect("its length");
        Box::new(Self {
            cipher: Box::new(cipher),
            iv: Iv::copy(iv),
        })
    }
}

impl Tls12AeadAlgorithm for ChaCha {
    fn encrypter(&self, key: AeadKey, iv: &[u8], _: &[u8]) -> Box<dyn MessageEncrypter> {
        Poly::new(&key, iv)
    }
    fn decrypter(&self, key: AeadKey, iv: &[u8]) -> Box<dyn MessageDecrypter> {
        Poly::new(&key, iv)
    }
    fn key_block_shape(&self) -> KeyBlockShape {
        KeyBlockShape {
            enc_key_len: 32,
            fixed_iv_len: 12,
            explicit_nonce_len: 0,
        }
    }
    fn extract_keys(
        &self,
        _: AeadKey,
        _: &[u8],
        _: &[u8],
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        Err(UnsupportedOperationError)
    }
}

impl MessageEncrypter for Poly {
    fn encrypt(
        &mut self,
        message: OutboundPlainMessage<'_>,
        number: u64,
    ) -> Result<OutboundOpaqueMessage, Error> {
        let len = message.payload.len();
        let mut out = PrefixedPayload::with_capacity(self.encrypted_payload_len(len));
        let nonce = Nonce::new(&self.iv, number).0.into();
        let aad = make_tls12_aad(number, message.typ, message.version, len);
        out.extend_from_chunks(&message.payload);
        let tag = self
            .cipher
            .encrypt_inout_detached(&nonce, &aad, out.as_mut().into())
            .map_err(|_| Error::EncryptError)?;
        out.extend_from_slice(&tag);
        Ok(OutboundOpaqueMessage::new(
            message.typ,
            message.version,
            out,
        ))
    }
    fn encrypted_payload_len(&self, len: usize) -> usize {
        len + TAG
    }
}

impl MessageDecrypter for Poly {
    fn decrypt<'a>(
        &mut self,
        mut message: InboundOpaqueMessage<'a>,
        number: u64,
    ) -> Result<InboundPlainMessage<'a>, Error> {
        let (kind, version) = (message.typ, message.version);
        let sealed = &mut message.payload;
        let len = sealed.len().checked_sub(TAG).ok_or(Error::DecryptError)?;
        let nonce = Nonce::new(&self.iv, number).0.into();
        let aad = make_tls12_aad(number, kind, version, len);
        let (text, tag) = sealed.split_at_mut(len);
        let tag = Tag::<ChaCha20Poly1305>::try_from(&*tag).map_err(|_| Error::DecryptError)?;
        self.cipher
            .decrypt_inout_detached(&nonce, &aad, text.into(), &tag)
            .map_err(|_| Error::DecryptError)?;
        // The most that one record holds.
        if len > 16_384 {
            return Err(Error::PeerSentOversizedRecord);
        }
        Ok(message.into_plain_message_range(0..len))
    }
}

static OF_RSA: &[SignatureScheme] = &[
    SignatureScheme::RSA_PSS_SHA512,
    SignatureScheme::RSA_PSS_SHA384,
    SignatureScheme::RSA_PSS_SHA256,
    SignatureScheme::RSA_PKCS1_SHA512,
    SignatureScheme::RSA_PKCS1_SHA384,
    SignatureScheme::RSA_PKCS1_SHA256,
];
static OF_CURVES: &[SignatureScheme] = &[
    SignatureScheme::ECDSA_NISTP384_SHA384,
    SignatureScheme::ECDSA_NISTP256_SHA256,
];

macro_rules! suite {
    ($suite:ident, $hash:ident, $sign:ident, $aead:expr) => {
        SupportedCipherSuite::Tls12({
            static SUITE: Tls12CipherSuite = Tls12CipherSuite {
                common: CipherSuiteCommon {
                    suite: CipherSuite::$suite,
                    hash_provider: &$hash,
                    confidentiality_limit: 1 << 24,
                },
                prf_provider: &PrfUsingHmac(&$hash),
                kx: KeyExchangeAlgorithm::ECDHE,
                sign: $sign,
                aead_alg: &$aead,
            };
            &SUITE
        })
    };
}

fn provider() -> CryptoProvider {
    CryptoProvider {
        // The shorter keys first: they are quicker, and as safe.
        cipher_suites: vec![
            suite!(
                TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
                With256,
                OF_RSA,
                Gcm::<16>
            ),
            suite!(
                TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
                With256,
                OF_CURVES,
                Gcm::<16>
            ),
            suite!(
                TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
                With384,
                OF_RSA,
                Gcm::<32>
            ),
            suite!(
                TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
                With384,
                OF_CURVES,
                Gcm::<32>
            ),
        ],
        kx_groups: vec![&P256],
        // `Serial` does that.
        signature_verification_algorithms: WebPkiSupportedAlgorithms {
            all: &[],
            mapping: &[],
        },
        secure_random: &FromDevice,
        key_provider: &NoKeys,
    }
}

/// The same with what printers of Prusa's take.
fn provider_for_prusa() -> CryptoProvider {
    CryptoProvider {
        cipher_suites: vec![
            suite!(
                TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
                With256,
                OF_CURVES,
                ChaCha
            ),
            suite!(
                TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
                With256,
                OF_CURVES,
                Gcm::<16>
            ),
        ],
        ..provider()
    }
}

/// Lets in who has a certificate for that serial number from one of the maker's authorities.
#[derive(Debug)]
struct Serial {
    number: String,
    makers: &'static [u8],
}

impl ServerCertVerifier for Serial {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        others: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let mut chain = vec![leaf.as_ref()];
        chain.extend(others.iter().map(AsRef::as_ref));
        // Printers have theirs for longer than anybody has them, and a device on a network
        // without internet may not know what day it is.
        let verdict = Anchors::new(self.makers)
            .and_then(|makers| verify_undated(&chain, &makers, Name::Common(&self.number)));
        match verdict {
            Ok(()) => Ok(ServerCertVerified::assertion()),
            Err(hs_chain::Error::WrongName) => Err(CertificateError::NotValidForName.into()),
            Err(_) => Err(CertificateError::UnknownIssuer.into()),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        leaf: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let good = Scheme::from_code_of_12(u16::from(signed.scheme))
            .zip(leaf_key(leaf).ok())
            .is_some_and(|(scheme, key)| {
                verify_signed(key, scheme, message, signed.signature()).is_ok()
            });
        match good {
            true => Ok(HandshakeSignatureValid::assertion()),
            false => Err(CertificateError::BadSignature.into()),
        }
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General("not offered".into()))
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        [OF_CURVES, OF_RSA].concat()
    }

    fn root_hint_subjects(&self) -> Option<&[DistinguishedName]> {
        None
    }
}

/// The last session with the printer, for the next connection to go on with.
#[derive(Default)]
struct Last(spin::Mutex<Option<Tls12ClientSessionValue>>);

impl fmt::Debug for Last {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Last")
    }
}

impl ClientSessionStore for Last {
    fn set_kx_hint(&self, _: ServerName<'static>, _: NamedGroup) {}
    fn kx_hint(&self, _: &ServerName<'_>) -> Option<NamedGroup> {
        None
    }
    fn set_tls12_session(&self, _: ServerName<'static>, value: Tls12ClientSessionValue) {
        *self.0.lock() = Some(value);
    }
    fn tls12_session(&self, _: &ServerName<'_>) -> Option<Tls12ClientSessionValue> {
        self.0.lock().clone()
    }
    fn remove_tls12_session(&self, _: &ServerName<'static>) {
        *self.0.lock() = None;
    }
    fn insert_tls13_ticket(&self, _: ServerName<'static>, _: Tls13ClientSessionValue) {}
    fn take_tls13_ticket(&self, _: &ServerName<'static>) -> Option<Tls13ClientSessionValue> {
        None
    }
}

/// The time is only for how old a session is, and the one there is has just been made.
#[derive(Debug)]
struct Always;

impl TimeProvider for Always {
    fn current_time(&self) -> Option<UnixTime> {
        Some(UnixTime::since_unix_epoch(Duration::from_secs(1)))
    }
}

/// Why there is no connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// It is another printer than the one with that serial number.
    Another,
    /// It has no certificate of the maker's.
    Stranger,
    /// Something else went wrong.
    Broken,
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        match error {
            Error::InvalidCertificate(CertificateError::NotValidForName) => Self::Another,
            Error::InvalidCertificate(_) => Self::Stranger,
            _ => Self::Broken,
        }
    }
}

/// What is believed of one printer: for all connections to it.
#[derive(Clone, Debug)]
pub struct Trust(Arc<ClientConfig>, ServerName<'static>);

impl Trust {
    /// The printer with that serial number, by whoever `makers` are ([`BAMBU`]). `None` if no
    /// serial number looks like that.
    pub fn new(serial: &str, makers: &'static [u8], random: Random) -> Option<Self> {
        RANDOM.call_once(|| random);
        // It goes along in the greeting, where a name of a computer would be.
        let name = ServerName::try_from(String::from(serial)).ok()?;
        let config = ClientConfig::builder_with_details(Arc::new(provider()), Arc::new(Always))
            .with_protocol_versions(&[&rustls::version::TLS12])
            .ok()?;
        let mut config = config
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Serial {
                number: serial.into(),
                makers,
            }))
            .with_no_client_auth();
        config.resumption = Resumption::store(Arc::new(Last::default()));
        Some(Self(Arc::new(config), name))
    }
}

/// What this device signs with, for one printer.
#[derive(Clone)]
struct Signs(p256::ecdsa::SigningKey);

impl fmt::Debug for Signs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Signs")
    }
}

const SIGNED: SignatureScheme = SignatureScheme::ECDSA_NISTP256_SHA256;

impl SigningKey for Signs {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn rustls::sign::Signer>> {
        let fits = offered.contains(&SIGNED);
        fits.then(|| Box::new(self.clone()) as Box<dyn rustls::sign::Signer>)
    }
    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::ECDSA
    }
}

impl rustls::sign::Signer for Signs {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        let signature: p256::ecdsa::Signature = self.0.sign(message);
        Ok(signature.to_der().as_bytes().to_vec())
    }
    fn scheme(&self) -> SignatureScheme {
        SIGNED
    }
}

#[derive(Debug)]
struct Only(Arc<CertifiedKey>);

impl ResolvesServerCert for Only {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }
}

/// What this device shows a printer that comes to it.
#[derive(Clone, Debug)]
pub struct Shown(Arc<ServerConfig>);

/// As much as one of Prusa's takes in one record.
const SMALL: usize = 1024;

impl Shown {
    /// `key`: what belongs to the certificate, which is DER. `None` if they make no sense.
    pub fn new(key: &[u8], certificate: &[u8], random: Random) -> Option<Self> {
        RANDOM.call_once(|| random);
        let key = p256::ecdsa::SigningKey::from_slice(key).ok()?;
        let certificate = CertificateDer::from(certificate.to_vec());
        let own = key.verifying_key().to_sec1_point(false);
        // It has the other half in it.
        if !leaf_key(&certificate).is_ok_and(|found| found.ends_with(own.as_bytes())) {
            return None;
        }
        let shown = CertifiedKey::new(vec![certificate], Arc::new(Signs(key)));
        let provider = Arc::new(provider_for_prusa());
        let mut config = ServerConfig::builder_with_details(provider, Arc::new(Always))
            .with_protocol_versions(&[&rustls::version::TLS12])
            .ok()?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(Only(Arc::new(shown))));
        config.max_fragment_size = Some(SMALL);
        Some(Self(Arc::new(config)))
    }
}

enum Side {
    /// To a printer.
    There(UnbufferedClientConnection),
    /// From one.
    Here(UnbufferedServerConnection),
}

/// One connection. Bytes go in and out as a network has them ([`Tls::take`], [`Tls::out`]) and
/// as they are meant ([`Tls::say`], [`Tls::heard`]).
pub struct Tls {
    side: Side,
    incoming: Vec<u8>,
    /// What waits until it can be sealed.
    plain: Vec<u8>,
    ends: bool,
    /// For the network.
    pub out: Vec<u8>,
    /// What the printer has said.
    pub heard: Vec<u8>,
    /// Both sides know each other, and what is said now is sealed.
    pub is_open: bool,
    /// The printer has said its last.
    pub is_over: bool,
}

impl fmt::Debug for Tls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Tls")
    }
}

/// The most that goes into one record, so that the other side has it soon.
const RECORD: usize = 4096;

impl Tls {
    fn with(side: Side) -> Self {
        Self {
            side,
            incoming: Vec::new(),
            plain: Vec::new(),
            ends: false,
            out: Vec::new(),
            heard: Vec::new(),
            is_open: false,
            is_over: false,
        }
    }

    /// Begins one. There is something for the network at once.
    pub fn new(trust: &Trust) -> Result<Self, Fault> {
        let connection = UnbufferedClientConnection::new(trust.0.clone(), trust.1.clone())?;
        let mut tls = Self::with(Side::There(connection));
        tls.go_on()?;
        Ok(tls)
    }

    /// Takes one that somebody else begins.
    pub fn taken(shown: &Shown) -> Result<Self, Fault> {
        let connection = UnbufferedServerConnection::new(shown.0.clone())?;
        Ok(Self::with(Side::Here(connection)))
    }

    /// Takes what came from the network.
    pub fn take(&mut self, bytes: &[u8]) -> Result<(), Fault> {
        self.incoming.extend_from_slice(bytes);
        self.go_on()
    }

    /// Says something, as soon as it can be sealed.
    pub fn say(&mut self, bytes: &[u8]) -> Result<(), Fault> {
        self.plain.extend_from_slice(bytes);
        self.go_on()
    }

    /// Says that that was all, after what still waits.
    pub fn end(&mut self) -> Result<(), Fault> {
        self.ends = true;
        self.go_on()
    }

    fn go_on(&mut self) -> Result<(), Fault> {
        let mut incoming = core::mem::take(&mut self.incoming);
        let mut done = false;
        while !done {
            // The connection is not needed for what else changes.
            let mut flow = Flow {
                plain: &mut self.plain,
                ends: &mut self.ends,
                out: &mut self.out,
                heard: &mut self.heard,
                is_open: &mut self.is_open,
                is_over: &mut self.is_over,
            };
            let (used, waits) = match &mut self.side {
                Side::There(connection) => flow.step(connection.process_tls_records(&mut incoming)),
                Side::Here(connection) => flow.step(connection.process_tls_records(&mut incoming)),
            }?;
            incoming.drain(..used);
            done = waits;
        }
        self.incoming = incoming;
        Ok(())
    }
}

/// Everything of a [`Tls`] but the connection.
struct Flow<'a> {
    plain: &'a mut Vec<u8>,
    ends: &'a mut bool,
    out: &'a mut Vec<u8>,
    heard: &'a mut Vec<u8>,
    is_open: &'a mut bool,
    is_over: &'a mut bool,
}

impl Flow<'_> {
    /// Does the next thing. Says how much of what came is used up, and whether it waits for
    /// more now.
    fn step<D>(&mut self, status: UnbufferedStatus<'_, '_, D>) -> Result<(usize, bool), Fault> {
        let mut used = status.discard;
        let mut waits = false;
        match status.state? {
            ConnectionState::ReadTraffic(mut traffic) => {
                while let Some(record) = traffic.next_record() {
                    let record = record?;
                    self.heard.extend_from_slice(record.payload);
                    used += record.discard;
                }
            }
            ConnectionState::EncodeTlsData(mut data) => {
                let at = self.out.len();
                let more = match data.encode(&mut []) {
                    Err(EncodeError::InsufficientSize(size)) => size.required_size,
                    _ => return Err(Fault::Broken),
                };
                self.out.resize(at + more, 0);
                let len = data.encode(&mut self.out[at..]);
                self.out.truncate(at + len.map_err(|_| Fault::Broken)?);
            }
            ConnectionState::TransmitTlsData(data) => data.done(),
            ConnectionState::WriteTraffic(mut traffic) => {
                *self.is_open = true;
                for piece in self.plain.chunks(RECORD) {
                    let at = self.out.len();
                    let more = match traffic.encrypt(piece, &mut []) {
                        Err(EncryptError::InsufficientSize(size)) => size.required_size,
                        _ => return Err(Fault::Broken),
                    };
                    self.out.resize(at + more, 0);
                    let len = traffic.encrypt(piece, &mut self.out[at..]);
                    self.out.truncate(at + len.map_err(|_| Fault::Broken)?);
                }
                self.plain.clear();
                if core::mem::take(self.ends) {
                    let at = self.out.len();
                    self.out.resize(at + 64, 0);
                    let len = traffic.queue_close_notify(&mut self.out[at..]);
                    self.out.truncate(at + len.map_err(|_| Fault::Broken)?);
                }
                waits = true;
            }
            ConnectionState::BlockedHandshake => waits = true,
            ConnectionState::PeerClosed | ConnectionState::Closed => {
                (*self.is_over, waits) = (true, true);
            }
            _ => return Err(Fault::Broken),
        }
        Ok((used, waits))
    }
}
