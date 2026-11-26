//! Locate declarations that a malformed document lost during TOML error recovery.

use std::ops::Range;
use toml_parser::{
    Source,
    parser::{EventKind, RecursionGuard, parse_document},
};

pub(super) struct Declaration {
    span: Range<usize>,
    key: String,
    missing_equals: bool,
}

pub(super) fn declarations(text: &str) -> Vec<Declaration> {
    use EventKind::{
        ArrayClose, ArrayOpen, ArrayTableOpen, Comment, InlineTableClose, InlineTableOpen,
        KeyValSep, Newline, SimpleKey, StdTableOpen, Whitespace,
    };

    let source = Source::new(text);
    let mut events = Vec::new();
    // Match the TOML document decoder's nesting limit when recovering keys.
    parse_document(
        &source.lex().into_vec(),
        &mut RecursionGuard::new(&mut events, 80),
        &mut (),
    );
    let mut result = Vec::new();
    let mut section = String::new();
    let mut depth = 0_u32;
    // Newlines in a multiline value do not start a declaration.
    let statements = events.split_inclusive(|event| match event.kind() {
        ArrayOpen | InlineTableOpen => {
            depth += 1;
            false
        }
        ArrayClose | InlineTableClose => {
            depth = depth.saturating_sub(1);
            false
        }
        Newline => depth == 0,
        _ => false,
    });
    for statement in statements {
        let Some(first) = statement
            .iter()
            .find(|e| !matches!(e.kind(), Whitespace | Comment | Newline))
        else {
            continue;
        };
        let header = matches!(first.kind(), StdTableOpen | ArrayTableOpen);
        let mut fields = Vec::new();
        let mut assigned = false;
        for event in statement {
            if event.kind() == KeyValSep {
                assigned = true;
                break;
            }
            if event.kind() == SimpleKey
                && let Some(raw) = source.get(*event)
            {
                let mut field = String::new();
                raw.decode_key(&mut field, &mut ());
                fields.push(field);
            }
        }
        let mut key = fields.join(".");
        if header {
            section.clone_from(&key);
        } else if !key.is_empty() && !section.is_empty() {
            key = format!("{section}.{key}");
        }
        let end = statement.last().map_or(text.len(), |e| e.span().end());
        result.push(Declaration {
            span: first.span().start()..end,
            key,
            missing_equals: !header && !assigned,
        });
    }
    result
}

pub(super) fn key_at(declarations: &[Declaration], offset: usize) -> &str {
    declarations
        .iter()
        .rev()
        .find(|d| d.span.start <= offset && offset <= d.span.end)
        .map(|d| d.key.as_str())
        .filter(|key| !key.is_empty())
        .unwrap_or("<document>")
}

/// A key without an equals sign stops the document builder. Blank that
/// declaration and reparse so diagnostics from subsequent tables survive.
/// Retaining newlines and byte lengths keeps all original source locations.
pub(super) fn without_incomplete(text: &str, declarations: &[Declaration]) -> Option<String> {
    let mut bytes = None;
    for declaration in declarations.iter().filter(|d| d.missing_equals) {
        let buffer = bytes.get_or_insert_with(|| text.as_bytes().to_vec());
        for byte in buffer.get_mut(declaration.span.clone())? {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    String::from_utf8(bytes?).ok()
}
