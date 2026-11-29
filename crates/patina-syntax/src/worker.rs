//! The syntax worker: one background thread that parses every open
//! document. Jobs for the same document are merged (only the newest text
//! is parsed), and a parse is abandoned as soon as a newer edit arrives,
//! so typing never queues up work. Injected languages (code fences,
//! Markdown inline text, Rust macros) are parsed here too.

use crate::grammar::{self, Grammar};
use crate::languages::{self, GrammarId, InjectionTarget};
use crate::text::{node_text, parse_input};
use ropey::Rope;
use std::collections::HashMap;
use std::ops::{ControlFlow, Range};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tree_sitter::{InputEdit, ParseOptions, Parser, Point, QueryCursor, StreamingIterator, Tree};

/// Wakes the UI thread when a parse finished.
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// Nested injections deeper than this are not parsed.
const MAX_DEPTH: u32 = 3;
/// Injected regions per document, all depths together.
const MAX_INJECTIONS: usize = 4000;

pub(crate) enum Job {
    Parse {
        doc: u64,
        version: u64,
        grammar: GrammarId,
        rope: Rope,
        /// `None`: parse from scratch.
        edits: Option<Vec<InputEdit>>,
        latest: Arc<AtomicU64>,
        reply: Sender<Parsed>,
        notify: Notify,
    },
    Close(u64),
}

/// One parsed tree: the document's language (depth 0) or an injection.
pub struct Layer {
    pub tree: Tree,
    pub grammar: &'static Grammar,
    /// TextMate root scope of the layer's language.
    pub scope: &'static str,
    pub depth: u32,
    /// The byte ranges an injection covers (empty for the root layer).
    pub ranges: Vec<Range<usize>>,
}

impl Clone for Layer {
    fn clone(&self) -> Self {
        Self {
            tree: self.tree.clone(),
            grammar: self.grammar,
            scope: self.scope,
            depth: self.depth,
            ranges: self.ranges.clone(),
        }
    }
}

/// An injection layer kept between parses, with whether an edit touched
/// it since (untouched ones are reused without parsing).
struct Injected {
    layer: Layer,
    dirty: bool,
}

/// What the worker keeps per document: the trees of the last parse,
/// edited to match the newest text it has seen.
struct DocState {
    root: Tree,
    injected: Vec<Injected>,
    /// The injections lag behind `root` (an injection pass was
    /// cancelled): the next pass queries the whole tree.
    rescan: bool,
    /// Edited bytes not scanned for injections yet (the root parse that
    /// should have was abandoned), in the current text.
    spans: Vec<Range<usize>>,
}

impl DocState {
    fn edit(&mut self, edits: &[InputEdit]) {
        if edits.len() > crate::MANY_EDITS {
            // Too many to track per injection: parse them all again.
            self.injected.clear();
            self.spans.clear();
            self.rescan = true;
            for e in edits {
                self.root.edit(e);
            }
            return;
        }
        for e in edits {
            self.root.edit(e);
            for s in &mut self.spans {
                crate::edit_range(s, e);
            }
            for inj in &mut self.injected {
                if inj
                    .layer
                    .ranges
                    .iter()
                    .any(|r| e.start_byte <= r.end && e.old_end_byte >= r.start)
                {
                    inj.dirty = true;
                }
                inj.layer.tree.edit(e);
                for r in &mut inj.layer.ranges {
                    crate::edit_range(r, e);
                }
            }
        }
    }
}

pub(crate) struct Parsed {
    pub version: u64,
    pub layers: Vec<Layer>,
    pub took: Duration,
}

pub(crate) fn sender() -> &'static Sender<Job> {
    static TX: OnceLock<Sender<Job>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("patina-syntax".into())
            .spawn(move || run(rx))
            .expect("spawn the syntax thread");
        tx
    })
}

struct Merged {
    version: u64,
    grammar: GrammarId,
    rope: Rope,
    edits: Option<Vec<InputEdit>>,
    latest: Arc<AtomicU64>,
    reply: Sender<Parsed>,
    notify: Notify,
}

fn run(rx: Receiver<Job>) {
    let mut parser = Parser::new();
    let mut docs: HashMap<u64, DocState> = HashMap::new();
    while let Ok(first) = rx.recv() {
        // Merge everything queued, per document, in arrival order.
        let mut order: Vec<u64> = Vec::new();
        let mut jobs: HashMap<u64, Merged> = HashMap::new();
        for job in std::iter::once(first).chain(rx.try_iter()) {
            match job {
                Job::Close(doc) => {
                    jobs.remove(&doc);
                    docs.remove(&doc);
                }
                Job::Parse {
                    doc,
                    version,
                    grammar,
                    rope,
                    edits,
                    latest,
                    reply,
                    notify,
                } => {
                    if !order.contains(&doc) {
                        order.push(doc);
                    }
                    match jobs.get_mut(&doc) {
                        Some(m) => {
                            m.version = version;
                            m.rope = rope;
                            m.reply = reply;
                            m.notify = notify;
                            m.latest = latest;
                            if m.grammar != grammar {
                                m.edits = None;
                                m.grammar = grammar;
                            }
                            match (&mut m.edits, edits) {
                                (Some(a), Some(b)) => a.extend(b),
                                (e, None) => *e = None,
                                (None, Some(_)) => {}
                            }
                        }
                        None => {
                            jobs.insert(
                                doc,
                                Merged {
                                    version,
                                    grammar,
                                    rope,
                                    edits,
                                    latest,
                                    reply,
                                    notify,
                                },
                            );
                        }
                    }
                }
            }
        }
        for doc in order {
            let Some(job) = jobs.remove(&doc) else {
                continue;
            };
            let Some(g) = grammar::get(job.grammar) else {
                continue;
            };
            // The bytes each edit inserted, in the final text.
            let edit_spans: Option<Vec<Range<usize>>> = job
                .edits
                .as_ref()
                .filter(|e| e.len() <= crate::MANY_EDITS)
                .map(|edits| {
                    let mut spans: Vec<Range<usize>> = Vec::new();
                    for e in edits {
                        for s in &mut spans {
                            crate::edit_range(s, e);
                        }
                        spans.push(e.start_byte..e.new_end_byte);
                    }
                    spans
                });
            let mut state = match job.edits {
                None => None,
                Some(edits) => docs.remove(&doc).map(|mut st| {
                    st.edit(&edits);
                    st
                }),
            };
            let edit_spans = edit_spans
                .map(|mut v| {
                    if let Some(st) = state.as_mut() {
                        v.append(&mut st.spans);
                    }
                    v
                })
                .filter(|v| v.len() <= crate::MANY_EDITS);
            let t = Instant::now();
            let version = job.version;
            let latest = job.latest.clone();
            // A first parse has nothing to continue from: cancelling it for
            // every newer edit would starve highlighting while someone
            // types faster than one full parse. Let it finish; the next
            // job edits its tree.
            let first = state.is_none();
            let mut cancel = |_: &tree_sitter::ParseState| {
                if !first && latest.load(Ordering::Relaxed) > version {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            };
            if parser.set_language(&g.language).is_err() {
                tracing::error!(grammar = ?job.grammar, "grammar ABI not supported");
                continue;
            }
            let _ = parser.set_included_ranges(&[]);
            let rope = &job.rope;
            let new = parser.parse_with_options(
                &mut |b, _| parse_input(rope, b),
                state.as_ref().map(|s| &s.root),
                Some(ParseOptions::new().progress_callback(&mut cancel)),
            );
            let Some(tree) = new else {
                // Abandoned for a newer edit: keep the edited trees, the
                // next job continues from them.
                parser.reset();
                if let Some(mut st) = state {
                    st.rescan |= edit_spans.is_none();
                    st.spans = edit_spans.unwrap_or_default();
                    docs.insert(doc, st);
                }
                continue;
            };
            let root_scope = languages::all()
                .find(|l| l.grammar == Some(job.grammar))
                .map_or("source", |l| l.scope);
            let root = Layer {
                tree: tree.clone(),
                grammar: g,
                scope: root_scope,
                depth: 0,
                ranges: Vec::new(),
            };
            // Where injections may have changed: the edits and what the
            // reparse restructured. `None`: look everywhere.
            let changed: Option<Vec<Range<usize>>> = match (&state, &edit_spans) {
                (Some(st), Some(spans))
                    if !st.rescan && !g.injections.as_ref().is_some_and(|i| i.combined) =>
                {
                    let mut v: Vec<Range<usize>> = st
                        .root
                        .changed_ranges(&tree)
                        .map(|r| r.start_byte..r.end_byte)
                        .collect();
                    v.extend(spans.iter().cloned());
                    Some(v)
                }
                _ => None,
            };
            let mut pool: Vec<Option<Injected>> = state
                .map(|st| st.injected.into_iter().map(Some).collect())
                .unwrap_or_default();
            let mut layers = Vec::new();
            if let Some(ch) = &changed {
                // Injections away from every change stay as they are.
                let touches = |l: &Layer| {
                    l.ranges
                        .iter()
                        .any(|r| ch.iter().any(|c| c.start <= r.end && c.end >= r.start))
                };
                for slot in &mut pool {
                    if slot
                        .as_ref()
                        .is_some_and(|i| !i.dirty && !touches(&i.layer))
                    {
                        layers.push(slot.take().expect("checked").layer);
                    }
                }
            }
            let mut budget = MAX_INJECTIONS.saturating_sub(layers.len());
            let mut cx = InjectCx {
                parser: &mut parser,
                rope,
                pool: &mut pool,
                budget: &mut budget,
                latest: &latest,
                version,
            };
            let complete = inject(&mut cx, &root, &mut layers, changed.as_deref());
            if !complete {
                // Cancelled midway: keep the old injections (edited, so
                // consistent with the text) for the next job.
                docs.insert(
                    doc,
                    DocState {
                        root: tree,
                        injected: pool
                            .into_iter()
                            .flatten()
                            .chain(
                                layers
                                    .into_iter()
                                    .map(|layer| Injected { layer, dirty: true }),
                            )
                            .collect(),
                        rescan: true,
                        spans: Vec::new(),
                    },
                );
                continue;
            }
            docs.insert(
                doc,
                DocState {
                    root: tree,
                    injected: layers
                        .iter()
                        .map(|l| Injected {
                            layer: l.clone(),
                            dirty: false,
                        })
                        .collect(),
                    rescan: false,
                    spans: Vec::new(),
                },
            );
            layers.insert(0, root);
            let took = t.elapsed();
            tracing::trace!(
                doc,
                version,
                ms = took.as_secs_f64() * 1e3,
                layers = layers.len(),
                "parsed"
            );
            if job
                .reply
                .send(Parsed {
                    version,
                    layers,
                    took,
                })
                .is_ok()
            {
                (job.notify)();
            }
        }
    }
}

/// `node`'s range without its named children's (what an injection
/// without `injection.include-children` covers). Anonymous children stay:
/// grammars such as Markdown's expose punctuation as anonymous tokens
/// inside content nodes (Neovim does the same).
fn without_children(node: tree_sitter::Node) -> Vec<tree_sitter::Range> {
    let mut out = Vec::new();
    let mut start = (node.start_byte(), node.start_position());
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.start_byte() > start.0 {
            out.push(range(start, (child.start_byte(), child.start_position())));
        }
        start = (child.end_byte(), child.end_position());
    }
    if node.end_byte() > start.0 {
        out.push(range(start, (node.end_byte(), node.end_position())));
    }
    out
}

fn range(a: (usize, Point), b: (usize, Point)) -> tree_sitter::Range {
    tree_sitter::Range {
        start_byte: a.0,
        end_byte: b.0,
        start_point: a.1,
        end_point: b.1,
    }
}

struct InjectCx<'a> {
    parser: &'a mut Parser,
    rope: &'a Rope,
    /// Injection layers of the previous parse, taken when reused.
    pool: &'a mut Vec<Option<Injected>>,
    budget: &'a mut usize,
    latest: &'a AtomicU64,
    version: u64,
}

impl InjectCx<'_> {
    fn cancelled(&self) -> bool {
        self.latest.load(Ordering::Relaxed) > self.version
    }

    /// The previous tree for an injection: the one with the same grammar,
    /// depth and ranges, else the same start. `(tree, reusable as is)`.
    fn previous(
        &mut self,
        gid: GrammarId,
        depth: u32,
        ranges: &[Range<usize>],
    ) -> Option<(Tree, bool)> {
        let same = |i: &Injected| i.layer.grammar.id == gid && i.layer.depth == depth;
        let k = self
            .pool
            .iter()
            .position(|p| {
                p.as_ref()
                    .is_some_and(|i| same(i) && i.layer.ranges == ranges)
            })
            .or_else(|| {
                self.pool.iter().position(|p| {
                    p.as_ref().is_some_and(|i| {
                        same(i)
                            && i.layer.ranges.first().map(|r| r.start)
                                == ranges.first().map(|r| r.start)
                    })
                })
            })?;
        let i = self.pool[k].take()?;
        let exact = i.layer.ranges == ranges;
        Some((i.layer.tree, exact && !i.dirty))
    }
}

/// Parses the injections of `layer` and theirs, appending to `out`.
/// False when cancelled by a newer edit.
/// `only`: query just these byte ranges (the changes since the last
/// parse); injections elsewhere were kept by the caller.
fn inject(
    cx: &mut InjectCx,
    layer: &Layer,
    out: &mut Vec<Layer>,
    only: Option<&[Range<usize>]>,
) -> bool {
    let Some(inj) = &layer.grammar.injections else {
        return true;
    };
    if layer.depth >= MAX_DEPTH {
        return true;
    }
    let Some(content_idx) = inj.content else {
        return true;
    };
    let rope = cx.rope;
    // (grammar, scope, ranges); combined patterns share one entry.
    let mut found: Vec<(GrammarId, &'static str, Vec<tree_sitter::Range>)> = Vec::new();
    let mut combined: HashMap<(usize, GrammarId), usize> = HashMap::new();
    let whole = std::slice::from_ref(&(0..usize::MAX));
    let windows = only.unwrap_or(whole);
    let mut cursor = QueryCursor::new();
    for w in windows {
        // One byte wider: a node ending right at a change (a paragraph cut
        // short by a new line) must be found again, as `touches` dropped it.
        cursor.set_byte_range(w.start.saturating_sub(1)..w.end.saturating_add(1));
        let mut matches = cursor.matches(
            &inj.query,
            layer.tree.root_node(),
            |n: tree_sitter::Node| node_text(rope, n.byte_range()),
        );
        while let Some(m) = matches.next() {
            if *cx.budget == 0 {
                break;
            }
            let props = inj.query.property_settings(m.pattern_index);
            let prop = |k: &str| props.iter().find(|p| &*p.key == k);
            let mut name: Option<String> = prop("injection.language")
                .and_then(|p| p.value.as_deref())
                .map(str::to_owned);
            if let Some(li) = inj.language
                && let Some(c) = m.captures().iter().find(|c| c.index == li)
            {
                let text: Vec<u8> = node_text(rope, c.node.byte_range())
                    .flatten()
                    .copied()
                    .collect();
                name = Some(String::from_utf8_lossy(&text).into_owned());
            }
            let target = if prop("injection.self").is_some() {
                languages::all()
                    .find(|l| l.grammar == Some(layer.grammar.id))
                    .map(InjectionTarget::Language)
            } else {
                name.as_deref().and_then(languages::for_injection)
            };
            let Some(target) = target else { continue };
            let Some(gid) = target.grammar() else {
                continue;
            };
            let scope = match target {
                InjectionTarget::Language(l) => l.scope,
                InjectionTarget::MarkdownInline => layer.scope,
            };
            let include_children = prop("injection.include-children").is_some();
            let mut ranges = Vec::new();
            for c in m.captures().iter().filter(|c| c.index == content_idx) {
                if include_children {
                    ranges.push(c.node.range());
                } else {
                    ranges.extend(without_children(c.node));
                }
            }
            if ranges.is_empty() {
                continue;
            }
            if prop("injection.combined").is_some() {
                let key = (m.pattern_index, gid);
                if let Some(&i) = combined.get(&key) {
                    found[i].2.extend(ranges);
                    continue;
                }
                combined.insert(key, found.len());
            }
            // Windows overlap the same match; kept layers (also nested
            // ones under a reparsed parent) cover it already.
            let first = ranges[0].start_byte;
            let depth = layer.depth + 1;
            if found
                .iter()
                .any(|f| f.0 == gid && f.2[0].start_byte == first)
                || (out.iter().any(|l| {
                    l.depth == depth
                        && l.grammar.id == gid
                        && l.ranges.first().map(|r| r.start) == Some(first)
                }))
            {
                continue;
            }
            *cx.budget -= 1;
            found.push((gid, scope, ranges));
        }
    }
    for (gid, scope, mut ranges) in found {
        if cx.cancelled() {
            return false;
        }
        let Some(g) = grammar::get(gid) else { continue };
        ranges.sort_by_key(|r| r.start_byte);
        ranges.dedup_by(|b, a| b.start_byte < a.end_byte);
        let byte_ranges: Vec<Range<usize>> =
            ranges.iter().map(|r| r.start_byte..r.end_byte).collect();
        let depth = layer.depth + 1;
        let tree = match cx.previous(gid, depth, &byte_ranges) {
            Some((tree, true)) => Some(tree),
            prev => {
                let old = prev.map(|p| p.0);
                if cx.parser.set_language(&g.language).is_err()
                    || cx.parser.set_included_ranges(&ranges).is_err()
                {
                    continue;
                }
                let t = cx.parser.parse_with_options(
                    &mut |b, _| parse_input(rope, b),
                    old.as_ref(),
                    None,
                );
                if t.is_none() {
                    cx.parser.reset();
                }
                t
            }
        };
        let Some(tree) = tree else { continue };
        let sub = Layer {
            tree,
            grammar: g,
            scope,
            depth,
            ranges: byte_ranges,
        };
        if !inject(cx, &sub, out, None) {
            return false;
        }
        out.push(sub);
    }
    let _ = cx.parser.set_included_ranges(&[]);
    true
}
