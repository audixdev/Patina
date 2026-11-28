// Minimal `vscode` API shim (Phase 0). Written from the public API
// documentation (vscode.d.ts semantics), not copied from microsoft/vscode.
// Phase 2 grows this namespace by namespace, driven by docs/compat.md.
'use strict';

// The vscode API level we claim; extensions compare `engines.vscode` to it.
const API_VERSION = '1.96.0';

class Disposable {
  static from(...items) {
    return new Disposable(() => items.forEach((d) => d && d.dispose && d.dispose()));
  }
  constructor(fn) {
    this._fn = fn;
  }
  dispose() {
    if (this._fn) {
      this._fn();
      this._fn = undefined;
    }
  }
}

class EventEmitter {
  constructor() {
    this._listeners = new Set();
    this.event = (listener, thisArg, disposables) => {
      const l = thisArg ? listener.bind(thisArg) : listener;
      this._listeners.add(l);
      const d = new Disposable(() => this._listeners.delete(l));
      if (Array.isArray(disposables)) disposables.push(d);
      return d;
    };
  }
  fire(e) {
    for (const l of [...this._listeners]) l(e);
  }
  dispose() {
    this._listeners.clear();
  }
}

class Memento {
  constructor() {
    this._m = new Map();
  }
  keys() {
    return [...this._m.keys()];
  }
  get(key, dflt) {
    return this._m.has(key) ? this._m.get(key) : dflt;
  }
  update(key, value) {
    if (value === undefined) this._m.delete(key);
    else this._m.set(key, value);
    return Promise.resolve();
  }
  setKeysForSync() {}
}

/** Host-wide state shared by every extension's API object. */
class Registry {
  constructor(conn) {
    this.conn = conn;
    this.commands = new Map(); // id -> { fn, thisArg, extensionId }
    this.unsupported = new Set();
  }

  noteUnsupported(path, extensionId) {
    const key = `${extensionId}:${path}`;
    if (this.unsupported.has(key)) return;
    this.unsupported.add(key);
    this.conn.notify('log', { level: 'warn', message: `unsupported API vscode.${path} used by ${extensionId}` });
  }
}

/** Wraps an object so reads of unimplemented members are reported. */
function tracked(obj, path, registry, extensionId) {
  return new Proxy(obj, {
    get(target, prop, recv) {
      if (typeof prop === 'symbol' || prop in target || prop === 'then') {
        return Reflect.get(target, prop, recv);
      }
      registry.noteUnsupported(`${path}${path ? '.' : ''}${String(prop)}`, extensionId);
      return undefined;
    },
  });
}

function createApi(registry, extension) {
  const { conn } = registry;
  const extId = extension.id;

  const showMessage = (severity) => (message, ...rest) => {
    // Signature: (message, options?, ...items) or (message, ...items).
    let items = rest;
    if (items.length && typeof items[0] === 'object' && items[0] !== null && !('title' in items[0])) {
      items = items.slice(1);
    }
    const titles = items.map((i) => (typeof i === 'string' ? i : i.title));
    return conn
      .request('window/showMessage', { severity, message, items: titles, extensionId: extId })
      .then((picked) => (picked == null ? undefined : items[titles.indexOf(picked)]));
  };

  const commands = {
    registerCommand(id, fn, thisArg) {
      if (registry.commands.has(id)) throw new Error(`command '${id}' already exists`);
      registry.commands.set(id, { fn, thisArg, extensionId: extId });
      conn.notify('command/registered', { command: id, extensionId: extId });
      return new Disposable(() => {
        registry.commands.delete(id);
        conn.notify('command/unregistered', { command: id });
      });
    },
    async executeCommand(id, ...args) {
      const local = registry.commands.get(id);
      if (local) return local.fn.apply(local.thisArg, args);
      // Not an extension command: the core owns it.
      return conn.request('command/execute', { command: id, args });
    },
    async getCommands() {
      const core = await conn.request('command/list', null);
      return [...new Set([...registry.commands.keys(), ...(core || [])])];
    },
  };

  const window = {
    showInformationMessage: showMessage('info'),
    showWarningMessage: showMessage('warning'),
    showErrorMessage: showMessage('error'),
  };

  const env = {
    appName: 'Patina',
    appHost: 'desktop',
    language: 'en',
    uiKind: 1, // UIKind.Desktop
    // Patina has no telemetry. These stay false/no-op forever.
    isTelemetryEnabled: false,
    onDidChangeTelemetryEnabled: new EventEmitter().event,
    machineId: 'someValue.machineId', // VS Code's documented value when telemetry is off
    sessionId: `patina-${process.pid}`,
  };

  const api = {
    version: API_VERSION,
    Disposable,
    EventEmitter,
    commands: tracked(commands, 'commands', registry, extId),
    window: tracked(window, 'window', registry, extId),
    env: tracked(env, 'env', registry, extId),
    ExtensionMode: { Production: 1, Development: 2, Test: 3 },
  };
  return tracked(api, '', registry, extId);
}

function createContext(extension) {
  return {
    subscriptions: [],
    extensionPath: extension.root,
    extension: { id: extension.id, extensionPath: extension.root, isActive: true, packageJSON: extension.packageJSON },
    globalState: new Memento(),
    workspaceState: new Memento(),
    extensionMode: 1,
    asAbsolutePath: (rel) => require('path').join(extension.root, rel),
  };
}

module.exports = { Registry, createApi, createContext, API_VERSION };
