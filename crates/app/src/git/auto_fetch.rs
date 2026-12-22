//! Il fetch automatico (`[git] fetch_every`): uno all'apertura e uno ogni
//! tanti minuti, senza domande e in silenzio. Un errore va solo nel log: senza
//! rete ce ne sarebbe uno ogni volta.

use std::path::PathBuf;
use std::time::Duration;

use iced::Task;

use super::{Msg, background};
use crate::{App, Message};

#[derive(Default)]
pub struct AutoFetch {
    /// The folder and the minutes in use; None: off.
    key: Option<(PathBuf, u32)>,
    /// Bumped with the key: older timers do nothing.
    generation: u64,
}

impl App {
    /// After every message: starts again when the folder or the setting
    /// changed.
    pub(super) fn sync_auto_fetch(&mut self) -> Task<Message> {
        let every = self.settings.config.git.fetch_every;
        let known = self.git.snapshot.as_ref();
        let on = every > 0 && known.is_some_and(|s| s.has_remote);
        let key = self.ws.root().filter(|_| on).map(|r| (r.to_owned(), every));
        let state = &mut self.git.auto_fetch;
        if key == state.key {
            return Task::none();
        }
        state.key = key;
        state.generation += 1;
        let generation = state.generation;
        self.auto_fetch(generation)
    }

    pub(super) fn auto_fetch(&mut self, generation: u64) -> Task<Message> {
        let state = &self.git.auto_fetch;
        let Some((root, _)) = state.key.clone().filter(|_| generation == state.generation) else {
            return Task::none();
        };
        // What is running talks to the remote, or changes the branches.
        if self.git.busy.is_some() {
            return self.fetch_later(generation);
        }
        let path = self.git_path();
        background(
            move || editor_git::fetch_quietly(&root, path.as_deref()),
            move |result| Msg::AutoFetched(generation, result),
        )
    }

    pub(super) fn auto_fetched(
        &mut self,
        generation: u64,
        result: Option<Result<(), String>>,
    ) -> Task<Message> {
        if generation != self.git.auto_fetch.generation {
            return Task::none();
        }
        match result {
            Some(Ok(())) => self.git.stale = true,
            Some(Err(e)) => tracing::info!("fetch automatico non riuscito: {e}"),
            None => {}
        }
        self.fetch_later(generation)
    }

    fn fetch_later(&self, generation: u64) -> Task<Message> {
        let every = self.git.auto_fetch.key.as_ref().map(|(_, every)| *every);
        let Some((manager, every)) = self.lsp.manager().zip(every) else {
            return Task::none();
        };
        let pause = Duration::from_secs(60 * u64::from(every));
        Task::perform(manager.sleep(pause), move |()| {
            Message::Git(Msg::AutoFetch(generation))
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::git::remote::tests::git;
    use crate::ui_test::{TempDir, Ui};
    use editor_core::Workspace;

    #[test]
    fn the_remote_is_fetched_alone() {
        let dir = TempDir::new("auto-fetch");
        let (root, other) = (dir.0.join("mio"), dir.0.join("altro"));
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "uno"]);
        git(&dir.0, &["clone", "-q", "mio", "altro"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "due"]);

        let mut ui = Ui::new(Workspace::new(&other));
        let away = |app: &crate::App| app.git.snapshot.as_ref().and_then(|s| s.away);
        // Not unless it is asked for.
        ui.wait("stato", |app| away(app) == Some((0, 0)));
        assert!(ui.app.git.auto_fetch.key.is_none());
        ui.app.settings.config.git.fetch_every = 5;
        ui.send(crate::Message::Git(super::Msg::CloseMenu));
        ui.wait("fetch", |app| away(app) == Some((0, 1)));
        assert_eq!((&ui.app.notice, &ui.app.modal), (&None, &None));

        // Without the remote: nothing but the log.
        std::fs::rename(&root, dir.0.join("via")).unwrap();
        let failed = editor_git::fetch_quietly(&other, None);
        assert!(failed.is_err());
        let generation = ui.app.git.auto_fetch.generation;
        ui.send(crate::Message::Git(super::Msg::AutoFetched(
            generation,
            Some(failed),
        )));
        assert_eq!((&ui.app.notice, &ui.app.modal), (&None, &None));
    }
}
