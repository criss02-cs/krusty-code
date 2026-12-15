//! I file enormi: senza colori né server LSP, che su un testo così grande
//! rallentano ogni tasto e occupano gigabyte di memoria.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use editor_core::ropey::Rope;
use editor_core::{AppliedTxn, DocId};

use crate::App;

const MAX_BYTES: usize = 20 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 1024 * 1024;

pub fn is_huge(rope: &Rope) -> bool {
    rope.len_bytes() > MAX_BYTES
        || (rope.len_bytes() > MAX_LINE_BYTES
            && rope.lines().any(|line| line.len_bytes() > MAX_LINE_BYTES))
}

/// Decided when a document appears (or gets another path) and after a big
/// insertion; a document found huge stays so until it is closed.
#[derive(Debug, Default)]
pub struct Huge(HashMap<DocId, (Option<PathBuf>, bool)>);

impl Huge {
    pub fn contains(&self, id: DocId) -> bool {
        self.0.get(&id).is_some_and(|(_, huge)| *huge)
    }
}

impl App {
    pub(crate) fn sync_huge(&mut self) {
        self.huge.0.retain(|id, _| self.ws.get(*id).is_some());
        for id in self.ws.ids() {
            let Some(doc) = self.ws.get(id) else { continue };
            let path = doc.buffer().path();
            if self.huge.0.get(&id).map(|(p, _)| p.as_deref()) != Some(path) {
                let entry = (path.map(Path::to_path_buf), is_huge(doc.rope()));
                self.huge.0.insert(id, entry);
            }
        }
    }

    /// Text pasted, or reloaded from the disk, may make a document huge.
    pub(crate) fn huge_changed(&mut self, id: DocId, changes: &[AppliedTxn]) {
        let Some(doc) = self.ws.get(id) else { return };
        let big = changes
            .iter()
            .flat_map(|c| c.txn.changes())
            .any(|c| c.inserted.len() > MAX_LINE_BYTES);
        let check = big || doc.rope().len_bytes() > MAX_BYTES;
        if !check || self.huge.contains(id) || !is_huge(doc.rope()) {
            return;
        }
        if let Some((_, huge)) = self.huge.0.get_mut(&id) {
            *huge = true;
        }
        // Both are decided again, this time without colors and server.
        self.syntaxes.remove(&id);
        self.lsp.forget(id);
    }
}

#[cfg(test)]
mod tests {
    use editor_core::Workspace;

    use super::*;
    use crate::ui_test::{TempDir, Ui};

    #[test]
    fn thresholds() {
        let lines = |line: usize, n: usize| Rope::from_str(&("x".repeat(line) + "\n").repeat(n));
        assert!(!is_huge(&lines(99, 200_000)));
        assert!(is_huge(&lines(99, 210_000)));
        assert!(!is_huge(&lines(MAX_LINE_BYTES - 1, 3)));
        assert!(is_huge(&lines(MAX_LINE_BYTES + 1, 1)));
    }

    #[test]
    fn a_huge_file_has_no_colors_and_says_so() {
        let dir = TempDir::new("huge");
        let small = dir.write("small.json", "[1]\n");
        let big = dir.write("big.json", &format!("[{}1]\n", "1,".repeat(600_000)));
        let mut ws = Workspace::new(&dir.0);
        ws.open(small).unwrap();
        ws.open(big).unwrap();
        let mut ui = Ui::new(ws);
        let big = ui.app.ws.active_id();
        assert!(ui.app.syntaxes[&big].syntax.is_none());
        assert!(ui.app.status_info().huge);
        ui.type_text("x");
        assert!(ui.app.doc().is_modified());

        // The other one is normal, until a huge line is pasted.
        let small = ui.app.ws.ids().find(|id| *id != big).unwrap();
        ui.app.ws.activate(small);
        ui.type_text(" ");
        assert!(ui.app.syntaxes[&small].syntax.is_some());
        assert!(!ui.app.status_info().huge);
        let line = vec![(0, 0, "1,".repeat(600_000))];
        let doc = ui.app.ws.get_mut(small).unwrap();
        doc.replace(line, std::time::Instant::now());
        ui.type_text("y");
        assert!(ui.app.syntaxes[&small].syntax.is_none());
        assert!(ui.app.status_info().huge);
        ui.shot("huge");
    }
}
