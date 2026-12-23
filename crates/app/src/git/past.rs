//! Il confronto di un file di un commit con com'era nel genitore: occupa il
//! posto dell'editor come quello con l'ultimo commit, ma non tocca il
//! documento che c'è sotto.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor_core::PaneId;
use editor_core::ropey::Rope;
use editor_git::{CommitFile, Hunk, Oid};
use editor_syntax::{Syntax, language};
use iced::widget::{operation, row, space};
use iced::{Element, Length, Task};

use super::{Compare, Highlighted, Msg, background, compare_frame, tool};
use crate::widget::EDITOR_ID;
use crate::widget::diff::{DiffView, Side};
use crate::{App, Message};

/// A commit and the position of one of its files.
pub type Key = (Oid, usize);

pub struct Past {
    key: Key,
    parent: Option<Oid>,
    path: PathBuf,
    /// The line to start from, in the commit.
    line: Option<usize>,
    diff: State,
}

enum State {
    Reading,
    /// Not a text.
    Nothing,
    Ready(PastDiff),
}

/// The two texts, with their highlighting.
#[derive(Debug, Clone)]
pub struct PastDiff {
    old: (Rope, Highlighted),
    new: (Rope, Highlighted),
    hunks: Vec<Hunk>,
}

impl Past {
    pub fn key(&self) -> Key {
        self.key
    }

    pub fn hunks(&self) -> &[Hunk] {
        match &self.diff {
            State::Ready(diff) => &diff.hunks,
            State::Reading | State::Nothing => &[],
        }
    }
}

fn highlighted(text: &str, path: &Path) -> (Rope, Highlighted) {
    let rope = Rope::from_str(text);
    let syntax = language::detect(Some(path), &rope)
        .filter(|_| !crate::huge::is_huge(&rope))
        .and_then(Syntax::new);
    let syntax = syntax.map(|mut syntax| {
        syntax.parse(&rope, None);
        Arc::new(syntax)
    });
    (rope, Highlighted(syntax))
}

impl App {
    /// A file of a commit, over the editor of the active pane.
    pub(super) fn open_past(&mut self, commit: Oid, index: usize) -> Task<Message> {
        let Some(files) = self.git.history.files(commit) else {
            return Task::none();
        };
        let Some(file) = files.files.get(index).cloned() else {
            return Task::none();
        };
        self.show_past((commit, index), files.parent, file, None)
    }

    pub(super) fn show_past(
        &mut self,
        (commit, index): Key,
        parent: Option<Oid>,
        file: CommitFile,
        line: Option<usize>,
    ) -> Task<Message> {
        let Some(root) = self.ws.root().map(Path::to_path_buf) else {
            return Task::none();
        };
        self.git.centered += 1;
        self.git.compare = Some(Compare {
            pane: self.ws.pane(),
            doc: self.ws.active_id(),
            at: 0,
            seen: (self.doc().revision(), self.primary()),
            syntax: None,
            parsing: false,
            past: Some(Past {
                key: (commit, index),
                parent,
                path: file.path.clone(),
                line,
                diff: State::Reading,
            }),
        });
        let read = background(
            move || {
                let (old, new) = file.texts(&root)?;
                Some(PastDiff {
                    hunks: editor_git::hunks(&old, &new),
                    old: highlighted(&old, file.from.as_ref().unwrap_or(&file.path)),
                    new: highlighted(&new, &file.path),
                })
            },
            move |diff| Msg::Past(commit, index, diff.flatten()),
        );
        // Also from one comparison to another.
        Task::batch([read, operation::focus(EDITOR_ID)])
    }

    pub(super) fn past_read(&mut self, key: Key, diff: Option<PastDiff>) {
        if let Some(compare) = self.git.compare.as_mut()
            && let Some(past) = compare.past.as_mut()
            && past.key == key
        {
            if let Some((diff, line)) = diff.as_ref().zip(past.line) {
                let at = diff.hunks.iter().position(|h| h.new.contains(&line));
                compare.at = at.unwrap_or(0);
                self.git.centered += 1;
            }
            past.diff = diff.map_or(State::Nothing, State::Ready);
        }
    }

    pub(super) fn open_from_past(&mut self, path: PathBuf) -> Task<Message> {
        let from = self.place();
        let before = self.ws.active_id();
        let task = self.open(path);
        if self.ws.active_id() != before {
            self.nav.push(from);
        }
        task
    }

    pub(super) fn past_view<'a>(
        &'a self,
        pane: PaneId,
        compare: &Compare,
        past: &'a Past,
    ) -> Element<'a, Message> {
        let name = past.path.file_name().unwrap_or_default().to_string_lossy();
        let commit = past.key.0.short();
        let commits = match past.parent {
            Some(parent) => format!("{} ↔ {commit}", parent.short()),
            None => commit,
        };
        let count = past.hunks().len();
        let state = match &past.diff {
            State::Reading => t!("Comparing…").to_owned(),
            State::Nothing => t!("Not text, or too large").to_owned(),
            State::Ready(_) if count == 0 => t!("No differences in the text").to_owned(),
            State::Ready(_) => tf!("{i} of {n}", i = compare.at.min(count - 1) + 1, n = count),
        };
        let body: Element<'_, Message> = match &past.diff {
            State::Ready(diff) => {
                let side = |(text, syntax): &'a (Rope, Highlighted)| Side {
                    text,
                    syntax: syntax.0.as_deref(),
                };
                DiffView::new(
                    side(&diff.old),
                    side(&diff.new),
                    &diff.hunks,
                    &self.theme,
                    &self.settings.font,
                    move |e| Message::Git(Msg::Compare(pane, e)),
                    (&self.keymap, self.chord.is_some()),
                )
                .active(pane == self.ws.pane())
                .revertible(false)
                .center(self.git.centered, compare.at)
                .into()
            }
            State::Reading | State::Nothing => space().height(Length::Fill).into(),
        };
        let open = tool(
            t!("Open File"),
            Msg::OpenFile(past.path.clone()),
            &self.theme,
        );
        // Not if it is gone since.
        let open = past.path.is_file().then_some(open);
        let tools = row![open, tool(t!("Close"), Msg::Leave, &self.theme)].spacing(crate::ui::GRID);
        let title = format!("{name}    {commits}    {state}");
        compare_frame(title, count, tools.into(), body, &self.theme)
    }
}
