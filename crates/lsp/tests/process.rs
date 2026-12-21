//! Il manager con un vero processo: il server finto `fake-lsp`.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use editor_core::{Command, Ctx, DocId, Document, Range, Selection, Workspace};
use editor_lsp::lsp_types::FileChangeType;
use editor_lsp::manager::{First, Manager, Status};
use editor_lsp::servers::{Framework, ServerConfig, ServerSettings};
use editor_lsp::{Event, ServerEvent};
use serde_json::{Value, json};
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
        .pop()
        .expect("a server to start");
    let result = start.init.await;
    manager.initialized(start.server, start.process, result);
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
    manager.initialized(start.server, start.process, result);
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
            .pop()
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
            .pop()
            .is_none()
    );
    assert_eq!(manager.servers().len(), 1);
    // Languages without a server are ignored.
    assert!(
        manager
            .open(next, &file(), "TOML", doc.rope(), root)
            .pop()
            .is_none()
    );
}

/// A server installed by the editor (here: the fake one where npm would
/// put pyright) is found after the `PATH`, and `retry` starts it.
#[tokio::test]
async fn installed_servers_are_found_and_retried() {
    let tmp = std::env::temp_dir().join(format!("krusty-installed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let empty = tmp.join("path");
    std::fs::create_dir_all(&empty).unwrap();
    let command = "pyright-langserver";
    let registry = vec![ServerConfig::new(
        "pyright",
        command,
        &[],
        &[("Rust", "rust")],
    )];
    let mut manager = Manager::with_registry(registry).unwrap();
    // Not in the `PATH` (even if this machine has it), nothing installed.
    manager.set_path(empty.to_str().unwrap().to_owned());
    let base = tmp.join("servers");
    manager.set_servers_dir(base.clone());
    let doc = Document::from_text("x");
    let root = std::env::current_dir().unwrap();
    assert!(
        manager
            .open(doc_id(), &file(), "Rust", doc.rope(), &root)
            .pop()
            .is_none()
    );
    assert_eq!(manager.servers()[0].status, Status::NotFound);

    let recipe = editor_lsp::install::recipe(command).unwrap();
    let bin = recipe
        .bin(&editor_lsp::install::dir(&base, command))
        .unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let exe = format!("{command}{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(env!("CARGO_BIN_EXE_fake-lsp"), bin.join(exe)).unwrap();

    let mut starts = manager.retry(command);
    assert_eq!(starts.len(), 1);
    let start = starts.remove(0);
    let result = start.init.await;
    manager.initialized(start.server, start.process, result);
    assert_eq!(manager.servers()[0].status, Status::Running);
    // The document attached while it was missing is open on it.
    assert!(manager.target(doc_id()).is_some());
    // Running: nothing to retry.
    assert!(manager.retry(command).is_empty());
    let _ = manager.shutdown_all().await;
    let _ = std::fs::remove_dir_all(&tmp);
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
        .pop()
        .unwrap();
    let result = start.init.await;
    manager.initialized(start.server, start.process, result);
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

#[tokio::test]
async fn code_actions_are_resolved_and_commands_ask_for_edits() {
    use lsp_types::request::{CodeActionRequest, CodeActionResolveRequest, ExecuteCommand};
    use lsp_types::{
        CodeActionContext, CodeActionOrCommand, CodeActionParams, ExecuteCommandParams,
        TextDocumentIdentifier,
    };

    let mut manager = Manager::with_registry(registry(&[])).unwrap();
    let mut events = manager.take_events().unwrap();
    let doc = Document::from_text("uno due\n");
    start(&mut manager, &doc).await;
    published(&mut events).await;
    let (target, at) = manager.position(doc_id(), 5).unwrap();
    let (_, actions) = target
        .client
        .request::<CodeActionRequest>(CodeActionParams {
            text_document: TextDocumentIdentifier {
                uri: target.uri.clone(),
            },
            range: lsp_types::Range::new(at.position, at.position),
            context: CodeActionContext::default(),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        });
    let actions = actions.await.unwrap().unwrap();
    let CodeActionOrCommand::CodeAction(upper) = actions[0].clone() else {
        panic!("{actions:?}");
    };
    assert!(upper.edit.is_none());
    let (_, resolved) = target.client.request::<CodeActionResolveRequest>(upper);
    assert!(resolved.await.unwrap().edit.is_some());

    // The command: the server asks for the edit, and hears what became of it.
    let CodeActionOrCommand::Command(command) = actions[2].clone() else {
        panic!("{actions:?}");
    };
    let (_, done) = target
        .client
        .request::<ExecuteCommand>(ExecuteCommandParams {
            command: command.command,
            arguments: command.arguments.unwrap_or_default(),
            work_done_progress_params: Default::default(),
        });
    done.await.unwrap();
    let Event::Request { id, method, params } = next_request(&mut events).await else {
        panic!("a request");
    };
    assert_eq!(method, "workspace/applyEdit");
    assert!(params["edit"]["changes"].is_object());
    target
        .client
        .respond(&id, serde_json::json!({ "applied": true }));
    assert_eq!(published_text(&mut events).await, "applied true");
    manager.shutdown_all().await;
}

async fn next_request(events: &mut UnboundedReceiver<ServerEvent>) -> Event {
    loop {
        if let event @ Event::Request { .. } = next(events).await {
            return event;
        }
    }
}

/// A "server" that is a shell script.
#[cfg(unix)]
fn script(text: &str) -> Vec<ServerConfig> {
    vec![ServerConfig::new(
        "script",
        "sh",
        &["-c", text],
        &[("Rust", "rust")],
    )]
}

/// Whether `manager`'s server fails to start, and its answer is taken.
#[cfg(unix)]
async fn start_failing(manager: &mut Manager) -> u64 {
    let id = start(manager, &Document::from_text("x")).await;
    assert!(failed_with(manager, id, "guasto"));
    id
}

#[cfg(unix)]
fn failed_with(manager: &Manager, id: u64, reason: &str) -> bool {
    matches!(&manager.server(id).unwrap().status, Status::Failed(e) if e.contains(reason))
}

#[cfg(unix)]
const INIT_ERROR: &str = r#"
b='{"jsonrpc":"2.0","id":1,"error":{"code":1,"message":"guasto"}}'
printf 'Content-Length: %d\r\n\r\n%s' ${#b} "$b"
"#;

#[cfg(unix)]
#[tokio::test]
async fn the_reason_of_a_failed_start_stays() {
    let mut manager = Manager::with_registry(script(&format!("{INIT_ERROR} sleep 0.2"))).unwrap();
    let mut events = manager.take_events().unwrap();
    let id = start_failing(&mut manager).await;
    let Event::Closed { expected, status } = next_closed(&mut events).await else {
        unreachable!()
    };
    manager.closed(id, expected, status);
    assert!(failed_with(&manager, id, "guasto"));
}

#[cfg(unix)]
#[tokio::test]
async fn the_end_of_the_old_process_does_not_touch_the_new_one() {
    let mut manager = Manager::with_registry(script(&format!("{INIT_ERROR} sleep 0.2"))).unwrap();
    let mut events = manager.take_events().unwrap();
    let id = start_failing(&mut manager).await;
    // "Restart" before the old process has ended.
    let second = manager.restart(id).unwrap();
    let closed = loop {
        let e = tokio::time::timeout(Duration::from_secs(10), events.recv());
        let e = e.await.unwrap().unwrap();
        // The two may end in any order.
        if matches!(e.event, Event::Closed { .. }) && e.process != second.process {
            break e;
        }
    };
    assert!(manager.is_stale(id, closed.process));
    assert!(!manager.is_stale(id, second.process));
    // Nor does a late answer of the old one.
    let gone = Err(editor_lsp::Error::ServerGone);
    manager.initialized(id, closed.process, gone);
    assert_eq!(manager.server(id).unwrap().status, Status::Starting);
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_that_ignores_exit_is_killed() {
    let dir = temp_root("hang");
    let pid_file = dir.join("pid");
    let text = format!("echo $$ > '{}'; exec sleep 47", pid_file.display());
    let mut manager = Manager::with_registry(script(&text)).unwrap();
    let mut events = manager.take_events().unwrap();
    let doc = Document::from_text("x");
    let root = std::env::current_dir().unwrap();
    manager
        .open(doc_id(), &file(), "Rust", doc.rope(), &root)
        .pop()
        .unwrap();
    // Written by the shell before it becomes `sleep`.
    let pid = loop {
        match std::fs::read_to_string(&pid_file) {
            Ok(pid) if pid.ends_with('\n') => break pid.trim().to_owned(),
            _ => tokio::time::sleep(Duration::from_millis(10)).await,
        }
    };
    let alive = || {
        let ps = std::process::Command::new("ps").args(["-p", &pid]).output();
        ps.unwrap().status.success()
    };
    assert!(alive());
    // Once this is over, so is the process: the app can quit.
    manager.shutdown_all().await;
    assert!(!alive());
    assert!(matches!(
        next_closed(&mut events).await,
        Event::Closed { expected: true, .. }
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn stderr_that_is_not_utf8_does_not_stop_the_server() {
    // A closed pipe would end the script at the second `echo`.
    let text = "printf '\\377\\n' >&2; sleep 0.3; echo due >&2; sleep 0.3; echo tre >&2; exit 5";
    let mut manager = Manager::with_registry(script(text)).unwrap();
    let mut events = manager.take_events().unwrap();
    let doc = Document::from_text("x");
    let root = std::env::current_dir().unwrap();
    manager
        .open(doc_id(), &file(), "Rust", doc.rope(), &root)
        .pop()
        .unwrap();
    let Event::Closed { status, .. } = next_closed(&mut events).await else {
        unreachable!()
    };
    let status = status.unwrap();
    assert!(status.contains('5') && status.ends_with("tre"), "{status}");
}

#[tokio::test]
async fn servers_of_another_folder_stop_with_their_last_document() {
    let mut manager = Manager::with_registry(registry(&[])).unwrap();
    let mut events = manager.take_events().unwrap();
    let id = start(&mut manager, &Document::from_text("x")).await;
    let here = std::env::current_dir().unwrap();
    let other = temp_root("other");
    manager.stop_unused(&other);
    assert!(manager.server(id).is_some(), "a document still uses it");
    manager.close(doc_id());
    manager.stop_unused(&here);
    assert!(manager.server(id).is_some(), "the folder is open");
    manager.stop_unused(&other);
    assert!(manager.server(id).is_none());
    assert!(matches!(
        next_closed(&mut events).await,
        Event::Closed { expected: true, .. }
    ));
    std::fs::remove_dir_all(other).unwrap();
}

#[tokio::test]
async fn a_prepared_server_is_the_one_documents_use() {
    let mut manager = Manager::with_registry(registry(&[])).unwrap();
    let mut events = manager.take_events().unwrap();
    let root = std::env::current_dir().unwrap();
    assert!(
        manager.prepare("Python", &root).is_none(),
        "no server for it"
    );
    let start = manager.prepare("Rust", &root).expect("a server to start");
    let result = start.init.await;
    manager.initialized(start.server, start.process, result);
    assert_eq!(manager.servers().len(), 1);
    assert_eq!(manager.servers()[0].status, Status::Running);
    assert!(manager.prepare("Rust", &root).is_none(), "already there");
    // The first document goes to it, at once.
    let doc = Document::from_text("fn main() {}\n");
    assert!(
        manager
            .open(doc_id(), &file(), "Rust", doc.rope(), &root)
            .pop()
            .is_none()
    );
    assert_eq!(manager.servers().len(), 1);
    assert_eq!(published(&mut events).await.0, "fn main() {}\n");
    manager.shutdown_all().await;
}

/// What the server knows of its settings, once it is `expected`:
/// `initializationOptions`, the last notification, the last answer.
async fn told(manager: &Manager, expected: Value) {
    let start = Instant::now();
    loop {
        let client = manager.target(doc_id()).unwrap().client;
        let told = client.request_raw("test/settings", Value::Null).1.await;
        if told.as_ref() == Ok(&expected) {
            return;
        }
        assert!(start.elapsed().as_secs() < 5, "{told:?}");
    }
}

#[tokio::test]
async fn settings_are_given_at_the_start_and_when_they_change() {
    let settings = |value: &str, init: Option<Value>| {
        let Value::Object(settings) = json!({ "fake": { "sezione": value } }) else {
            unreachable!()
        };
        let init_options = init;
        let settings = ServerSettings {
            settings,
            init_options,
        };
        std::collections::HashMap::from([("fake".to_owned(), settings)])
    };
    let all = |value: &str| json!({ "fake": { "sezione": value } });
    let mut manager = Manager::with_registry(registry(&[])).unwrap();
    let mut events = manager.take_events().unwrap();
    assert!(manager.set_settings(settings("a", None)).is_empty());
    let doc = Document::from_text("x");
    let id = start(&mut manager, &doc).await;
    told(&manager, json!([{ "sezione": "a" }, all("a"), ["a"]])).await;

    // While it runs: nothing to restart, unless the options change.
    assert!(manager.set_settings(settings("b", None)).is_empty());
    told(&manager, json!([{ "sezione": "a" }, all("b"), ["b"]])).await;
    let new = || settings("b", Some(json!({ "o": 1 })));
    assert_eq!(manager.set_settings(new()), ["fake"]);
    assert!(manager.set_settings(new()).is_empty(), "said once");

    manager
        .target(doc_id())
        .unwrap()
        .client
        .notify_raw("test/crash", Value::Null);
    next_closed(&mut events).await;
    manager.closed(id, false, None);
    // Stopped on its own: other settings are a reason to try again.
    assert!(manager.set_settings(new()).is_empty());
    assert!(manager.try_again().is_empty());
    let other = settings("b", Some(json!({ "o": 2 })));
    assert!(manager.set_settings(other).is_empty());
    let start = manager.try_again().pop().unwrap();
    assert!(manager.try_again().is_empty());
    let result = start.init.await;
    manager.initialized(start.server, start.process, result);
    told(&manager, json!([{ "o": 2 }, all("b"), ["b"]])).await;
    manager.shutdown_all().await;
}

#[tokio::test]
async fn a_template_has_the_server_of_its_framework_too() {
    let root = temp_root("beside");
    let page = root.join("a.html");
    let config = |name: &str, beside| ServerConfig {
        beside,
        ..ServerConfig::new(
            name,
            env!("CARGO_BIN_EXE_fake-lsp"),
            &[],
            &[("HTML", "html"), ("TypeScript", "typescript")],
        )
    };
    let servers = vec![
        config("angular", Some(Framework::Angular)),
        config("html", None),
    ];
    let mut manager = Manager::with_registry(servers).unwrap();
    let mut events = manager.take_events().unwrap();
    let mut doc = Document::from_text("<p>\n");
    doc.track_changes();

    // Not a project of the framework: only the server of the language.
    let starts = manager.open(doc_id(), &page, "HTML", doc.rope(), &root);
    assert_eq!(starts.len(), 1);
    manager.close(doc_id());
    std::fs::write(root.join("angular.json"), "{}").unwrap();
    let more = manager.open(doc_id(), &page, "HTML", doc.rope(), &root);
    assert_eq!(more.len(), 1);
    let names = |m: &Manager| -> Vec<String> {
        m.servers_of(doc_id())
            .map(|s| s.config.name.clone())
            .collect()
    };
    assert_eq!(names(&manager), ["html", "angular"]);

    // The second starts after an edit: it gets the text and version of now.
    let mut starts = starts.into_iter().chain(more);
    let first = starts.next().unwrap();
    manager.initialized(first.server, first.process, first.init.await);
    assert_eq!(published(&mut events).await, ("<p>\n".to_owned(), 0));
    run(&mut doc, Command::InsertText("a".into()));
    manager.changed(doc_id(), &doc.take_changes());
    assert_eq!(published(&mut events).await, ("a<p>\n".to_owned(), 1));
    let second = starts.next().unwrap();
    manager.initialized(second.server, second.process, second.init.await);
    assert_eq!(published(&mut events).await, ("a<p>\n".to_owned(), 1));
    run(&mut doc, Command::InsertText("b".into()));
    manager.changed(doc_id(), &doc.take_changes());
    for _ in 0..2 {
        assert_eq!(published(&mut events).await, ("ab<p>\n".to_owned(), 2));
    }

    // In a template the server beside answers first.
    let ask = |m: &Manager, found| {
        m.ask::<lsp_types::request::HoverRequest>(
            doc_id(),
            1,
            First::Language,
            |c| c.hover_provider.is_some(),
            &|position| lsp_types::HoverParams {
                text_document_position_params: position,
                work_done_progress_params: Default::default(),
            },
            found,
        )
        .unwrap()
    };
    let asked = ask(&manager, Option::is_some);
    let order: Vec<_> = asked.requests.iter().map(|(s, _)| *s).collect();
    assert_eq!(order, [second.server, first.server]);
    assert!(asked.answer.await.unwrap().is_some());
    assert!(ask(&manager, |_| false).answer.await.unwrap().is_some());

    // One stops: the other goes on, with the same versions.
    let client = manager.server(second.server).unwrap().client().unwrap();
    client.notify_raw("test/crash", Value::Null);
    let Event::Closed { expected, status } = next_closed(&mut events).await else {
        unreachable!()
    };
    manager.closed(second.server, expected, status);
    assert_eq!(ask(&manager, Option::is_some).requests.len(), 1);
    run(&mut doc, Command::InsertText("c".into()));
    manager.changed(doc_id(), &doc.take_changes());
    assert_eq!(published(&mut events).await, ("abc<p>\n".to_owned(), 3));
}
