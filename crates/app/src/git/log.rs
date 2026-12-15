//! L'elenco dei commit nella vista GIT: letto in un thread quando la vista è
//! aperta, con il grafo disegnato a fianco.

use std::collections::HashMap;
use std::path::Path;

use editor_git::{Commit, CommitFiles, Graph, Log, Oid, RefKind};
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{Tree, Widget};
use iced::widget::{Column, button, column, container, mouse_area, row, text, tooltip};
use iced::{
    Alignment, Border, Color, Element, Length, Rectangle, Renderer, Size, Task, Theme, mouse,
};

use super::{MAX_FILES, Msg, SIZE, background, file_cell};
use crate::file_tree::Mode;
use crate::theme::{AppTheme, color};
use crate::{App, Message};

/// Commits read at first, and added by "Mostra altri".
const PAGE: usize = 200;
const ROW: f32 = 24.0;
/// Width of a column of the graph.
const LANE: f32 = 11.0;
/// Columns drawn, at most: the others are on the last one.
const MAX_LANES: usize = 8;
const LINE: f32 = 2.0;
const DOT: f32 = 9.0;
/// Lines of the message in the tooltip.
const MAX_MESSAGE: usize = 20;

/// What a list was read for: the generations of folder and commits, and how
/// many.
pub type Key = (u64, u64, usize);

#[derive(Default)]
pub struct History {
    log: Log,
    /// None: never read.
    read: Option<Key>,
    running: bool,
    /// Pages after the first.
    more: usize,
    /// Only the title is shown.
    pub collapsed: bool,
    /// The commits whose files are shown.
    open: HashMap<Oid, Files>,
}

enum Files {
    Reading,
    Failed,
    Ready(CommitFiles),
}

impl History {
    pub fn is_empty(&self) -> bool {
        self.log.commits.is_empty()
    }

    /// For another folder; a reading of the old one may still be running.
    pub fn clear(&mut self) {
        *self = Self {
            running: self.running,
            collapsed: self.collapsed,
            ..Self::default()
        };
    }

    pub fn toggle(&mut self) {
        self.collapsed = !self.collapsed;
    }

    pub fn files_read(&mut self, oid: Oid, files: Option<CommitFiles>) {
        // Not if it was closed meanwhile.
        if let Some(entry) = self.open.get_mut(&oid) {
            *entry = files.map_or(Files::Failed, Files::Ready);
        }
    }

    pub fn files(&self, oid: Oid) -> Option<&CommitFiles> {
        match self.open.get(&oid)? {
            Files::Ready(files) => Some(files),
            Files::Reading | Files::Failed => None,
        }
    }

    /// The title of the list: a click hides it or shows it.
    pub fn title<'a>(&self, theme: &AppTheme) -> Element<'a, Msg> {
        let arrow = if self.collapsed { "▸" } else { "▾" };
        let muted = color(theme.ui.muted);
        let words = row![
            text(arrow).size(18).line_height(iced::Pixels(14.0)),
            text("COMMIT").size(11)
        ]
        .spacing(5)
        .align_y(Alignment::Center);
        let title = container(words)
            .width(Length::Fill)
            .padding([6, 10])
            .style(move |_| container::Style::default().color(muted));
        mouse_area(title)
            .on_press(Msg::ToggleCommits)
            .interaction(mouse::Interaction::Pointer)
            .into()
    }

    /// The rows of the list; `shown` is the file in the comparison.
    pub fn view<'a>(
        &'a self,
        root: &Path,
        shown: Option<(Oid, usize)>,
        theme: &AppTheme,
    ) -> Element<'a, Msg> {
        let mut rows = Column::new();
        for commit in &self.log.commits {
            let open = self.open.get(&commit.oid);
            rows = rows.push(commit_row(commit, open.is_some(), theme));
            let note = |s: String| {
                let words = text(s).size(SIZE).color(color(theme.ui.muted));
                below(commit, container(words).padding([0, 10]).into(), theme)
            };
            let files = match open {
                None => continue,
                Some(Files::Reading) => {
                    rows = rows.push(note("Lettura…".to_owned()));
                    continue;
                }
                Some(Files::Failed) => {
                    rows = rows.push(note("Commit non leggibile".to_owned()));
                    continue;
                }
                Some(Files::Ready(files)) => &files.files,
            };
            if files.is_empty() {
                rows = rows.push(note("Nessun file cambiato".to_owned()));
            }
            for (i, file) in files.iter().enumerate().take(MAX_FILES) {
                let info = (file.path.as_path(), file.status, file.from.as_deref());
                let selected = shown == Some((commit.oid, i));
                let cell = mouse_area(file_cell(info, root, selected, theme))
                    .on_press(Msg::OpenPast(commit.oid, i))
                    .interaction(mouse::Interaction::Pointer);
                rows = rows.push(below(commit, cell.into(), theme));
            }
            if files.len() > MAX_FILES {
                let others = files.len() - MAX_FILES;
                rows = rows.push(note(format!("… altri {others} file")));
            }
        }
        if self.log.more {
            let accent = color(theme.ui.accent);
            let label = if self.running {
                "Lettura…"
            } else {
                "Mostra altri"
            };
            rows = rows.push(
                button(text(label).size(SIZE).color(accent))
                    .padding([5, 10])
                    .style(|_: &Theme, _| button::Style::default())
                    .on_press(Msg::MoreCommits),
            );
        }
        rows.into()
    }
}

impl App {
    /// Reads the commits again if they changed, only while they are shown.
    pub(super) fn sync_git_log(&mut self) -> Task<Message> {
        let shown = self.sidebar.visible && self.sidebar.mode == Mode::Git;
        let Some(root) = self.ws.root().filter(|_| shown) else {
            return Task::none();
        };
        let git = &mut self.git;
        let limit = PAGE * (git.history.more + 1);
        let key = (git.folder, git.commits, limit);
        if git.history.running || git.history.read == Some(key) {
            return Task::none();
        }
        git.history.running = true;
        let root = root.to_path_buf();
        background(
            move || Log::read(&root, limit),
            move |result| {
                let log = match result {
                    Some(Ok(log)) => Some(log.unwrap_or_default()),
                    Some(Err(e)) => {
                        eprintln!("krustycode: commit non leggibili: {e}");
                        None
                    }
                    None => None,
                };
                Msg::Log(key, log)
            },
        )
    }

    pub(super) fn log_read(&mut self, key: Key, log: Option<Log>) {
        let history = &mut self.git.history;
        history.running = false;
        if key.0 != self.git.folder {
            return;
        }
        // Even if unreadable: it is not tried again until something changes.
        history.read = Some(key);
        if let Some(log) = log {
            history.log = log;
        }
    }

    pub(super) fn toggle_commit(&mut self, oid: Oid) -> Task<Message> {
        let history = &mut self.git.history;
        if history.open.remove(&oid).is_some() {
            return Task::none();
        }
        let Some(root) = self.ws.root().map(Path::to_path_buf) else {
            return Task::none();
        };
        history.open.insert(oid, Files::Reading);
        background(
            move || CommitFiles::read(&root, oid),
            move |result| {
                let files = match result {
                    Some(Ok(files)) => Some(files),
                    Some(Err(e)) => {
                        eprintln!("krustycode: commit {} non leggibile: {e}", oid.short());
                        None
                    }
                    None => None,
                };
                Msg::CommitFiles(oid, files)
            },
        )
    }

    pub(super) fn more_commits(&mut self) {
        let history = &mut self.git.history;
        if !history.running && history.log.more {
            history.more += 1;
        }
    }
}

/// A row under a commit: its lines of the graph go on.
fn below<'a>(commit: &'a Commit, content: Element<'a, Msg>, theme: &AppTheme) -> Element<'a, Msg> {
    let graph = GraphCell::new(&commit.graph, Dot::None, theme);
    row![graph, container(content).width(Length::Fill)]
        .height(ROW)
        .align_y(Alignment::Center)
        .into()
}

fn commit_row<'a>(commit: &'a Commit, open: bool, theme: &AppTheme) -> Element<'a, Msg> {
    let ui = theme.ui;
    let muted = color(ui.muted);
    let one_line = |s: &'a str| text(s).size(SIZE).wrapping(text::Wrapping::None);
    let is_head = commit.refs.iter().any(|(k, _)| *k == RefKind::Current);
    let dot = if is_head { Dot::Head } else { Dot::Commit };
    let label = row![
        one_line(&commit.summary),
        one_line(&commit.author).size(SIZE - 1).color(muted)
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let mut cells = row![
        GraphCell::new(&commit.graph, dot, theme),
        container(label).width(Length::Fill).clip(true),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if let Some((kind, name)) = commit.refs.first() {
        cells = cells.push(badge(*kind, one_line(name), theme));
    }
    if commit.refs.len() > 1 {
        let others = text(format!("+{}", commit.refs.len() - 1)).size(SIZE - 2);
        cells = cells.push(others.color(muted));
    }
    if commit.local_only {
        cells = cells.push(text("↑").size(SIZE).color(color(ui.accent)));
    }
    let cells = container(cells)
        .height(ROW)
        .padding(iced::Padding::default().right(10))
        .align_y(Alignment::Center)
        .style({
            let bg = open.then(|| color(ui.current_line).into());
            move |_| container::Style {
                background: bg,
                ..container::Style::default()
            }
        });
    let cells = mouse_area(cells)
        .on_press(Msg::ToggleCommit(commit.oid))
        .interaction(mouse::Interaction::Pointer);
    tooltip(cells, details(commit, theme), tooltip::Position::Right)
        .gap(4)
        .into()
}

fn badge<'a>(kind: RefKind, name: text::Text<'a>, theme: &AppTheme) -> Element<'a, Msg> {
    let tint = color(match kind {
        RefKind::Current => theme.ui.accent,
        RefKind::Branch => theme.git.added,
        RefKind::Remote => theme.terminal.magenta,
        RefKind::Tag => theme.git.modified,
    });
    container(name.size(SIZE - 2).color(tint))
        .padding([1, 5])
        .max_width(110)
        .clip(true)
        .style(move |_| container::Style {
            border: Border {
                color: tint,
                width: 1.0,
                radius: 4.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}

fn details<'a>(commit: &'a Commit, theme: &AppTheme) -> Element<'a, Msg> {
    let muted = color(theme.ui.muted);
    let mut message: Vec<&str> = commit.message.lines().take(MAX_MESSAGE).collect();
    if commit.message.lines().count() > MAX_MESSAGE {
        message.push("…");
    }
    let who = format!("{}, {}", commit.author, commit.date);
    let mut content = column![
        text(who).size(SIZE).color(muted),
        text(message.join("\n")).size(SIZE),
    ]
    .spacing(8);
    if !commit.refs.is_empty() {
        let names = commit.refs.iter().map(|(_, name)| name.as_str());
        let names = names.collect::<Vec<_>>().join(", ");
        content = content.push(text(names).size(SIZE).color(color(theme.ui.accent)));
    }
    let id = if commit.local_only {
        format!("{} · non ancora inviato", commit.oid.short())
    } else {
        commit.oid.short()
    };
    let content = content.push(text(id).size(SIZE - 1).color(muted));
    let (popup, border, fg) = (theme.ui.popup, theme.ui.border, theme.ui.foreground);
    container(content)
        .padding(10)
        .max_width(460)
        .style(move |_| {
            container::background(color(popup))
                .color(color(fg))
                .border(Border {
                    color: color(border),
                    width: 1.0,
                    radius: 4.0.into(),
                })
        })
        .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dot {
    Commit,
    Head,
    /// Between a commit and the next: only the lines that go down.
    None,
}

/// The piece of the graph next to a commit.
struct GraphCell<'a> {
    graph: &'a Graph,
    dot: Dot,
    lanes: [Color; 6],
    background: Color,
}

impl<'a> GraphCell<'a> {
    fn new(graph: &'a Graph, dot: Dot, theme: &AppTheme) -> Self {
        let t = &theme.terminal;
        let others = [t.yellow, t.magenta, t.green, t.cyan, t.red];
        let [a, b, c, d, e] = others.map(color);
        Self {
            graph,
            dot,
            lanes: [color(theme.ui.accent), a, b, c, d, e],
            background: color(theme.ui.panel),
        }
    }

    fn width(&self) -> f32 {
        let lines = self.graph.up.iter().chain(&self.graph.down);
        let last = lines.map(|(a, b)| *a.max(b)).max().unwrap_or(0);
        let last = last.max(self.graph.column).min(MAX_LANES - 1);
        10.0 + (last + 1) as f32 * LANE
    }

    /// The center of a column.
    fn x(column: usize) -> f32 {
        10.0 + (column.min(MAX_LANES - 1) as f32 + 0.5) * LANE
    }
}

impl<Message> Widget<Message, Theme, Renderer> for GraphCell<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.width()), Length::Fixed(ROW))
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &Renderer, _limits: &Limits) -> Node {
        Node::new(Size::new(self.width(), ROW))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        // On whole pixels: the rows must join without gaps.
        let (left, top) = (bounds.x.round(), bounds.y.round());
        let bottom = (bounds.y + ROW).round();
        let middle = ((top + bottom) / 2.0).round();
        let mut fill = |x: f32, y: f32, width: f32, height: f32, radius: f32, c: Color| {
            let quad = Quad {
                bounds: Rectangle {
                    x,
                    y,
                    width,
                    height,
                },
                border: Border {
                    radius: radius.into(),
                    ..Border::default()
                },
                ..Quad::default()
            };
            renderer.fill_quad(quad, c);
        };
        let tint = |column: usize| self.lanes[column % self.lanes.len()];
        let half = LINE / 2.0;
        if self.dot == Dot::None {
            for (_, lane) in &self.graph.down {
                let x = (left + Self::x(*lane) - half).round();
                fill(x, top, LINE, bottom - top, 0.0, tint(*lane));
            }
            return;
        }
        let column = self.graph.column;
        // Down or up along its own column, then across to the commit.
        let up = self.graph.up.iter().map(|(from, _)| (*from, top, middle));
        let down = self.graph.down.iter();
        let down = down.map(|(_, to)| (*to, middle, bottom));
        for (lane, from, to) in up.chain(down) {
            let x = (left + Self::x(lane) - half).round();
            fill(x, from, LINE, to - from, 0.0, tint(lane));
        }
        let joins = self.graph.up.iter().filter(|(a, b)| a != b).map(|l| l.0);
        let leaves = self.graph.down.iter().filter(|(a, b)| a != b);
        for lane in joins.chain(leaves.map(|l| l.1)) {
            let (a, b) = (Self::x(lane.min(column)), Self::x(lane.max(column)));
            let x = (left + a - half).round();
            fill(x, middle - half, b - a + LINE, LINE, 0.0, tint(lane));
        }
        let x = (left + Self::x(column)).round();
        let mut dot = |size: f32, c: Color| {
            let r = size / 2.0;
            fill(x - r, middle - r, size, size, r, c);
        };
        if self.dot == Dot::Head {
            dot(DOT + 3.0, tint(column));
            dot(DOT - 2.0, self.background);
        } else {
            dot(DOT, tint(column));
        }
    }
}

impl<'a, Message: 'a> From<GraphCell<'a>> for Element<'a, Message> {
    fn from(cell: GraphCell<'a>) -> Self {
        Self::new(cell)
    }
}

#[cfg(test)]
mod tests {
    use editor_core::Workspace;
    use editor_project::watcher::FsEvent;
    use iced::keyboard::Modifiers;

    use super::*;
    use crate::ui_test::{MOD, TempDir, Ui};

    #[test]
    fn the_commits_are_listed_and_follow_the_repository() {
        let dir = TempDir::new("git-log");
        let time = std::cell::Cell::new(1_700_000_000);
        let git = |args: &[&str]| {
            time.set(time.get() + 3600);
            let date = format!("{} +0100", time.get());
            let output = std::process::Command::new("git")
                .args(["-c", "user.name=Ada", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(&dir.0)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}");
        };
        let commit = |m: &str| git(&["commit", "-q", "--allow-empty", "-m", m]);
        let a = dir.write("a.txt", "a\n");
        git(&["init", "-q", "-b", "main"]);
        let mut ws = Workspace::new(&dir.0);
        ws.open(a).unwrap();
        let mut ui = Ui::new(ws);
        // Not read until it is shown; no commits yet.
        ui.wait("branch", |app| app.git.branch().is_some());
        assert_eq!(ui.app.git.history.read, None);
        ui.chord("g", MOD | Modifiers::SHIFT);
        ui.wait("letto", |app| app.git.history.read.is_some());
        assert!(ui.app.git.history.is_empty());

        git(&["add", "-A"]);
        commit("Primo commit");
        git(&["tag", "v1"]);
        commit("Secondo");
        git(&["switch", "-q", "-c", "ramo"]);
        commit("Sul ramo");
        git(&["switch", "-q", "main"]);
        commit("Su main, con un titolo molto lungo che non ci sta");
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(&["merge", "-q", "--no-ff", "-m", "Unisce ramo", "ramo"]);
        commit("Ultimo\n\nCon una spiegazione\nsu due righe.");
        dir.write("a.txt", "b\n");
        ui.send(Message::Fs(vec![FsEvent::Git]));
        ui.wait("commit", |app| app.git.history.log.commits.len() == 6);
        ui.wait("modifica", |app| app.git.files().len() == 1);
        let commits = &ui.app.git.history.log.commits;
        let local: Vec<bool> = commits.iter().map(|c| c.local_only).collect();
        assert_eq!(local, [true, true, false, true, false, false]);
        ui.frame();
        ui.move_to(60.0, 122.0);
        ui.frame();
        ui.shot("git-log");

        // The files of the merge, below it; then one compared.
        dir.write("toml/c.toml", "# Uno\n[a]\nnome = \"uno\"\n\nfine = 1\n");
        git(&["add", "-A"]);
        commit("Aggiunge c.toml");
        let new = "# Uno\n[a]\nnome = \"due\"\n\nfine = 1\naltro = 2\n";
        dir.write("toml/c.toml", new);
        dir.write("toml/d.txt", "d\n");
        git(&["rm", "-q", "a.txt"]);
        git(&["add", "-A"]);
        commit("Cambia c.toml");
        ui.send(Message::Fs(vec![FsEvent::Git]));
        ui.wait("otto", |app| app.git.history.log.commits.len() == 8);
        ui.wait("pulito", |app| app.git.files().is_empty());
        ui.frame();
        let oid = |app: &App, i: usize| app.git.history.log.commits[i].oid;
        let (last, merge) = (oid(&ui.app, 0), oid(&ui.app, 3));
        // Below the tabs, the note on the changes and the title.
        let y = |i: f32| 98.0 + i * ROW;
        ui.click(60.0, y(0.0));
        ui.wait("file", |app| app.git.history.files(last).is_some());
        assert_eq!(ui.app.git.history.files(last).unwrap().files.len(), 3);
        ui.send(Message::Git(Msg::ToggleCommit(merge)));
        ui.wait("vuoto", |app| app.git.history.files(merge).is_some());
        ui.frame();
        let pane = ui.app.ws.pane();
        ui.click(80.0, y(2.0));
        ui.wait("confronto", |app| app.git.compared_hunks().len() == 2);
        assert!(ui.app.comparing(pane).is_some());
        ui.move_to(700.0, 500.0);
        ui.frame();
        ui.shot("git-past");
        // Read-only, with its own steps; the arrows do nothing.
        let text = ui.app.doc().rope().to_string();
        ui.type_text("x");
        ui.chord("z", MOD);
        ui.send(Message::Git(Msg::Compare(
            pane,
            crate::widget::diff::DiffEvent::Revert { hunk: 0 },
        )));
        ui.send(Message::Git(Msg::Step { forward: true }));
        assert_eq!(ui.app.git.compare.as_ref().unwrap().at, 1);
        assert_eq!(ui.app.doc().rope().to_string(), text);
        // Another file, then Esc: the keyboard follows.
        ui.click(80.0, y(1.0));
        ui.wait("eliminato", |app| app.git.compared_hunks().len() == 1);
        ui.key(iced::keyboard::key::Named::Escape, Modifiers::empty());
        assert_eq!(ui.app.comparing(pane), None);
        ui.type_text("x");
        assert!(ui.app.doc().is_modified());
        ui.chord("z", MOD);
        // "Apri il file": the one of today.
        ui.send(Message::Git(Msg::OpenPast(last, 1)));
        ui.send(Message::Git(Msg::OpenFile(dir.0.join("toml/c.toml"))));
        assert_eq!(ui.app.comparing(pane), None);
        assert_eq!(ui.app.doc().rope().to_string(), new);

        // Closed again, and the whole list by its title.
        ui.click(60.0, y(0.0));
        assert!(ui.app.git.history.files(last).is_none());
        ui.click(60.0, y(-1.0));
        assert!(ui.app.git.history.collapsed);
        std::thread::sleep(std::time::Duration::from_millis(60));
        ui.shot("git-collapsing");
        std::thread::sleep(std::time::Duration::from_millis(300));
        ui.frame();
        ui.shot("git-collapsed");
        // What is hidden gets no clicks, the title at the bottom does.
        ui.click(60.0, y(0.0));
        assert!(!ui.app.git.history.open.contains_key(&last));
        ui.click(60.0, 687.0);
        assert!(!ui.app.git.history.collapsed);

        // "Mostra altri" reads one more page.
        for i in 0..PAGE {
            commit(&format!("commit {i}"));
        }
        ui.send(Message::Fs(vec![FsEvent::Git]));
        ui.wait("pagina", |app| app.git.history.log.more);
        assert_eq!(ui.app.git.history.log.commits.len(), PAGE);
        ui.send(Message::Git(Msg::MoreCommits));
        ui.wait("tutti", |app| !app.git.history.log.more);
        assert_eq!(ui.app.git.history.log.commits.len(), PAGE + 8);
    }
}
