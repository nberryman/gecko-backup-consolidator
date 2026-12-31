// Shared helpers: Tauri bridge, escaping, formatting, tiny DOM utilities, modals, toasts.

const T = window.__TAURI__;

export const invoke = (cmd, args = {}) => T.core.invoke(cmd, args);
export const listen = (event, cb) => T.event.listen(event, cb);
export const dialog = T.dialog;

/** Escapes text for safe insertion into HTML. File names can contain anything. */
export function esc(value) {
  return String(value ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

export function bytes(n) {
  n = Number(n) || 0;
  const u = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return i === 0 ? `${n} B` : `${n.toFixed(n < 10 ? 2 : 1)} ${u[i]}`;
}

export function num(n) {
  return (Number(n) || 0).toLocaleString();
}

export function duration(secs) {
  secs = Math.max(0, Math.round(secs || 0));
  const h = Math.floor(secs / 3600), m = Math.floor((secs % 3600) / 60), s = secs % 60;
  if (h) return `${h}h ${m}m`;
  if (m) return `${m}m ${s}s`;
  return `${s}s`;
}

export function date(unix) {
  if (!unix) return '—';
  return new Date(unix * 1000).toLocaleString();
}

export function pct(a, b) {
  return b > 0 ? Math.min(100, (a / b) * 100) : 0;
}

/** Creates an element from an HTML string (single root). */
export function html(str) {
  const t = document.createElement('template');
  t.innerHTML = str.trim();
  return t.content.firstElementChild;
}

export const $ = (sel, root = document) => root.querySelector(sel);
export const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];

/** Sets bar widths declared as data-w (CSP forbids inline style attributes). */
export function applyBars(root) {
  for (const el of $$('[data-w]', root)) el.style.width = `${el.dataset.w}%`;
  for (const el of $$('[data-left]', root)) el.style.left = `${el.dataset.left}%`;
  for (const el of $$('[data-sw]', root)) el.style.setProperty('--sw', el.dataset.sw);
  for (const el of $$('[data-bg]', root)) el.style.background = el.dataset.bg;
}

export function bar(percent, cls = '') {
  return `<div class="bar ${cls}"><i data-w="${percent.toFixed(2)}"></i></div>`;
}

// ---------------------------------------------------------------------------------------
// Toasts
// ---------------------------------------------------------------------------------------

export function toast(message, level = 'info', timeout = 6000) {
  const root = $('#toasts');
  const el = html(`<div class="toast ${esc(level)}" role="status"><div>${esc(message)}</div>
    <button class="btn small ghost" aria-label="Dismiss">✕</button></div>`);
  el.querySelector('button').onclick = () => el.remove();
  root.appendChild(el);
  while (root.children.length > 5) root.firstElementChild.remove();
  if (timeout) setTimeout(() => el.remove(), timeout);
}

export async function guard(promise, okMessage) {
  try {
    const r = await promise;
    if (okMessage) toast(okMessage, 'success');
    return r;
  } catch (e) {
    toast(typeof e === 'string' ? e : (e?.message || String(e)), 'error', 9000);
    throw e;
  }
}

// ---------------------------------------------------------------------------------------
// Modals
// ---------------------------------------------------------------------------------------

const modalStack = [];

/**
 * Opens a modal. `body` is an HTML string; `buttons` are {label, cls, value, close}.
 * Returns {el, close, result} where result resolves with the clicked button's value.
 */
export function modal({ title, body, buttons = [], wide = false, dismissable = true, onOpen }) {
  const root = $('#modal-root');
  const el = html(`<div class="modal-backdrop" role="dialog" aria-modal="true" aria-label="${esc(title)}">
    <div class="modal ${wide ? 'wide' : ''}">
      <div class="modal-head"><h1>${esc(title)}</h1>
        ${dismissable ? '<button class="btn small ghost" data-close aria-label="Close">✕</button>' : ''}</div>
      <div class="modal-body"></div>
      ${buttons.length ? '<div class="modal-foot"></div>' : ''}
    </div></div>`);
  const bodyEl = el.querySelector('.modal-body');
  if (typeof body === 'string') bodyEl.innerHTML = body; else if (body) bodyEl.appendChild(body);
  let resolve;
  const result = new Promise((r) => { resolve = r; });
  const close = (value) => {
    el.remove();
    const i = modalStack.indexOf(close);
    if (i >= 0) modalStack.splice(i, 1);
    resolve(value);
  };
  const foot = el.querySelector('.modal-foot');
  for (const b of buttons) {
    const btn = html(`<button class="btn ${esc(b.cls || '')}">${esc(b.label)}</button>`);
    if (b.id) btn.id = b.id;
    btn.onclick = async () => {
      if (b.onClick) {
        const keep = await b.onClick(btn);
        if (keep === false) return;
      }
      if (b.close !== false) close(b.value);
    };
    foot.appendChild(btn);
  }
  if (dismissable) {
    el.querySelector('[data-close]').onclick = () => close(undefined);
    el.addEventListener('mousedown', (e) => { if (e.target === el) close(undefined); });
  }
  el.dataset.dismissable = dismissable ? '1' : '';
  modalStack.push(close);
  el._close = close;
  root.appendChild(el);
  applyBars(el);
  if (onOpen) onOpen(el, close);
  const first = el.querySelector('input, select, textarea, .modal-foot .btn.primary');
  if (first) setTimeout(() => first.focus(), 30);
  return { el, close, result };
}

export function modalOpen() {
  return modalStack.length > 0;
}

document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && modalStack.length) {
    const top = $('#modal-root').lastElementChild;
    if (top?.dataset.dismissable) modalStack[modalStack.length - 1](undefined);
  }
});

export function confirmDialog(title, message, okLabel = 'Continue', danger = false) {
  return modal({
    title,
    body: `<p>${message}</p>`,
    buttons: [
      { label: 'Cancel', value: false },
      { label: okLabel, cls: danger ? 'danger solid' : 'primary', value: true },
    ],
  }).result.then((v) => v === true);
}

/** Compares dotted versions ("1.2.10" > "1.2.9"). Returns 1, 0 or -1. */
export function compareVersions(a, b) {
  const pa = String(a).replace(/^v/, '').split(/[.+-]/).map((x) => parseInt(x, 10) || 0);
  const pb = String(b).replace(/^v/, '').split(/[.+-]/).map((x) => parseInt(x, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] || 0) - (pb[i] || 0);
    if (d) return d > 0 ? 1 : -1;
  }
  return 0;
}
