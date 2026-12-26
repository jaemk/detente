//! Reaching GitHub through a proxy that re-signs TLS with its own certificate authority, as
//! corporate proxies do. Linux only: `SSL_CERT_FILE` stands in for installing the authority in
//! the system store.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::Arc;

use detente_core::github::{Connection, RestMethod};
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

/// Answers one `CONNECT` to `host`, then one request inside it with `answer`, returning the
/// request's head.
fn serve(
    listener: &TcpListener,
    tls: &Arc<rustls::ServerConfig>,
    host: &str,
    answer: &str,
) -> std::io::Result<Vec<String>> {
    let (mut socket, _) = listener.accept()?;
    let connect = head(&mut BufReader::new(socket.try_clone()?))?;
    assert!(
        connect[0].starts_with(&format!("connect {host}:443")),
        "{connect:?}"
    );
    socket.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;

    let session = rustls::ServerConnection::new(tls.clone()).map_err(std::io::Error::other)?;
    let mut stream = BufReader::new(rustls::StreamOwned::new(session, socket));
    let request = head(&mut stream)?;
    let length = request
        .iter()
        .find_map(|line| line.strip_prefix("content-length: "))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    stream.read_exact(&mut vec![0; length])?;

    let stream = stream.get_mut();
    stream.write_all(answer.as_bytes())?;
    stream.flush()?;
    Ok(request)
}

/// A response with `status`, `headers` (each ending in a line break), and `body`.
fn response(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{headers}connection: close\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// Set in the copy of this test that makes the request: the environment is read by the
/// client, and a test cannot change its own without `unsafe`.
const CLIENT: &str = "DETENTE_PROXY_TEST_CLIENT";

/// Runs `test` again as the client of a proxy at the address returned, which `serve` answers
/// with a certificate for `hosts` from an authority the client's system trusts.
fn through_proxy(
    test: &str,
    hosts: &[&str],
    serve: impl Fn(&TcpListener, &Arc<rustls::ServerConfig>) + Send + 'static,
) {
    let mut params = CertificateParams::new(Vec::new()).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_key = KeyPair::generate().unwrap();
    let ca = params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(params, ca_key);
    let key = KeyPair::generate().unwrap();
    let hosts: Vec<String> = hosts.iter().map(|h| (*h).to_owned()).collect();
    let leaf = CertificateParams::new(hosts)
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
    let tls = Arc::new(tls);
    let server = std::thread::spawn(move || serve(&listener, &tls));

    let mut client = Command::new(std::env::current_exe().unwrap());
    client
        .args(["--exact", test])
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
    server.join().unwrap();
}

#[test]
fn a_certificate_authority_the_system_trusts_is_accepted() {
    if std::env::var_os(CLIENT).is_some() {
        let mut send = detente_core::github::http("token".into());
        assert_eq!(send(json!({})), Ok(json!({ "data": { "ok": true } })));
        return;
    }
    through_proxy(
        "a_certificate_authority_the_system_trusts_is_accepted",
        &["api.github.com"],
        |listener, tls| {
            let body = r#"{"data":{"ok":true}}"#;
            let ok = response("200 OK", "content-type: application/json\r\n", body);
            serve(listener, tls, "api.github.com", &ok).unwrap();
        },
    );
}

#[test]
fn a_rest_delete_sends_its_body() {
    if std::env::var_os(CLIENT).is_some() {
        let connection = Connection::with_token(|_| Ok("secret".into()));
        let mut client = connection.client("github.com").unwrap();
        let body = json!({ "reviewers": ["bob"] });
        let path = "/repos/o/r/pulls/7/requested_reviewers";
        let done = client.rest(RestMethod::DeleteOf(body), path);
        assert_eq!(done.as_deref(), Ok(b"{}".as_slice()));
        return;
    }
    through_proxy(
        "a_rest_delete_sends_its_body",
        &["api.github.com"],
        |listener, tls| {
            let done = response("200 OK", "", "{}");
            let asked = serve(listener, tls, "api.github.com", &done).unwrap();
            assert!(asked[0].starts_with("delete /repos/o/r/pulls/7/requested_reviewers "));
            let length = asked
                .iter()
                .find_map(|l| l.strip_prefix("content-length: "));
            assert!(length.is_some_and(|length| length != "0"), "{asked:?}");
        },
    );
}

#[test]
fn a_rest_redirect_is_followed_without_the_token() {
    if std::env::var_os(CLIENT).is_some() {
        let connection = Connection::with_token(|_| Ok("secret".into()));
        let mut client = connection.client("github.com").unwrap();
        let log = client.rest(RestMethod::Get, "/repos/o/r/actions/jobs/1/logs");
        assert_eq!(log.as_deref(), Ok(b"the log".as_slice()));
        let again = client.rest(RestMethod::Post(None), "/repos/o/r/actions/runs/2/rerun");
        let refused = "GitHub answered 403 Forbidden: Resource not accessible";
        assert_eq!(again, Err(refused.into()));
        return;
    }
    through_proxy(
        "a_rest_redirect_is_followed_without_the_token",
        &["api.github.com", "logs.example.com"],
        |listener, tls| {
            let there = "location: https://logs.example.com/1\r\n";
            let moved = response("302 Found", there, "");
            let asked = serve(listener, tls, "api.github.com", &moved).unwrap();
            assert!(asked[0].starts_with("get /repos/o/r/actions/jobs/1/logs "));
            assert!(asked.iter().any(|l| l == "authorization: bearer secret"));
            let log = response("200 OK", "", "the log");
            let followed = serve(listener, tls, "logs.example.com", &log).unwrap();
            assert!(
                !followed.iter().any(|l| l.contains("secret")),
                "{followed:?}"
            );
            let body = r#"{"message":"Resource not accessible"}"#;
            let no = response("403 Forbidden", "", body);
            let asked = serve(listener, tls, "api.github.com", &no).unwrap();
            assert!(asked[0].starts_with("post /repos/o/r/actions/runs/2/rerun "));
        },
    );
}
