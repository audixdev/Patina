# ADR 0004: Syntax highlighting — tree-sitter core, TextMate scopes as the common language

- Status: **Accepted** (maintainer sign-off, 2026-11-29)
- Date: 2026-11-29
- Related: ADR 0002 (extension host), roadmap M7 and Phase 2

## Context

Patina needs syntax highlighting for its own bundled languages now (M7) and
for languages that VS Code extensions contribute later (Phase 2). Those
extensions almost always contribute **TextMate grammars** (`.tmLanguage.json`
with Oniguruma regexes), not tree-sitter grammars. VS Code themes color
**TextMate scopes** (`tokenColors`), plus semantic tokens from language
servers (`semanticTokenColors`).

Budgets that matter: < 8 ms p99 keystroke-to-pixel on a 10k-line file,
startup < 150 ms (nothing on the UI thread before the first frame),
idle CPU ≈ 0.

Options considered:

1. **TextMate only** (e.g. `syntect`, or a port of `vscode-textmate`):
   identical behaviour to VS Code for extension grammars, but line-by-line
   regex tokenizing is slow on large files and gives no syntax tree (no
   structural selection, folding or indentation from it later).
2. **Tree-sitter only:** fast incremental parsing and a real tree, but
   extension-contributed TextMate grammars would be unusable.
3. **Tree-sitter for bundled languages, TextMate for the rest**, both
   naming tokens by TextMate scopes so one theme engine serves both.

## Decision

Option 3.

1. **Tree-sitter is the core highlighter.** Grammars are **statically
   linked** crates from crates.io (`tree-sitter-rust`, `-toml-ng`, `-json`,
   `-md`, `-javascript`, `-typescript`, `-python`, `-c`, `-go`, `-yaml`,
   `-bash`; all MIT, checked by `cargo deny`). Their own highlight and
   injection queries are used unchanged (from the crates' `*_QUERY`
   constants; nothing vendored). Loading grammars at runtime (shared
   objects, or tree-sitter's wasm loader, which pulls in wasmtime) is
   **deferred** to Phase 2, when extensions may ship tree-sitter grammars;
   statically linked grammars need no `unsafe` loading code and no
   platform-specific packaging.
2. **TextMate scopes are the common language.** Every tree-sitter capture
   name maps to the TextMate scope a VS Code grammar would give the same
   token (`function.method` → `entity.name.function.member`; table in
   `crates/patina-syntax/src/highlights.rs`, longest-prefix fallback).
   Tokens carry the scope stack `[language root scope, token scope]`
   (`["source.rust", "keyword"]`); injected code uses its own root scope.
   Patina's own themes are written as TextMate rules too, so imported VS
   Code themes and Verdigris go through the same resolver
   (`patina_theme::TokenTheme`, VS Code's selector matching and
   precedence).
3. **TextMate grammars come in Phase 2**, for languages without a bundled
   tree-sitter grammar. They will produce the same `(range, scope stack)`
   spans, so the editor and the themes need no change. Engine choice
   (a port of MIT `vscode-textmate` vs `syntect`; Oniguruma via `onig`
   vs `fancy-regex`) is left to that milestone and needs a license check
   (Oniguruma is BSD-2). When both exist for a language, the bundled
   tree-sitter grammar wins by default; a setting to prefer the
   extension's TextMate grammar can come later.
4. **Semantic tokens** (LSP, M8) are a layer on top of either:
   `semanticTokenColors` rules first, then VS Code's standard
   token-type → TextMate scope fallbacks (`patina_theme::SemanticTheme`),
   only when the theme enables `semanticHighlighting`.
5. **Threading.** One `patina-syntax` worker thread parses every open
   document. The UI thread only (a) applies edits to the existing trees
   (`Tree::edit`, so colors move with the text in the same frame) and
   (b) runs the highlight query over the visible lines when it paints.
   The worker merges queued jobs per document, abandons a parse when a
   newer edit arrives (progress callback), reparses incrementally,
   reuses injection trees the edits did not touch, and runs the
   injection query only over changed ranges. Query compilation also
   happens on the worker, on first use of a grammar.
6. **Limits.** Files over 10 MB are not parsed (VS Code: 20 MB);
   highlighting is skipped when the visible lines span more than 1 MB;
   injections nest at most 3 deep and at most 4,000 per document.

## Consequences

- Bundled languages highlight fast and incrementally; keystrokes pay
  ~0.2 ms on the UI thread for a 10k-line Rust file (see `docs/perf.md`
  "M7").
- The binary grows by the grammars' parse tables (see `docs/perf.md`
  "M7", build footprint). Each new bundled grammar costs size; add them
  deliberately.
- Highlighting differs in detail from VS Code's TextMate grammars for the
  same language (e.g. tree-sitter's `keyword` has no `keyword.control`
  split). Themes still apply, because both name tokens by scope.
- Phase 2 must add a TextMate engine before extension-contributed
  languages are colored; until then they are plain text with working
  comments and `files.associations`.
- Highlights are recomputed for the visible lines on every edit; there is
  no per-line token cache across edits. Measured cheap enough; revisit if
  very long visible lines make it costly.
