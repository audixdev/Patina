# ADR 0002: Extension host — own Node host and protocol, porting MIT extHost code selectively

- Status: **Proposed** (awaiting maintainer sign-off at the end of Phase 0)
- Date: 2026-11-28
- Spike: `crates/patina-exthost`, `exthost/`, `spikes/exthost-spike`

## Context

Patina must run VS Code extensions (.vsix, from Open VSX) in a separate Node
process that starts only when an extension activates. The VS Code source
(microsoft/vscode) is MIT, so we may reuse its extension host code with
notices preserved. The question is *how much* to reuse, and what protocol
the Rust core speaks with the host.

## What was built

- `crates/patina-exthost` (Rust):
  - `rpc`: JSON-RPC 2.0 with LSP-style `Content-Length` framing. It is
    bidirectional: either side can send requests and notifications. This is
    the same framing LSP and DAP use, so one implementation serves all
    three.
  - `vsix`: installs a `.vsix` (ZIP/OPC) into an extensions directory. It
    refuses path traversal and symlink entries, cleans up partial installs,
    and parses `package.json` (id, `main`, `activationEvents`,
    `contributes`).
  - `HostProcess`: spawns `node exthost/src/main.js`, routes responses to
    waiters, and answers host→core requests on worker threads.
  - `ExtensionManager`: **lazy**. No process exists until a command needs
    an extension. It resolves activation (`onCommand:` and, as in VS Code
    ≥ 1.74, contributed commands), starts the host, activates, then
    executes.
- `exthost/` (Node, no dependencies, no build step): the RPC peer, a
  `Module._load` hook that makes `require('vscode')` return a
  **per-extension** API object, activation/deactivation, and a minimal
  `vscode` shim: `commands.*`, `window.show{Information,Warning,Error}Message`,
  `env` (telemetry hard-off), `Disposable`, `EventEmitter`, and an
  `ExtensionContext` with in-memory `Memento`s. Reads of unimplemented API
  members are reported to the core (`unsupported API vscode.languages used
  by …`). That report will feed `docs/compat.md`.
- `spikes/exthost-spike`: packs a fixture extension into a real `.vsix`,
  installs it, shows the host is not running, runs
  `helloPatina.sayHello`, and benchmarks round-trips. The extension calls
  back into the core twice: `executeCommand('patina.core.version')` (a
  core-owned command) and `showInformationMessage` with items (a UI
  request that returns the picked item).

### Measurements (Node 24, same machine as ADR 0001)

| Metric | Result |
|---|---|
| Install .vsix (pack + extract + parse) | 0.8 ms |
| Host process start to `initialize` answered | 28–30 ms |
| First command, including host start and activation | 30–32 ms |
| Command round-trip core→host→extension→core (64-byte payload) | p50 25–30 µs, p99 69–78 µs (n = 5,000) |
| Host RSS with one extension active | ~64 MB |
| Shutdown (deactivate + exit) | ~11 ms |

A user-visible command that activates its extension pays ~30 ms once. RPC
overhead is negligible next to the 8 ms frame budget.

## Options evaluated

### A. Run VS Code's own extension host unmodified, implement the main-thread side in Rust

The host side (`src/vs/workbench/api/common`, 122 files, ~2.3 MB of
TypeScript) implements the whole `vscode.*` namespace. We would implement
the `MainThread*` services in Rust over VS Code's RPC (`rpcProtocol.ts`,
`proxyIdentifier.ts`).

- Pros: maximum fidelity of the extension-facing API (argument validation,
  events, type conversions) for free.
- Cons:
  - The protocol is **internal and unversioned**. `extHost.protocol.ts` is
    213 KB and defines **173** `MainThread*/ExtHost*Shape` interfaces that
    change with each monthly VS Code release.
  - The host calls many main-thread services during startup alone
    (extension service, logging, storage, workspace, telemetry…), so we
    would need a large surface before *anything* works.
  - The marshalling is VS Code-specific (custom buffers, URI revival,
    cancellation), and we would have to ship and track a built code-oss
    output.
  - We would inherit telemetry plumbing that must be neutered on every
    upgrade.

### B. Own host and protocol, port MIT modules selectively (**chosen**)

Keep the spike's architecture: our own coarse-grained JSON-RPC protocol,
designed around Patina's features and versioned by us, plus a shim
`vscode` namespace. Where VS Code's code is self-contained logic, port it
(with the MIT header and a `THIRD_PARTY_NOTICES` entry) instead of
rewriting:

- Good candidates: `extHostTypes.ts` and `extHostTypes/*` (Position,
  Range, Selection, Uri, Diagnostic, TextEdit, WorkspaceEdit, SnippetString,
  MarkdownString…), `vs/base/common/uri.ts`, glob matching, parts of
  `extHostTypeConverters.ts`, and the provider adapter logic in
  `extHostLanguageFeatures.ts`.
- Poor candidates: anything entangled with VS Code's DI container
  (`platform/instantiation`), telemetry (`extHostTelemetry`), or the RPC
  proxies. Even `extHostCommands.ts` imports the instantiation service,
  telemetry and editor-core types. We port the *behaviour*, not the
  wiring.

### C. Port the extHost tree wholesale, swap only the RPC layer

A middle ground: copy `api/common` plus its `vs/base` and `vs/platform`
dependencies and compile them with TypeScript. It has the same upgrade
treadmill as A, without A's benefit of an unmodified upstream. Not chosen,
but individual namespaces may follow this pattern when porting them is
clearly cheaper than reimplementing (likely `languages.*`).

## Decision

**Option B.** Patina ships its own Node extension host (`exthost/`) and its
own JSON-RPC protocol (documented in `crates/patina-exthost/src/lib.rs`, to
be versioned via `initialize`), and grows the `vscode` shim namespace by
namespace, driven by `docs/compat.md`. MIT code from microsoft/vscode is
ported per module with per-file headers and `THIRD_PARTY_NOTICES` entries.
The shim is currently written from the public API semantics; no VS Code
code has been copied yet.

## Consequences

- **Compatibility is earned API by API.** The unsupported-API reporter and
  the top-30 extension list (Phase 2) show where to spend effort.
  Extensions that check `vscode.version` see the API level we declare
  (`1.96.0` in the spike). That value must track what we really implement.
- **Protocol design:** coarse-grained and document-oriented, like LSP
  (`didOpen`/`didChange` with incremental edits, provider registration
  with selectors, request/response for provider calls). JSON is fine at
  these rates. The framing allows switching to a binary encoding later if
  document sync shows up in profiles.
- **Laziness is structural:** the core reads manifests itself, so
  contributions (commands, keybindings, configuration, views, languages)
  are known without starting Node. The host starts on the first activation
  event (`onCommand`, `onLanguage`, `workspaceContains`, `onView`,
  `onStartupFinished`, `*`).
- **Node runtime:** the spike uses `node` from `PATH` (`PATINA_NODE`
  overrides it). Extensions expect a recent LTS with the Node APIs Electron
  provides. Shipping a pinned Node LTS binary (MIT; its bundled
  dependencies' notices must go in `THIRD_PARTY_NOTICES`) vs. requiring a
  system Node is an **open question for the maintainer** (packaging, size,
  updates).
- **Security model** is the same as VS Code's: extensions run with the
  user's privileges. The host gets no special network access and does no
  telemetry; `env.isTelemetryEnabled` is always false. Open VSX signature
  verification (`.sigzip`) is a Phase 2 task.
- **One host per window**, restartable on crash. Pending requests fail fast
  when the host exits (implemented in the spike).

## Open items for Phase 2

- `vscode.d.ts`-driven type checking of the shim (the typings are MIT).
- Cancellation tokens across RPC (`$/cancelRequest`, as in LSP).
- Webviews via wry, with a message bridge to the host.
- Extension storage (`globalState`/`workspaceState` persistence,
  `secrets` via the OS keyring, opt-in).
- Activation-event coverage and `extensionDependencies` ordering.
