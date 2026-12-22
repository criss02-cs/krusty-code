//! Server LSP finto per i test di processo (`tests/process.rs`) e per
//! provare l'app a mano senza un server vero.
//!
//! - `initialize`: sync incrementale e la codifica chiesta (`--utf8`,
//!   altrimenti utf-16), poi chiede `workspace/configuration`;
//! - tiene il testo dei documenti applicando `didOpen`/`didChange` come un
//!   server vero e a ogni modifica pubblica una diagnostica il cui messaggio
//!   è il testo intero, con la versione;
//! - `textDocument/hover`: Markdown con la posizione ricevuta;
//! - `textDocument/definition`: la riga 20 righe più sotto nello stesso file;
//!   dalla prima riga due risultati (righe 11 e 26);
//! - `textDocument/completion` (trigger `.`): voci fisse (vedi [`completion`]),
//!   documentazione solo con `completionItem/resolve`;
//! - `textDocument/signatureHelp` (trigger `(` `,`): una firma a tre
//!   parametri dentro una parentesi aperta sulla riga, altrimenti `null`;
//! - `textDocument/formatting`: toglie gli spazi a fine riga e trasforma le
//!   tabulazioni iniziali in 4 spazi;
//! - `documentSymbol`, `workspace/symbol`: le righe che iniziano con `fn `;
//! - `textDocument/references`, `prepareRename`, `rename`: le occorrenze
//!   della parola (intera) nei documenti aperti e, per il rename, anche nei
//!   file `.rs` della radice non aperti (`documentChanges` con le versioni;
//!   `--changes` usa `changes`);
//! - `textDocument/documentHighlight`: le occorrenze nel documento;
//! - `textDocument/inlayHint`: `: tipo` dopo il nome di ogni `let <nome>` e
//!   `primo: ` dopo ogni `esempio(`;
//! - `textDocument/semanticTokens/full`: ogni `let` è una parola chiave, ogni
//!   `esempio` una funzione;
//! - `textDocument/codeAction`: vedi [`Server::code_actions`]; il comando
//!   `fake.prepend` chiede `workspace/applyEdit` e pubblica come diagnostica
//!   la risposta (`applied <bool>`);
//! - con `--watch` registra un watcher per `**/*.txt` (solo creazione e
//!   cancellazione) e per ogni `didChangeWatchedFiles` pubblica una
//!   diagnostica sul file con messaggio `watched <tipo>`;
//! - la notifica `test/crash` lo fa uscire con codice 3.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use editor_lsp::jsonrpc::{self, Incoming};
use editor_lsp::lsp_types::Uri;
use editor_lsp::transport::{FrameReader, write_frame};
use editor_lsp::uri;
use serde_json::{Value, json};
use tokio::io::{Stdout, stdin, stdout};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opts = Opts {
        utf8: args.iter().any(|a| a == "--utf8"),
        changes: args.iter().any(|a| a == "--changes"),
        watch: args.iter().any(|a| a == "--watch"),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(serve(opts));
}

#[derive(Clone, Copy)]
struct Opts {
    utf8: bool,
    /// Rename answers with `changes` instead of `documentChanges`.
    changes: bool,
    /// Registers a file watcher after `initialized`.
    watch: bool,
}

struct Doc {
    text: String,
    version: i64,
}

struct Server {
    opts: Opts,
    docs: HashMap<String, Doc>,
    root: Option<PathBuf>,
    /// Completion requests so far (shown in an item, to see re-requests).
    completions: u64,
    /// `initializationOptions`, the last `didChangeConfiguration` and the
    /// last answer to `workspace/configuration` (`test/settings`).
    settings: [Value; 3],
}

async fn send(out: &mut Stdout, body: Vec<u8>) {
    write_frame(out, &body).await.expect("stdout");
}

async fn serve(opts: Opts) {
    let mut reader = FrameReader::new(stdin());
    let mut out = stdout();
    let mut server = Server {
        opts,
        docs: HashMap::new(),
        root: None,
        completions: 0,
        settings: [Value::Null, Value::Null, Value::Null],
    };
    while let Ok(Some(body)) = reader.read().await {
        let Ok(msg) = Incoming::parse(&body) else {
            continue;
        };
        match msg {
            Incoming::Request { id, method, params } => {
                if method == "workspace/executeCommand" {
                    // Sent before the answer, as typescript-language-server.
                    let edit = prepend(&params["arguments"][0]);
                    let params = json!({ "edit": edit });
                    send(
                        &mut out,
                        jsonrpc::request(APPLY_EDIT, "workspace/applyEdit", &params),
                    )
                    .await;
                }
                if method == "initialize" {
                    server.settings[0] = params["initializationOptions"].clone();
                }
                let result = server.request(&method, &params);
                send(&mut out, jsonrpc::response(&id, &Ok(result))).await;
            }
            Incoming::Notification { method, params } => match method.as_str() {
                "initialized" => {
                    ask_settings(&mut out).await;
                    if opts.watch {
                        let params = json!({ "registrations": [{
                            "id": "txt",
                            "method": "workspace/didChangeWatchedFiles",
                            "registerOptions": { "watchers": [
                                { "globPattern": "**/*.txt", "kind": 5 }
                            ] }
                        }] });
                        send(
                            &mut out,
                            jsonrpc::request(998, "client/registerCapability", &params),
                        )
                        .await;
                    }
                }
                "workspace/didChangeConfiguration" => {
                    server.settings[1] = params["settings"].clone();
                    ask_settings(&mut out).await;
                }
                "workspace/didChangeWatchedFiles" => {
                    for change in params["changes"].as_array().into_iter().flatten() {
                        let uri = change["uri"].as_str().unwrap_or_default();
                        let text = format!("watched {}", change["type"]);
                        publish(&mut out, uri, &text, &Value::Null).await;
                    }
                }
                "textDocument/didOpen" => {
                    let doc = &params["textDocument"];
                    let uri = doc["uri"].as_str().unwrap_or_default().to_owned();
                    let text = doc["text"].as_str().unwrap_or_default().to_owned();
                    let version = doc["version"].as_i64().unwrap_or(0);
                    publish(&mut out, &uri, &text, &doc["version"]).await;
                    server.docs.insert(uri, Doc { text, version });
                }
                "textDocument/didChange" => {
                    let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                    let Some(doc) = server.docs.get_mut(uri) else {
                        continue;
                    };
                    for change in params["contentChanges"].as_array().into_iter().flatten() {
                        apply(&mut doc.text, change, opts.utf8);
                    }
                    doc.version = params["textDocument"]["version"].as_i64().unwrap_or(0);
                    let text = doc.text.clone();
                    publish(&mut out, uri, &text, &params["textDocument"]["version"]).await;
                }
                "textDocument/didClose" => {
                    let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                    server.docs.remove(uri);
                }
                "exit" => std::process::exit(0),
                "test/crash" => std::process::exit(3),
                _ => {}
            },
            Incoming::Response { id, result } if id == APPLY_EDIT => {
                let applied = result.is_ok_and(|r| r["applied"] == true);
                let uris: Vec<String> = server.docs.keys().cloned().collect();
                for uri in uris {
                    publish(&mut out, &uri, &format!("applied {applied}"), &Value::Null).await;
                }
            }
            Incoming::Response { id, result } if id == SETTINGS => {
                server.settings[2] = result.unwrap_or_default();
            }
            Incoming::Response { .. } => {}
        }
    }
}

/// The id of our `workspace/configuration` requests.
const SETTINGS: i64 = 999;

async fn ask_settings(out: &mut Stdout) {
    let params = json!({ "items": [{ "section": "fake.sezione" }] });
    let body = jsonrpc::request(SETTINGS, "workspace/configuration", &params);
    send(out, body).await;
}

/// The id of our `workspace/applyEdit` requests.
const APPLY_EDIT: i64 = 997;

/// A line on top of document `uri`.
fn prepend(uri: &Value) -> Value {
    let origin = json!({ "line": 0, "character": 0 });
    let edit = json!({ "range": { "start": origin, "end": origin }, "newText": "# in cima\n" });
    let uri = uri.as_str().unwrap_or_default();
    json!({ "changes": { uri: [edit] } })
}

impl Server {
    fn request(&mut self, method: &str, params: &Value) -> Value {
        let utf8 = self.opts.utf8;
        match method {
            "test/settings" => json!(self.settings),
            "initialize" => {
                self.root = params["rootUri"]
                    .as_str()
                    .and_then(|s| s.parse::<Uri>().ok())
                    .and_then(|u| uri::to_path(&u));
                json!({
                    "capabilities": {
                        "positionEncoding": if utf8 { "utf-8" } else { "utf-16" },
                        "textDocumentSync": { "openClose": true, "change": 2, "save": {} },
                        "hoverProvider": true,
                        "definitionProvider": true,
                        "completionProvider": { "triggerCharacters": ["."], "resolveProvider": true },
                        "signatureHelpProvider": {
                            "triggerCharacters": ["(", ","],
                            "retriggerCharacters": [")"]
                        },
                        "documentFormattingProvider": true,
                        "referencesProvider": true,
                        "documentHighlightProvider": true,
                        "documentSymbolProvider": true,
                        "workspaceSymbolProvider": true,
                        "renameProvider": { "prepareProvider": true },
                        "inlayHintProvider": true,
                        "semanticTokensProvider": {
                            "legend": { "tokenTypes": ["keyword", "function"], "tokenModifiers": [] },
                            "full": true
                        },
                        "codeActionProvider": { "resolveProvider": true },
                        "executeCommandProvider": { "commands": ["fake.prepend"] },
                        "workspace": { "fileOperations": { "willRename": {
                            "filters": [{ "pattern": { "glob": "**/*.toml", "matches": "file" } }]
                        } } }
                    }
                })
            }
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
            "textDocument/completion" => {
                self.completions += 1;
                match self.doc_at(params) {
                    Some((text, at)) => completion(text, at, utf8, self.completions),
                    None => Value::Null,
                }
            }
            "completionItem/resolve" => {
                let mut item = params.clone();
                let label = item["label"].as_str().unwrap_or_default().to_owned();
                item["documentation"] = json!({
                    "kind": "markdown",
                    "value": format!("Documentazione di **{label}**.\n\n```rust\nlet x = {label};\n```")
                });
                item
            }
            "textDocument/signatureHelp" => match self.doc_at(params) {
                Some((text, at)) => signature_help(text, at),
                None => Value::Null,
            },
            "textDocument/formatting" => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                match self.docs.get(uri) {
                    Some(doc) => formatting(&doc.text, utf8),
                    None => Value::Null,
                }
            }
            "textDocument/references" => {
                let Some(word) = self.doc_at(params).and_then(|(t, at)| word(t, at)) else {
                    return Value::Null;
                };
                let mut out = Vec::new();
                let mut uris: Vec<&String> = self.docs.keys().collect();
                uris.sort();
                for uri in uris {
                    for r in occurrences(&self.docs[uri].text, &word, utf8) {
                        out.push(json!({ "uri": uri, "range": r }));
                    }
                }
                Value::Array(out)
            }
            "textDocument/documentHighlight" => {
                let Some((text, at)) = self.doc_at(params) else {
                    return Value::Null;
                };
                let found = word(text, at).map(|word| occurrences(text, &word, utf8));
                let found = found.into_iter().flatten();
                Value::Array(found.map(|r| json!({ "range": r, "kind": 2 })).collect())
            }
            "textDocument/documentSymbol" => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                let Some(doc) = self.docs.get(uri) else {
                    return Value::Null;
                };
                let symbols = functions(&doc.text, utf8).into_iter().map(|(name, range)| {
                    json!({ "name": name, "kind": 12, "range": range, "selectionRange": range })
                });
                Value::Array(symbols.collect())
            }
            "workspace/symbol" => {
                let query = params["query"].as_str().unwrap_or_default();
                let mut out = Vec::new();
                for (uri, doc) in &self.docs {
                    for (name, range) in functions(&doc.text, utf8) {
                        if name.contains(query) {
                            out.push(json!({
                                "name": name, "kind": 12, "containerName": "finto",
                                "location": { "uri": uri, "range": range }
                            }));
                        }
                    }
                }
                Value::Array(out)
            }
            "textDocument/prepareRename" => {
                let Some((text, at)) = self.doc_at(params) else {
                    return Value::Null;
                };
                match word_range(text, at) {
                    Some((start, end)) => json!({
                        "range": { "start": position(text, start, utf8), "end": position(text, end, utf8) },
                        "placeholder": &text[start..end]
                    }),
                    None => Value::Null,
                }
            }
            "textDocument/rename" => self.rename(params),
            "workspace/willRenameFiles" => self.will_rename(params),
            "textDocument/inlayHint" => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                match self.docs.get(uri) {
                    Some(doc) => inlay_hints(&doc.text, utf8),
                    None => Value::Null,
                }
            }
            "textDocument/semanticTokens/full" => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                match self.docs.get(uri) {
                    Some(doc) => json!({ "data": semantic_tokens(&doc.text, utf8) }),
                    None => Value::Null,
                }
            }
            "textDocument/codeAction" => self.code_actions(params),
            "codeAction/resolve" => {
                let mut action = params.clone();
                action["edit"] = action["data"].clone();
                action
            }
            _ => Value::Null,
        }
    }

    /// The text of the request's document and the byte offset of its position.
    fn doc_at(&self, params: &Value) -> Option<(&str, usize)> {
        let uri = params["textDocument"]["uri"].as_str()?;
        let doc = self.docs.get(uri)?;
        Some((
            &doc.text,
            offset(&doc.text, &params["position"], self.opts.utf8),
        ))
    }

    /// At a word:
    /// - `Tutto maiuscolo` (refactor): its edit comes with the resolve;
    /// - `Non disponibile`: disabled;
    /// - `Aggiungi in cima`: a bare command, `fake.prepend`;
    /// - for each diagnostic sent with its `data`, `Correggi: <data>`
    ///   (quickfix, preferred): `ok ` before it.
    ///
    /// Asked only for one of them:
    /// - `source.fixAll`: `teh` becomes `the`, with the resolve;
    /// - `source.organizeImports`: the first lines, those with `import`, in
    ///   order.
    fn code_actions(&self, params: &Value) -> Value {
        let utf8 = self.opts.utf8;
        let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
        let Some(doc) = self.docs.get(uri) else {
            return Value::Null;
        };
        if let Some(only) = params["context"]["only"][0].as_str() {
            let text = &doc.text;
            let (from, to, new) = match only {
                "source.fixAll" => match text.find("teh") {
                    Some(at) => (at, at + 3, "the".to_owned()),
                    None => return json!([]),
                },
                "source.organizeImports" => {
                    let lines = text.split_inclusive('\n');
                    let mut lines: Vec<_> = lines.take_while(|l| l.starts_with("import")).collect();
                    let end = lines.iter().map(|l| l.len()).sum();
                    lines.sort_unstable();
                    (0, end, lines.concat())
                }
                _ => return Value::Null,
            };
            let range = json!({
                "start": position(text, from, utf8), "end": position(text, to, utf8)
            });
            let edit = json!({ "changes": { uri: [{ "range": range, "newText": new }] } });
            let place = if only == "source.fixAll" {
                "data"
            } else {
                "edit"
            };
            return json!([{ "title": only, "kind": format!("{only}.finto"), place: edit }]);
        }
        let at = offset(&doc.text, &params["range"]["start"], utf8);
        let Some((start, end)) = word_range(&doc.text, at) else {
            return Value::Null;
        };
        let upper = json!({ "documentChanges": [{
            "textDocument": { "uri": uri, "version": doc.version },
            "edits": [{
                "range": {
                    "start": position(&doc.text, start, utf8),
                    "end": position(&doc.text, end, utf8)
                },
                "newText": doc.text[start..end].to_uppercase()
            }]
        }] });
        let mut out = vec![
            json!({ "title": "Tutto maiuscolo", "kind": "refactor.rewrite", "data": upper }),
            json!({
                "title": "Non disponibile", "kind": "refactor",
                "disabled": { "reason": "mai" }
            }),
            json!({ "title": "Aggiungi in cima", "command": "fake.prepend", "arguments": [uri] }),
        ];
        for d in params["context"]["diagnostics"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(data) = d["data"].as_str() else {
                continue;
            };
            let from = &d["range"]["start"];
            let edit = json!({ "range": { "start": from, "end": from }, "newText": "ok " });
            out.push(json!({
                "title": format!("Correggi: {data}"),
                "kind": "quickfix",
                "isPreferred": true,
                "edit": { "changes": { uri: [edit] } }
            }));
        }
        Value::Array(out)
    }

    /// `percorso` in the open documents becomes the new path of the file.
    fn will_rename(&self, params: &Value) -> Value {
        let new = params["files"][0]["newUri"].as_str().unwrap_or_default();
        let new = new.parse::<Uri>().ok().and_then(|u| uri::to_path(&u));
        let new = new.map(|p| uri::normalize(&p)).unwrap_or_default();
        let root = self.root.as_deref().map(uri::normalize).unwrap_or_default();
        let new = new.strip_prefix(&root).unwrap_or(&new);
        let new = new.to_string_lossy().replace('\\', "/");
        let mut changes = serde_json::Map::new();
        for (uri, doc) in &self.docs {
            let edits: Vec<Value> = occurrences(&doc.text, "percorso", self.opts.utf8)
                .into_iter()
                .map(|range| json!({ "range": range, "newText": new }))
                .collect();
            if !edits.is_empty() {
                changes.insert(uri.clone(), Value::Array(edits));
            }
        }
        json!({ "changes": changes })
    }

    fn rename(&self, params: &Value) -> Value {
        let utf8 = self.opts.utf8;
        let Some(word) = self.doc_at(params).and_then(|(t, at)| word(t, at)) else {
            return Value::Null;
        };
        let new_name = params["newName"].as_str().unwrap_or_default();
        // (uri, version, edits): open documents, then `.rs` files of the root.
        let mut files: Vec<(String, Value, Vec<Value>)> = Vec::new();
        let edits = |text: &str| -> Vec<Value> {
            occurrences(text, &word, utf8)
                .into_iter()
                .map(|range| json!({ "range": range, "newText": new_name }))
                .collect()
        };
        let mut open: Vec<PathBuf> = Vec::new();
        for (uri, doc) in &self.docs {
            if let Some(path) = uri.parse::<Uri>().ok().and_then(|u| uri::to_path(&u)) {
                open.push(path);
            }
            let e = edits(&doc.text);
            if !e.is_empty() {
                files.push((uri.clone(), json!(doc.version), e));
            }
        }
        for path in root_files(self.root.as_deref()) {
            if open
                .iter()
                .any(|p| uri::normalize(p) == uri::normalize(&path))
            {
                continue;
            }
            let (Ok(text), Some(uri)) = (std::fs::read_to_string(&path), uri::from_path(&path))
            else {
                continue;
            };
            let e = edits(&text);
            if !e.is_empty() {
                files.push((uri.as_str().to_owned(), Value::Null, e));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        if self.opts.changes {
            let changes: serde_json::Map<String, Value> = files
                .into_iter()
                .map(|(uri, _, edits)| (uri, Value::Array(edits)))
                .collect();
            json!({ "changes": changes })
        } else {
            let changes: Vec<Value> = files
                .into_iter()
                .map(|(uri, version, edits)| {
                    json!({ "textDocument": { "uri": uri, "version": version }, "edits": edits })
                })
                .collect();
            json!({ "documentChanges": changes })
        }
    }
}

/// The `.rs` files directly in `root`.
fn root_files(root: Option<&Path>) -> Vec<PathBuf> {
    let Some(entries) = root.and_then(|r| std::fs::read_dir(r).ok()) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .collect();
    files.sort();
    files
}

/// Items for the word before byte `at`:
/// - `esempio`: function snippet `esempio(${1:x}, ${2:y})$0` with a
///   `textEdit` over the typed word and an import as additional edit;
/// - `elemento`: just a label;
/// - `enumerato`: an `InsertReplaceEdit` (insert up to the cursor, replace
///   the whole word);
/// - `richiesta_N`: N = completion requests so far;
/// - `voce_00`..`voce_29`: many items, to scroll.
///
/// The list is incomplete when the word starts with `x`.
fn completion(text: &str, at: usize, utf8: bool, n: u64) -> Value {
    let start = word_start(text, at);
    let end = word_end(text, at);
    let prefix = &text[start..at];
    let range = |a: usize, b: usize| json!({ "start": position(text, a, utf8), "end": position(text, b, utf8) });
    let origin = json!({ "line": 0, "character": 0 });
    let mut items = vec![
        json!({
            "label": "esempio",
            "kind": 3,
            "detail": "fn esempio(x: i32, y: i32) -> bool",
            "insertTextFormat": 2,
            "textEdit": { "range": range(start, at), "newText": "esempio(${1:x}, ${2:y})$0" },
            "additionalTextEdits": [{
                "range": { "start": origin, "end": origin },
                "newText": "use crate::esempio;\n"
            }],
            "sortText": "0"
        }),
        json!({ "label": "elemento", "kind": 6, "detail": "i32", "sortText": "1" }),
        json!({
            "label": "enumerato",
            "kind": 13,
            "textEdit": { "insert": range(start, at), "replace": range(start, end), "newText": "enumerato" },
            "sortText": "2"
        }),
        json!({ "label": format!("richiesta_{n}"), "kind": 14, "sortText": "3" }),
    ];
    for i in 0..30 {
        items.push(json!({ "label": format!("voce_{i:02}"), "kind": 5, "detail": "campo", "sortText": format!("4{i:02}") }));
    }
    json!({ "isIncomplete": prefix.starts_with('x'), "items": items })
}

/// One signature with three parameters if byte `at` is inside an open
/// parenthesis of its line; the active parameter counts the commas.
fn signature_help(text: &str, at: usize) -> Value {
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let mut depth = 0i32;
    let mut commas = 0;
    for c in text[line_start..at].chars() {
        match c {
            '(' => {
                depth += 1;
                commas = 0;
            }
            ')' => depth -= 1,
            ',' if depth > 0 => commas += 1,
            _ => {}
        }
    }
    if depth <= 0 {
        return Value::Null;
    }
    let label = "fn esempio(primo: i32, secondo: &str, terzo: bool) -> bool";
    let param = |name: &str| {
        let start = label.find(name).unwrap_or(0) as u32;
        let end = label[start as usize..]
            .find([',', ')'])
            .map_or(label.len() as u32, |i| start + i as u32);
        json!({ "label": [start, end], "documentation": format!("Il parametro `{name}`.") })
    };
    json!({
        "signatures": [{
            "label": label,
            "documentation": { "kind": "markdown", "value": "Una funzione **di esempio**." },
            "parameters": [param("primo"), param("secondo"), param("terzo")]
        }],
        "activeSignature": 0,
        "activeParameter": commas
    })
}

fn inlay_hints(text: &str, utf8: bool) -> Value {
    let types = text.match_indices("let ").map(|(i, found)| {
        let at = word_end(text, i + found.len());
        json!({ "position": position(text, at, utf8), "label": ": tipo", "kind": 1 })
    });
    let parameters = text.match_indices("esempio(").map(|(i, found)| {
        json!({
            "position": position(text, i + found.len(), utf8),
            "label": [{ "value": "primo:" }], "kind": 2, "paddingRight": true
        })
    });
    Value::Array(types.chain(parameters).collect())
}

fn semantic_tokens(text: &str, utf8: bool) -> Vec<u64> {
    let words = ["let", "esempio"];
    let mut found: Vec<(usize, usize)> = (0..words.len())
        .flat_map(|kind| {
            text.match_indices(words[kind])
                .map(move |(at, _)| (at, kind))
        })
        .collect();
    found.sort_unstable();
    let mut last = (0, 0);
    let mut data = Vec::new();
    for (at, kind) in found {
        let p = position(text, at, utf8);
        let number = |name: &str| p[name].as_u64().unwrap_or_default();
        let (line, character) = (number("line"), number("character"));
        let start = if line == last.0 {
            character - last.1
        } else {
            character
        };
        data.extend([
            line - last.0,
            start,
            words[kind].len() as u64,
            kind as u64,
            0,
        ]);
        last = (line, character);
    }
    data
}

/// Trailing whitespace removed, leading tabs turned into 4 spaces.
/// The lines that start with `fn `: name and range.
fn functions(text: &str, utf8: bool) -> Vec<(String, Value)> {
    let mut at = 0;
    let mut out = Vec::new();
    for line in text.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("fn ") {
            let name: String = rest.chars().take_while(|c| *c != '(').collect();
            let end = at + line.trim_end().len();
            let range = json!({
                "start": position(text, at, utf8), "end": position(text, end, utf8)
            });
            out.push((name, range));
        }
        at += line.len();
    }
    out
}

fn formatting(text: &str, utf8: bool) -> Value {
    let mut edits = Vec::new();
    let mut line_start = 0;
    for line in text.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let tabs = body.len() - body.trim_start_matches('\t').len();
        if tabs > 0 {
            edits.push(json!({
                "range": { "start": position(text, line_start, utf8), "end": position(text, line_start + tabs, utf8) },
                "newText": "    ".repeat(tabs)
            }));
        }
        let trimmed = body.trim_end_matches([' ', '\t']).len();
        if trimmed < body.len() && trimmed >= tabs {
            edits.push(json!({
                "range": {
                    "start": position(text, line_start + trimmed, utf8),
                    "end": position(text, line_start + body.len(), utf8)
                },
                "newText": ""
            }));
        }
        line_start += line.len();
    }
    Value::Array(edits)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_start(text: &str, at: usize) -> usize {
    text[..at]
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_word(c))
        .last()
        .map_or(at, |(i, _)| i)
}

fn word_end(text: &str, at: usize) -> usize {
    text[at..]
        .char_indices()
        .find(|&(_, c)| !is_word(c))
        .map_or(text.len(), |(i, _)| at + i)
}

/// The word around byte `at`, if any.
fn word_range(text: &str, at: usize) -> Option<(usize, usize)> {
    let (start, end) = (word_start(text, at), word_end(text, at));
    (start < end).then_some((start, end))
}

fn word(text: &str, at: usize) -> Option<String> {
    word_range(text, at).map(|(a, b)| text[a..b].to_owned())
}

/// Whole-word occurrences of `word`, as LSP ranges.
fn occurrences(text: &str, word: &str, utf8: bool) -> Vec<Value> {
    text.match_indices(word)
        .filter(|&(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + word.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
        .map(|(i, _)| {
            json!({ "start": position(text, i, utf8), "end": position(text, i + word.len(), utf8) })
        })
        .collect()
}

async fn publish(out: &mut Stdout, uri: &str, text: &str, version: &Value) {
    let params = json!({
        "uri": uri,
        "version": version,
        "diagnostics": [{
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } },
            "message": text,
            "data": "prova"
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

/// The byte offset of an LSP position.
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

/// The LSP position of byte `at`.
fn position(text: &str, at: usize, utf8: bool) -> Value {
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line = text[..line_start].matches('\n').count();
    let character: usize = if utf8 {
        at - line_start
    } else {
        text[line_start..at].chars().map(char::len_utf16).sum()
    };
    json!({ "line": line, "character": character })
}
