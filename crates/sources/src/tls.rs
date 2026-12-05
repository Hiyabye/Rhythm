//! Complete a known missing server chain without adding certificate trust anchors.
use base64::{engine::general_purpose::STANDARD, Engine};
use rustls::{
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        WebPkiServerVerifier,
    },
    pki_types::{CertificateDer, ServerName, UnixTime},
    ClientConfig, ConfigBuilder, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
    WantsVerifier,
};
use std::sync::Arc;

const INTERMEDIATES: &str = include_str!("certificates/sogang-intermediates.pem");

#[derive(Debug)]
struct ChainCompletion {
    standard: Arc<WebPkiServerVerifier>,
    supplemental: Vec<CertificateDer<'static>>,
}

/// Hosts that serve their leaf without the Sectigo OV R36 intermediate. The
/// continuing-education and admission sites (#80 step 4) were observed doing
/// so on 2026-11-24 with the same `*.sogang.ac.kr` leaf.
const COMPLETED_HOSTS: [&str; 6] = [
    "www.sogang.ac.kr",
    "new-cms.sogang.ac.kr",
    "eclass.sogang.ac.kr",
    "scec.sogang.ac.kr",
    "klec.sogang.ac.kr",
    "admission.sogang.ac.kr",
];

impl ServerCertVerifier for ChainCompletion {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        // These exact hosts currently omit their intermediate. No other host, and
        // no wildcard or suffix match, receives the supplemental candidates.
        if matches!(
            server_name,
            ServerName::DnsName(name)
                if COMPLETED_HOSTS.contains(&name.as_ref())
        ) {
            let mut chain = intermediates.to_vec();
            for certificate in &self.supplemental {
                if !chain.contains(certificate) {
                    chain.push(certificate.clone());
                }
            }
            // These are untrusted chain candidates, never roots. WebPKI still checks
            // signatures, constraints, validity, hostname, and the Mozilla trust path.
            self.standard
                .verify_server_cert(end_entity, &chain, server_name, ocsp_response, now)
        } else {
            self.standard.verify_server_cert(
                end_entity,
                intermediates,
                server_name,
                ocsp_response,
                now,
            )
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.standard
            .verify_tls12_signature(message, cert, signature)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.standard
            .verify_tls13_signature(message, cert, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.standard.supported_verify_schemes()
    }
}

fn roots() -> RootCertStore {
    RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
}

fn verifier() -> Result<Arc<ChainCompletion>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let standard = WebPkiServerVerifier::builder_with_provider(Arc::new(roots()), provider)
        .build()
        .map_err(|_| "HTTPS 인증서 검증을 준비하지 못했습니다.".to_string())?;
    let supplemental = decode_pem(INTERMEDIATES)?;
    if supplemental.len() != 2 {
        return Err("학교 서버의 중간 인증서 구성을 확인해 주세요.".into());
    }
    Ok(Arc::new(ChainCompletion {
        standard,
        supplemental,
    }))
}

fn builder() -> Result<ConfigBuilder<ClientConfig, WantsVerifier>, String> {
    ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|_| "안전한 TLS 프로토콜을 준비하지 못했습니다.".to_string())
}

/// The TLS setup of the school transport and the eClass client. Reqwest must
/// use this exact rustls version's ClientConfig. No global crypto provider,
/// operating-system store, or application-wide trust setting is changed.
pub fn config() -> Result<ClientConfig, String> {
    Ok(builder()?
        .dangerous()
        .with_custom_certificate_verifier(verifier()?)
        .with_no_client_auth())
}

fn public_verifier() -> Result<Arc<WebPkiServerVerifier>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    WebPkiServerVerifier::builder_with_provider(Arc::new(roots()), provider)
        .build()
        .map_err(|_| "HTTPS 인증서 검증을 준비하지 못했습니다.".to_string())
}

/// The TLS setup of every Rustls client that reaches a public service instead
/// of a school host: the feed, model downloads, the updater, R2 and Workers AI.
/// It is what reqwest 0.12's built-in `rustls-tls` config was: the ring
/// provider, TLS 1.3 and 1.2, Mozilla's roots (`webpki_roots`, without the
/// school chain completion) under the standard WebPKI verifier, no client
/// certificate, SNI on and `http/1.1` as the only ALPN protocol. Reqwest 0.13
/// would otherwise take the process-wide crypto provider, which Rhythm never
/// installs (building the client would panic), and verify with the operating
/// system's trust store, so every such client passes this config instead.
pub fn public_config() -> Result<ClientConfig, String> {
    let mut config = builder()?
        .with_webpki_verifier(public_verifier()?)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

pub(crate) fn decode_pem(pem: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    if pem.len() > 32 * 1024 {
        return Err("중간 인증서 파일이 너무 큽니다.".into());
    }
    let mut certificates = Vec::new();
    let mut rest = pem.trim();
    while !rest.is_empty() {
        let body = rest
            .strip_prefix("-----BEGIN CERTIFICATE-----")
            .ok_or("중간 인증서 형식이 올바르지 않습니다.")?;
        let (body, remaining) = body
            .split_once("-----END CERTIFICATE-----")
            .ok_or("중간 인증서가 완전하지 않습니다.")?;
        let encoded: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        let der = STANDARD
            .decode(encoded)
            .map_err(|_| "중간 인증서 인코딩이 올바르지 않습니다.".to_string())?;
        if der.is_empty() || certificates.len() >= 8 {
            return Err("중간 인증서 구성이 올바르지 않습니다.".into());
        }
        certificates.push(CertificateDer::from(der));
        rest = remaining.trim();
    }
    Ok(certificates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::time::Duration;

    fn leaf() -> CertificateDer<'static> {
        decode_pem(include_str!("certificates/www-leaf-test.pem"))
            .unwrap()
            .remove(0)
    }
    fn valid_time() -> UnixTime {
        // Fixed inside the fixture leaf's 2026-08-13 to 2027-02-27 validity window.
        UnixTime::since_unix_epoch(Duration::from_secs(1_792_800_000))
    }

    #[test]
    fn pinned_intermediates_do_not_expand_mozilla_roots() {
        let certificates = decode_pem(INTERMEDIATES).unwrap();
        let expected = [
            "6542d176bed50f193c0ce297ae44ecd8a0a86bec2ede682769344059b4e78530",
            "b5286796dadf16521de41772ab2fdb5818729971b5274721146c6e8172befe07",
        ];
        assert_eq!(certificates.len(), expected.len());
        for (certificate, fingerprint) in certificates.iter().zip(expected) {
            assert_eq!(
                Sha256::digest(certificate.as_ref())
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>(),
                fingerprint
            );
        }
        assert_eq!(roots().roots, webpki_roots::TLS_SERVER_ROOTS);
        assert!(config().is_ok());
    }

    #[test]
    fn missing_chain_is_completed_only_for_exact_university_host() {
        let verifier = verifier().unwrap();
        let name = ServerName::try_from("www.sogang.ac.kr").unwrap();
        assert!(verifier
            .standard
            .verify_server_cert(&leaf(), &[], &name, &[], valid_time())
            .is_err());
        assert!(verifier
            .verify_server_cert(&leaf(), &[], &name, &[], valid_time())
            .is_ok());
        let dormitory = ServerName::try_from("new-cms.sogang.ac.kr").unwrap();
        assert!(verifier
            .verify_server_cert(&leaf(), &[], &dormitory, &[], valid_time())
            .is_ok());
        for host in [
            "scec.sogang.ac.kr",
            "klec.sogang.ac.kr",
            "admission.sogang.ac.kr",
        ] {
            let name = ServerName::try_from(host).unwrap();
            assert!(verifier
                .verify_server_cert(&leaf(), &[], &name, &[], valid_time())
                .is_ok());
        }
        // The wildcard leaf also covers computing, but no chain is supplied for it.
        let other = ServerName::try_from("computing.sogang.ac.kr").unwrap();
        assert!(verifier
            .verify_server_cert(&leaf(), &[], &other, &[], valid_time())
            .is_err());
        assert!(verifier
            .verify_server_cert(&leaf(), &verifier.supplemental, &other, &[], valid_time())
            .is_ok());
    }

    #[test]
    fn hostname_expiry_encoding_and_tampered_signatures_still_fail() {
        let verifier = verifier().unwrap();
        let name = ServerName::try_from("www.sogang.ac.kr").unwrap();
        let wrong = ServerName::try_from("wrong.example").unwrap();
        assert!(verifier
            .verify_server_cert(&leaf(), &verifier.supplemental, &wrong, &[], valid_time())
            .is_err());
        let expired = UnixTime::since_unix_epoch(Duration::from_secs(1_893_456_000));
        assert!(verifier
            .verify_server_cert(&leaf(), &[], &name, &[], expired)
            .is_err());
        assert!(verifier
            .verify_server_cert(
                &CertificateDer::from(vec![1, 2, 3]),
                &[],
                &name,
                &[],
                valid_time()
            )
            .is_err());
        let mut tampered = leaf().as_ref().to_vec();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(verifier
            .verify_server_cert(
                &CertificateDer::from(tampered),
                &[],
                &name,
                &[],
                valid_time()
            )
            .is_err());
    }

    #[test]
    fn public_config_is_ring_with_mozilla_roots_and_no_chain_completion() {
        use rustls::crypto::CryptoProvider;
        let config = public_config().unwrap();
        let ring = rustls::crypto::ring::default_provider();
        let suites = |provider: &CryptoProvider| {
            provider
                .cipher_suites
                .iter()
                .map(|suite| suite.suite())
                .collect::<Vec<_>>()
        };
        let groups = |provider: &CryptoProvider| {
            provider
                .kx_groups
                .iter()
                .map(|group| group.name())
                .collect::<Vec<_>>()
        };
        assert_eq!(suites(config.crypto_provider()), suites(&ring));
        assert_eq!(groups(config.crypto_provider()), groups(&ring));
        assert_eq!(config.alpn_protocols, [b"http/1.1".to_vec()]);
        assert!(config.enable_sni);
        assert!(!config.enable_early_data);

        let verifier = public_verifier().unwrap();
        let supplemental = decode_pem(INTERMEDIATES).unwrap();
        let name = ServerName::try_from("www.sogang.ac.kr").unwrap();
        // A complete chain from the server still reaches a Mozilla root...
        assert!(verifier
            .verify_server_cert(&leaf(), &supplemental, &name, &[], valid_time())
            .is_ok());
        // ...but no host, not even a school host, gets the bundled intermediates.
        assert!(verifier
            .verify_server_cert(&leaf(), &[], &name, &[], valid_time())
            .is_err());
        let wrong = ServerName::try_from("wrong.example").unwrap();
        assert!(verifier
            .verify_server_cert(&leaf(), &supplemental, &wrong, &[], valid_time())
            .is_err());
    }

    #[tokio::test]
    #[ignore = "bounded live check; requires university network access"]
    async fn live_main_api_uses_verified_completed_chain() {
        use crate::transport::{Access, Client, Fetch};
        use std::sync::atomic::AtomicBool;
        let url = url::Url::parse("https://www.sogang.ac.kr/api/api/v1/mainKo/BbsData?pkId=551637")
            .unwrap();
        let response = Client::new("Rhythm-test")
            .unwrap()
            .get(
                &url,
                None,
                1024 * 1024,
                &AtomicBool::new(false),
                Access::Source,
            )
            .await
            .unwrap();
        let Fetch::Body { bytes, .. } = response else {
            panic!("expected JSON document")
        };
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["data"]["pkId"], 551637);
        assert!(value["data"]["content"]
            .as_str()
            .unwrap()
            .contains("강의평가"));
    }
}
