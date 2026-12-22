//! La connessione con un adattatore: richieste numerate e le loro risposte,
//! eventi. Il framing è quello di LSP, i messaggi no.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use editor_lsp::log::Log;
use editor_lsp::transport::{FrameReader, write_frame};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};

/// An event of the adapter: its name and body.
pub type Event = (String, Value);

type Answer = Result<Value, String>;

struct State {
    /// `None` once the connection is over.
    pending: Option<HashMap<i64, oneshot::Sender<Answer>>>,
    seq: i64,
}

struct Inner {
    out: mpsc::UnboundedSender<Vec<u8>>,
    state: Mutex<State>,
}

#[derive(Clone)]
pub struct Client(Arc<Inner>);

impl Client {
    /// The events come from the receiver, which ends with the connection.
    pub fn connect<R, W>(
        reader: R,
        mut writer: W,
        name: String,
        log: Option<Log>,
        rt: &Handle,
    ) -> (Self, mpsc::UnboundedReceiver<Event>)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (out, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (events, events_rx) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            out,
            state: Mutex::new(State {
                pending: Some(HashMap::new()),
                seq: 1,
            }),
        });
        let traffic = log.clone().map(|log| (log, name.clone()));
        rt.spawn(async move {
            while let Some(body) = out_rx.recv().await {
                if let Some((log, name)) = &traffic {
                    log.traffic(name, "-->", &body);
                }
                if write_frame(&mut writer, &body).await.is_err() {
                    break;
                }
            }
        });
        let client = Self(inner);
        let this = client.clone();
        rt.spawn(async move {
            let mut reader = FrameReader::new(reader);
            loop {
                let body = match reader.read().await {
                    Ok(Some(body)) => body,
                    Ok(None) => break,
                    Err(e) => {
                        tracing::debug!("{name}: lettura fallita: {e}");
                        break;
                    }
                };
                if let Some(log) = &log {
                    log.traffic(&name, "<--", &body);
                }
                match serde_json::from_slice::<Value>(&body) {
                    Ok(message) => this.received(message, &events),
                    Err(e) => tracing::warn!("{name}: messaggio non valido: {e}"),
                }
            }
            // Their senders are dropped: who waits gets an error.
            if let Ok(mut state) = this.0.state.lock() {
                state.pending = None;
            }
        });
        (client, events_rx)
    }

    fn received(&self, mut message: Value, events: &mpsc::UnboundedSender<Event>) {
        let body = message["body"].take();
        match message["type"].as_str() {
            Some("response") => {
                let waiting = self.0.state.lock().ok().and_then(|mut state| {
                    let seq = message["request_seq"].as_i64()?;
                    state.pending.as_mut()?.remove(&seq)
                });
                let answer = if message["success"].as_bool() == Some(true) {
                    Ok(body)
                } else {
                    Err(error_text(&message, &body))
                };
                if let Some(waiting) = waiting {
                    // Nobody waits any more: fine.
                    let _ = waiting.send(answer);
                }
            }
            Some("event") => {
                if let Some(name) = message["event"].as_str() {
                    let _ = events.send((name.to_owned(), body));
                }
            }
            // We declare no support for what an adapter may ask.
            Some("request") => {
                let command = &message["command"];
                self.send(json!({
                    "type": "response",
                    "request_seq": message["seq"],
                    "success": false,
                    "command": command,
                    "message": "non supportato",
                }));
            }
            _ => {}
        }
    }

    fn send(&self, mut message: Value) {
        let Ok(mut state) = self.0.state.lock() else {
            return;
        };
        message["seq"] = state.seq.into();
        state.seq += 1;
        // Closed: who waits for an answer is told by its own channel.
        let _ = self.0.out.send(message.to_string().into_bytes());
    }

    /// Sent at once, whether or not the result is awaited.
    pub fn request(
        &self,
        command: &str,
        arguments: Value,
    ) -> impl Future<Output = Answer> + Send + 'static + use<> {
        let (tx, rx) = oneshot::channel();
        if let Ok(mut state) = self.0.state.lock() {
            let seq = state.seq;
            state.seq += 1;
            if let Some(pending) = &mut state.pending {
                pending.insert(seq, tx);
                let message = json!({
                    "seq": seq,
                    "type": "request",
                    "command": command,
                    "arguments": arguments,
                });
                let _ = self.0.out.send(message.to_string().into_bytes());
            }
        }
        async move {
            rx.await
                .unwrap_or_else(|_| Err("l'adattatore di debug si è fermato".to_owned()))
        }
    }
}

/// The error for the user: `body.error.format` with its variables, otherwise
/// `message`.
fn error_text(message: &Value, body: &Value) -> String {
    let error = &body["error"];
    if let Some(format) = error["format"].as_str() {
        let mut text = format.to_owned();
        for (name, value) in error["variables"].as_object().into_iter().flatten() {
            let value = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            text = text.replace(&format!("{{{name}}}"), &value);
        }
        return text;
    }
    message["message"]
        .as_str()
        .unwrap_or("errore sconosciuto")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_readable() {
        let message = json!({ "message": "breve" });
        assert_eq!(error_text(&message, &Value::Null), "breve");
        let body = json!({ "error": { "format": "manca {file}", "variables": { "file": "a" } } });
        assert_eq!(error_text(&message, &body), "manca a");
    }

    #[tokio::test]
    async fn answers_find_their_request_and_the_end_is_an_error() {
        let (ours, theirs) = tokio::io::duplex(4096);
        let (r, w) = tokio::io::split(ours);
        let (client, mut events) = Client::connect(r, w, "finto".into(), None, &Handle::current());
        let (r, mut w) = tokio::io::split(theirs);
        let mut reader = FrameReader::new(r);
        let a = client.request("a", json!({}));
        let b = client.request("b", json!({}));
        let c = client.request("c", json!({}));
        for _ in 0..3 {
            reader.read().await.unwrap().unwrap();
        }
        for message in [
            json!({ "type": "event", "event": "output", "body": { "output": "x" } }),
            json!({ "type": "response", "request_seq": 2, "success": true, "body": 7 }),
            json!({ "type": "response", "request_seq": 1, "success": false, "message": "no" }),
            json!({ "seq": 9, "type": "request", "command": "runInTerminal" }),
        ] {
            write_frame(&mut w, message.to_string().as_bytes())
                .await
                .unwrap();
        }
        assert_eq!(b.await, Ok(json!(7)));
        assert_eq!(a.await, Err("no".to_owned()));
        assert_eq!(events.recv().await.unwrap().0, "output");
        // What it asks is refused, not ignored: it would wait for ever.
        let refused = reader.read().await.unwrap().unwrap();
        let refused: Value = serde_json::from_slice(&refused).unwrap();
        assert_eq!(refused["request_seq"], 9);
        assert_eq!(refused["success"], false);
        drop((reader, w));
        assert!(c.await.is_err());
        assert!(client.request("d", json!({})).await.is_err());
        assert!(events.recv().await.is_none());
    }
}
