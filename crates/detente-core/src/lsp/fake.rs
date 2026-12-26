//! A language server in the test's process, for tests of what uses [`Client`] (feature
//! `test-support`).

use std::io::{BufReader, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Client, read_message};

/// The messages a fake server received, in order.
#[derive(Clone, Default)]
pub struct Received(Arc<Mutex<Vec<Value>>>);

impl Received {
    /// Every message received.
    pub fn all(&self) -> Vec<Value> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The messages received with `method`.
    pub fn method(&self, method: &str) -> Vec<Value> {
        self.all()
            .into_iter()
            .filter(|m| m.get("method").and_then(Value::as_str) == Some(method))
            .collect()
    }
}

/// Connects a client for the work tree at `root` to a fake server on pipes, its positions in
/// `encoding` (`utf-8` or `utf-16`). The fake answers `initialize` (with what `answer` gives
/// for it, when that names `capabilities`), asks the client for its
/// configuration once initialized, and answers other requests with `answer` given the method
/// and parameters: with an `error` when that names one, or not at all when it gives `None`.
/// `exit` or a closed pipe ends it. It gives `answer` the client's notifications too: an answer
/// to one that names a `method` is sent as a notification of the server's
/// (`publishDiagnostics`).
pub fn client(
    root: &Path,
    encoding: &'static str,
    answer: impl Fn(&str, &Value) -> Option<Value> + Send + 'static,
) -> Result<(Client, Received), String> {
    configured(root, encoding, &Value::Null, answer)
}

/// [`client`], configured with `settings`.
pub fn configured(
    root: &Path,
    encoding: &'static str,
    settings: &Value,
    answer: impl Fn(&str, &Value) -> Option<Value> + Send + 'static,
) -> Result<(Client, Received), String> {
    let (client_reads, server_writes) = std::io::pipe().map_err(|e| e.to_string())?;
    let (server_reads, client_writes) = std::io::pipe().map_err(|e| e.to_string())?;
    let received = Received::default();
    let log = received.0.clone();
    std::thread::Builder::new()
        .name("lsp-fake".into())
        .spawn(move || {
            let mut reader = BufReader::new(server_reads);
            let mut writer = server_writes;
            let mut send = |message: Value| {
                let body = message.to_string();
                let _ = write!(writer, "Content-Length: {}\r\n\r\n{body}", body.len());
                let _ = writer.flush();
            };
            while let Some(message) = read_message(&mut reader) {
                log.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(message.clone());
                let method = message.get("method").and_then(Value::as_str).unwrap_or("");
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                match (method, message.get("id").cloned()) {
                    ("exit", _) => break,
                    ("initialize", Some(id)) => {
                        let result = answer(method, &params)
                            .filter(|result| result.get("capabilities").is_some())
                            .unwrap_or_else(|| {
                                json!({"capabilities": {
                                    "positionEncoding": encoding,
                                    "implementationProvider": true,
                                    "typeDefinitionProvider": true,
                                    "callHierarchyProvider": true,
                                }})
                            });
                        send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
                    }
                    ("initialized", None) => send(json!({
                        "jsonrpc": "2.0", "id": "config", "method": "workspace/configuration",
                        "params": {"items": [{"section": "a"}, {"section": "b"}]},
                    })),
                    ("shutdown", Some(id)) => {
                        send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
                    }
                    (method, Some(id)) if !method.is_empty() => {
                        if let Some(result) = answer(method, &params) {
                            send(match result.get("error") {
                                Some(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
                                None => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                            });
                        }
                    }
                    (method, None) if !method.is_empty() => {
                        if let Some(mut notification) = answer(method, &params)
                            && notification.get("method").is_some()
                        {
                            notification["jsonrpc"] = json!("2.0");
                            send(notification);
                        }
                    }
                    _ => {}
                }
            }
        })
        .map_err(|e| e.to_string())?;
    let client = Client::connect(
        client_reads,
        client_writes,
        root,
        settings.clone(),
        None,
        Duration::from_secs(5),
    )?;
    Ok((client, received))
}
