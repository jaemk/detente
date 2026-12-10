//! Reaching GitHub through a proxy that re-signs TLS with its own certificate authority, as
//! corporate proxies do. Linux only: `SSL_CERT_FILE` stands in for installing the authority in
//! the system store.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::Arc;

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::json;

/// The lines up to the blank one ending a request's head.
fn head(from: &mut impl BufRead) -> std::io::Result<Vec<String>> {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if from.read_line(&mut line)? == 0 || line == "\r\n" {
            return Ok(lines);
        }
        lines.push(line.trim().to_ascii_lowercase());
    }
}

/// Answers one `CONNECT`, then one request inside it as `api.github.com`.
fn serve(listener: TcpListener, tls: rustls::ServerConfig) -> std::io::Result<()> {
    let (mut socket, _) = listener.accept()?;
    let connect = head(&mut BufReader::new(socket.try_clone()?))?;
    assert!(connect[0].starts_with("connect api.github.com:443"));
    socket.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;

    let session = rustls::ServerConnection::new(Arc::new(tls)).map_err(std::io::Error::other)?;
    let mut stream = BufReader::new(rustls::StreamOwned::new(session, socket));
    let request = head(&mut stream)?;
    let length = request
        .iter()
        .find_map(|line| line.strip_prefix("content-length: "))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    stream.read_exact(&mut vec![0; length])?;

    let body = r#"{"data":{"ok":true}}"#;
    let stream = stream.get_mut();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

/// Set in the copy of this test that makes the request: the environment is read by the
/// client, and a test cannot change its own without `unsafe`.
const CLIENT: &str = "DETENTE_PROXY_TEST_CLIENT";

#[test]
fn a_certificate_authority_the_system_trusts_is_accepted() {
    if std::env::var_os(CLIENT).is_some() {
        let mut send = detente_core::github::http("token".into());
        assert_eq!(send(json!({})), Ok(json!({ "data": { "ok": true } })));
        return;
    }
    let mut params = CertificateParams::new(Vec::new()).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_key = KeyPair::generate().unwrap();
    let ca = params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(params, ca_key);
    let key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec!["api.github.com".into()])
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();

    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(leaf.der().to_vec())],
            PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
        .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let roots = dir.path().join("ca.pem");
    std::fs::write(&roots, ca.pem()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || serve(listener, tls));

    let mut client = Command::new(std::env::current_exe().unwrap());
    client
        .arg("a_certificate_authority_the_system_trusts_is_accepted")
        .env(CLIENT, "1")
        .env("HTTPS_PROXY", proxy)
        .env("SSL_CERT_FILE", &roots);
    for name in [
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
        "SSL_CERT_DIR",
    ] {
        client.env_remove(name);
    }
    let output = client.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    server.join().unwrap().unwrap();
}
