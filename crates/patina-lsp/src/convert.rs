//! Server results → [`crate::types`].

use crate::position::{Encoding, Lines};
use crate::types::*;
use crate::uri::uri_to_path;
use lsp_types as lt;
use serde_json::Value;

/// Markdown (as servers write hovers and documentation) to plain text:
/// code fences dropped (their contents kept), rules become a blank line,
/// inline emphasis and escapes removed, links show their text.
pub fn markdown_to_plain(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut in_fence = false;
    for line in md.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if matches!(t.trim_end(), "---" | "___" | "***") {
            if !out.ends_with("\n\n") && !out.is_empty() {
                out.push('\n');
            }
            continue;
        }
        let t = t.trim_start_matches('#').trim_start();
        let mut s = String::with_capacity(t.len());
        let mut chars = t.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' if chars.peek().is_some_and(|n| n.is_ascii_punctuation()) => {
                    s.push(chars.next().unwrap_or('\\'));
                }
                '`' => {}
                '*' if chars.peek() == Some(&'*') => {
                    chars.next();
                }
                '[' => {
                    // [text](url) → text
                    let rest: String = chars.clone().collect();
                    if let Some(close) = rest.find("](")
                        && let Some(end) = rest[close..].find(')')
                    {
                        s.push_str(&rest[..close]);
                        for _ in 0..rest[..close + end + 1].chars().count() {
                            chars.next();
                        }
                    } else {
                        s.push('[');
                    }
                }
                c => s.push(c),
            }
        }
        out.push_str(&s);
        out.push('\n');
    }
    // Collapse runs of blank lines.
    let mut clean = String::with_capacity(out.len());
    let mut blank = 0;
    for l in out.lines() {
        if l.trim().is_empty() {
            blank += 1;
            if blank > 1 || clean.is_empty() {
                continue;
            }
        } else {
            blank = 0;
        }
        clean.push_str(l.trim_end());
        clean.push('\n');
    }
    clean.trim_end().to_owned()
}

fn markup(m: &lt::MarkupContent) -> String {
    match m.kind {
        lt::MarkupKind::Markdown => markdown_to_plain(&m.value),
        lt::MarkupKind::PlainText => m.value.trim_end().to_owned(),
    }
}

fn documentation(d: &lt::Documentation) -> String {
    match d {
        lt::Documentation::String(s) => s.trim_end().to_owned(),
        lt::Documentation::MarkupContent(m) => markup(m),
    }
}

fn marked(m: &lt::MarkedString) -> String {
    match m {
        lt::MarkedString::String(s) => markdown_to_plain(s),
        lt::MarkedString::LanguageString(l) => l.value.trim_end().to_owned(),
    }
}

pub fn hover(v: Value, lines: &Lines) -> Reply {
    if v.is_null() {
        return Reply::Hover(None);
    }
    match serde_json::from_value::<lt::Hover>(v) {
        Ok(h) => {
            let text = match &h.contents {
                lt::HoverContents::Scalar(m) => marked(m),
                lt::HoverContents::Array(a) => a
                    .iter()
                    .map(marked)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
                lt::HoverContents::Markup(m) => markup(m),
            };
            let range = h.range.map(|r| lines.bytes(r));
            Reply::Hover((!text.trim().is_empty()).then_some((text, range)))
        }
        Err(e) => Reply::Error(format!("bad hover: {e}")),
    }
}

pub fn completion_item(raw: Value, lines: &Lines) -> Option<Completion> {
    let it: lt::CompletionItem = serde_json::from_value(raw.clone()).ok()?;
    let edit = it.text_edit.as_ref().map(|e| match e {
        lt::CompletionTextEdit::Edit(e) => {
            let r = lines.bytes(e.range);
            CompletionEdit {
                insert: r.clone(),
                replace: r,
                text: e.new_text.clone(),
            }
        }
        lt::CompletionTextEdit::InsertAndReplace(e) => CompletionEdit {
            insert: lines.bytes(e.insert),
            replace: lines.bytes(e.replace),
            text: e.new_text.clone(),
        },
    });
    let label_detail = it.label_details.as_ref().and_then(|d| {
        let s = format!(
            "{}{}",
            d.detail.as_deref().unwrap_or(""),
            d.description
                .as_deref()
                .map(|x| format!(" {x}"))
                .unwrap_or_default()
        );
        (!s.trim().is_empty()).then(|| s.trim().to_owned())
    });
    Some(Completion {
        filter_text: it.filter_text.clone().unwrap_or_else(|| it.label.clone()),
        sort_text: it.sort_text.clone().unwrap_or_else(|| it.label.clone()),
        insert_text: it.insert_text.clone().unwrap_or_else(|| it.label.clone()),
        snippet: it.insert_text_format == Some(lt::InsertTextFormat::SNIPPET),
        preselect: it.preselect.unwrap_or(false),
        deprecated: it.deprecated.unwrap_or(false)
            || it
                .tags
                .as_ref()
                .is_some_and(|t| t.contains(&lt::CompletionItemTag::DEPRECATED)),
        additional_edits: it
            .additional_text_edits
            .iter()
            .flatten()
            .map(|e| (lines.bytes(e.range), e.new_text.clone()))
            .collect(),
        commit_characters: it.commit_characters.clone().unwrap_or_default(),
        documentation: it.documentation.as_ref().map(documentation),
        detail: it.detail.clone(),
        kind: it.kind,
        label_detail,
        label: it.label,
        edit,
        raw,
    })
}

pub fn completion(v: Value, lines: &Lines) -> Reply {
    let (items, incomplete) = match v {
        Value::Array(a) => (a, false),
        Value::Object(mut o) => {
            let inc = o
                .get("isIncomplete")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match o.remove("items") {
                Some(Value::Array(a)) => (a, inc),
                _ => (Vec::new(), inc),
            }
        }
        _ => (Vec::new(), false),
    };
    Reply::Completion {
        items: items
            .into_iter()
            .filter_map(|i| completion_item(i, lines))
            .collect(),
        incomplete,
    }
}

pub fn locations(v: Value, enc: Encoding) -> Reply {
    if v.is_null() {
        return Reply::Locations(Vec::new());
    }
    let r: lt::GotoDefinitionResponse = match serde_json::from_value(v) {
        Ok(r) => r,
        Err(e) => return Reply::Error(format!("bad locations: {e}")),
    };
    let loc = |uri: &lt::Uri, range: lt::Range| {
        uri_to_path(uri.as_str()).map(|path| Location {
            path,
            range,
            encoding: enc,
        })
    };
    let out = match r {
        lt::GotoDefinitionResponse::Scalar(l) => loc(&l.uri, l.range).into_iter().collect(),
        lt::GotoDefinitionResponse::Array(a) => {
            a.iter().filter_map(|l| loc(&l.uri, l.range)).collect()
        }
        lt::GotoDefinitionResponse::Link(a) => a
            .iter()
            .filter_map(|l| loc(&l.target_uri, l.target_selection_range))
            .collect(),
    };
    Reply::Locations(out)
}

pub fn symbols(v: Value, lines: &Lines) -> Reply {
    if v.is_null() {
        return Reply::Symbols(Vec::new());
    }
    let r: lt::DocumentSymbolResponse = match serde_json::from_value(v) {
        Ok(r) => r,
        Err(e) => return Reply::Error(format!("bad symbols: {e}")),
    };
    let mut out = Vec::new();
    match r {
        lt::DocumentSymbolResponse::Flat(a) => {
            for s in a {
                out.push(Symbol {
                    name: s.name,
                    detail: None,
                    kind: s.kind,
                    selection: lines.bytes(s.location.range),
                    depth: 0,
                    container: s.container_name,
                });
            }
        }
        lt::DocumentSymbolResponse::Nested(a) => {
            fn walk(
                s: Vec<lt::DocumentSymbol>,
                depth: usize,
                parent: Option<&str>,
                lines: &Lines,
                out: &mut Vec<Symbol>,
            ) {
                for d in s {
                    out.push(Symbol {
                        name: d.name.clone(),
                        detail: d.detail.clone(),
                        kind: d.kind,
                        selection: lines.bytes(d.selection_range),
                        depth,
                        container: parent.map(str::to_owned),
                    });
                    if let Some(c) = d.children {
                        walk(c, depth + 1, Some(&d.name), lines, out);
                    }
                }
            }
            walk(a, 0, None, lines, &mut out);
        }
    }
    out.sort_by_key(|s| s.selection.start);
    Reply::Symbols(out)
}

pub fn diagnostics(ds: Vec<lt::Diagnostic>, lines: Option<&Lines>) -> Vec<Diagnostic> {
    ds.into_iter()
        .map(|d| {
            let tags = d.tags.unwrap_or_default();
            Diagnostic {
                bytes: lines.map(|l| l.bytes(d.range)),
                range: d.range,
                severity: Severity::from_lsp(d.severity),
                message: d.message,
                source: d.source,
                code: d.code.map(|c| match c {
                    lt::NumberOrString::Number(n) => n.to_string(),
                    lt::NumberOrString::String(s) => s,
                }),
                unnecessary: tags.contains(&lt::DiagnosticTag::UNNECESSARY),
                deprecated: tags.contains(&lt::DiagnosticTag::DEPRECATED),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ropey::Rope;
    use serde_json::json;

    #[test]
    fn markdown_flattens() {
        let md = "```rust\nfn foo() -> u32\n```\n\n---\n\nReturns **the** `answer`. See [docs](https://x.y).\n\n\n\\* not a list";
        assert_eq!(
            markdown_to_plain(md),
            "fn foo() -> u32\n\nReturns the answer. See docs.\n\n* not a list"
        );
    }

    #[test]
    fn completion_items_convert() {
        let rope = Rope::from_str("let x = fo\n");
        let l = Lines::new(&rope, false, Encoding::Utf16);
        let r = completion(
            json!({"isIncomplete": true, "items": [
                {"label": "foo", "kind": 3, "insertTextFormat": 2,
                 "textEdit": {"range": {"start": {"line": 0, "character": 8}, "end": {"line": 0, "character": 10}}, "newText": "foo($1)"},
                 "additionalTextEdits": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "use a::foo;\n"}]},
                {"label": "bar", "detail": "u32", "documentation": {"kind": "markdown", "value": "**bar**"}},
                {"label": "baz", "textEdit": {"newText": "baz",
                    "insert": {"start": {"line": 0, "character": 8}, "end": {"line": 0, "character": 10}},
                    "replace": {"start": {"line": 0, "character": 8}, "end": {"line": 0, "character": 11}}}}
            ]}),
            &l,
        );
        let Reply::Completion { items, incomplete } = r else {
            panic!()
        };
        assert!(incomplete);
        assert_eq!(items.len(), 3);
        assert!(items[0].snippet);
        assert_eq!(items[0].edit.as_ref().unwrap().insert, 8..10);
        assert_eq!(
            items[0].additional_edits,
            vec![(0..0, "use a::foo;\n".into())]
        );
        assert_eq!(items[1].documentation.as_deref(), Some("bar"));
        assert_eq!(items[1].insert_text, "bar");
        assert_eq!(
            items[2].edit.as_ref().unwrap().replace,
            8..10,
            "clamped at the line end"
        );
    }

    #[test]
    fn nested_symbols_flatten_in_order() {
        let rope = Rope::from_str("struct A {\n  b: u8,\n}\nfn c() {}\n");
        let l = Lines::new(&rope, false, Encoding::Utf8);
        let range = |a: u32, b: u32| json!({"start": {"line": a, "character": 0}, "end": {"line": b, "character": 1}});
        let r = symbols(
            json!([
                {"name": "c", "kind": 12, "range": range(3, 3), "selectionRange": range(3, 3)},
                {"name": "A", "kind": 23, "range": range(0, 2), "selectionRange": range(0, 0),
                 "children": [{"name": "b", "kind": 8, "range": range(1, 1), "selectionRange": range(1, 1)}]}
            ]),
            &l,
        );
        let Reply::Symbols(s) = r else { panic!() };
        let names: Vec<_> = s.iter().map(|s| (s.name.as_str(), s.depth)).collect();
        assert_eq!(names, vec![("A", 0), ("b", 1), ("c", 0)]);
        assert_eq!(s[1].container.as_deref(), Some("A"));
    }

    #[test]
    fn definition_links() {
        let r = locations(
            json!([{"targetUri": "file:///a/b.rs",
                    "targetRange": {"start": {"line": 1, "character": 0}, "end": {"line": 3, "character": 0}},
                    "targetSelectionRange": {"start": {"line": 1, "character": 3}, "end": {"line": 1, "character": 6}}}]),
            Encoding::Utf16,
        );
        let Reply::Locations(l) = r else { panic!() };
        assert_eq!(l[0].path, std::path::PathBuf::from("/a/b.rs"));
        assert_eq!(l[0].range.start, lt::Position::new(1, 3));
    }
}
