// Thin wrappers over the shoebill JSON API.

async function call(path, options = {}) {
  const res = await fetch(path, { headers: { 'content-type': 'application/json' }, ...options });
  if (!res.ok) {
    let message = res.status === 401 ? 'Login required' : `Request failed (${res.status})`;
    try {
      message = (await res.json()).error || message;
    } catch {
      /* not JSON */
    }
    throw new Error(message);
  }
  return res.json();
}

export const get = (path) => call(path);
export const post = (path, body) => call(path, { method: 'POST', body: JSON.stringify(body) });
export const put = (path, body) => call(path, { method: 'PUT', body: JSON.stringify(body) });
export const del = (path) => call(path, { method: 'DELETE' });

// One shared event stream. on('detection', fn) returns an unsubscribe function.
let source = null;
const listeners = new Map();

export function on(type, fn) {
  if (!source) source = new EventSource('/api/events');
  if (!listeners.has(type)) {
    listeners.set(type, new Set());
    source.addEventListener(type, (e) => {
      let data = null;
      try {
        data = JSON.parse(e.data);
      } catch {
        return;
      }
      for (const f of listeners.get(type)) f(data);
    });
  }
  listeners.get(type).add(fn);
  return () => listeners.get(type).delete(fn);
}

export const pct = (p) => Math.round(p * 100) + '%';

export function niceDate(iso) {
  const [y, m, d] = iso.split('-').map(Number);
  return new Date(y, m - 1, d).toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short' });
}

export function bytes(n) {
  if (n == null) return '—';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i++;
  }
  return (n >= 100 || i === 0 ? Math.round(n) : n.toFixed(1)) + ' ' + units[i];
}
