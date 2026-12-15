//! Cronologia delle posizioni (Alt+← / Alt+→): dove si era prima di ogni
//! salto (go-to-definition), anche tra file. Le posizioni seguono le
//! modifiche dei documenti; un documento chiuso si riapre dal suo percorso.

use std::path::PathBuf;

use editor_core::transaction::Assoc;
use editor_core::{AppliedTxn, DocId};

/// Positions kept in each direction.
const MAX: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub doc: DocId,
    /// To open the file again if the document was closed.
    pub path: Option<PathBuf>,
    pub pos: usize,
}

#[derive(Debug, Default)]
pub struct History {
    back: Vec<Place>,
    forward: Vec<Place>,
}

impl History {
    /// A jump is leaving `from`: it becomes the place to go back to.
    pub fn push(&mut self, from: Place) {
        self.forward.clear();
        if self.back.last() != Some(&from) {
            self.back.push(from);
        }
        if self.back.len() > MAX {
            self.back.remove(0);
        }
    }

    /// The place to go to from `current`, going back or forward, skipping
    /// (and forgetting) those that are not `valid`; `current` goes on the
    /// other side.
    pub fn go(
        &mut self,
        back: bool,
        current: Place,
        valid: impl Fn(&Place) -> bool,
    ) -> Option<Place> {
        let (from, to) = if back {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
        while let Some(place) = from.pop() {
            if valid(&place) {
                to.push(current);
                return Some(place);
            }
        }
        None
    }

    /// Moves the places in `doc` through its edits.
    pub fn map(&mut self, doc: DocId, changes: &[AppliedTxn]) {
        for place in self.back.iter_mut().chain(&mut self.forward) {
            if place.doc == doc {
                for a in changes {
                    place.pos = a.txn.map_pos(place.pos, Assoc::Before);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use editor_core::{Command, Ctx, Document, PaneId, Range, Selection, Workspace};

    use super::*;

    fn place(doc: DocId, pos: usize) -> Place {
        Place {
            doc,
            path: None,
            pos,
        }
    }

    fn all(_: &Place) -> bool {
        true
    }

    #[test]
    fn places_that_cannot_be_reached_are_skipped() {
        let mut ws = Workspace::new(".");
        let a = ws.active_id();
        let b = ws.new_untitled();
        let mut h = History::default();
        h.push(place(a, 1));
        h.push(place(b, 2));
        // b was closed (no path): back goes to a.
        let only_a = |p: &Place| p.doc == a;
        assert_eq!(h.go(true, place(a, 9), only_a), Some(place(a, 1)));
        assert_eq!(h.go(false, place(a, 1), all), Some(place(a, 9)));
        assert_eq!(h.go(true, place(a, 9), |_| false), None);
        // Nothing left behind, and `current` was not pushed forward.
        assert_eq!(h.go(false, place(a, 0), all), None);
    }

    #[test]
    fn back_and_forward() {
        let mut ws = Workspace::new(".");
        let a = ws.active_id();
        let b = ws.new_untitled();
        let mut h = History::default();
        // a:5 → b:0 → a:40
        h.push(place(a, 5));
        h.push(place(b, 0));
        assert_eq!(h.go(true, place(a, 40), all), Some(place(b, 0)));
        assert_eq!(h.go(true, place(b, 0), all), Some(place(a, 5)));
        assert_eq!(h.go(true, place(a, 5), all), None);
        assert_eq!(h.go(false, place(a, 5), all), Some(place(b, 0)));
        assert_eq!(h.go(false, place(b, 0), all), Some(place(a, 40)));
        assert_eq!(h.go(false, place(a, 40), all), None);
        // A new jump drops the forward places.
        h.go(true, place(a, 40), all);
        h.push(place(b, 3));
        assert_eq!(h.go(false, place(a, 1), all), None);
    }

    #[test]
    fn places_follow_edits() {
        let id = Workspace::new(".").active_id();
        let mut doc = Document::from_text("abc\ndef\n");
        doc.track_changes();
        let mut h = History::default();
        h.push(place(id, 5));
        let ctx = Ctx {
            page_lines: 10,
            now: Instant::now(),
        };
        doc.execute(
            PaneId::default(),
            Command::SetSelection(Selection::single(Range::point(0))),
            &ctx,
        );
        doc.execute(PaneId::default(), Command::InsertText("xyz\n".into()), &ctx);
        h.map(id, &doc.take_changes());
        assert_eq!(h.go(true, place(id, 0), all).map(|p| p.pos), Some(9));
    }
}
