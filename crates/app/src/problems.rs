//! La tab "Problemi" del pannello in basso: errori, avvisi e informazioni
//! di tutti i file, anche quelli non aperti, raggruppati per file. Per un
//! documento aperto le posizioni sono quelle mappate sul testo attuale;
//! per gli altri quelle pubblicate dal server.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use editor_core::Command;
use editor_lsp::Encoding;
use editor_lsp::lsp_types::Position;
use iced::widget::{Column, container, operation, row, scrollable};
use iced::{Alignment, Element, Length, Padding, Task};

use crate::diagnostics::Severity;
use crate::goto::Jump;
use crate::terminal::Cover;
use crate::theme::color;
use crate::ui::{self, GRID, Icon, RowState};
use crate::{App, Message, widget};

/// Rows built at most: the list builds them all.
const MAX_ROWS: usize = 1000;

#[derive(Debug, Clone)]
pub enum Msg {
    Show,
    Open(PathBuf, Place),
}

/// Where a problem is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// In the text of the open document.
    Char(usize),
    /// As the server published it, for a file that is not open.
    Lsp(Position, Encoding),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub severity: Severity,
    pub message: String,
    /// Source and code (`rustc E0308`).
    pub detail: String,
    /// From 1.
    pub line: usize,
    pub column: usize,
    pub place: Place,
}

fn detail(source: Option<&str>, code: Option<&str>) -> String {
    [source, code]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

impl App {
    /// The problems per file (hints excluded), files sorted by path and
    /// problems by position.
    pub(crate) fn problems(&self) -> BTreeMap<PathBuf, Vec<Problem>> {
        let mut files: BTreeMap<PathBuf, Vec<Problem>> = BTreeMap::new();
        let mut seen = HashSet::new();
        for (path, file) in self.diagnostics.files() {
            let doc = self
                .ws
                .find_path(path)
                .filter(|&doc| self.diagnostics.has_doc(doc));
            let list = files.entry(path.clone()).or_default();
            match doc.and_then(|doc| Some((doc, self.ws.get(doc)?))) {
                Some((id, doc)) => {
                    // Two servers for one file: the document has those of one.
                    if !seen.insert(id) {
                        continue;
                    }
                    let rope = doc.rope();
                    for d in self.diagnostics.of(id) {
                        if d.severity == Severity::Hint {
                            continue;
                        }
                        let start = d.start.min(rope.len_chars());
                        let line = rope.char_to_line(start);
                        list.push(Problem {
                            severity: d.severity,
                            message: d.message.clone(),
                            detail: detail(d.source.as_deref(), d.code.as_deref()),
                            line: line + 1,
                            column: start - rope.line_to_char(line) + 1,
                            place: Place::Char(start),
                        });
                    }
                }
                None => {
                    for d in &file.items {
                        if d.severity == Severity::Hint {
                            continue;
                        }
                        list.push(Problem {
                            severity: d.severity,
                            message: d.message.clone(),
                            detail: detail(d.source.as_deref(), d.code.as_deref()),
                            line: d.start.line as usize + 1,
                            column: d.start.character as usize + 1,
                            place: Place::Lsp(d.start, file.encoding),
                        });
                    }
                }
            }
        }
        files.retain(|_, list| !list.is_empty());
        for list in files.values_mut() {
            list.sort_by_key(|p| (p.line, p.column, p.severity));
        }
        files
    }

    /// Shows the tab, or hides the panel if it is already shown.
    pub(crate) fn toggle_problems(&mut self) -> Task<Message> {
        let t = &mut self.terminals;
        if t.visible && t.cover == Some(Cover::Problems) {
            t.visible = false;
            return Task::none();
        }
        t.visible = true;
        t.cover = Some(Cover::Problems);
        // The keyboard leaves the terminal, now covered.
        operation::focus(widget::EDITOR_ID)
    }

    pub(crate) fn problem_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Show => {
                self.terminals.cover = Some(Cover::Problems);
                operation::focus(widget::EDITOR_ID)
            }
            Msg::Open(path, Place::Lsp(position, encoding)) => self.jump(Jump {
                path,
                position,
                encoding,
            }),
            Msg::Open(path, Place::Char(pos)) => {
                let from = self.place();
                let Some(id) = self.ws.find_path(&path) else {
                    return Task::none();
                };
                self.ws.activate(id);
                self.nav.push(from);
                let pos = pos.min(self.doc().rope().len_chars());
                self.execute(Command::SetCursor { pos, extend: false });
                self.center += 1;
                operation::focus(widget::EDITOR_ID)
            }
        }
    }

    /// The list, in the panel below the editors.
    pub(crate) fn problems_view(&self) -> Element<'_, Message> {
        let theme = &self.theme;
        let ui = theme.ui;
        let d = theme.diagnostics;
        let muted = color(ui.muted);
        let files = self.problems();
        if files.is_empty() {
            return container(ui::label(t!("No problems")).color(muted))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .into();
        }
        let mut list = Column::new();
        let mut rows = 0;
        'files: for (path, problems) in files {
            if rows >= MAX_ROWS {
                list = list.push(
                    container(ui::small(t!("Other problems not shown")).color(muted))
                        .padding([GRID, 2.0 * GRID]),
                );
                break;
            }
            let rel = self.label(&path);
            let (dir, name) = match rel.rsplit_once('/') {
                Some((dir, name)) => (dir.to_owned(), name.to_owned()),
                None => (String::new(), rel),
            };
            let header = row![
                ui::file_mark(&path, theme),
                ui::label(name).color(color(ui.foreground)),
                container(ui::small(dir).color(muted))
                    .width(Length::Fill)
                    .clip(true),
                ui::small(problems.len().to_string()).color(muted),
            ]
            .spacing(1.5 * GRID)
            .align_y(Alignment::Center);
            list = list.push(
                container(header)
                    .height(ui::ROW)
                    .padding([0.0, 2.0 * GRID])
                    .align_y(Alignment::Center),
            );
            rows += 1;
            for p in problems {
                if rows >= MAX_ROWS {
                    continue 'files;
                }
                rows += 1;
                let (which, tint) = match p.severity {
                    Severity::Error => (Icon::Error, d.error),
                    Severity::Warning => (Icon::Warning, d.warning),
                    _ => (Icon::Info, d.info),
                };
                let message = p.message.lines().next().unwrap_or_default().to_owned();
                let content = row![
                    ui::icon(which, 14.0, color(tint)),
                    container(
                        row![
                            ui::label(message).color(color(ui.foreground)),
                            ui::small(p.detail).color(muted),
                        ]
                        .spacing(1.5 * GRID)
                        .align_y(Alignment::Center)
                    )
                    .width(Length::Fill)
                    .clip(true),
                    ui::small(format!("{}:{}", p.line, p.column))
                        .font(ui::MONO)
                        .color(muted),
                ]
                .spacing(1.5 * GRID)
                .align_y(Alignment::Center);
                let content = container(content).padding(Padding::ZERO.left(3.0 * GRID));
                list = list.push(
                    ui::list_row(content, RowState::Normal, theme)
                        .on_press(Message::Problems(Msg::Open(path.clone(), p.place))),
                );
            }
        }
        let list = scrollable(list.padding(Padding::ZERO.bottom(GRID)))
            .direction(ui::list_bar())
            .height(Length::Fill);
        list.into()
    }
}

#[cfg(test)]
mod tests {
    use editor_core::Workspace;
    use editor_lsp::lsp_types;

    use super::*;
    use crate::commands::Cmd;
    use crate::diagnostics::Diagnostic;
    use crate::ui_test::{TempDir, Ui};

    fn diagnostic(start: usize, severity: Severity, message: &str) -> Diagnostic {
        Diagnostic {
            start,
            end: start + 1,
            severity,
            message: message.to_owned(),
            source: Some("prova".to_owned()),
            code: None,
            raw: lsp_types::Diagnostic::default(),
            server: 0,
        }
    }

    #[test]
    fn the_list_shows_the_problems_and_goes_to_them() {
        let dir = TempDir::new("problems");
        let mut ws = Workspace::new(&dir.0);
        let path = dir.write("a.txt", "uno\ndue tre\n");
        ws.open(&path).unwrap();
        let other = dir.write("b.txt", "zero\nuno\n");
        let mut ui = Ui::new(ws);
        let doc = ui.app.ws.active_id();
        ui.app.diagnostics.set_for_tests(
            doc,
            path.clone(),
            vec![
                diagnostic(8, Severity::Warning, "secondo"),
                diagnostic(1, Severity::Error, "primo\naltre righe"),
                diagnostic(2, Severity::Hint, "nascosto"),
            ],
        );
        // A file that is not open: the position as published.
        let start = Position::new(1, 2);
        let published = lsp_types::Diagnostic {
            range: lsp_types::Range::new(start, start),
            message: "chiuso".to_owned(),
            ..lsp_types::Diagnostic::default()
        };
        let server = (1, Encoding::Utf16);
        let diags = &mut ui.app.diagnostics;
        diags.publish(server, other.clone(), None, None, vec![published]);

        let files = ui.app.problems();
        let problems: Vec<_> = files.values().flatten().collect();
        let messages: Vec<_> = problems.iter().map(|p| p.message.as_str()).collect();
        assert_eq!(messages, ["primo\naltre righe", "secondo", "chiuso"]);
        assert_eq!((problems[1].line, problems[1].column), (2, 5));
        assert_eq!((problems[2].line, problems[2].column), (2, 3));

        // The counts of the status bar open it.
        let show = || Message::Status(crate::status_bar::Msg::Run(Cmd::Problems));
        ui.send(show());
        assert!(ui.app.terminals.visible && ui.app.terminals.cover == Some(Cover::Problems));
        ui.shot("problems");
        ui.send(Message::Problems(Msg::Open(path.clone(), Place::Char(8))));
        assert_eq!(ui.app.primary().head, 8);
        ui.send(Message::Problems(Msg::Open(
            other.clone(),
            problems[2].place,
        )));
        assert_eq!(ui.app.doc().buffer().path(), Some(other.as_path()));
        assert_eq!(ui.app.primary().head, 7);
        // Again: the panel hides.
        ui.send(show());
        assert!(!ui.app.terminals.visible);
    }
}
