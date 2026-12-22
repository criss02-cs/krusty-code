//! Sessioni intere: con l'adattatore finto, e (ignorato di default) con
//! CodeLLDB su un programma Rust vero.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use editor_dap::{Adapter, Build, Event, Kind, Launch, Options, Output, Session, Step, Stop};

/// Waits for a future that another runtime completes.
fn wait<T>(future: impl Future<Output = T>) -> T {
    let rt = tokio::runtime::Builder::new_current_thread().build();
    rt.unwrap().block_on(future)
}

fn fake(args: &[&str]) -> Launch {
    let adapter = Adapter {
        kind: Kind::Other,
        name: "finto".into(),
        program: env!("CARGO_BIN_EXE_fake-dap").into(),
        args: args.iter().map(ToString::to_string).collect(),
    };
    let mut launch = Launch::new("prova", adapter, std::env::temp_dir());
    launch.program = Some("programma".into());
    launch
}

fn start(launch: Launch, breakpoints: &[(&Path, &[usize])]) -> (Session, Receiver<Event>) {
    let breakpoints = breakpoints
        .iter()
        .map(|(path, lines)| (path.to_path_buf(), lines.to_vec()))
        .collect::<BTreeMap<_, _>>();
    let options = Options {
        launch,
        breakpoints,
        path: None,
        log: None,
    };
    let (tx, rx) = channel();
    let session = Session::start(options, move |event| {
        let _ = tx.send(event);
    });
    (session.unwrap(), rx)
}

/// The events up to the first that `pick` wants.
fn until<T>(events: &Receiver<Event>, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    let start = Instant::now();
    let mut seen = Vec::new();
    loop {
        let left = Duration::from_secs(60).saturating_sub(start.elapsed());
        match events.recv_timeout(left) {
            Ok(event) => {
                seen.push(format!("{event:?}"));
                if let Some(found) = pick(event) {
                    return found;
                }
            }
            Err(e) => panic!("{e}; visti: {seen:#?}"),
        }
    }
}

fn stopped(events: &Receiver<Event>) -> Stop {
    until(events, |event| match event {
        Event::Stopped(stop) => Some(stop),
        Event::Ended(end) => panic!("finita: {end:?}"),
        _ => None,
    })
}

fn ended(events: &Receiver<Event>) -> Result<Option<i64>, String> {
    until(events, |event| match event {
        Event::Ended(end) => Some(end),
        _ => None,
    })
}

#[test]
fn a_program_is_followed_to_its_end() {
    for flags in [&[][..], &["--late"]] {
        let file = std::env::temp_dir().join("a.txt");
        let (session, events) = start(fake(flags), &[(&file, &[3, 50])]);
        let states = until(&events, |event| match event {
            Event::Breakpoints(path, states) if path == file => Some(states),
            _ => None,
        });
        assert_eq!(
            states.iter().map(|b| b.verified).collect::<Vec<_>>(),
            [true, false]
        );
        let stop = stopped(&events);
        assert_eq!((stop.reason.as_str(), stop.thread), ("breakpoint", 1));
        assert_eq!(stop.threads[0].name, "main");
        assert_eq!((stop.frames[0].line, stop.frames[1].line), (3, 1));
        assert_eq!(stop.frames[0].path(), Some(file.as_path()));

        let scopes = wait(session.scopes(stop.frames[0].id)).unwrap();
        assert!(!scopes[0].expensive && scopes[1].expensive);
        let locals = wait(session.variables(scopes[0].variables_reference)).unwrap();
        assert_eq!(
            (locals[0].name.as_str(), locals[0].value.as_str()),
            ("n", "3")
        );
        let inside = wait(session.variables(locals[1].variables_reference)).unwrap();
        assert_eq!(inside[0].value, "7");
        assert_eq!(
            wait(session.evaluate("n", Some(1), "repl")).unwrap().result,
            "3"
        );
        let unknown = wait(session.evaluate("boh", Some(1), "repl"));
        assert_eq!(unknown.unwrap_err(), "nome sconosciuto");

        session.step(Step::Over);
        let stop = stopped(&events);
        assert_eq!((stop.reason.as_str(), stop.frames[0].line), ("step", 4));
        // One added while it runs.
        session.set_breakpoints(&file, vec![7]);
        session.resume();
        assert_eq!(stopped(&events).frames[0].line, 7);
        session.resume();
        let mut printed = String::new();
        let end = until(&events, |event| match event {
            Event::Output(Output::Stdout, text) => {
                printed += &text;
                None
            }
            Event::Ended(end) => Some(end),
            _ => None,
        });
        assert_eq!((end, printed.as_str()), (Ok(Some(3)), "fine\n"));
    }
}

#[test]
fn stopping_ends_the_session_wherever_it_is() {
    let file = std::env::temp_dir().join("a.txt");
    let (mut session, events) = start(fake(&[]), &[(&file, &[2])]);
    stopped(&events);
    wait(session.stop());
    assert_eq!(ended(&events), Ok(None));
    // The adapter does not even answer.
    let (mut session, events) = start(fake(&["--mute"]), &[]);
    until(&events, |e| (e == Event::Starting).then_some(()));
    wait(session.stop());
    assert_eq!(ended(&events), Ok(None));
}

#[test]
fn failures_say_why() {
    let (_session, events) = start(fake(&["--refuse"]), &[]);
    assert_eq!(ended(&events), Err("programma inesistente".to_owned()));

    let (_session, events) = start(fake(&["--crash"]), &[]);
    let why = ended(&events).unwrap_err();
    assert!(why.contains("qualcosa è andato storto"), "{why}");

    let mut launch = fake(&[]);
    launch.adapter.program = "/non/esiste/davvero".into();
    let (_session, events) = start(launch, &[]);
    assert!(ended(&events).unwrap_err().contains("esiste"));
}

/// A project with one program, removed at the end.
struct Project(PathBuf);

impl Project {
    fn new(name: &str, main: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dap-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let manifest = "[package]\nname = \"prova\"\nedition = \"2024\"\n[workspace]\n";
        std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        std::fs::write(dir.join("src/main.rs"), main).unwrap();
        Self(dir)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_failed_build_shows_the_errors() {
    let project = Project::new("errore", "fn main() { let x: i32 = \"\"; }\n");
    let mut launch = fake(&[]);
    launch.root = project.0.clone();
    launch.build = Some(Build::Cargo(vec!["build".into()]));
    let (_session, events) = start(launch, &[]);
    let mut console = String::new();
    let end = until(&events, |event| match event {
        Event::Output(Output::Console, text) => {
            console += &text;
            None
        }
        Event::Ended(end) => Some(end),
        _ => None,
    });
    assert!(end.unwrap_err().contains("compilazione"));
    assert!(console.contains("E0308"), "{console}");
}

/// `cargo test -p editor-dap -- --ignored` with CodeLLDB installed.
#[test]
#[ignore = "vuole CodeLLDB"]
fn codelldb_debugs_a_rust_program() {
    let main = "fn doppio(n: i32) -> i32 {
    let due = n * 2;
    let tre = due + 0;
    tre
}

fn main() {
    let voci = vec![doppio(4), 5];
    println!(\"ciao {}\", voci[0]);
    eprintln!(\"errore\");
    std::process::exit(4);
}
";
    let project = Project::new("vero", main);
    let places = editor_dap::adapters::Places {
        home: std::env::home_dir(),
        ..Default::default()
    };
    let adapter = editor_dap::adapters::find("codelldb", &places).unwrap();
    let bins = editor_dap::targets::bins(&project.0, None).unwrap();
    let mut launch = Launch::new("prova", adapter, &project.0);
    launch.build = Some(Build::Cargo(bins[0].cargo()));
    let file = project.0.join("src/main.rs");
    let (session, events) = start(launch, &[(&file, &[3])]);
    let stop = stopped(&events);
    assert!(stop.frames[0].name.contains("doppio"), "{stop:?}");
    assert_eq!(stop.frames[0].line, 3);
    let frame = stop.frames[0].id;
    let scopes = wait(session.scopes(frame)).unwrap();
    let locals = wait(session.variables(scopes[0].variables_reference)).unwrap();
    let due = locals.iter().find(|v| v.name == "due").unwrap();
    assert_eq!(due.value, "8");
    let value = wait(session.evaluate("due", Some(frame), "hover")).unwrap();
    assert_eq!(value.result, "8");
    session.step(Step::Out);
    let stop = stopped(&events);
    assert!(stop.frames[0].name.contains("main"), "{stop:?}");
    session.resume();
    let (mut out, mut err) = (String::new(), String::new());
    let end = until(&events, |event| match event {
        Event::Output(Output::Stdout, text) => {
            out += &text;
            None
        }
        Event::Output(Output::Stderr, text) => {
            err += &text;
            None
        }
        Event::Ended(end) => Some(end),
        _ => None,
    });
    assert_eq!(end, Ok(Some(4)));
    assert_eq!((out.trim(), err.trim()), ("ciao 8", "errore"));
}
