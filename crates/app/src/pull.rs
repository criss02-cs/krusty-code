//! Quello che il server sa di un documento intero e si chiede da capo quando
//! cambia (inlay hint, semantic tokens): per i documenti visibili, quando il
//! testo è fermo da [`DELAY`] o il server dice che è cambiato. Intanto quello
//! di prima segue le modifiche.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use editor_core::DocId;
use editor_lsp::ServerId;
use editor_lsp::jsonrpc::{CONTENT_MODIFIED, SERVER_CANCELLED};
use editor_lsp::lsp_types::ServerCapabilities;
use iced::Task;

use crate::{App, Message};

const DELAY: Duration = Duration::from_millis(400);

/// What an answer depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub doc: DocId,
    revision: u64,
    /// The server and its process.
    server: (ServerId, u64),
    refresh: u64,
}

struct Entry<T> {
    items: Arc<Vec<T>>,
    asked: Option<Key>,
    /// The request waiting for its answer.
    pending: Option<(ServerId, i64)>,
}

pub struct Pull<T> {
    docs: HashMap<DocId, Entry<T>>,
    /// Grows when a server says that its answers changed.
    refresh: u64,
}

impl<T> Default for Pull<T> {
    fn default() -> Self {
        Self {
            docs: HashMap::new(),
            refresh: 0,
        }
    }
}

impl<T> Pull<T> {
    pub fn of(&self, doc: DocId) -> Arc<Vec<T>> {
        let entry = self.docs.get(&doc);
        entry.map(|e| e.items.clone()).unwrap_or_default()
    }

    pub fn refresh(&mut self) {
        self.refresh += 1;
    }

    pub fn clear(&mut self) {
        self.docs.clear();
    }

    /// Follows an edit of the text.
    pub fn update(&mut self, doc: DocId, f: impl FnOnce(&[T]) -> Vec<T>) {
        if let Some(entry) = self.docs.get_mut(&doc).filter(|e| !e.items.is_empty()) {
            entry.items = Arc::new(f(&entry.items));
        }
    }

    /// Nothing newer was asked.
    pub fn is_current(&self, key: Key) -> bool {
        self.docs
            .get(&key.doc)
            .is_some_and(|e| e.asked == Some(key))
    }

    pub fn sent(&mut self, key: Key, request: i64) {
        if let Some(entry) = self.docs.get_mut(&key.doc) {
            entry.pending = Some((key.server.0, request));
        }
    }

    /// The answer to `key`, if it is still wanted.
    pub fn answered(&mut self, key: Key, items: Arc<Vec<T>>) {
        if self.is_current(key)
            && let Some(entry) = self.docs.get_mut(&key.doc)
        {
            entry.pending = None;
            entry.items = items;
        }
    }

    /// What to ask now, and whether to wait for the text to be still;
    /// `keys`: of the documents on screen, without one if their server has
    /// nothing to give. Then the requests to cancel.
    #[expect(clippy::type_complexity, reason = "used once, by `App::pull`")]
    fn due(&mut self, keys: Vec<(DocId, Option<Key>)>) -> (Vec<(Key, bool)>, Vec<(ServerId, i64)>) {
        let (mut due, mut old) = (Vec::new(), Vec::new());
        for (id, key) in keys {
            let Some(key) = key else {
                self.docs.remove(&id);
                continue;
            };
            let entry = self.docs.entry(id).or_insert_with(|| Entry {
                items: Arc::default(),
                asked: None,
                pending: None,
            });
            if entry.asked != Some(key) {
                let edited = entry.asked.is_some_and(|a| a.revision != key.revision);
                entry.asked = Some(key);
                old.extend(entry.pending.take());
                due.push((key, edited));
            }
        }
        (due, old)
    }
}

/// The server dropped the request because something changed.
pub fn is_outdated(e: &editor_lsp::Error) -> bool {
    matches!(e, editor_lsp::Error::Response(e)
        if matches!(e.code, CONTENT_MODIFIED | SERVER_CANCELLED))
}

impl App {
    /// After every message: asks for what changed in the documents on
    /// screen, with `ask` or, while the text changes, later with `wait`.
    pub(crate) fn pull<T>(
        &mut self,
        pull: fn(&mut App) -> &mut Pull<T>,
        offered: fn(&ServerCapabilities) -> bool,
        ask: fn(&mut App, Key) -> Task<Message>,
        wait: fn(Key) -> Message,
    ) -> Task<Message> {
        let refresh = pull(self).refresh;
        let key = |doc| {
            let manager = self.lsp.manager()?;
            let server = manager.server_of(doc)?;
            if !offered(server.capabilities.as_ref()?) {
                return None;
            }
            // Not before `didOpen`.
            manager.target(doc)?;
            Some(Key {
                doc,
                revision: self.ws.get(doc)?.revision(),
                server: (server.id, server.process),
                refresh,
            })
        };
        let keys = self.ws.visible().into_iter().map(|d| (d, key(d))).collect();
        let open: Vec<DocId> = self.ws.ids().collect();
        let state = pull(self);
        state.docs.retain(|id, _| open.contains(id));
        let (due, old) = state.due(keys);
        for (server, request) in old {
            self.lsp.cancel(server, request);
        }
        Task::batch(due.into_iter().map(|(key, edited)| {
            if edited {
                self.pull_later(key, wait)
            } else {
                ask(self, key)
            }
        }))
    }

    pub(crate) fn pull_later(&self, key: Key, wait: fn(Key) -> Message) -> Task<Message> {
        self.lsp.manager().map_or_else(Task::none, |manager| {
            Task::perform(manager.sleep(DELAY), move |()| wait(key))
        })
    }
}
