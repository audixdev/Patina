// Patina extension host entry point. Spawned lazily by the Rust core
// (crates/patina-exthost) and spoken to over stdin/stdout.
'use strict';

const Module = require('module');
const path = require('path');
const fs = require('fs');
const { Connection } = require('./rpc');
const { Registry, createApi, createContext, API_VERSION } = require('./vscode-shim');

// stdout carries the protocol; route console output to the core's log.
const conn = new Connection(process.stdin, process.stdout);
for (const level of ['log', 'info', 'warn', 'error', 'debug']) {
  console[level] = (...args) =>
    conn.notify('log', { level, message: args.map((a) => (typeof a === 'string' ? a : require('util').inspect(a))).join(' ') });
}

const registry = new Registry(conn);
const extensions = new Map(); // id -> { root, module, context, api, exports }

// `require('vscode')` resolves to a per-extension API object, chosen by
// which extension's directory the requiring module lives in.
const originalLoad = Module._load;
Module._load = function (request, parent, isMain) {
  if (request === 'vscode') {
    const file = parent && parent.filename;
    for (const ext of extensions.values()) {
      if (file && (file === ext.root || file.startsWith(ext.root + path.sep))) return ext.api;
    }
    throw new Error(`require('vscode') from outside an extension: ${file}`);
  }
  return originalLoad.apply(this, arguments);
};

conn.onRequest('initialize', (params) => ({
  hostVersion: '0.0.1',
  apiVersion: API_VERSION,
  node: process.version,
  core: params && params.coreVersion,
}));

conn.onRequest('extension/activate', async ({ id, root, main, reason }) => {
  if (extensions.has(id)) return { alreadyActive: true };
  const packageJSON = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
  const ext = { id, root: path.resolve(root), packageJSON };
  ext.api = createApi(registry, ext);
  ext.context = createContext(ext);
  extensions.set(id, ext);
  if (!main) return { activated: true, hasMain: false };
  const t0 = process.hrtime.bigint();
  try {
    ext.module = require(path.join(ext.root, main));
    if (typeof ext.module.activate === 'function') {
      ext.exports = await ext.module.activate(ext.context);
    }
  } catch (e) {
    extensions.delete(id);
    throw new Error(`activating ${id} (${reason}) failed: ${e && e.stack || e}`);
  }
  return { activated: true, ms: Number(process.hrtime.bigint() - t0) / 1e6 };
});

conn.onRequest('command/execute', async ({ command, args }) => {
  const c = registry.commands.get(command);
  if (!c) throw new Error(`command '${command}' not found`);
  const r = await c.fn.apply(c.thisArg, args || []);
  return r === undefined ? null : r;
});

conn.onRequest('shutdown', async () => {
  for (const ext of extensions.values()) {
    try {
      if (ext.module && typeof ext.module.deactivate === 'function') await ext.module.deactivate();
    } catch (e) {
      console.error(`deactivate ${ext.id} failed`, e);
    }
    for (const d of ext.context.subscriptions) {
      try {
        d.dispose();
      } catch (_) {}
    }
  }
  setImmediate(() => process.exit(0));
  return null;
});

// Exit with the core: stdin closing is handled by Connection.
process.on('uncaughtException', (e) => conn.notify('log', { level: 'error', message: `uncaught: ${e && e.stack || e}` }));
