//! I pannelli sullo schermo: l'albero degli split (`pane_grid` di iced, che
//! conserva lo stato dei widget per pannello comunque cambi l'albero), il
//! focus e il trascinamento delle tab da un pannello all'altro. Quali tab ha
//! ogni pannello lo sa il `Workspace`.

use std::collections::HashMap;

use editor_core::{Close, DocId, PaneId};
use editor_session::Layout;
use iced::advanced::widget::operation as core_operation;
use iced::advanced::widget::operation::{Operation, Outcome};
use iced::widget::pane_grid::{self, Axis, Configuration, Node, Pane};
use iced::widget::{Id, column, container, mouse_area, opaque, operation, row, space, stack};
use iced::{Color, Element, Length, Rectangle, Task, Vector, mouse};

use crate::search_bar::SearchBar;
use crate::theme::color;
use crate::ui::{self, GAP};
use crate::{App, Message, tabs, widget};

/// How far from the space between two panes the mouse can be to drag it.
const LEEWAY: f32 = 2.0;
const MIN_SIZE: f32 = 120.0;

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Resize(pane_grid::ResizeEvent),
    /// A dragged tab is over a pane, or has left it.
    Over(PaneId),
    Left(PaneId),
    /// The left button was released, anywhere.
    Released,
    /// Scrolls the tabs of a pane to the active one.
    Reveal(PaneId),
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    pane: PaneId,
    doc: DocId,
    over: Option<PaneId>,
    /// The tab under the mouse, in the pane `over`.
    tab: Option<DocId>,
}

pub struct Panes {
    grid: pane_grid::State<PaneId>,
    /// The tab under the pressed button.
    drag: Option<Drag>,
    /// The active tab of each pane, its place and how many there are, when
    /// they were last scrolled.
    revealed: HashMap<PaneId, (DocId, usize, usize)>,
}

/// Scrolls `bar` as little as it takes to show the whole of `tab`.
struct Reveal {
    bar: Id,
    tab: Id,
    /// The bar, and how far it is scrolled.
    view: Option<(Rectangle, f32)>,
    found: Option<Rectangle>,
}

impl<T: 'static> Operation<T> for Reveal {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.tab) {
            self.found = Some(bounds);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _content: Rectangle,
        translation: Vector,
        _state: &mut dyn core_operation::Scrollable,
    ) {
        if id == Some(&self.bar) {
            self.view = Some((bounds, translation.x));
        }
    }

    fn finish(&self) -> Outcome<T> {
        let Some(((view, scrolled), tab)) = self.view.zip(self.found) else {
            return Outcome::None;
        };
        let (from, to) = (tab.x - view.x, tab.x + tab.width - view.x);
        let x = if from < scrolled {
            from
        } else if to > scrolled + view.width {
            to - view.width
        } else {
            return Outcome::None;
        };
        let offset = core_operation::scrollable::AbsoluteOffset {
            x: Some(x),
            y: None,
        };
        Outcome::Chain(Box::new(core_operation::scrollable::scroll_to(
            self.bar.clone(),
            offset,
        )))
    }
}

impl Panes {
    pub fn new(first: PaneId) -> Self {
        Self {
            grid: pane_grid::State::new(first).0,
            drag: None,
            revealed: HashMap::new(),
        }
    }

    /// The panes of another session.
    pub fn with_layout(layout: Configuration<PaneId>) -> Self {
        Self {
            grid: pane_grid::State::with_configuration(layout),
            drag: None,
            revealed: HashMap::new(),
        }
    }

    /// The tree of splits, each pane made by `pane`.
    pub fn layout(&self, pane: &dyn Fn(PaneId) -> editor_session::Pane) -> Layout {
        fn visit(
            node: &Node,
            grid: &pane_grid::State<PaneId>,
            pane: &dyn Fn(PaneId) -> editor_session::Pane,
        ) -> Layout {
            match node {
                Node::Split {
                    axis, ratio, a, b, ..
                } => Layout::Split {
                    side_by_side: *axis == Axis::Vertical,
                    ratio: *ratio,
                    a: Box::new(visit(a, grid, pane)),
                    b: Box::new(visit(b, grid, pane)),
                },
                Node::Pane(p) => Layout::Pane(grid.get(*p).map(|p| pane(*p)).unwrap_or_default()),
            }
        }
        visit(self.grid.layout(), &self.grid, pane)
    }

    fn find(&self, id: PaneId) -> Option<Pane> {
        self.grid.iter().find(|(_, p)| **p == id).map(|(p, _)| *p)
    }

    /// From left to right and from top to bottom, as in the tree of splits:
    /// Ctrl+1 is the first.
    pub fn order(&self) -> Vec<PaneId> {
        fn visit(node: &Node, grid: &pane_grid::State<PaneId>, out: &mut Vec<PaneId>) {
            match node {
                Node::Split { a, b, .. } => {
                    visit(a, grid, out);
                    visit(b, grid, out);
                }
                Node::Pane(p) => out.extend(grid.get(*p)),
            }
        }
        let mut out = Vec::new();
        visit(self.grid.layout(), &self.grid, &mut out);
        out
    }

    /// `new` next to (or below) `pane`.
    fn split(&mut self, pane: PaneId, new: PaneId, axis: Axis) {
        if let Some(p) = self.find(pane) {
            self.grid.split(axis, p, new);
        }
    }

    /// Takes `pane` off the screen; returns the one that gets its space.
    fn close(&mut self, pane: PaneId) -> Option<PaneId> {
        let (_, sibling) = self.grid.close(self.find(pane)?)?;
        self.grid.get(sibling).copied()
    }

    pub fn start_drag(&mut self, pane: PaneId, doc: DocId) {
        self.drag = Some(Drag {
            pane,
            doc,
            over: None,
            tab: None,
        });
    }

    pub fn over_tab(&mut self, pane: PaneId, id: DocId) {
        if let Some(drag) = &mut self.drag {
            (drag.over, drag.tab) = (Some(pane), Some(id));
        }
    }

    pub fn left_tab(&mut self, id: DocId) {
        if let Some(drag) = &mut self.drag
            && drag.tab == Some(id)
        {
            drag.tab = None;
        }
    }

    pub fn many(&self) -> bool {
        self.grid.len() > 1
    }

    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }
}

impl App {
    /// Moves the focus to a pane: what belonged to the other's cursor goes.
    pub(crate) fn focus_pane(&mut self, pane: PaneId) {
        if pane == self.ws.pane() {
            return;
        }
        self.close_completion();
        self.close_signature();
        self.hide_popup();
        self.clear_link();
        self.rename = None;
        self.ws.focus_pane(pane);
    }

    /// Ctrl+\ and Ctrl+K Ctrl+\.
    pub(crate) fn split(&mut self, axis: Axis) -> Task<Message> {
        let from = self.ws.pane();
        self.close_completion();
        self.close_signature();
        let new = self.ws.split();
        self.panes.split(from, new, axis);
        // The new view has no scroll yet: it shows the cursor.
        self.center += 1;
        operation::focus(widget::EDITOR_ID)
    }

    /// One pane becomes two; several become the active one, with the tabs of
    /// all.
    pub(crate) fn toggle_split(&mut self) -> Task<Message> {
        if !self.panes.many() {
            return self.split(Axis::Vertical);
        }
        let (to, active) = (self.ws.pane(), self.ws.active_id());
        for pane in self.panes.order() {
            for id in self.ws.tabs(pane).to_vec() {
                self.ws.move_tab(pane, id, to);
            }
        }
        self.ws.activate(active);
        self.center += 1;
        operation::focus(widget::EDITOR_ID)
    }

    /// Ctrl+1/2/3.
    pub(crate) fn focus_nth(&mut self, n: usize) -> Task<Message> {
        if let Some(&pane) = self.panes.order().get(n) {
            self.focus_pane(pane);
        }
        operation::focus(widget::EDITOR_ID)
    }

    /// Closes a tab; if its pane goes with it, the focus passes to the pane
    /// that takes its space.
    pub(crate) fn close_tab(&mut self, pane: PaneId, id: DocId) -> Close {
        let focused = self.ws.pane() == pane;
        let outcome = self.ws.close_tab(pane, id);
        if self.ws.panes().all(|p| p != pane)
            && let Some(sibling) = self.panes.close(pane)
            && focused
        {
            self.ws.focus_pane(sibling);
        }
        outcome
    }

    /// After every message: panes the workspace closed leave the screen.
    pub(crate) fn sync_panes(&mut self) {
        let open: Vec<PaneId> = self.ws.panes().collect();
        for pane in self.panes.order() {
            if !open.contains(&pane) {
                self.panes.close(pane);
            }
        }
    }

    /// Where the dragged tab goes among those of `pane`: past the one under
    /// the mouse if it comes from its left.
    fn drop_place(&self, drag: &Drag, pane: PaneId) -> Option<tabs::Drop> {
        let on = drag.tab.filter(|_| drag.over == Some(pane))?;
        if drag.pane != pane {
            return Some(tabs::Drop { on, after: false });
        }
        let tabs = self.ws.tabs(pane);
        let place = |id| tabs.iter().position(|t| *t == id);
        let (from, to) = (place(drag.doc)?, place(on)?);
        (from != to).then_some(tabs::Drop {
            on,
            after: to > from,
        })
    }

    /// After every message: a tab that becomes active, or moves, is brought
    /// into view. The scroll comes with the next message, when the bar has
    /// its new tabs.
    pub(crate) fn reveal_tabs(&mut self) -> Task<Message> {
        let mut now = HashMap::new();
        for pane in self.ws.panes() {
            let tabs = self.ws.tabs(pane);
            if let Some(id) = self.ws.active_in(pane) {
                let place = tabs.iter().position(|t| *t == id).unwrap_or(0);
                now.insert(pane, (id, place, tabs.len()));
            }
        }
        let changed = now
            .iter()
            .filter(|(pane, tab)| self.panes.revealed.get(pane) != Some(tab))
            .map(|(pane, _)| Task::done(Message::Pane(Msg::Reveal(*pane))));
        let tasks = Task::batch(changed);
        self.panes.revealed = now;
        tasks
    }

    pub(crate) fn pane_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Resize(e) => self.panes.grid.resize(e.split, e.ratio),
            Msg::Over(pane) => {
                if let Some(drag) = &mut self.panes.drag {
                    drag.over = Some(pane);
                }
            }
            Msg::Left(pane) => {
                if let Some(drag) = &mut self.panes.drag
                    && drag.over == Some(pane)
                {
                    drag.over = None;
                }
            }
            Msg::Released => {
                // The tree has had its own message, if it was there.
                self.sidebar.cancel_drag();
                let Some(drag) = self.panes.drag.take() else {
                    return Task::none();
                };
                let Drag { pane, doc, .. } = drag;
                match drag.over {
                    Some(to) if to != pane => {
                        self.focus_pane(to);
                        self.ws.place_tab(pane, doc, to, drag.tab);
                        self.center += 1;
                        return operation::focus(widget::EDITOR_ID);
                    }
                    _ => {
                        if let Some(drop) = self.drop_place(&drag, pane) {
                            let tabs = self.ws.tabs(pane);
                            let i = tabs.iter().position(|t| *t == drop.on);
                            let after = i.and_then(|i| tabs.get(i + 1)).copied();
                            let before = if drop.after { after } else { Some(drop.on) };
                            self.ws.place_tab(pane, doc, pane, before);
                        }
                    }
                }
            }
            Msg::Reveal(pane) => {
                return iced::advanced::widget::operate(Reveal {
                    bar: tabs::bar_id(pane),
                    tab: tabs::active_id(pane),
                    view: None,
                    found: None,
                });
            }
        }
        Task::none()
    }

    pub(crate) fn panes_view(&self) -> Element<'_, Message> {
        let order = self.panes.order();
        let grid = pane_grid::PaneGrid::new(&self.panes.grid, |_, pane, _| {
            self.pane_view(*pane, order.len() > 1).into()
        })
        .spacing(GAP)
        .min_size(MIN_SIZE)
        .on_resize(LEEWAY, |e| Message::Pane(Msg::Resize(e)));
        grid.into()
    }

    /// Always the same children, whatever is open: the editor keeps its
    /// state (scroll, focus).
    fn pane_view(&self, pane: PaneId, many: bool) -> Element<'_, Message> {
        let focused = pane == self.ws.pane();
        // An empty pane has no tab (see `welcome.rs`).
        let blank = self.is_blank(pane);
        let markdown = self
            .ws
            .active_in(pane)
            .and_then(|id| self.ws.get(id))
            .is_some_and(crate::preview::is_markdown);
        let preview = (markdown && !blank).then(|| self.preview_mode(pane));
        let tabs = tabs::view(
            &self.ws,
            pane,
            focused && !blank,
            blank,
            preview,
            self.panes.drag.map(|drag| self.drop_place(&drag, pane)),
            &self.theme,
        )
        .map(move |msg| Message::Tab(pane, msg));
        // The bar works on the active view, and is shown over it.
        let bar: Element<'_, Message> = match &self.search {
            Some(bar) if focused => bar
                .view(self.doc(), self.primary(), &self.theme)
                .map(Message::Search),
            _ => space().height(0).into(),
        };
        let layer: Element<'_, Message> = match &self.panes.drag {
            Some(drag) if many => {
                let target = drag.over == Some(pane) && drag.pane != pane;
                let tint = Color {
                    a: if target { 0.2 } else { 0.0 },
                    ..color(self.theme.ui.accent)
                };
                let area = container(space())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| container::background(tint));
                let area = mouse_area(area)
                    .on_enter(Message::Pane(Msg::Over(pane)))
                    .on_exit(Message::Pane(Msg::Left(pane)))
                    .interaction(mouse::Interaction::Grabbing);
                // The tabs say where among them.
                column![space().height(tabs::HEIGHT), opaque(area)].into()
            }
            _ => space().into(),
        };
        let content = column![
            tabs,
            self.ws
                .active_in(pane)
                .filter(|_| !blank)
                .map(|id| self.breadcrumb(pane, id)),
            bar,
            self.conflict_bar(pane),
            // The rounded corners stay free.
            container(row![
                stack![
                    self.editor(pane, focused),
                    self.preview_only(pane),
                    self.compare_view(pane),
                    self.welcome_view(pane),
                ],
                self.preview_side(pane),
            ])
            .padding(iced::Padding::ZERO.top(ui::GRID).bottom(GAP)),
        ];
        stack![ui::pane(content, &self.theme), layer].into()
    }

    /// The preview of Markdown, on the right (nothing without one): always a
    /// child, so the editor keeps its state.
    fn preview_side(&self, pane: PaneId) -> Element<'_, Message> {
        let Some(id) = self.previewing(pane) else {
            return space().width(0).into();
        };
        let line = color(self.theme.ui.border);
        let divider = container(space().width(1).height(Length::Fill))
            .style(move |_| container::background(line));
        row![divider, self.preview_view(pane, id)]
            .width(Length::Fill)
            .into()
    }

    fn editor(&self, pane: PaneId, focused: bool) -> Element<'_, Message> {
        let Some(id) = self.ws.active_in(pane) else {
            return space().into();
        };
        let Some(doc) = self.ws.get(id) else {
            return space().into();
        };
        let syntax = self.syntaxes.get(&id).and_then(|s| s.syntax.as_ref());
        let search = self.search.as_ref().filter(|_| focused);
        // Covered by the comparison, which has the keyboard.
        let comparing = self.comparing(pane).is_some();
        let mut view =
            widget::editor_view(id, doc, pane, &self.theme, move |e| Message::Edit(pane, e))
                .on_pointer(move |p| Message::Pointer(pane, p));
        if self.previewing(pane).is_some() {
            view =
                view.on_scroll(move |f| Message::Preview(crate::preview::Msg::Scrolled(pane, f)));
        }
        view.active(focused && !comparing)
            .link(self.link_range().filter(|_| focused))
            .popups(if focused && !comparing {
                self.popups()
            } else {
                Vec::new()
            })
            .center(self.center)
            .scrolls(&self.session.scrolls)
            .times(&self.frame_times)
            .search(search.and_then(SearchBar::searcher))
            .search_marks(search.map_or(&[][..], |bar| bar.matches(doc)))
            .diagnostics(self.diagnostics.of(id))
            .hints(self.inlay_hints.of(id))
            .bulb(self.bulb(pane))
            .occurrences(self.occurrences_in(pane))
            .breakpoints(self.breakpoint_marks(id))
            .stopped(self.execution_line(id))
            .conflicts(self.conflicts_of(id))
            .tokens(self.semantic.of(id))
            .inline_messages(self.settings.config.editor.inline_diagnostics)
            .changes(self.git.changes(id, doc))
            .font(&self.settings.font)
            .keymap(&self.keymap, self.chord.is_some())
            .syntax(syntax)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use editor_core::{Range, Workspace};
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::ui_test::{MOD, TempDir, Ui};

    fn two_files(name: &str) -> (TempDir, Ui) {
        let dir = TempDir::new(name);
        let lines: String = (1..=200).map(|i| format!("riga {i}\n")).collect();
        let a = dir.write("a.txt", &lines);
        let b = dir.write("b.txt", "altro file\n");
        let mut ws = Workspace::new(&dir.0);
        ws.open(b).unwrap();
        ws.open(a).unwrap();
        (dir, Ui::new(ws))
    }

    #[test]
    fn splits_share_the_text_and_keep_their_focus() {
        let (_dir, mut ui) = two_files("split");
        let left = ui.app.ws.pane();
        ui.type_text("x");
        ui.chord("\\", MOD);
        let right = ui.app.ws.pane();
        assert_ne!(left, right);
        // The keyboard goes to the new pane only.
        ui.type_text("y");
        assert!(ui.app.doc().rope().to_string().starts_with("xyriga 1\n"));
        ui.chord("1", MOD);
        assert_eq!(ui.app.ws.pane(), left);
        ui.key(Named::End, MOD);
        ui.key(Named::Enter, Modifiers::empty());
        ui.type_text("z");
        assert!(ui.app.doc().rope().to_string().ends_with("\nz"));
        // The other view did not move.
        let doc = ui.app.doc();
        assert_eq!(doc.selection(right).primary(), Range::point(2));
        // Nested, below.
        ui.chord("k", MOD);
        ui.chord("\\", MOD);
        assert_eq!(ui.app.panes.order().len(), 3);
        ui.shot("split");
        // The wheel scrolls the pane under the mouse, not the active one.
        let before = ui.shot("before");
        ui.move_to(900.0, 300.0);
        ui.wheel(-3.0);
        ui.frame();
        assert_ne!(before, ui.shot("scrolled"));
        assert_ne!(ui.app.ws.pane(), right);
        ui.wheel(3.0);
        // A click moves the focus.
        ui.click(900.0, 300.0);
        assert_eq!(ui.app.ws.pane(), right);
        // All the tabs in one pane, and split again.
        let toggle = || Message::Menu(crate::menu::Msg::Pick(crate::Cmd::ToggleSplit));
        let (ids, active) = (ui.app.ws.ids().count(), ui.app.ws.active_id());
        ui.send(toggle());
        assert_eq!(ui.app.panes.order(), [right]);
        assert_eq!(ui.app.ws.tabs(right).len(), ids);
        assert_eq!(ui.app.ws.active_id(), active);
        ui.send(toggle());
        ui.chord("k", MOD);
        ui.chord("\\", MOD);
        assert_eq!(ui.app.panes.order().len(), 3);
        // Ctrl+W on the only tab closes the pane, without questions: the
        // document is still open elsewhere.
        ui.chord("w", MOD);
        assert_eq!(ui.app.panes.order().len(), 2);
        assert!(ui.app.modal.is_none());
        ui.type_text("w");
        assert!(ui.app.doc().rope().to_string().contains('w'));
    }

    /// A click in the other pane takes the keyboard (and the caret) away
    /// from the one that had it.
    #[test]
    fn only_the_active_pane_has_the_keyboard() {
        let (_dir, mut ui) = two_files("one-caret");
        ui.chord("\\", MOD);
        assert_eq!(ui.focused(), 1);
        let right = ui.bounds(crate::widget::EDITOR_ID);
        ui.click(right.x - 200.0, right.y + 40.0);
        assert_eq!(ui.focused(), 1);
        ui.click(right.x + 200.0, right.y + 40.0);
        assert_eq!(ui.focused(), 1);
    }

    #[test]
    fn a_tab_is_dragged_to_another_pane() {
        let (_dir, mut ui) = two_files("drag");
        let left = ui.app.ws.pane();
        let id = ui.app.ws.active_id();
        ui.chord("\\", MOD);
        let right = ui.app.ws.pane();
        ui.chord("1", MOD);
        ui.chord("n", MOD);
        let new = ui.app.ws.active_id();
        ui.type_text("nuovo");
        assert_eq!(ui.app.ws.tabs(left).last(), Some(&new));
        let tab = ui.find("untitled").center();
        ui.move_to(tab.x, tab.y);
        ui.press();
        assert_eq!(ui.app.ws.active_id(), new, "the tab under the mouse");
        ui.move_to(800.0, 300.0);
        ui.shot("drag");
        ui.release();
        assert_eq!(ui.app.ws.tabs(right), [id, new]);
        assert_eq!(ui.app.ws.pane(), right);
        assert!(!ui.app.ws.tabs(left).contains(&new));
        // Released outside: nothing moves.
        let tab = ui.find("untitled").center();
        ui.move_to(tab.x, tab.y);
        ui.press();
        ui.move_to(50.0, 400.0);
        ui.release();
        assert_eq!(ui.app.ws.tabs(right), [id, new]);
    }

    #[test]
    fn tabs_are_put_in_order_and_kept_in_view() {
        let dir = TempDir::new("tab-order");
        let mut ws = Workspace::new(&dir.0);
        let ids: Vec<_> = (0..14)
            .map(|i| {
                ws.open(dir.write(&format!("documento-{i:02}.txt"), "a"))
                    .unwrap()
            })
            .collect();
        ws.activate(ids[0]);
        let mut ui = Ui::new(ws);
        let pane = ui.app.ws.pane();
        ui.settle();
        let bar = ui.bounds(tabs::bar_id(pane));
        // The name is also in the tree and in the path, further down.
        let find = |ui: &mut Ui, name: &str| {
            let all = ui.find_all(name).into_iter();
            all.min_by(|a, b| a.y.total_cmp(&b.y)).unwrap().center()
        };
        // Dragged onto the one on its right, and back onto that on its left.
        let drag = |ui: &mut Ui, tab: &str, to: &str| {
            let [from, to] = [tab, to].map(|t| find(ui, t));
            ui.move_to(from.x, from.y);
            ui.press();
            ui.move_to(to.x, to.y);
            ui.shot("tab-drag");
            ui.release();
            ui.settle();
        };
        drag(&mut ui, "documento-00", "documento-01");
        assert_eq!(ui.app.ws.tabs(pane)[..3], [ids[1], ids[0], ids[2]]);
        assert_eq!(ui.app.ws.active_id(), ids[0]);
        drag(&mut ui, "documento-00", "documento-01");
        assert_eq!(ui.app.ws.tabs(pane), ids);
        // A click is not a drag.
        let tab = find(&mut ui, "documento-01");
        ui.click(tab.x, tab.y);
        assert_eq!(ui.app.ws.tabs(pane), ids);

        let visible = |ui: &mut Ui| {
            ui.settle();
            ui.frame();
            let x = ui.scroll_x(tabs::bar_id(pane));
            let tab = ui.bounds(tabs::active_id(pane));
            let (from, to) = (tab.x - bar.x - x, tab.x + tab.width - bar.x - x);
            assert!(
                from >= -0.5 && to <= bar.width + 0.5,
                "{from}..{to} in {bar:?}"
            );
            x
        };
        for id in [ids[13], ids[5], ids[0]] {
            ui.app.ws.activate(id);
            ui.send(Message::Fs(Vec::new()));
            let x = visible(&mut ui);
            assert_eq!(x > 0.0, id != ids[0], "{x}");
        }
        ui.shot("tabs-many");
        let shift = Modifiers::CTRL | Modifiers::SHIFT;
        ui.key(Named::PageDown, shift);
        assert_eq!(ui.app.ws.tabs(pane)[..2], [ids[1], ids[0]]);
        ui.key(Named::PageUp, shift);
        ui.key(Named::PageUp, shift);
        assert_eq!(ui.app.ws.tabs(pane), ids);
    }

    #[test]
    fn panes_are_numbered_as_on_the_screen() {
        let mut ws = Workspace::new(".");
        let a = ws.pane();
        let mut panes = Panes::new(a);
        // a | b, then a over c, then b | d.
        let b = ws.split();
        panes.split(a, b, Axis::Vertical);
        let c = ws.split();
        panes.split(a, c, Axis::Horizontal);
        let d = ws.split();
        panes.split(b, d, Axis::Vertical);
        assert_eq!(panes.order(), [a, c, b, d]);
        // The space of a closed pane goes to the one it was split from.
        assert_eq!(panes.close(c), Some(a));
        assert_eq!(panes.order(), [a, b, d]);
        panes.close(b);
        panes.close(d);
        assert_eq!(panes.close(a), None, "the last one stays");
        assert_eq!(panes.order(), [a]);
    }

    #[test]
    fn the_separator_resizes_and_the_search_counts_in_the_active_pane() {
        let (_dir, mut ui) = two_files("resize");
        ui.chord("\\", MOD);
        let ratio = |ui: &Ui| match ui.app.panes.grid.layout() {
            pane_grid::Node::Split { ratio, .. } => *ratio,
            pane_grid::Node::Pane(_) => panic!("non diviso"),
        };
        assert_eq!(ratio(&ui), 0.5);
        // The separator is left of the active pane.
        let x = ui.bounds(crate::widget::EDITOR_ID).x - 3.0;
        ui.move_to(x, 300.0);
        ui.press();
        ui.move_to(x + 80.0, 300.0);
        ui.release();
        assert!(ratio(&ui) > 0.55, "{}", ratio(&ui));
        ui.chord("f", MOD);
        ui.type_text("riga 19");
        // 19, 190..199.
        ui.wait("conteggio", |app| {
            let bar = app.search.as_ref();
            bar.is_some_and(|bar| bar.matches(app.doc()).len() == 11)
        });
    }

    #[test]
    fn frame_times_are_shown_without_getting_in_the_way() {
        let (_dir, mut ui) = two_files("frame-times");
        let before = ui.shot("frame-times-off");
        let run = |cmd| Message::Global(crate::Global::Run(cmd), iced::event::Status::Ignored);
        ui.send(run(crate::Cmd::ToggleFrameTimes));
        ui.type_text("x");
        assert!(ui.shot("frame-times") != before);
        // Clicks under it reach the editor.
        ui.click(900.0, 600.0);
        assert!(ui.app.primary().head > 1);
    }

    #[test]
    fn a_very_long_line_is_edited_like_the_others() {
        let dir = TempDir::new("long-line");
        // 0000,0001,... 5 chars each; the second line starts with wide ones.
        let numbers: String = (0..10_000).map(|i| format!("{i:04},")).collect();
        let text = format!("corta\n{numbers}\n{}{numbers}\n", "è漢".repeat(50));
        let path = dir.write("a.json", &text);
        let mut ws = Workspace::new(&dir.0);
        ws.open(path).unwrap();
        let mut ui = Ui::new(ws);
        let (x, y, lh) = ui.mark_position();
        let line = |ui: &Ui, n: usize| ui.app.doc().rope().line(n).to_string();
        // At the far end, then typing there.
        ui.click(x + 100.0, y + lh * 1.5);
        ui.key(Named::End, Modifiers::empty());
        ui.type_text("fine");
        assert!(line(&ui, 1).ends_with("9999,fine\n"));
        ui.shot("long-end");
        // A click there lands where it is seen: on the line below, the same
        // place (the wide chars take 50 more columns).
        let head = ui.app.primary().head;
        let scrolled = ui
            .app
            .session
            .scrolls
            .get(ui.app.ws.pane(), ui.app.ws.active_id());
        assert!(scrolled.unwrap().1 > 300_000.0);
        ui.click(x + 303.0, y + lh * 1.5);
        let a = ui.app.primary().head;
        ui.click(x + 303.0, y + lh * 2.5);
        let b = ui.app.primary().head;
        let line_start = |n| ui.app.doc().rope().line_to_char(n);
        assert!(a < head && a > head - 200, "{a} {head}");
        assert_eq!((a - line_start(1)) - (b - line_start(2)), 50);
        // What was clicked is what is selected and deleted.
        ui.key(Named::ArrowLeft, Modifiers::SHIFT);
        ui.key(Named::Backspace, Modifiers::empty());
        assert_eq!(line(&ui, 2).chars().count(), 100 + 50_000);
        ui.key(Named::Home, Modifiers::empty());
        ui.shot("long-start");
        let scrolled = ui
            .app
            .session
            .scrolls
            .get(ui.app.ws.pane(), ui.app.ws.active_id());
        assert_eq!(scrolled.unwrap().1, 0.0);
    }
}
