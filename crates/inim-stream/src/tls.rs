//! TLS 1.3 as INIM uses it inside QUIC (spec §7.11 "Protocol"): both sides
//! show a bare Ed25519 key (RFC 7250), each accepts exactly the one that came
//! inside MLS, `X25519MLKEM768` is the only key exchange, and nothing is kept
//! from one connection for the next.

use std::sync::Arc;

use quinn_proto::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, aws_lc_rs as lc};
use rustls::pki_types::{CertificateDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig,
    SignatureScheme,
};

use crate::key::{KeyRefused, PublicKey, StreamKey};

/// The one application protocol. Another version of the stream plane gets
/// another name.
pub const ALPN: &[u8] = b"inim/1";

/// What the client is told to call the server; it is not sent and nobody
/// looks at it.
pub(crate) const NAME: &str = "inim";

/// Accepts exactly one key.
#[derive(Debug)]
struct Pinned {
    spki: Vec<u8>,
    algs: WebPkiSupportedAlgorithms,
}

impl Pinned {
    fn check(&self, shown: &CertificateDer<'_>, more: usize) -> Result<(), Error> {
        if more == 0 && shown.as_ref() == self.spki {
            Ok(())
        } else {
            Err(CertificateError::ApplicationVerificationFailure.into())
        }
    }

    fn signed(
        &self,
        message: &[u8],
        shown: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let spki = SubjectPublicKeyInfoDer::from(shown.as_ref());
        rustls::crypto::verify_tls13_signature_with_raw_key(message, &spki, dss, &self.algs)
    }
}

/// There is no TLS 1.2 here to verify anything of.
fn never() -> Result<HandshakeSignatureValid, Error> {
    Err(Error::General("TLS 1.3 only".into()))
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        shown: &CertificateDer<'_>,
        more: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.check(shown, more.len())
            .map(|()| ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _shown: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        never()
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        shown: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.signed(message, shown, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ClientCertVerifier for Pinned {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        shown: &CertificateDer<'_>,
        more: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.check(shown, more.len())
            .map(|()| ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _shown: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        never()
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        shown: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.signed(message, shown, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// One key exchange. A peer that offers anything else is refused, and since
/// nothing else is there, no message on the way can make the two settle for
/// less.
fn provider() -> Arc<CryptoProvider> {
    Arc::new(CryptoProvider {
        kx_groups: vec![lc::kx_group::X25519MLKEM768],
        cipher_suites: vec![
            lc::cipher_suite::TLS13_AES_128_GCM_SHA256,
            lc::cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
        ],
        ..lc::default_provider()
    })
}

fn pinned(peer: &PublicKey, p: &CryptoProvider) -> Arc<Pinned> {
    Arc::new(Pinned {
        spki: peer.spki(),
        algs: p.signature_verification_algorithms,
    })
}

fn server_config(me: &StreamKey, peer: &PublicKey) -> Result<ServerConfig, KeyRefused> {
    let p = provider();
    let shown = rustls::server::AlwaysResolvesServerRawPublicKeys::new(me.certified()?);
    let mut c = ServerConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| KeyRefused)?
        .with_client_cert_verifier(pinned(peer, &p))
        .with_cert_resolver(Arc::new(shown));
    c.alpn_protocols = vec![ALPN.to_vec()];
    c.send_tls13_tickets = 0;
    c.max_early_data_size = 0;
    Ok(c)
}

fn client_config(me: &StreamKey, peer: &PublicKey) -> Result<ClientConfig, KeyRefused> {
    let p = provider();
    let shown = rustls::client::AlwaysResolvesClientRawPublicKeys::new(me.certified()?);
    let mut c = ClientConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| KeyRefused)?
        .dangerous()
        .with_custom_certificate_verifier(pinned(peer, &p))
        .with_client_cert_resolver(Arc::new(shown));
    c.alpn_protocols = vec![ALPN.to_vec()];
    c.resumption = rustls::client::Resumption::disabled();
    c.enable_early_data = false;
    c.enable_sni = false;
    Ok(c)
}

/// For answering the contact's connections.
pub(crate) fn server(
    me: &StreamKey,
    peer: &PublicKey,
) -> Result<Arc<QuicServerConfig>, KeyRefused> {
    let c = QuicServerConfig::try_from(server_config(me, peer)?).map_err(|_| KeyRefused)?;
    Ok(Arc::new(c))
}

/// For starting one.
pub(crate) fn client(
    me: &StreamKey,
    peer: &PublicKey,
) -> Result<Arc<QuicClientConfig>, KeyRefused> {
    let c = QuicClientConfig::try_from(client_config(me, peer)?).map_err(|_| KeyRefused)?;
    Ok(Arc::new(c))
}

#[cfg(test)]
mod tests {
    use rustls::NamedGroup;
    use rustls::quic::{ClientConnection, Connection, KeyChange, ServerConnection, Space, Version};

    use super::*;

    fn key(n: u8) -> StreamKey {
        StreamKey::from_seed([n; 32]).expect("key")
    }

    /// The handshake in memory: the group both chose, the ALPN, the size of
    /// the client's first flight, and what the server says when all is done.
    fn handshake(
        c: ClientConfig,
        s: ServerConfig,
    ) -> Result<(NamedGroup, Vec<u8>, usize, usize), Error> {
        let params = vec![0u8; 80]; // about what quinn's transport parameters take
        let name = ServerName::try_from(NAME).expect("name");
        let mut c: Connection =
            ClientConnection::new(Arc::new(c), Version::V1, name, params.clone())?.into();
        let mut s: Connection = ServerConnection::new(Arc::new(s), Version::V1, params)?.into();
        let (mut first, mut last) = (0, 0);
        let mut space = [Space::Initial, Space::Initial];
        for i in 0..8 {
            for up in [true, false] {
                loop {
                    let mut b = vec![];
                    let k = if up {
                        c.write_hs(&mut b)
                    } else {
                        s.write_hs(&mut b)
                    };
                    if i == 0 && up {
                        first += b.len();
                    }
                    let at = &mut space[usize::from(up)];
                    if !up && *at == Space::ApplicationData {
                        last += b.len();
                    }
                    if !b.is_empty() {
                        if up {
                            s.read_hs_in_space(&b, *at)?;
                        } else {
                            c.read_hs_in_space(&b, *at)?;
                        }
                    }
                    match k {
                        Some(KeyChange::Handshake { .. }) => *at = Space::Handshake,
                        Some(KeyChange::OneRtt { .. }) => *at = Space::ApplicationData,
                        None if b.is_empty() => break,
                        None => {}
                    }
                }
            }
        }
        if c.is_handshaking() || s.is_handshaking() {
            return Err(Error::General("not finished".into()));
        }
        let group = c.negotiated_key_exchange_group().expect("group").name();
        let alpn = c.alpn_protocol().expect("alpn").to_vec();
        Ok((group, alpn, first, last))
    }

    fn pair() -> (ClientConfig, ServerConfig) {
        let (a, b) = (key(1), key(2));
        (
            client_config(&a, &b.public()).expect("client"),
            server_config(&b, &a.public()).expect("server"),
        )
    }

    /// A Destination that has not spoken with ours before takes one New
    /// Session in 200 ms, so the first flight has to fit one packet: 1773
    /// bytes less what QUIC adds.
    #[test]
    fn post_quantum_in_one_packet() {
        let (c, s) = pair();
        let (group, alpn, first, last) = handshake(c, s).expect("handshake");
        assert_eq!(group, NamedGroup::X25519MLKEM768);
        assert_eq!(alpn, b"inim/1");
        assert!(first < 1700, "a first flight of {first} bytes");
        assert_eq!(last, 0, "no ticket for another time");
    }

    #[test]
    fn only_the_key_from_mls_passes() {
        let (a, b, x) = (key(1), key(2), key(3));
        let run = |c: &StreamKey, to: &StreamKey, s: &StreamKey, of: &StreamKey| {
            handshake(
                client_config(c, &to.public()).expect("client"),
                server_config(s, &of.public()).expect("server"),
            )
        };
        assert!(run(&a, &b, &b, &a).is_ok());
        assert!(run(&x, &b, &b, &a).is_err(), "somebody else calls");
        assert!(run(&a, &b, &x, &a).is_err(), "somebody else answers");
        // a node must not take its own key for the contact's
        assert!(run(&b, &b, &b, &a).is_err(), "called with the own key");
    }

    #[test]
    fn no_other_key_exchange() {
        for up in [true, false] {
            let (mut c, mut s) = pair();
            let old = Arc::new(CryptoProvider {
                kx_groups: vec![lc::kx_group::X25519],
                ..lc::default_provider()
            });
            let (a, b) = (key(1), key(2));
            if up {
                let shown = rustls::client::AlwaysResolvesClientRawPublicKeys::new(
                    a.certified().expect("key"),
                );
                c = ClientConfig::builder_with_provider(old.clone())
                    .with_protocol_versions(&[&rustls::version::TLS13])
                    .expect("tls")
                    .dangerous()
                    .with_custom_certificate_verifier(pinned(&b.public(), &old))
                    .with_client_cert_resolver(Arc::new(shown));
                c.alpn_protocols = vec![ALPN.to_vec()];
            } else {
                let shown = rustls::server::AlwaysResolvesServerRawPublicKeys::new(
                    b.certified().expect("key"),
                );
                s = ServerConfig::builder_with_provider(old.clone())
                    .with_protocol_versions(&[&rustls::version::TLS13])
                    .expect("tls")
                    .with_client_cert_verifier(pinned(&a.public(), &old))
                    .with_cert_resolver(Arc::new(shown));
                s.alpn_protocols = vec![ALPN.to_vec()];
            }
            assert!(handshake(c, s).is_err(), "X25519 alone, client: {up}");
        }
    }

    #[test]
    fn no_other_protocol() {
        let (mut c, s) = pair();
        c.alpn_protocols = vec![b"inim/2".to_vec()];
        assert!(handshake(c, s).is_err());
    }
}
