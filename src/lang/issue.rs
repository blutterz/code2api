//! Problems found while reading source. A parse failure is always data, never `Err`:
//! the caller keeps a partial model and shows the issue.

/// One problem at one place in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub col: u32,
    pub message: String,
    /// Stable code so tests and the UI can group issues (`lexer`, `kotlin.prop`, …).
    pub rule: &'static str,
}

impl Issue {
    pub fn new(line: u32, col: u32, rule: &'static str, message: impl Into<String>) -> Self {
        Self { line, col, message: message.into(), rule }
    }
}
