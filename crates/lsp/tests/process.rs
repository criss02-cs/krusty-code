//! Il manager con un vero processo: il server finto `fake-lsp`.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use editor_core::{Command, Ctx, DocId, Document, Range, Selection, Workspace};
use editor_lsp::lsp_types::FileChangeType;
use editor_lsp::manager::{Manager, Status};
use editor_lsp::servers::ServerConfig;
use editor_lsp::{Event, ServerEvent};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;

fn registry(args: &[&str]) -> Vec<ServerConfig> {
    vec![ServerConfig::new(
        "fake",
        env!("CARGO_BIN_EXE_fake-lsp"),
        args,
        &[("Rust", "rust")],
    )]
}

async fn next(events: &mut UnboundedReceiver<ServerEvent>) -> Event {
    tokio::time::timeout(Duration::from_secs(10), events.recv())
        .await
        .expect("no event from the server")
        .expect("channel closed")
        .event
}

/// The next published text and version (the fake server publishes the
/// whole text as the message of a diagnostic).
async fn published(events: &mut UnboundedReceiver<ServerEvent>) -> (String, i64) {
    loop {
        if let Event::Notification { method, params } = next(events).await
            && method == "textDocument/publishDiagnostics"
        {
            let text = params["diagnostics"][0]["message"].as_str().unwrap();
            return (text.to_owned(), params["version"].as_i64().unwrap());
        }
    }
}

fn doc_id() -> DocId {
    Workspace::new(".").active_id()
}

fn file() -> PathBuf {
    std::env::current_dir().unwrap().join("prova.rs")
}

fn run(doc: &mut Document, cmd: Command) {
    let ctx = Ctx {
        page_lines: 10,
        now: Instant::now(),
    };
    doc.execute(editor_core::PaneId::default(), cmd, &ctx);
}

async fn start(manager: &mut Manager, doc: &Document) -> u64 {
    let root = std::env::current_dir().unwrap();
    let start = manager
        .open(doc_id(), &file(), "Rust", doc.rope(), &root)
        .expect("a server to start");
    let result = start.init.await;
    manager.initialized(start.server, result);
    start.server
}

async fn round_trip(args: &'static [&'static str]) {
    let mut manager = Manager::with_registry(registry(args)).unwrap();
    let mut events = manager.take_events().unwrap();
    let mut doc = Document::from_text("fn é() {\n    let 😀 = 1;\n}\n");
    doc.track_changes();
    let id = start(&mut manager, &doc).await;
    assert_eq!(manager.server(id).unwrap().status, Status::Running);
    assert_eq!(published(&mut events).await, (doc.rope().to_string(), 0));

    // Multi-cursor typing, sent as incremental changes.
    let ranges = vec![Range::point(3), Range::point(17), Range::point(26)];
    run(&mut doc, Command::SetSelection(Selection::new(ranges, 2)));
    run(&mut doc, Command::InsertText("ü👍".into()));
    run(&mut doc, Command::InsertNewline);
    manager.changed(doc_id(), &doc.take_changes());
    assert_eq!(published(&mut events).await, (doc.rope().to_string(), 1));
    run(&mut doc, Command::Undo);
    manager.changed(doc_id(), &doc.take_changes());
    assert_eq!(published(&mut events).await, (doc.rope().to_string(), 2));

    // A request with a converted position.
    let (target, params) = manager.position(doc_id(), 4).unwrap();
    let (_, hover) =
        target
            .client
            .request::<lsp_types::request::HoverRequest>(lsp_types::HoverParams {
                text_document_position_params: params,
                work_done_progress_params: Default::default(),
            });
    let hover = hover.await.unwrap().unwrap();
    let lsp_types::HoverContents::Markup(markup) = hover.contents else {
        panic!("{hover:?}");
    };
    let col = if args.is_empty() { 4 } else { 5 };
    assert!(
        markup
            .value
            .contains(&format!("**{{\"character\":{col},\"line\":0}}**")),
        "{}",
        markup.value
    );

    // A crash, then a restart that opens the current text again.
    manager
        .target(doc_id())
        .unwrap()
        .client
        .notify_raw("test/crash", Value::Null);
    let Event::Closed { expected, status } = next_closed(&mut events).await else {
        unreachable!()
    };
    assert!(!expected);
    assert!(status.unwrap().contains('3'));
    manager.closed(id, expected, None);
    assert!(matches!(
        manager.server(id).unwrap().status,
        Status::Failed(_)
    ));
    assert!(manager.target(doc_id()).is_none());
    run(&mut doc, Command::InsertText("x".into()));
    manager.changed(doc_id(), &doc.take_changes());
    let start = manager.restart(id).unwrap();
    let result = start.init.await;
    manager.initialized(start.server, result);
    assert_eq!(published(&mut events).await, (doc.rope().to_string(), 0));

    // Quitting.
    manager.shutdown_all().await;
    let Event::Closed { expected, .. } = next_closed(&mut events).await else {
        unreachable!()
    };
    assert!(expected);
}

async fn next_closed(events: &mut UnboundedReceiver<ServerEvent>) -> Event {
    loop {
        let event = next(events).await;
        if matches!(event, Event::Closed { .. }) {
            return event;
        }
    }
}

#[tokio::test]
async fn utf16_server_round_trip() {
    round_trip(&[]).await;
}

#[tokio::test]
async fn utf8_server_round_trip() {
    round_trip(&["--utf8"]).await;
}

#[tokio::test]
async fn missing_program_is_reported_and_nothing_breaks() {
    let registry = vec![ServerConfig::new(
        "assente",
        "server-lsp-che-non-esiste",
        &[],
        &[("Rust", "rust")],
    )];
    let mut manager = Manager::with_registry(registry).unwrap();
    let doc = Document::from_text("x");
    let root = Path::new(".");
    assert!(
        manager
            .open(doc_id(), &file(), "Rust", doc.rope(), root)
            .is_none()
    );
    assert_eq!(manager.servers()[0].status, Status::NotFound);
    assert!(manager.target(doc_id()).is_none());
    // Not retried for the next file.
    let other = std::env::current_dir().unwrap().join("altro.rs");
    let mut ws = Workspace::new(".");
    ws.new_untitled();
    let next = ws.active_id();
    assert_ne!(next, doc_id());
    assert!(
        manager
            .open(next, &other, "Rust", doc.rope(), root)
            .is_none()
    );
    assert_eq!(manager.servers().len(), 1);
    // Languages without a server are ignored.
    assert!(
        manager
            .open(next, &file(), "TOML", doc.rope(), root)
            .is_none()
    );
}

#[tokio::test]
async fn watched_files_go_to_servers_that_registered() {
    let mut manager = Manager::with_registry(registry(&["--watch"])).unwrap();
    let mut events = manager.take_events().unwrap();
    let doc = Document::from_text("x");
    let id = start(&mut manager, &doc).await;
    // The registration arrives as an event for the manager (before or
    // after the first publication).
    loop {
        if let Event::Notification { method, params } = next(&mut events).await
            && method == "client/registerCapability"
        {
            manager.register_capability(id, params);
            break;
        }
    }
    let root = std::env::current_dir().unwrap();
    let (txt, rs) = (root.join("a.txt"), root.join("b.rs"));
    manager.did_change_watched_files(&[
        // Not wanted: a change (only create and delete), another extension.
        (txt.clone(), FileChangeType::CHANGED),
        (rs, FileChangeType::CREATED),
        (txt.clone(), FileChangeType::DELETED),
    ]);
    // Skips the publication of the opened document ("x").
    let mut text = published_text(&mut events).await;
    if text == "x" {
        text = published_text(&mut events).await;
    }
    assert_eq!(text, "watched 3");
    // Nothing else was sent: the next publication is for the next change.
    manager.did_change_watched_files(&[(txt, FileChangeType::CREATED)]);
    assert_eq!(published_text(&mut events).await, "watched 1");
}

/// The message of the next publication (with or without version).
async fn published_text(events: &mut UnboundedReceiver<ServerEvent>) -> String {
    loop {
        if let Event::Notification { method, params } = next(events).await
            && method == "textDocument/publishDiagnostics"
        {
            return params["diagnostics"][0]["message"]
                .as_str()
                .unwrap()
                .to_owned();
        }
    }
}

fn temp_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("editor-lsp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Completion, resolve, signature help, formatting, references and rename
/// against the fake server, with positions in both encodings.
async fn m4b_requests(args: &'static [&'static str]) {
    use lsp_types::request::{
        Completion, Formatting, PrepareRenameRequest, References, Rename, ResolveCompletionItem,
        SignatureHelpRequest,
    };
    use lsp_types::{
        CompletionParams, CompletionResponse, CompletionTextEdit, DocumentChanges,
        DocumentFormattingParams, FormattingOptions, PrepareRenameResponse, ReferenceContext,
        ReferenceParams, RenameParams, SignatureHelpParams, TextDocumentIdentifier,
    };

    let root = temp_root(if args.is_empty() { "utf16" } else { "utf8" });
    std::fs::write(root.join("altro.rs"), "fn f() { uno(); uno(); }\n").unwrap();
    std::fs::write(root.join("estraneo.rs"), "fn g() {}\n").unwrap();
    let path = root.join("prova.rs");
    let mut manager = Manager::with_registry(registry(args)).unwrap();
    let mut events = manager.take_events().unwrap();
    let text = "fn uno() {\n    uno(😀, 2);  \n\tuno\n}\n";
    let doc = Document::from_text(text);
    let start = manager
        .open(doc_id(), &path, "Rust", doc.rope(), &root)
        .unwrap();
    let result = start.init.await;
    manager.initialized(start.server, result);
    published(&mut events).await;
    let caps = manager
        .server(start.server)
        .unwrap()
        .capabilities
        .clone()
        .unwrap();
    assert!(caps.completion_provider.unwrap().resolve_provider.unwrap());

    // Completion after "un" on line 2 ("\tun|o"): the edit covers "un".
    let pos = text.find("\tuno").unwrap() + 3;
    let pos = doc.rope().byte_to_char(pos);
    let (target, params) = manager.position(doc_id(), pos).unwrap();
    let (_, list) = target.client.request::<Completion>(CompletionParams {
        text_document_position: params,
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
        context: None,
    });
    let Some(CompletionResponse::List(list)) = list.await.unwrap() else {
        panic!("a list");
    };
    assert!(!list.is_incomplete);
    assert_eq!(list.items.len(), 34);
    let esempio = list.items[0].clone();
    let Some(CompletionTextEdit::Edit(edit)) = &esempio.text_edit else {
        panic!("{esempio:?}");
    };
    assert_eq!(edit.range.start, lsp_types::Position::new(2, 1));
    assert_eq!(edit.range.end, lsp_types::Position::new(2, 3));
    assert!(esempio.documentation.is_none());
    let Some(CompletionTextEdit::InsertAndReplace(e)) = &list.items[2].text_edit else {
        panic!("{:?}", list.items[2]);
    };
    assert_eq!(e.replace.end, lsp_types::Position::new(2, 4));
    let (_, resolved) = target.client.request::<ResolveCompletionItem>(esempio);
    let resolved = resolved.await.unwrap();
    assert!(resolved.documentation.is_some());

    // Signature help after "uno(😀, ": the second parameter.
    let pos = doc.rope().byte_to_char(text.find(", 2").unwrap() + 2);
    let (target, params) = manager.position(doc_id(), pos).unwrap();
    let (_, help) = target
        .client
        .request::<SignatureHelpRequest>(SignatureHelpParams {
            context: None,
            text_document_position_params: params,
            work_done_progress_params: Default::default(),
        });
    let help = help.await.unwrap().unwrap();
    assert_eq!(help.active_parameter, Some(1));
    assert_eq!(help.signatures[0].parameters.as_ref().unwrap().len(), 3);

    // Formatting: trailing spaces of line 1, the tab of line 2.
    let target = manager.target(doc_id()).unwrap();
    let (_, edits) = target
        .client
        .request::<Formatting>(DocumentFormattingParams {
            text_document: TextDocumentIdentifier {
                uri: target.uri.clone(),
            },
            options: FormattingOptions {
                tab_size: 4,
                insert_spaces: true,
                ..Default::default()
            },
            work_done_progress_params: Default::default(),
        });
    let edits = edits.await.unwrap().unwrap();
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[1].new_text, "    ");

    // References of `uno`: three in this document.
    let (target, params) = manager.position(doc_id(), 4).unwrap();
    let (_, refs) = target.client.request::<References>(ReferenceParams {
        text_document_position: params.clone(),
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
        context: ReferenceContext {
            include_declaration: true,
        },
    });
    assert_eq!(refs.await.unwrap().unwrap().len(), 3);

    let (_, prepare) = target
        .client
        .request::<PrepareRenameRequest>(params.clone());
    let Some(PrepareRenameResponse::RangeWithPlaceholder { range, placeholder }) =
        prepare.await.unwrap()
    else {
        panic!("a range with a placeholder");
    };
    assert_eq!(placeholder, "uno");
    assert_eq!(range.start, lsp_types::Position::new(0, 3));

    // Rename: this document (with its version) and `altro.rs` (not open).
    let (_, edit) = target.client.request::<Rename>(RenameParams {
        text_document_position: params,
        new_name: "due".into(),
        work_done_progress_params: Default::default(),
    });
    let edit = edit.await.unwrap().unwrap();
    let Some(DocumentChanges::Edits(changes)) = edit.document_changes else {
        panic!("{edit:?}");
    };
    assert_eq!(changes.len(), 2);
    let files: Vec<_> = changes
        .iter()
        .map(|c| {
            let path = editor_lsp::uri::to_path(&c.text_document.uri).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, c.text_document.version, c.edits.len())
        })
        .collect();
    assert!(files.contains(&("altro.rs".into(), None, 2)), "{files:?}");
    assert!(
        files.contains(&("prova.rs".into(), Some(0), 3)),
        "{files:?}"
    );
    manager.shutdown_all().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn m4b_requests_utf16() {
    m4b_requests(&[]).await;
}

#[tokio::test]
async fn m4b_requests_utf8() {
    m4b_requests(&["--utf8"]).await;
}
