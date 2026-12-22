//! Un adattatore finto per i test, su stdio: "esegue" un programma di dieci
//! righe, fermandosi ai breakpoint. Ogni riga eseguita incrementa `n`.
//! Argomenti: `--mute` non risponde a `initialize`; `--refuse` rifiuta
//! l'avvio; `--late` risponde a `launch` solo dopo `configurationDone`;
//! `--crash` esce appena il programma parte.

#![allow(clippy::unwrap_used)]

use std::io::{BufRead, Read, Write, stdin, stdout};

use serde_json::{Value, json};

const LINES: usize = 10;

struct Fake {
    seq: i64,
    source: Value,
    breakpoints: Vec<usize>,
    line: usize,
}

fn read() -> Option<Value> {
    let mut input = stdin().lock();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        match line.trim().split_once(": ") {
            Some((_, n)) => length = n.parse().ok()?,
            None => break,
        }
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

impl Fake {
    fn send(&mut self, mut message: Value) {
        self.seq += 1;
        message["seq"] = self.seq.into();
        let body = message.to_string();
        let mut out = stdout().lock();
        write!(out, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        out.flush().unwrap();
    }

    fn event(&mut self, name: &str, body: Value) {
        self.send(json!({ "type": "event", "event": name, "body": body }));
    }

    fn reply(&mut self, request: &Value, body: Value) {
        self.send(json!({
            "type": "response", "request_seq": request["seq"], "success": true,
            "command": request["command"], "body": body,
        }));
    }

    fn refuse(&mut self, request: &Value, why: &str) {
        self.send(json!({
            "type": "response", "request_seq": request["seq"], "success": false,
            "command": request["command"], "message": why,
        }));
    }

    /// Runs up to the next breakpoint, or to the end.
    fn run(&mut self) {
        while self.line < LINES {
            self.line += 1;
            if self.breakpoints.contains(&self.line) {
                self.event("stopped", json!({ "reason": "breakpoint", "threadId": 1 }));
                return;
            }
        }
        self.end();
    }

    fn end(&mut self) {
        self.event(
            "output",
            json!({ "category": "stdout", "output": "fine\n" }),
        );
        self.event("exited", json!({ "exitCode": 3 }));
        self.event("terminated", json!({}));
    }
}

fn main() {
    let has = |flag: &str| std::env::args().any(|a| a == flag);
    let mut fake = Fake {
        seq: 0,
        source: Value::Null,
        breakpoints: Vec::new(),
        line: 0,
    };
    let mut launch = None;
    while let Some(request) = read() {
        let args = &request["arguments"];
        match request["command"].as_str().unwrap() {
            "initialize" if has("--mute") => {}
            "initialize" => {
                let body = json!({ "supportsConfigurationDoneRequest": true });
                fake.reply(&request, body);
            }
            "launch" if has("--refuse") => fake.refuse(&request, "programma inesistente"),
            "launch" => {
                if has("--late") {
                    launch = Some(request.clone());
                } else {
                    fake.reply(&request, Value::Null);
                }
                fake.event("initialized", Value::Null);
            }
            "setBreakpoints" => {
                fake.source = args["source"].clone();
                let lines = args["breakpoints"].as_array().unwrap().iter();
                let lines = lines.map(|b| b["line"].as_u64().unwrap() as usize);
                fake.breakpoints = lines.collect();
                let states: Vec<Value> = fake
                    .breakpoints
                    .iter()
                    .map(|&line| json!({ "id": line, "verified": line <= LINES, "line": line }))
                    .collect();
                fake.reply(&request, json!({ "breakpoints": states }));
            }
            "configurationDone" => {
                fake.reply(&request, Value::Null);
                if let Some(launch) = launch.take() {
                    fake.reply(&launch, Value::Null);
                }
                if has("--crash") {
                    eprintln!("qualcosa è andato storto");
                    std::process::exit(1);
                }
                fake.run();
            }
            "threads" => {
                fake.reply(
                    &request,
                    json!({ "threads": [{ "id": 1, "name": "main" }] }),
                );
            }
            "stackTrace" => {
                let frame = |id: usize, name: &str, line| {
                    json!({ "id": id, "name": name, "line": line, "column": 1,
                            "source": fake.source })
                };
                let frames = [frame(1, "interna", fake.line), frame(2, "main", 1)];
                fake.reply(&request, json!({ "stackFrames": frames }));
            }
            "scopes" => {
                let scopes = json!([
                    { "name": "Locali", "variablesReference": 10 },
                    { "name": "Registri", "variablesReference": 11, "expensive": true },
                ]);
                fake.reply(&request, json!({ "scopes": scopes }));
            }
            "variables" if args["variablesReference"] == 10 => {
                let variables = json!([
                    { "name": "n", "value": fake.line.to_string(), "type": "i32",
                      "variablesReference": 0 },
                    { "name": "punto", "value": "{…}", "type": "Punto",
                      "variablesReference": 12 },
                ]);
                fake.reply(&request, json!({ "variables": variables }));
            }
            "variables" => {
                let variables = json!([{ "name": "x", "value": "7", "variablesReference": 0 }]);
                fake.reply(&request, json!({ "variables": variables }));
            }
            "evaluate" if args["expression"] == "n" => {
                let result = fake.line.to_string();
                fake.reply(&request, json!({ "result": result, "type": "i32" }));
            }
            "evaluate" => fake.refuse(&request, "nome sconosciuto"),
            "next" | "stepIn" | "stepOut" => {
                fake.reply(&request, Value::Null);
                fake.line += 1;
                if fake.line > LINES {
                    fake.end();
                } else {
                    fake.event("stopped", json!({ "reason": "step", "threadId": 1 }));
                }
            }
            "continue" => {
                fake.reply(&request, Value::Null);
                fake.run();
            }
            "disconnect" => {
                fake.reply(&request, Value::Null);
                return;
            }
            _ => fake.refuse(&request, "comando sconosciuto"),
        }
    }
}
