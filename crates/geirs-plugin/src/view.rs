//! Helpers for building template views (not a contract).
//!
//! Each language keeps its own view structs; what is shared is the text that
//! really is the same everywhere. Wording that differs per language is a
//! parameter, so every language keeps its exact output.

use geirs_core::Field;

use crate::docs;

/// The notes a struct field adds to its doc comment, in a fixed order:
/// `Constraints: ...`, `Default (applied by the server): ...`, the read-only
/// note and the write-only note.
///
/// `code` turns a piece of text into the language's code span (a function
/// returning its input unchanged is fine). `read_only_verb` completes
/// `Read-only: sent by the server, never <verb> by this client.`
/// (`"encoded"`, `"serialized"`, `"written"`).
pub fn field_notes(
    field: &Field,
    code: &dyn Fn(&str) -> String,
    read_only_verb: &str,
) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(c) = docs::constraints_line(&field.constraints, code) {
        notes.push(c);
    }
    if let Some(d) = &field.default {
        notes.push(format!(
            "Default (applied by the server): {}.",
            code(&d.to_string())
        ));
    }
    if field.read_only {
        notes.push(format!(
            "Read-only: sent by the server, never {read_only_verb} by this client."
        ));
    }
    if field.write_only {
        notes.push("Write-only: the server does not return it.".to_owned());
    }
    notes
}
