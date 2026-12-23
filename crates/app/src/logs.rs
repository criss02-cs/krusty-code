//! I log nell'app: dove sono, quanto si scrive, e i comandi per aprirli.

use std::path::PathBuf;

use editor_config::LogLevel;
use editor_core::{Command, Movement};
use editor_lsp::log::Log;
use iced::Task;
use tracing::level_filters::LevelFilter;

use crate::{App, Message};

#[derive(Debug, Default)]
pub struct Logs {
    /// None in the tests.
    dir: Option<PathBuf>,
    /// The last message of the status bar that was logged.
    notice: Option<String>,
}

/// Before anything else that may want to say something.
pub fn init() {
    let Some(dir) = editor_config::log_dir() else {
        return;
    };
    match editor_log::init(&dir) {
        Ok(()) => tracing::info!(
            "KrustyCode {} ({} {}), processo {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::process::id()
        ),
        Err(e) => eprintln!("krustycode: log non disponibile: {e}"),
    }
}

impl App {
    pub(crate) fn open_logs(&mut self, dir: Option<PathBuf>) {
        if let (Some(dir), Some(manager)) = (&dir, self.lsp.manager_mut()) {
            match Log::open(&dir.join(editor_log::LSP_LOG)) {
                Ok(log) => manager.set_log(log),
                Err(e) => tracing::warn!("log LSP non disponibile: {e}"),
            }
        }
        self.logs.dir = dir;
    }

    pub(crate) fn set_log_level(&self) {
        let log = &self.settings.config.log;
        editor_log::set_level(match log.level {
            LogLevel::Off => LevelFilter::OFF,
            LogLevel::Error => LevelFilter::ERROR,
            LogLevel::Warn => LevelFilter::WARN,
            LogLevel::Info => LevelFilter::INFO,
            LogLevel::Debug => LevelFilter::DEBUG,
            LogLevel::Trace => LevelFilter::TRACE,
        });
        if let Some(lsp) = self.lsp.manager().and_then(|m| m.log()) {
            lsp.set_traffic(
                log.lsp_messages || std::env::var_os(editor_lsp::log::ENV_VAR).is_some(),
            );
        }
    }

    /// What the user is told is in the log too.
    pub(crate) fn log_notice(&mut self) {
        if self.notice != self.logs.notice {
            if let Some(text) = &self.notice {
                tracing::info!("avviso: {text}");
            }
            self.logs.notice.clone_from(&self.notice);
        }
    }

    /// Opens a log at its end; if it is open already it is read again.
    pub(crate) fn open_log(&mut self, lsp: bool) -> Task<Message> {
        let path = if lsp {
            let log = self.lsp.manager().and_then(|m| m.log());
            log.map(|l| l.path().to_path_buf())
        } else {
            self.logs.dir.as_ref().map(|d| d.join(editor_log::APP_LOG))
        };
        let Some(path) = path.filter(|p| p.is_file()) else {
            self.notice = Some(t!("The log is not available").to_owned());
            return Task::none();
        };
        let task = self.open(path.clone());
        if self.ws.active_doc().buffer().path() == Some(&path) {
            // It is not watched: it changes all the time.
            self.check_docs(&[path]);
            let end = Command::Move {
                movement: Movement::DocEnd,
                extend: false,
            };
            self.ws.execute(end, 0, std::time::Instant::now());
        }
        task
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use editor_core::Workspace;

    use super::*;
    use crate::commands::Cmd;
    use crate::ui_test::{TempDir, Ui};

    #[test]
    fn the_logs_open_at_the_end_and_are_read_again() {
        let dir = TempDir::new("logs");
        let mut ui = Ui::new(Workspace::new(&dir.0));
        let run = |cmd| Message::Global(crate::Global::Run(cmd), iced::event::Status::Ignored);
        ui.send(run(Cmd::OpenLog));
        assert!(ui.app.notice.take().is_some());

        let logs = dir.0.join("log");
        ui.app.open_logs(Some(logs.clone()));
        fs::write(logs.join(editor_log::APP_LOG), "uno\n").unwrap();
        ui.send(run(Cmd::OpenLog));
        assert_eq!(ui.app.doc().rope().to_string(), "uno\n");
        assert_eq!(ui.app.primary().head, 4);
        fs::write(logs.join(editor_log::APP_LOG), "uno\ndue\n").unwrap();
        ui.send(run(Cmd::OpenLog));
        assert_eq!(ui.app.doc().rope().to_string(), "uno\ndue\n");
        assert_eq!(ui.app.primary().head, 8);

        let lsp = ui.app.lsp.manager().unwrap().log().unwrap().clone();
        lsp.traffic("prova", "-->", b"niente");
        lsp.write("prova", "err", "una riga");
        ui.send(run(Cmd::OpenLspLog));
        assert!(
            ui.app
                .doc()
                .rope()
                .to_string()
                .ends_with(" prova err una riga\n")
        );
        assert!(!ui.app.doc().rope().to_string().contains("niente"));
        assert!(ui.app.modal.is_none() && !ui.app.doc().is_modified());
    }
}
