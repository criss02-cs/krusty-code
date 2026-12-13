//! Server LSP finto per i test di processo (`tests/process.rs`).
//!
//! - `initialize`: risponde con sync incrementale e la codifica chiesta
//!   (`--utf8`, altrimenti utf-16), poi chiede `workspace/configuration`;
//! - tiene il testo dei documenti applicando `didOpen`/`didChange` come un
//!   server vero e a ogni modifica pubblica una diagnostica il cui messaggio
//!   è il testo intero, con la versione;
//! - `textDocument/hover`: Markdown con la posizione ricevuta;
//! - `textDocument/definition`: la riga 20 righe più sotto nello stesso file;
//!   dalla prima riga due risultati (righe 11 e 26);
//! - la notifica `test/crash` lo fa uscire con codice 3.

use std::collections::HashMap;

use editor_lsp::jsonrpc::{self, Incoming};
use editor_lsp::transport::{FrameReader, write_frame};
use serde_json::{Value, json};
use tokio::io::{Stdout, stdin, stdout};

fn main() {
    let utf8 = std::env::args().any(|a| a == "--utf8");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(serve(utf8));
}

async fn send(out: &mut Stdout, body: Vec<u8>) {
    write_frame(out, &body).await.expect("stdout");
}

async fn serve(utf8: bool) {
    let mut reader = FrameReader::new(stdin());
    let mut out = stdout();
    let mut docs: HashMap<String, String> = HashMap::new();
    while let Ok(Some(body)) = reader.read().await {
        let Ok(msg) = Incoming::parse(&body) else {
            continue;
        };
        match msg {
            Incoming::Request { id, method, params } => {
                let result = match method.as_str() {
                    "initialize" => json!({
                        "capabilities": {
                            "positionEncoding": if utf8 { "utf-8" } else { "utf-16" },
                            "textDocumentSync": { "openClose": true, "change": 2, "save": {} },
                            "hoverProvider": true,
                            "definitionProvider": true
                        }
                    }),
                    "textDocument/hover" => json!({ "contents": {
                        "kind": "markdown",
                        "value": format!(
                            "```rust\nfn esempio(x: i32) -> bool\n```\n\nPosizione **{}** con `codice` e *corsivo*.",
                            params["position"]
                        )
                    } }),
                    "textDocument/definition" => {
                        let uri = &params["textDocument"]["uri"];
                        let line = params["position"]["line"].as_u64().unwrap_or(0);
                        let at = |line: u64| {
                            let p = json!({ "line": line, "character": 4 });
                            json!({ "uri": uri, "range": { "start": p, "end": p } })
                        };
                        if line == 0 {
                            json!([at(10), at(25)])
                        } else {
                            at(line + 20)
                        }
                    }
                    _ => Value::Null,
                };
                send(&mut out, jsonrpc::response(&id, &Ok(result))).await;
            }
            Incoming::Notification { method, params } => match method.as_str() {
                "initialized" => {
                    let params = json!({ "items": [{ "section": "fake" }] });
                    send(
                        &mut out,
                        jsonrpc::request(999, "workspace/configuration", &params),
                    )
                    .await;
                }
                "textDocument/didOpen" => {
                    let doc = &params["textDocument"];
                    let uri = doc["uri"].as_str().unwrap_or_default().to_owned();
                    let text = doc["text"].as_str().unwrap_or_default().to_owned();
                    publish(&mut out, &uri, &text, &doc["version"]).await;
                    docs.insert(uri, text);
                }
                "textDocument/didChange" => {
                    let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                    let Some(text) = docs.get_mut(uri) else {
                        continue;
                    };
                    for change in params["contentChanges"].as_array().into_iter().flatten() {
                        apply(text, change, utf8);
                    }
                    let text = text.clone();
                    publish(&mut out, uri, &text, &params["textDocument"]["version"]).await;
                }
                "exit" => std::process::exit(0),
                "test/crash" => std::process::exit(3),
                _ => {}
            },
            Incoming::Response { .. } => {}
        }
    }
}

async fn publish(out: &mut Stdout, uri: &str, text: &str, version: &Value) {
    let params = json!({
        "uri": uri,
        "version": version,
        "diagnostics": [{
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } },
            "message": text
        }]
    });
    send(
        out,
        jsonrpc::notification("textDocument/publishDiagnostics", &params),
    )
    .await;
}

fn apply(text: &mut String, change: &Value, utf8: bool) {
    let new = change["text"].as_str().unwrap_or_default();
    if change.get("range").is_none() {
        *text = new.to_owned();
        return;
    }
    let start = offset(text, &change["range"]["start"], utf8);
    let end = offset(text, &change["range"]["end"], utf8);
    text.replace_range(start..end, new);
}

fn offset(text: &str, p: &Value, utf8: bool) -> usize {
    let line = p["line"].as_u64().unwrap_or(0) as usize;
    let character = p["character"].as_u64().unwrap_or(0) as usize;
    let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
    let mut units = 0;
    for (i, c) in text[start..].char_indices() {
        if units >= character || c == '\n' {
            return start + i;
        }
        units += if utf8 { c.len_utf8() } else { c.len_utf16() };
    }
    text.len()
}
