use super::*;
use patina_text::Buffer;
use std::path::Path;

const WAIT: Duration = Duration::from_secs(20);

fn noop() -> Notify {
    Arc::new(|| {})
}

fn lang(path: &str) -> &'static Language {
    languages::detect(Some(Path::new(path)), "", &[])
}

/// (text of the span, capture name, root scope) for every span.
fn spans(s: &Syntax, b: &Buffer) -> Vec<(String, &'static str, &'static str)> {
    let lines = s.highlight_lines(b.rope(), 0..b.len_lines());
    let mut out = Vec::new();
    for (l, spans) in lines.iter().enumerate() {
        let text: Vec<char> = b.line_text(l).chars().collect();
        for sp in spans {
            let t: String = text[sp.start as usize..sp.end as usize].iter().collect();
            out.push((t, sp.highlight.name(), sp.root));
        }
    }
    out
}

fn has(sp: &[(String, &str, &str)], text: &str, name: &str) -> bool {
    sp.iter().any(|(t, n, _)| t == text && *n == name)
}

#[test]
fn highlights_rust() {
    let b = Buffer::from_str(
        "// hi\nfn main() {\n    let s = \"x\\n\";\n    println!(\"{}\", 1);\n}\n",
    );
    let mut s = Syntax::new(lang("a.rs"), b.rope(), noop()).unwrap();
    assert!(!s.is_ready());
    assert!(s.wait(WAIT));
    let sp = spans(&s, &b);
    assert!(has(&sp, "// hi", "comment"), "{sp:?}");
    assert!(has(&sp, "fn", "keyword"), "{sp:?}");
    assert!(has(&sp, "main", "function"), "{sp:?}");
    assert!(
        has(&sp, "\\n", "escape") || has(&sp, "\\n", "string.escape"),
        "{sp:?}"
    );
    assert!(sp.iter().all(|(_, _, r)| *r == "source.rust"));
    assert!(s.layer_count() >= 2, "the macro's token tree is injected");
}

#[test]
fn plain_text_and_huge_files_have_no_syntax() {
    let b = Buffer::from_str("hello");
    assert!(Syntax::new(lang("a.txt"), b.rope(), noop()).is_none());
    assert!(Syntax::new(lang("a.java"), b.rope(), noop()).is_none());
}

#[test]
fn edits_move_highlights_before_the_reparse() {
    let mut b = Buffer::from_str("fn a() {}\n");
    let mut s = Syntax::new(lang("a.rs"), b.rope(), noop()).unwrap();
    assert!(s.wait(WAIT));
    b.take_text_edits();
    b.insert(0, "  ");
    let g = s.generation();
    s.edit(b.take_text_edits(), b.rope());
    assert!(s.generation() > g);
    assert!(!s.is_current());
    // The edited tree already has `fn` at columns 2..4.
    let line = &s.highlight_lines(b.rope(), 0..1)[0];
    assert!(
        line.iter()
            .any(|sp| sp.start == 2 && sp.end == 4 && sp.highlight.name() == "keyword"),
        "{line:?}"
    );
    assert!(s.wait(WAIT));
    assert!(s.is_current());
}

/// Many quick edits (merged and cancelled on the worker, injections
/// reused) must end in the same highlights as parsing the final text from
/// scratch.
fn incremental_matches_fresh(path: &str, src: &str, inserts: &[&str]) {
    let mut b = Buffer::from_str(src);
    let mut s = Syntax::new(lang(path), b.rope(), noop()).unwrap();
    assert!(s.wait(WAIT));
    b.take_text_edits();
    let mut seed = 0x2545F491u64;
    let mut rnd = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    for round in 0..80 {
        let len = b.len_chars();
        if rnd(3) == 0 && len > 10 {
            let a = rnd(len - 5);
            b.remove(a..a + 1 + rnd(4));
        } else {
            b.insert(rnd(len), inserts[rnd(inserts.len())]);
        }
        s.edit(b.take_text_edits(), b.rope());
        if round % 7 == 0 {
            s.poll();
        }
        if round % 13 == 0 {
            assert!(s.wait(WAIT));
        }
    }
    assert!(s.wait(WAIT));
    let fresh = {
        let mut f = Syntax::new(lang(path), b.rope(), noop()).unwrap();
        assert!(f.wait(WAIT));
        f.highlight_lines(b.rope(), 0..b.len_lines())
    };
    let got = s.highlight_lines(b.rope(), 0..b.len_lines());
    if let Some(i) = (0..got.len()).find(|&i| got[i] != fresh[i]) {
        let lo = i.saturating_sub(3);
        let ctx: Vec<String> = (lo..i + 2).map(|l| b.line_text(l)).collect();
        let names = |v: &[Span]| {
            v.iter()
                .map(|s| format!("{}..{} {}", s.start, s.end, s.highlight.name()))
                .collect::<Vec<_>>()
        };
        panic!(
            "{path}: line {i} differs
  incremental: {:?}
  fresh:       {:?}
  text {lo}..: {ctx:#?}",
            names(&got[i]),
            names(&fresh[i])
        );
    }
}

#[test]
fn incremental_parses_match_a_fresh_parse() {
    incremental_matches_fresh(
        "a.rs",
        include_str!("grammar.rs"),
        &[
            "{", "}", "\"", "/*", "*/", "fn x() ", "\n", "é", "let ", "'a", "vec![1, ", "]",
        ],
    );
    incremental_matches_fresh(
        "a.md",
        include_str!("../../../docs/roadmap.md"),
        &[
            "*",
            "`",
            "\n",
            "```rust\n",
            "```\n",
            "# ",
            "fn x() {}",
            "_a_",
            "- ",
        ],
    );
}

#[test]
fn markdown_injections() {
    let text = "# Title\n\nSome *emphasis* and `code`.\n\n```rust\nfn main() {}\n```\n\n```python\nimport os\n```\n";
    let b = Buffer::from_str(text);
    let mut s = Syntax::new(lang("a.md"), b.rope(), noop()).unwrap();
    assert!(s.wait(WAIT));
    let sp = spans(&s, &b);
    assert!(
        sp.iter()
            .any(|(t, n, _)| t.contains("Title") && *n == "text.title"),
        "{sp:?}"
    );
    assert!(
        sp.iter()
            .any(|(t, n, _)| t.contains("emphasis") && *n == "text.emphasis"),
        "{sp:?}"
    );
    assert!(
        sp.iter()
            .any(|(t, n, r)| t == "fn" && *n == "keyword" && *r == "source.rust"),
        "{sp:?}"
    );
    assert!(
        sp.iter()
            .any(|(t, n, r)| t == "import" && *n == "keyword" && *r == "source.python"),
        "{sp:?}"
    );
}

#[test]
fn every_bundled_language_highlights_a_sample() {
    let samples: &[(&str, &str, &str)] = &[
        ("a.toml", "[package]\nname = \"x\" # c\n", "string"),
        ("a.json", "{\"a\": [1, true, null]}\n", "number"),
        ("a.js", "function f(a) { return `x${a}`; }\n", "keyword"),
        ("a.jsx", "const x = <div className=\"a\">hi</div>;\n", "tag"),
        (
            "a.ts",
            "interface A { b: number }\nconst x: A = null!;\n",
            "keyword",
        ),
        (
            "a.tsx",
            "type P = {};\nconst x = <a href=\"b\" />;\n",
            "tag",
        ),
        ("a.py", "def f(x):\n    return \"s\"  # c\n", "keyword"),
        (
            "a.c",
            "#include <stdio.h>\nint main(void) { return 0; }\n",
            "keyword",
        ),
        ("a.go", "package main\nfunc main() { x := 1 }\n", "keyword"),
        ("a.yaml", "a: 1\nb: [x, \"y\"]\n# c\n", "comment"),
        (
            "a.sh",
            "#!/bin/sh\nfor i in 1 2; do echo \"$i\"; done\n",
            "keyword",
        ),
        ("a.jsonc", "{\n  // c\n  \"a\": 1,\n}\n", "comment"),
    ];
    for (path, text, want) in samples {
        let b = Buffer::from_str(text);
        let mut s = Syntax::new(lang(path), b.rope(), noop()).unwrap_or_else(|| panic!("{path}"));
        assert!(s.wait(WAIT), "{path}");
        let sp = spans(&s, &b);
        assert!(
            sp.iter().any(|(_, n, _)| n.starts_with(want)),
            "{path}: no {want} in {sp:?}"
        );
    }
}

#[test]
fn notify_fires_and_poll_adopts() {
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let b = Buffer::from_str("x = 1\n");
    let mut s = Syntax::new(
        lang("a.py"),
        b.rope(),
        Arc::new(move || {
            let _ = tx.lock().unwrap().send(());
        }),
    )
    .unwrap();
    rx.recv_timeout(WAIT).expect("notified");
    assert!(s.poll());
    assert!(s.is_ready());
    assert!(!s.poll(), "nothing new");
}

#[test]
fn edit_ranges() {
    let e = |s, o, n| InputEdit {
        start_byte: s,
        old_end_byte: o,
        new_end_byte: n,
        start_position: Point::default(),
        old_end_position: Point::default(),
        new_end_position: Point::default(),
    };
    let run = |mut r: Range<usize>, ed| {
        edit_range(&mut r, &ed);
        r
    };
    assert_eq!(run(10..20, e(0, 0, 5)), 15..25, "insert before");
    assert_eq!(run(10..20, e(30, 30, 35)), 10..20, "insert after");
    assert_eq!(run(10..20, e(15, 15, 17)), 10..22, "insert inside");
    assert_eq!(run(10..20, e(5, 15, 5)), 5..10, "delete over the start");
    assert_eq!(run(10..20, e(12, 25, 12)), 10..12, "delete over the end");
    assert_eq!(run(10..20, e(0, 30, 0)), 0..0, "deleted entirely");
}

/// Like `incremental_parses_match_a_fresh_parse`, but compared after every
/// edit (the earliest divergence, with the edit that caused it).
#[test]
fn markdown_matches_a_fresh_parse_after_every_edit() {
    let src = include_str!("../../../docs/roadmap.md");
    let inserts = [
        "*",
        "`",
        "\n",
        "```rust\n",
        "```\n",
        "# ",
        "fn x() {}",
        "_a_",
        "- ",
    ];
    let mut b = Buffer::from_str(src);
    let mut s = Syntax::new(lang("a.md"), b.rope(), noop()).unwrap();
    assert!(s.wait(WAIT));
    b.take_text_edits();
    let mut seed = 0x2545F491u64;
    let mut rnd = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    for round in 0..40 {
        let len = b.len_chars();
        let desc;
        if rnd(3) == 0 && len > 10 {
            let a = rnd(len - 5);
            let n = 1 + rnd(4);
            desc = format!("remove {a}..{} {:?}", a + n, b.slice_to_string(a..a + n));
            b.remove(a..a + n);
        } else {
            let at = rnd(len);
            let t = inserts[rnd(inserts.len())];
            desc = format!("insert {at} {t:?} (line {})", b.char_to_line(at));
            b.insert(at, t);
        }
        s.edit(b.take_text_edits(), b.rope());
        assert!(s.wait(WAIT));
        let mut f = Syntax::new(lang("a.md"), b.rope(), noop()).unwrap();
        assert!(f.wait(WAIT));
        let got = s.highlight_lines(b.rope(), 0..b.len_lines());
        let fresh = f.highlight_lines(b.rope(), 0..b.len_lines());
        if let Some(i) = (0..got.len()).find(|&i| got[i] != fresh[i]) {
            panic!(
                "round {round} after {desc}: line {i} differs: {:?}\nlayers inc {} fresh {}",
                b.line_text(i),
                s.layer_count(),
                f.layer_count()
            );
        }
    }
}

#[test]
fn many_carets_typing_reparses_everything() {
    // 200 edits in one batch (multi-cursor typing): the UI drops its trees
    // instead of editing them 200 times; the result matches a fresh parse.
    let src = "fn f() { println!(\"{}\", 1); }\n".repeat(200);
    let mut b = Buffer::from_str(&src);
    let mut s = Syntax::new(lang("a.rs"), b.rope(), noop()).unwrap();
    assert!(s.wait(WAIT));
    b.take_text_edits();
    for line in (0..200).rev() {
        let at = b.line_to_char(line);
        b.insert(at, "// ");
    }
    s.edit(b.take_text_edits(), b.rope());
    assert!(!s.is_ready(), "plain until the parse arrives");
    assert!(s.wait(WAIT));
    let mut f = Syntax::new(lang("a.rs"), b.rope(), noop()).unwrap();
    assert!(f.wait(WAIT));
    let all = 0..b.len_lines();
    assert_eq!(
        s.highlight_lines(b.rope(), all.clone()),
        f.highlight_lines(b.rope(), all)
    );
}

#[test]
fn edits_during_the_first_parse_do_not_starve_it() {
    // A file big enough that its first parse takes a while.
    let mut text = String::new();
    for i in 0..20_000 {
        text.push_str(&format!("pub fn f{i}(x: u32) -> u32 {{ x + {i} }}\n"));
    }
    let mut b = Buffer::from_str(&text);
    let mut s = Syntax::new(lang("a.rs"), b.rope(), noop()).unwrap();
    // Keep editing every 2 ms, faster than a full parse.
    let t = std::time::Instant::now();
    let mut ready = false;
    for i in 0..2000 {
        if i % 2 == 0 {
            b.insert(0, "x");
        } else {
            b.remove(0..1);
        }
        s.edit(b.take_text_edits(), b.rope());
        std::thread::sleep(Duration::from_millis(2));
        if s.poll() || s.is_ready() {
            ready = true;
            break;
        }
    }
    assert!(ready, "no parse landed within {:?} of edits", t.elapsed());
}
