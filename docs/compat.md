# Extension compatibility

Tracks which VS Code extensions work in Patina, and which `vscode.*` APIs
they need. This starts in Phase 2. The extension host already logs every
unimplemented API an extension touches (`unsupported API vscode.X used by
Y`); those logs feed this table.

| Extension (Open VSX id) | Version | Status | Missing APIs / notes |
|---|---|---|---|
| `patina-fixtures.hello-patina` (spike fixture) | 0.1.0 | ✅ passes | Touches `vscode.languages` (reported as unsupported, as intended) |

Status legend: ✅ works · 🟡 partly works · ❌ fails to activate or is unusable.
