import assert from 'node:assert/strict';

// These fixtures attach to an already-running page. Preserve which ones require
// a successful target listing even when a page WebSocket override is present.
const devPage = /127\.0\.0\.1:1420|localhost:1420/;
const cockpitPage = /127\.0\.0\.1:1420|localhost:1420|tauri\.localhost/;
const activation = /profile-activation-window/;
const missing = 'Start the actual native dev Cockpit with CDP enabled.';
const profile = {
  missing: 'The already-running native dev Cockpit must expose its page debugging target.',
  failed: 'Native page debugging connection failed.',
  closed: 'Native page debugging connection closed.',
  timeoutMs: 12_000,
  timeout: method => `Native CDP ${method} timed out.`,
};
const message = {
  ...profile, discovery: 'always',
  missing: 'The running native dev Cockpit must expose its page debugging target.',
};
const overview = {
  port: 9227, exclude: activation, evaluateFunction: true,
  missing: 'The running native dev Cockpit must expose its WebView debugging page.',
  failed: 'Native page connection failed',
  openingTimeout: 'Native page connection timed out',
  closed: 'Native page closed',
  timeoutMs: 20_000,
  timeout: method => `${method} timed out`,
};
const imageCache = {
  discovery: 'only', host: devPage, missing,
  closed: 'Dev Cockpit disconnected.',
  timeoutMs: 30_000,
  timeout: method => `${method} timed out.`,
};
const status = {
  discovery: 'always', missing, evaluateOnly: true,
  closed: 'Dev Cockpit disconnected.',
  timeoutMs: 10_000,
};

export const nativePages = {
  profile,
  paletteDrag: { ...profile, events: true },
  message,
  panelSwitch: {
    ...message, timeoutMs: 90_000,
    failed: 'Native debugging connection failed.',
    closed: 'Native debugging connection closed.',
  },
  overview,
  routing: { ...overview, port: 9222, missing: 'The running native dev Cockpit must expose its WebView CDP page.' },
  wiring: {
    ...profile, exclude: activation, events: true, exceptionValue: true,
    missing: 'Start the actual native dev Cockpit with its page debugging target enabled.',
    openingTimeout: 'Native page connection timed out.',
    failed: 'Native page connection failed.',
    closed: 'Native page connection closed.',
  },
  offline: {
    discovery: 'only', exclude: activation, missing, requireOpen: true,
    closed: 'Native Cockpit window closed.',
    timeoutMs: 20_000,
    timeout: method => `CDP ${method} timed out`,
  },
  imageCache,
  panelSave: {
    ...imageCache, exclude: activation, timeoutMs: 120_000,
    missing: 'Start the real native dev Cockpit with CDP enabled.',
    closed: 'Native Cockpit disconnected.',
  },
  serialHeartbeat: { ...status, exclude: /profile-progress/, timeout: () => 'Native status request timed out.' },
  usbRecovery: { ...status, exclude: /profile-(?:progress|activation-window)/, timeout: () => 'Native request timed out.' },
};

async function pageEndpoint(page, env, listTargets) {
  const override = env.OSG_NATIVE_PAGE_WS;
  if (!page.discovery && override) return override;
  const host = env.OSG_NATIVE_CDP_URL ?? `http://127.0.0.1:${page.port ?? 9222}`;
  const response = await listTargets(`${host}/json/list`, { signal: AbortSignal.timeout(5000) });
  const targets = await response.json();
  const target = targets.find(item => item.type === 'page'
    && (page.host ?? cockpitPage).test(item.url) && !page.exclude?.test(item.url));
  const endpoint = (page.discovery === 'always' ? override : undefined) ?? target?.webSocketDebuggerUrl;
  assert.ok(endpoint, page.missing);
  return endpoint;
}

async function openSocket(page, endpoint, RawSocket, WebSocket) {
  if (RawSocket) {
    const socket = new RawSocket(endpoint, { handshakeTimeout: 8000 });
    await new Promise((resolve, reject) => {
      socket.once('open', resolve);
      socket.once('error', error => reject(page.failed ? new Error(page.failed) : error));
    });
    // The following close event rejects any pending calls.
    socket.on('error', () => {});
    return socket;
  }
  const socket = new WebSocket(endpoint);
  try {
    await new Promise((resolve, reject) => {
      const timer = page.openingTimeout && setTimeout(() => reject(new Error(page.openingTimeout)), 8000);
      socket.addEventListener('open', () => { clearTimeout(timer); resolve(); }, { once: true });
      socket.addEventListener('error', error => {
        clearTimeout(timer);
        reject(page.failed ? new Error(page.failed) : error);
      }, { once: true });
    });
  } catch (error) {
    if (page.requireOpen) socket.close();
    throw error;
  }
  return socket;
}

/** Keep environment reads and transport creation lazy, including retries in the same fixture. */
export function nativeConnector(page, options = {}) {
  const { RawSocket, redact = text => text } = options;
  return async function connectNative() {
    const endpoint = await pageEndpoint(page, options.env ?? process.env, options.fetch ?? globalThis.fetch);
    const socket = await openSocket(page, endpoint, RawSocket, options.WebSocket ?? globalThis.WebSocket);
    const pending = new Map(), listeners = new Map(), errors = [];
    let sequence = 0;

    function receive(message) {
      if (message.method === 'Runtime.exceptionThrown' && page.evaluateFunction) errors.push(message.params.exceptionDetails);
      if (message.method && page.events) {
        for (const listener of listeners.get(message.method) ?? []) listener(message.params);
        return;
      }
      const operation = pending.get(message.id);
      if (!operation) return;
      clearTimeout(operation.timer);
      pending.delete(message.id);
      if (message.error) operation.reject(new Error(redact(message.error.message)));
      else operation.resolve(message.result);
    }

    function disconnected() {
      for (const operation of pending.values()) {
        clearTimeout(operation.timer);
        operation.reject(new Error(page.closed));
      }
      pending.clear();
    }

    if (RawSocket) {
      socket.on('message', bytes => receive(JSON.parse(bytes.toString())));
      socket.on('close', disconnected);
    } else {
      socket.addEventListener('message', event => receive(JSON.parse(event.data)));
      socket.addEventListener('close', disconnected);
    }

    function send(method, params = {}) {
      return new Promise((resolve, reject) => {
        if (page.requireOpen && socket.readyState !== 1) {
          reject(new Error('Native Cockpit window is closed.'));
          return;
        }
        const id = ++sequence;
        const timer = setTimeout(() => {
          pending.delete(id);
          reject(new Error(page.timeout(method)));
        }, page.timeoutMs);
        pending.set(id, { resolve, reject, timer });
        socket.send(JSON.stringify({ id, method, params }));
      });
    }

    async function evaluate(expression, ...args) {
      if (page.evaluateFunction) expression = `(${expression.toString()})(...${JSON.stringify(args)})`;
      const reply = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
      const details = reply.exceptionDetails;
      if (details) {
        const value = page.exceptionValue ? details.exception?.value : undefined;
        throw new Error(redact(details.exception?.description ?? value ?? details.text));
      }
      return reply.result.value;
    }

    function on(method, callback) {
      listeners.set(method, [...(listeners.get(method) ?? []), callback]);
    }
    const close = () => socket.close();
    if (page.evaluateOnly) return { evaluate, close };
    if (page.evaluateFunction) return { send, errors, evaluate, close };
    if (page.events) return { send, on, evaluate, close };
    return { send, evaluate, close };
  };
}
