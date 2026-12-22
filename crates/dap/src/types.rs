//! Le parti del protocollo che si usano. Tutto ciò che un adattatore può
//! omettere ha un default: molti non rispettano la specifica alla lettera.

use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Capabilities {
    pub supports_configuration_done_request: bool,
    pub supports_exception_info_request: bool,
    pub exception_breakpoint_filters: Vec<ExceptionFilter>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ExceptionFilter {
    pub filter: String,
    /// On unless the user says otherwise.
    pub default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Thread {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Source {
    pub name: Option<String>,
    pub path: Option<PathBuf>,
    /// Not zero: only the adapter has the text (disassembly), not a file.
    #[serde(rename = "sourceReference")]
    pub reference: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Frame {
    pub id: i64,
    pub name: String,
    pub source: Option<Source>,
    /// From 1.
    pub line: usize,
}

impl Frame {
    /// The file it is in, if there is one.
    pub fn path(&self) -> Option<&std::path::Path> {
        let source = self.source.as_ref().filter(|s| s.reference == 0)?;
        source.path.as_deref()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Scope {
    pub name: String,
    pub variables_reference: i64,
    /// Slow to read: only when asked for.
    pub expensive: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Variable {
    pub name: String,
    pub value: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// Not zero: it has others inside.
    pub variables_reference: i64,
}

/// The result of an expression.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Evaluated {
    pub result: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub variables_reference: i64,
}

/// What the adapter made of a breakpoint.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Breakpoint {
    pub id: Option<i64>,
    pub verified: bool,
    pub message: Option<String>,
}
