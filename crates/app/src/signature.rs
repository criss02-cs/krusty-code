//! Signature help: popup sopra il cursore con la firma della funzione e il
//! parametro attivo evidenziato.
//!
//! Si apre sui caratteri di trigger del server (`(` `,` per rust-analyzer),
//! con Ctrl+Shift+Space o dopo un completamento che lo chiede; mentre è
//! aperto ogni modifica o movimento rifà la richiesta (`ContentChange`), e il
//! popup si chiude quando il server non risponde più con una firma (il
//! cursore è uscito dalla chiamata) o con Esc.

use editor_core::transaction::Assoc;
use editor_core::{AppliedTxn, DocId};
use editor_lsp::lsp_types::request::SignatureHelpRequest;
use editor_lsp::lsp_types::{
    ParameterLabel, SignatureHelp, SignatureHelpContext, SignatureHelpParams,
    SignatureHelpTriggerKind,
};
use editor_lsp::{First, Requests};
use iced::widget::text::Span;
use iced::widget::{container, rich_text};
use iced::{Element, Font, Task};

use crate::markdown::{self, Block};
use crate::theme::{AppTheme, SyntaxTheme, color};
use crate::ui::{self, GRID};
use crate::{App, Message, popup, widget};

#[derive(Debug, Clone)]
pub enum Msg {
    Response(u64, Box<Result<Option<SignatureHelp>, editor_lsp::Error>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Ctrl+Shift+Space, or after a completion.
    Invoked,
    Char(char),
    /// The text or the cursor moved while the popup is open.
    Change,
}

/// The popup, from the first request until the server has no signature.
pub struct Session {
    doc: DocId,
    /// (revision, cursor) the last request was made for.
    key: (u64, usize),
    /// The requests waiting for their answer (with generation and cursor).
    pending: Option<(Requests, u64, usize)>,
    /// The answer shown (none yet: nothing is drawn).
    shown: Option<Shown>,
}

struct Shown {
    /// Where the popup is anchored: the cursor of the first answer, moved
    /// by the edits since.
    anchor: usize,
    help: SignatureHelp,
    label: String,
    /// Byte range of the active parameter in `label`.
    param: Option<(usize, usize)>,
    /// (active, count) when there is more than one signature.
    overload: Option<(usize, usize)>,
    docs: Vec<Block>,
}

impl Shown {
    fn new(anchor: usize, help: SignatureHelp, theme: &SyntaxTheme) -> Option<Self> {
        let count = help.signatures.len();
        let active = (help.active_signature.unwrap_or(0) as usize).min(count.checked_sub(1)?);
        let signature = &help.signatures[active];
        let label = signature.label.clone();
        let index = signature.active_parameter.or(help.active_parameter);
        let parameter = index.and_then(|i| signature.parameters.as_ref()?.get(i as usize));
        let param = parameter.and_then(|p| param_range(&label, &p.label));
        let mut docs = Vec::new();
        if let Some(doc) = parameter.and_then(|p| p.documentation.as_ref()) {
            docs.extend(markdown::documentation(doc, theme));
        }
        if let Some(doc) = &signature.documentation {
            docs.extend(markdown::documentation(doc, theme));
        }
        Some(Self {
            anchor,
            overload: (count > 1).then_some((active + 1, count)),
            help,
            label,
            param,
            docs,
        })
    }

    fn view<'a>(&'a self, theme: &AppTheme) -> Element<'a, Message> {
        let accent = color(theme.ui.accent_bright);
        let mut spans: Vec<Span<'a, (), Font>> = Vec::new();
        if let Some((active, count)) = self.overload {
            spans.push(Span::new(format!("{active}/{count}  ")).color(color(theme.ui.muted)));
        }
        let code = |s: &'a str| {
            Span::new(s)
                .font(ui::MONO)
                .color(color(theme.ui.foreground))
        };
        match self.param {
            Some((start, end)) => {
                spans.push(code(&self.label[..start]));
                spans.push(code(&self.label[start..end]).color(accent).underline(true));
                spans.push(code(&self.label[end..]));
            }
            None => spans.push(code(&self.label)),
        }
        let label = container(rich_text(spans).size(ui::TEXT)).padding([2.0 * GRID, 3.0 * GRID]);
        let mut parts = vec![label.into()];
        parts.extend(popup::docs(&self.docs, None, theme));
        popup::sections(parts, theme)
    }
}

/// Byte range of a parameter in the signature's label: a substring (looked
/// for after the opening parenthesis, so a parameter named like the
/// function is found in the list) or UTF-16 offsets.
fn param_range(label: &str, param: &ParameterLabel) -> Option<(usize, usize)> {
    match param {
        ParameterLabel::Simple(s) if !s.is_empty() => {
            let from = label.find('(').unwrap_or(0);
            let start = from + label[from..].find(s.as_str())?;
            Some((start, start + s.len()))
        }
        ParameterLabel::Simple(_) => None,
        ParameterLabel::LabelOffsets([start, end]) => {
            let byte = |offset: u32| {
                let mut units = 0;
                for (i, c) in label.char_indices() {
                    if units >= offset {
                        return Some(i);
                    }
                    units += c.len_utf16() as u32;
                }
                (units >= offset).then_some(label.len())
            };
            let (start, end) = (byte(*start)?, byte(*end)?);
            (start < end).then_some((start, end))
        }
    }
}

impl App {
    fn signature_provider(&self, doc: DocId) -> Option<(Vec<String>, Vec<String>)> {
        let servers = self.lsp.manager()?.servers_of(doc);
        let mut providers = servers
            .filter_map(|s| s.capabilities.as_ref()?.signature_help_provider.as_ref())
            .peekable();
        providers.peek()?;
        let (mut triggers, mut retriggers) = (Vec::new(), Vec::new());
        for p in providers {
            triggers.extend(p.trigger_characters.iter().flatten().cloned());
            retriggers.extend(p.retrigger_characters.iter().flatten().cloned());
        }
        Some((triggers, retriggers))
    }

    /// After typing `typed`: a trigger character asks (also with the popup
    /// open); other text is handled by [`Self::sync_signature`].
    pub(crate) fn signature_typed(&mut self, typed: &str) -> Task<Message> {
        let mut chars = typed.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Task::none();
        };
        let Some((triggers, retriggers)) = self.signature_provider(self.ws.active_id()) else {
            return Task::none();
        };
        let open = self.signature.is_some();
        let s = c.to_string();
        if triggers.contains(&s) || (open && retriggers.contains(&s)) {
            return self.request_signature(Trigger::Char(c));
        }
        Task::none()
    }

    /// Ctrl+Shift+Space.
    pub(crate) fn invoke_signature(&mut self) -> Task<Message> {
        self.request_signature(Trigger::Invoked)
    }

    pub(crate) fn request_signature(&mut self, trigger: Trigger) -> Task<Message> {
        // The server must have the text just typed.
        let flush = self.sync_docs();
        Task::batch([flush, self.send_signature(trigger)])
    }

    fn send_signature(&mut self, trigger: Trigger) -> Task<Message> {
        let doc = self.ws.active_id();
        let primary = self.ws.selection().primary();
        let revision = self.doc().revision();
        // A selection (a snippet placeholder) asks at its head.
        if self.signature_provider(doc).is_none() {
            return Task::none();
        }
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        let session = self.signature.as_ref().filter(|s| s.doc == doc);
        let context = SignatureHelpContext {
            trigger_kind: match trigger {
                Trigger::Invoked => SignatureHelpTriggerKind::INVOKED,
                Trigger::Char(_) => SignatureHelpTriggerKind::TRIGGER_CHARACTER,
                Trigger::Change => SignatureHelpTriggerKind::CONTENT_CHANGE,
            },
            trigger_character: match trigger {
                Trigger::Char(c) => Some(c.to_string()),
                _ => None,
            },
            is_retrigger: session.is_some(),
            active_signature_help: session.and_then(|s| Some(s.shown.as_ref()?.help.clone())),
        };
        let asked = manager.ask::<SignatureHelpRequest>(
            doc,
            primary.head,
            First::Language,
            |c| c.signature_help_provider.is_some(),
            &|position| SignatureHelpParams {
                context: Some(context.clone()),
                text_document_position_params: position,
                work_done_progress_params: Default::default(),
            },
            |help| help.as_ref().is_some_and(|h| !h.signatures.is_empty()),
        );
        let Some(asked) = asked else {
            return Task::none();
        };
        self.generation += 1;
        let generation = self.generation;
        let pending = (asked.requests, generation, primary.head);
        let key = (revision, primary.head);
        match &mut self.signature {
            Some(session) if session.doc == doc => {
                if let Some((mut old, _, _)) = session.pending.replace(pending) {
                    self.lsp.cancel_all(&mut old);
                }
                session.key = key;
            }
            _ => {
                self.close_signature();
                self.signature = Some(Session {
                    doc,
                    key,
                    pending: Some(pending),
                    shown: None,
                });
            }
        }
        Task::perform(asked.answer, move |r| {
            Message::Signature(Msg::Response(generation, Box::new(r)))
        })
    }

    pub(crate) fn close_signature(&mut self) {
        if let Some(session) = self.signature.take()
            && let Some((mut requests, _, _)) = session.pending
        {
            self.lsp.cancel_all(&mut requests);
        }
    }

    pub(crate) fn signature_visible(&self) -> bool {
        self.signature.as_ref().is_some_and(|s| s.shown.is_some())
    }

    pub(crate) fn signature_message(&mut self, msg: Msg) -> Task<Message> {
        let Msg::Response(generation, result) = msg;
        let Some(session) = &mut self.signature else {
            return Task::none();
        };
        let Some((_, _, anchor)) = session.pending.take_if(|p| p.1 == generation) else {
            return Task::none();
        };
        let help = match *result {
            Ok(Some(help)) if !help.signatures.is_empty() => help,
            // Outside a call (or an error): the popup goes.
            _ => {
                self.signature = None;
                return Task::none();
            }
        };
        // The popup stays where it opened while it is open.
        let anchor = session.shown.as_ref().map_or(anchor, |s| s.anchor);
        match Shown::new(anchor, help, &self.theme.syntax) {
            Some(shown) => {
                if let Some(session) = &mut self.signature {
                    session.shown = Some(shown);
                }
            }
            None => self.signature = None,
        }
        Task::none()
    }

    /// The edits of `doc` move the anchor.
    pub(crate) fn signature_map(&mut self, doc: DocId, changes: &[AppliedTxn]) {
        if let Some(session) = self.signature.as_mut().filter(|s| s.doc == doc)
            && let Some(shown) = &mut session.shown
        {
            for a in changes {
                shown.anchor = a.txn.map_pos(shown.anchor, Assoc::Before);
            }
        }
    }

    /// After every message: another document closes the popup; a new text
    /// or cursor asks again.
    pub(crate) fn sync_signature(&mut self) -> Task<Message> {
        let Some(session) = &self.signature else {
            return Task::none();
        };
        let doc = self.doc();
        let primary = self.primary();
        if session.doc != self.ws.active_id() {
            self.close_signature();
            return Task::none();
        }
        if session.key == (doc.revision(), primary.head) {
            return Task::none();
        }
        self.request_signature(Trigger::Change)
    }

    pub(crate) fn signature_popup(&self) -> Option<widget::Popup<'_, Message>> {
        let session = self
            .signature
            .as_ref()
            .filter(|s| s.doc == self.ws.active_id())?;
        let shown = session.shown.as_ref()?;
        // Both would often end up on the same side of the line, overlapping:
        // the completion list wins while it is open.
        if self.completion_visible() {
            return None;
        }
        Some(widget::Popup {
            anchor: shown.anchor.min(self.doc().rope().len_chars()),
            reachable: false,
            below: false,
            content: shown.view(&self.theme),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use editor_lsp::lsp_types::{Documentation, ParameterInformation, SignatureInformation};

    use super::*;

    /// As a server would fill it, for the screenshots.
    pub(crate) fn open(app: &mut App, anchor: usize) {
        let parameter = ParameterInformation {
            label: ParameterLabel::Simple("char_range: R".into()),
            documentation: None,
        };
        let signature = SignatureInformation {
            label: "fn slice<R>(&self, char_range: R) -> RopeSlice".into(),
            documentation: Some(Documentation::String("Una parte del rope.".into())),
            parameters: Some(vec![parameter]),
            active_parameter: Some(0),
        };
        let help = SignatureHelp {
            signatures: vec![signature],
            active_signature: None,
            active_parameter: None,
        };
        app.signature = Some(Session {
            doc: app.ws.active_id(),
            key: (app.doc().revision(), anchor),
            pending: None,
            shown: Shown::new(anchor, help, &app.theme.syntax),
        });
    }

    #[test]
    fn parameter_by_substring_after_the_parenthesis() {
        let label = "fn primo(primo: i32, b: bool)";
        let range = param_range(label, &ParameterLabel::Simple("primo: i32".into()));
        assert_eq!(range, Some((9, 19)));
        assert_eq!(
            param_range(label, &ParameterLabel::Simple("zzz".into())),
            None
        );
    }

    #[test]
    fn parameter_by_utf16_offsets() {
        // "é" is one UTF-16 unit and two bytes; "😀" two units, four bytes.
        let label = "fn é😀(x: u8)";
        let start = "fn é😀(".encode_utf16().count() as u32;
        let range = param_range(label, &ParameterLabel::LabelOffsets([start, start + 5]));
        let bytes = "fn é😀(".len();
        assert_eq!(range, Some((bytes, bytes + 5)));
        assert_eq!(
            param_range(label, &ParameterLabel::LabelOffsets([0, 99])),
            None
        );
    }
}
