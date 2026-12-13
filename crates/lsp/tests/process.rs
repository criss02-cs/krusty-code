//! Il manager con un vero processo: il server finto `fake-lsp`.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use editor_core::{Command, Ctx, DocId, Document, Range, Selection, Workspace};
use editor_lsp::manager::{Manager, Status};
use editor_lsp::servers::ServerConfig;
use editor_lsp::{Event, ServerEvent};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;

fn registry(args: &'static [&'static str]) -> &'static [ServerConfig] {
    Box::leak(Box::new([ServerConfig {
        name: "fake",
        command: env!("CARGO_BIN_EXE_fake-lsp"),
        args,
        languages: &[("Rust", "rust")],
    }]))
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
    doc.execute(cmd, &ctx);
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
    let registry: &'static [ServerConfig] = Box::leak(Box::new([ServerConfig {
        name: "assente",
        command: "server-lsp-che-non-esiste",
        args: &[],
        languages: &[("Rust", "rust")],
    }]));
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
