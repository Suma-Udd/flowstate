/*
 * The smallest possible client for the DevTools protocol: enough to run code
 * in a Flowstate window and take a picture of it in CI.
 */
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** Waits for the first page of the app listening on `port` and connects. */
export async function cdp(port, { timeoutMs = 90_000, match = () => true } = {}) {
  const deadline = Date.now() + timeoutMs;
  let target;
  while (!target) {
    if (Date.now() > deadline) throw new Error('No Flowstate window appeared.');
    try {
      const targets = await (await fetch(`http://127.0.0.1:${port}/json`, { signal: AbortSignal.timeout(5000) })).json();
      target = targets.find((entry) => entry.type === 'page' && /index\.html|tauri/.test(entry.url) && match(entry));
    } catch {
      // Not listening yet.
    }
    if (!target) await wait(500);
  }

  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    socket.onopen = resolve;
    socket.onerror = () => reject(new Error('The window refused the connection.'));
  });
  const pending = new Map();
  let nextId = 0;
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    pending.get(message.id)?.(message);
    pending.delete(message.id);
  };

  function send(method, params = {}) {
    if (socket.readyState !== WebSocket.OPEN) return Promise.reject(new Error('The window is gone.'));
    nextId += 1;
    const id = nextId;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`${method} got no answer.`));
      }, 30_000);
      pending.set(id, (message) => {
        clearTimeout(timer);
        if (message.error) reject(new Error(message.error.message));
        else resolve(message.result);
      });
      socket.send(JSON.stringify({ id, method, params }));
    });
  }

  return {
    url: target.url,
    send,
    close: () => socket.close(),
    /** The value of a JavaScript expression in the page; promises are awaited. */
    async evaluate(expression) {
      const { result, exceptionDetails } = await send('Runtime.evaluate', {
        expression,
        awaitPromise: true,
        returnByValue: true,
      });
      if (exceptionDetails) {
        throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
      }
      return result.value;
    },
  };
}
