// JSON-RPC 2.0 over stdio with LSP-style Content-Length framing.
// Mirrors crates/patina-exthost/src/rpc.rs.
'use strict';

class Connection {
  constructor(input, output) {
    this.output = output;
    this.buffer = Buffer.alloc(0);
    this.nextId = 1;
    this.pending = new Map();
    this.requestHandlers = new Map();
    this.notificationHandlers = new Map();
    input.on('data', (chunk) => this._onData(chunk));
    input.on('end', () => this._onClose());
  }

  onRequest(method, fn) {
    this.requestHandlers.set(method, fn);
  }

  onNotification(method, fn) {
    this.notificationHandlers.set(method, fn);
  }

  request(method, params) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this._send({ jsonrpc: '2.0', id, method, params: params ?? null });
    });
  }

  notify(method, params) {
    this._send({ jsonrpc: '2.0', method, params: params ?? null });
  }

  _send(msg) {
    const body = Buffer.from(JSON.stringify(msg), 'utf8');
    this.output.write(`Content-Length: ${body.length}\r\n\r\n`);
    this.output.write(body);
  }

  _onData(chunk) {
    this.buffer = Buffer.concat([this.buffer, chunk]);
    for (;;) {
      const sep = this.buffer.indexOf('\r\n\r\n');
      if (sep < 0) return;
      const header = this.buffer.subarray(0, sep).toString('ascii');
      const m = /Content-Length:\s*(\d+)/i.exec(header);
      if (!m) throw new Error('missing Content-Length');
      const len = Number(m[1]);
      const start = sep + 4;
      if (this.buffer.length < start + len) return;
      const body = this.buffer.subarray(start, start + len).toString('utf8');
      this.buffer = this.buffer.subarray(start + len);
      this._dispatch(JSON.parse(body));
    }
  }

  async _dispatch(msg) {
    if (msg.method === undefined) {
      const p = this.pending.get(msg.id);
      if (!p) return;
      this.pending.delete(msg.id);
      if (msg.error) {
        const err = new Error(msg.error.message);
        err.code = msg.error.code;
        p.reject(err);
      } else {
        p.resolve(msg.result);
      }
      return;
    }
    if (msg.id === undefined) {
      const h = this.notificationHandlers.get(msg.method);
      if (h) h(msg.params);
      return;
    }
    const h = this.requestHandlers.get(msg.method);
    if (!h) {
      this._send({ jsonrpc: '2.0', id: msg.id, error: { code: -32601, message: `no handler for ${msg.method}` } });
      return;
    }
    try {
      const result = await h(msg.params);
      this._send({ jsonrpc: '2.0', id: msg.id, result: result === undefined ? null : result });
    } catch (e) {
      this._send({ jsonrpc: '2.0', id: msg.id, error: { code: -32603, message: String(e && e.message || e) } });
    }
  }

  _onClose() {
    for (const p of this.pending.values()) p.reject(new Error('connection closed'));
    this.pending.clear();
    process.exit(0);
  }
}

module.exports = { Connection };
