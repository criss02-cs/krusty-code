//! L'elenco dei commit nella vista GIT: letto in un thread quando la vista è
//! aperta, con il grafo disegnato a fianco.

use editor_git::{Commit, Graph, Log, RefKind};
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{Tree, Widget};
use iced::widget::{Column, button, column, container, row, text, tooltip};
use iced::{
    Alignment, Border, Color, Element, Length, Rectangle, Renderer, Size, Task, Theme, mouse,
};

use super::{Msg, SIZE, background};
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
}

impl History {
    pub fn is_empty(&self) -> bool {
        self.log.commits.is_empty()
    }

    /// For another folder; a reading of the old one may still be running.
    pub fn clear(&mut self) {
        *self = Self {
            running: self.running,
            ..Self::default()
        };
    }

    /// The rows of the list.
    pub fn view<'a>(&'a self, theme: &AppTheme) -> Element<'a, Msg> {
        let commits = self.log.commits.iter();
        let mut rows = Column::with_children(commits.map(|c| commit_row(c, theme)));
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

    pub(super) fn more_commits(&mut self) {
        let history = &mut self.git.history;
        if !history.running && history.log.more {
            history.more += 1;
        }
    }
}

fn commit_row<'a>(commit: &'a Commit, theme: &AppTheme) -> Element<'a, Msg> {
    let ui = theme.ui;
    let muted = color(ui.muted);
    let one_line = |s: &'a str| text(s).size(SIZE).wrapping(text::Wrapping::None);
    let is_head = commit.refs.iter().any(|(k, _)| *k == RefKind::Current);
    let label = row![
        one_line(&commit.summary),
        one_line(&commit.author).size(SIZE - 1).color(muted)
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let mut cells = row![
        GraphCell::new(&commit.graph, is_head, theme),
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
        .align_y(Alignment::Center);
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
        format!("{} · non ancora inviato", commit.id)
    } else {
        commit.id.clone()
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

/// The piece of the graph next to a commit.
struct GraphCell<'a> {
    graph: &'a Graph,
    is_head: bool,
    lanes: [Color; 6],
    background: Color,
}

impl<'a> GraphCell<'a> {
    fn new(graph: &'a Graph, is_head: bool, theme: &AppTheme) -> Self {
        let t = &theme.terminal;
        let others = [t.yellow, t.magenta, t.green, t.cyan, t.red];
        let [a, b, c, d, e] = others.map(color);
        Self {
            graph,
            is_head,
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
        let column = self.graph.column;
        // Down or up along its own column, then across to the commit.
        let up = self.graph.up.iter().map(|(from, _)| (*from, top, middle));
        let down = self.graph.down.iter();
        let down = down.map(|(_, to)| (*to, middle, bottom));
        let half = LINE / 2.0;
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
        if self.is_head {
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

        // "Mostra altri" reads one more page.
        for i in 0..PAGE {
            commit(&format!("commit {i}"));
        }
        ui.send(Message::Fs(vec![FsEvent::Git]));
        ui.wait("pagina", |app| app.git.history.log.more);
        assert_eq!(ui.app.git.history.log.commits.len(), PAGE);
        ui.send(Message::Git(Msg::MoreCommits));
        ui.wait("tutti", |app| !app.git.history.log.more);
        assert_eq!(ui.app.git.history.log.commits.len(), PAGE + 6);
    }
}
