// Gecko Backup Consolidator — main UI controller.
//
// The UI is a thin view over the Rust engine: it renders snapshots pushed via the
// "gecko://changed" event and sends user intents as commands. Nothing here blocks.

import { invoke, listen, dialog, esc, bytes, num, duration, date, pct, $, $$, html, applyBars, bar, toast, guard, modal, modalOpen, confirmDialog } from './lib.js';
import { openTour, openGuide } from './guide.js';
import { confirmMaster, passphraseDialog, filesDialog, settingsDialog, historyDialog, aboutDialog, checkForUpdate, showUpdate } from './dialogs.js';

const state = {
  snap: null,
  settings: null,
  info: null,
  drives: [],
  seenNotices: new Set(),
  decisionId: null,
  fetching: false,
  pendingFetch: false,
};

const KIND = {
  homogeneous: { label: 'Same type', icon: null },
  loose: { label: 'Loose files', icon: null },
  project: { label: 'Project', icon: 'PRJ' },
  package: { label: 'Dependencies', icon: 'PKG' },
  many_small_files: { label: 'Many small files', icon: 'ZIP' },
  system_backup: { label: 'System backup', icon: 'SYS' },
  game_library: { label: 'Game library', icon: 'GAM' },
  sensitive: { label: 'Sensitive', icon: 'KEY' },
  media: { label: 'Photos & videos', icon: null },
  mixed: { label: 'Mixed', icon: 'MIX' },
};

const BUSY = new Set(['running', 'paused', 'waiting', 'stopping']);

function categories() {
  return state.settings?.categories || [];
}
function catById(id) {
  return categories().find((c) => c.id === id);
}
function catColor(id) {
  const i = categories().findIndex((c) => c.id === id);
  return `var(--c${i < 0 ? 8 : i % 9})`;
}
function kindIcon(u) {
  const k = KIND[u.kind] || { icon: '?' };
  if (k.icon) return k.icon;
  const top = u.breakdown?.[0]?.id;
  const c = catById(top);
  return esc((c?.label || '?').slice(0, 2).toUpperCase());
}

function describeDecision(d) {
  if (!d) return '';
  const a = d.action;
  let s;
  switch (a.type) {
    case 'category': {
      const c = catById(a.id);
      const arr = a.date_mode === 'year_month' ? ' · by year/month' : a.date_mode === 'year' ? ' · by year' : '';
      s = `${c ? c.folder : a.id}${arr}`;
      break;
    }
    case 'keep_structure': s = 'Drive Archives (original structure)'; break;
    case 'custom': s = `Custom: ${a.path}`; break;
    case 'zip': s = 'One zip file'; break;
    case 'skip': s = 'Skip'; break;
    case 'by_type': {
      const to = a.routes.filter((r) => r.action.type !== 'skip').map((r) => describeDecision({ action: r.action, encrypt: 'plain' }));
      s = `Split by type → ${[...new Set(to)].join(', ') || 'nothing'}`;
      if (a.routes.some((r) => r.action.type === 'skip')) s += ' (some types skipped)';
      break;
    }
    default: s = a.type;
  }
  if (d.encrypt === 'all') s += ' · encrypted';
  else if (d.encrypt === 'sensitive_only') s += ' · encrypt sensitive files';
  return s;
}

// ---------------------------------------------------------------------------------------
// Data flow
// ---------------------------------------------------------------------------------------

async function refresh() {
  if (state.fetching) { state.pendingFetch = true; return; }
  state.fetching = true;
  try {
    state.snap = await invoke('snapshot');
    render();
  } catch (e) {
    console.error(e);
  } finally {
    state.fetching = false;
    if (state.pendingFetch) { state.pendingFetch = false; refresh(); }
  }
}

async function refreshDrives() {
  try {
    state.drives = await invoke('list_drives');
    renderDrives();
  } catch (e) { console.error(e); }
}

function render() {
  const s = state.snap;
  if (!s) return;
  renderRunControls(s);
  renderBanners(s);
  renderMaster(s);
  renderSources(s);
  renderDrives();
  renderDecision(s);
  renderUpcoming(s);
  renderSpace(s);
  renderProgress(s);
  renderQueue(s);
  renderNotices(s);
}

// ---------------------------------------------------------------------------------------
// Top bar
// ---------------------------------------------------------------------------------------

function renderRunControls(s) {
  const r = s.run;
  const root = $('#run-controls');
  const hasMaster = !!s.master;
  const st = r.status;
  let buttons = '';
  if (st === 'running' || st === 'waiting') {
    buttons = `<button class="btn" data-act="pause">Pause</button>
      <button class="btn" data-act="finish" title="Finish the current item, then stop. Remaining decisions are kept.">Stop after current</button>
      <button class="btn danger" data-act="cancel" title="Stop immediately. The file in progress is discarded; everything finished stays.">Stop now</button>`;
  } else if (st === 'paused') {
    buttons = `<button class="btn primary" data-act="resume">Resume</button>
      <button class="btn danger" data-act="cancel">Stop now</button>`;
  } else if (st === 'stopping') {
    buttons = '<button class="btn" disabled>Stopping…</button>';
  } else {
    const nothing = s.queue_total === 0 && s.pending_total === 0;
    const dis = !hasMaster || nothing ? 'disabled' : '';
    buttons = `<button class="btn" data-act="dry" ${dis} title="Simulate the whole run without writing anything">Dry run</button>
      <button class="btn primary" data-act="start" ${dis} title="${hasMaster ? 'Copy queued items to the master' : 'Choose a master first'}">Start consolidating</button>`;
  }
  if (root.dataset.sig !== `${st}|${hasMaster}|${s.queue_total}|${s.pending_total}`) {
    root.dataset.sig = `${st}|${hasMaster}|${s.queue_total}|${s.pending_total}`;
    root.innerHTML = buttons;
    for (const b of $$('[data-act]', root)) b.onclick = () => runAction(b.dataset.act);
  }
  const line = {
    idle: hasMaster ? 'Ready' : 'Choose a master to begin',
    running: r.dry_run ? 'Dry run in progress — nothing is written' : 'Consolidating…',
    waiting: 'Waiting for your decisions…',
    paused: 'Paused',
    stopping: 'Stopping…',
    done: r.dry_run ? 'Dry run finished' : 'Finished',
    cancelled: 'Stopped',
    failed: 'Stopped with an error',
  }[st] || st;
  $('#run-status-line').textContent = line;
}

async function runAction(act) {
  const s = state.snap;
  if (act === 'start' || act === 'dry') {
    if (act === 'start' && s.estimate?.status === 'error') {
      const ok = await confirmDialog('Not enough space', esc(s.estimate.message) + '<br><br>Gecko will pause automatically when the master is full. Start anyway?', 'Start anyway');
      if (!ok) return;
    }
    await guard(invoke('start', { dryRun: act === 'dry' }));
  } else if (act === 'pause') await invoke('pause');
  else if (act === 'resume') await invoke('resume');
  else if (act === 'finish') await invoke('finish');
  else if (act === 'cancel') {
    if (await confirmDialog('Stop now?', 'The file being copied right now is discarded. Everything already copied stays safely on the master, and remaining decisions are kept so you can continue later.', 'Stop now', true)) {
      await invoke('cancel');
    }
  }
  refresh();
}

// ---------------------------------------------------------------------------------------
// Banners and notices
// ---------------------------------------------------------------------------------------

function renderBanners(s) {
  const area = $('#banner-area');
  const parts = [];
  if (s.resume) {
    parts.push(`<div class="banner info"><div><b>An interrupted session was found</b> (started ${esc(date(s.resume.started))},
      ${num(s.resume.decided_units)} decided item(s) not finished; sources: ${esc(s.resume.sources.map((x) => x.label).join(', '))}).
      Reconnect those drives and resume, or discard it. Files already copied are safe either way.</div>
      <span class="spacer"></span><button class="btn small" data-b="discard">Discard</button><button class="btn small primary" data-b="resume">Resume</button></div>`);
  }
  const needsKey = s.master && !s.master.unlocked && s.queue.some((u) => u.status === 'queued' && (u.decision?.encrypt === 'all' || (u.decision?.encrypt === 'sensitive_only' && u.sensitive_files > 0)));
  if (needsKey) {
    parts.push(`<div class="banner warn"><div>Some queued items are set to be encrypted. They will wait until you ${s.master.encryption_enabled ? 'unlock encryption' : 'set an encryption passphrase'}.</div>
      <span class="spacer"></span><button class="btn small primary" data-b="key">${s.master.encryption_enabled ? 'Unlock' : 'Set passphrase'}</button></div>`);
  }
  const sig = parts.join('');
  if (area.dataset.sig === sig) return;
  area.dataset.sig = sig;
  area.innerHTML = sig;
  for (const b of $$('[data-b]', area)) {
    b.onclick = async () => {
      if (b.dataset.b === 'resume') {
        const missing = await guard(invoke('resume_session'));
        if (missing.length) toast(`Not available: ${missing.join('; ')}. Connect them and add them again to continue their items.`, 'warning', 12000);
        else toast('Resuming: rescanning sources. Copying restarts automatically once scans finish.', 'info');
        waitThenStart();
      } else if (b.dataset.b === 'discard') {
        await invoke('discard_session');
      } else if (b.dataset.b === 'key') {
        await passphraseDialog(s.master.encryption_enabled);
      }
      refresh();
    };
  }
}

/** After resuming, start copying once all rescans are done. */
function waitThenStart() {
  const t = setInterval(async () => {
    const s = state.snap;
    if (!s) return;
    if (s.sources.some((x) => x.status === 'scanning')) return;
    clearInterval(t);
    if (!BUSY.has(s.run.status)) {
      try { await invoke('start', { dryRun: false }); } catch (e) { toast(String(e), 'error'); }
    }
  }, 700);
}

function renderNotices(s) {
  for (const n of s.notices) {
    if (state.seenNotices.has(n.id)) continue;
    state.seenNotices.add(n.id);
    toast(n.message, n.level, n.level === 'error' ? 0 : 7000);
    invoke('dismiss_notice', { id: n.id });
  }
}

// ---------------------------------------------------------------------------------------
// Left column
// ---------------------------------------------------------------------------------------

function spaceBlock(total, free, extraCls = '') {
  const used = Math.max(0, total - free);
  const p = pct(used, total);
  const cls = p > 95 ? 'danger' : p > 85 ? 'warn' : '';
  return `<div class="space">${bar(p, `${cls} ${extraCls}`)}
    <div class="space-legend"><span>${bytes(used)} used</span><span><b>${bytes(free)}</b> free of ${bytes(total)}</span></div></div>`;
}

function renderMaster(s) {
  const body = $('#master-body');
  const m = s.master;
  let out;
  if (!m) {
    out = `<p class="muted small-text">Plug in the drive that will hold the consolidated copy, then click <b>Use as master</b> below, or choose any folder.</p>
      <button class="btn primary" id="btn-choose-master">Choose master folder…</button>`;
  } else {
    out = `<div class="card">
        <div class="card-title"><span class="ellipsis">${esc(m.drive_name || m.label)}</span><span class="badge green">master</span>
          ${m.max_file_size ? '<span class="badge warn">FAT32</span>' : ''}</div>
        <div class="card-sub">${esc(m.root)}</div>
        ${spaceBlock(m.total_bytes, m.free_bytes)}
        <div class="row gap wrap small-text muted">
          <span>${esc(m.file_system || '?')}</span>·<span>${num(m.catalog.files)} files stored (${bytes(m.catalog.bytes)})</span>
          ${m.known_sources.length ? `·<span>${m.known_sources.length} source drive(s) so far</span>` : ''}
          ${linkBadge(m.connection)}
        </div>
        <div class="row gap wrap">
          <button class="btn small" id="btn-reveal">Show in file manager</button>
          <button class="btn small" id="btn-key">${m.unlocked ? '🔓 Encryption unlocked' : m.encryption_enabled ? '🔒 Unlock encryption' : 'Set up encryption'}</button>
          <button class="btn small ghost" id="btn-change-master" ${BUSY.has(s.run.status) ? 'disabled' : ''}>Change Master</button>
        </div>
      </div>`;
  }
  if (body.dataset.sig === out) return;
  body.dataset.sig = out;
  body.innerHTML = out;
  applyBars(body);
  const choose = async () => {
    const path = await dialog.open({ directory: true, multiple: false, title: 'Choose the master location' });
    if (path) await useMaster(path);
  };
  $('#btn-choose-master', body)?.addEventListener('click', choose);
  $('#btn-change-master', body)?.addEventListener('click', choose);
  $('#btn-reveal', body)?.addEventListener('click', () => guard(invoke('reveal_in_master', { rel: null })));
  $('#btn-key', body)?.addEventListener('click', async () => {
    if (m.unlocked) {
      if (await confirmDialog('Lock encryption?', 'Encrypted items will wait in the queue until you unlock again.', 'Lock')) await invoke('lock_encryption');
    } else {
      await passphraseDialog(m.encryption_enabled);
    }
    refresh();
  });
}

async function useMaster(path) {
  const insp = await guard(invoke('inspect_master', { path }));
  if (!(await confirmMaster(insp))) return;
  await guard(invoke('open_master', { path }), 'Master ready.');
  refresh();
  refreshDrives();
}

async function addSource(path) {
  await guard(invoke('add_source', { path, label: null }));
  refresh();
}

function renderSources(s) {
  const body = $('#sources-body');
  const out = s.sources.length
    ? s.sources.map((x) => {
      const scanning = x.status === 'scanning';
      const prev = x.previous_marker;
      return `<div class="card">
          <div class="card-title"><span class="ellipsis">${esc(x.label)}</span>
            ${scanning ? '<span class="badge info">scanning…</span>' : x.status === 'ready' ? `<span class="badge green">${num(x.units)} groups</span>` : `<span class="badge danger">${esc(x.status)}</span>`}
            <span class="spacer"></span>
            <button class="btn small ghost" data-remove="${esc(x.id)}" title="Remove this source">✕</button></div>
          <div class="card-sub">${esc(x.root)}</div>
          ${x.total_bytes ? spaceBlock(x.total_bytes, x.free_bytes) : ''}
          <div class="small-text muted">${scanning
            ? `${num(x.progress.files)} files · ${bytes(x.progress.bytes)} found${x.progress.current ? `<div class="scan-path mono">${esc(tail(x.progress.current, 60))}</div>` : ''}`
            : `${num(x.files)} files · ${bytes(x.bytes)} to consider · ${esc(x.file_system)}${x.pending ? ` · <b>${num(x.pending)} awaiting decisions</b>` : ''}`}
            ${x.scan_errors ? ` · <span class="badge warn">${num(x.scan_errors)} unreadable</span>` : ''} ${linkBadge(x.connection)}</div>
          ${prev ? `<div class="small-text muted">Seen before: first ${esc(date(prev.first_seen))}, last ${esc(date(prev.last_used))}${prev.masters?.length ? ` · into ${prev.masters.length} master(s)` : ''}</div>` : ''}
        </div>`;
    }).join('')
    : '<p class="empty">No sources yet. Add old backup drives, memory cards or folders.</p>';
  if (body.dataset.sig === out) return;
  body.dataset.sig = out;
  body.innerHTML = out;
  applyBars(body);
  for (const b of $$('[data-remove]', body)) {
    b.onclick = async () => {
      if (await confirmDialog('Remove source?', 'Its undecided and queued items are removed from the list. Nothing on the drive is touched.', 'Remove')) {
        await guard(invoke('remove_source', { id: b.dataset.remove }));
        refresh();
      }
    };
  }
}

// "USB · 480 Mb/s", "Thunderbolt", "Internal"; the full description (and any slow-link
// warning) shows on hover.
function linkBadge(c) {
  if (!c) return '';
  const what = c.internal ? 'Internal' : c.bus || '';
  const speed = c.link_bps ? humanBps(c.link_bps) : '';
  const text = [what, speed].filter(Boolean).join(' · ');
  if (!text) return '';
  return `<span class="badge link ${c.slow ? 'warn' : ''}" title="${esc(c.note || 'Connection')}">${esc(text)}</span>`;
}
// The last `n` characters of a path, with a leading ellipsis when shortened.
function tail(p, n) {
  return p.length > n ? `…${p.slice(-n)}` : p;
}
function humanBps(b) {
  if (b >= 1e9) { const g = b / 1e9; return `${Number.isInteger(g) ? g : g.toFixed(1)} Gb/s`; }
  return `${Math.round(b / 1e6)} Mb/s`;
}

function renderDrives() {
  const body = $('#drives-body');
  const s = state.snap;
  const busy = s && BUSY.has(s.run.status);
  const masterRoot = s?.master?.root || '';
  const sourceRoots = new Set((s?.sources || []).map((x) => x.root));
  // The system drive is only listed when Settings allow it as a master.
  const showSystem = state.settings?.allow_system_drive_as_master;
  const shown = state.drives.map((d, i) => [d, i]).filter(([d]) => showSystem || !d.is_system);
  const out = shown.length
    ? shown.map(([d, i]) => {
      const isMasterHere = masterRoot && (masterRoot === d.mount_point || masterRoot.startsWith(d.mount_point.replace(/[\\/]$/, '') + (masterRoot.includes('\\') ? '\\' : '/')));
      const badges = [
        d.is_system ? '<span class="badge warn">system</span>' : '',
        d.removable ? '<span class="badge">removable</span>' : '',
        d.kind === 'hdd' ? '<span class="badge">HDD</span>' : d.kind === 'ssd' ? '<span class="badge">SSD</span>' : '',
        linkBadge(d.connection),
        d.read_only ? '<span class="badge danger">read-only</span>' : '',
        d.master ? `<span class="badge green" title="Created ${esc(date(d.master.created))}">used as master</span>` : '',
        d.source ? `<span class="badge info" title="Last used ${esc(date(d.source.last_used))}">used as source · ${esc(new Date(d.source.last_used * 1000).toLocaleDateString())}</span>` : '',
      ].join('');
      return `<div class="card">
          <div class="card-title"><span class="ellipsis">${esc(d.display_name)}</span><span class="muted small-text">${esc(d.file_system)}</span></div>
          <div class="card-sub">${esc(d.mount_point)}</div>
          ${spaceBlock(d.total_bytes, d.free_bytes)}
          <div class="badges">${badges}</div>
          <div class="drive-actions">
            <button class="btn small" data-master="${i}" ${busy || isMasterHere || d.read_only ? 'disabled' : ''} title="${d.is_system ? 'System drives are blocked as masters unless allowed in Settings' : ''}">Use as master</button>
            <button class="btn small" data-source="${i}" ${sourceRoots.has(d.mount_point) || isMasterHere ? 'disabled' : ''}>Add as source</button>
          </div></div>`;
    }).join('')
    : state.drives.length
      ? '<p class="empty">Only the system drive was found. Connect a backup drive, or allow the system drive in Settings.</p>'
      : '<p class="empty">No drives detected.</p>';
  if (body.dataset.sig === out) return;
  body.dataset.sig = out;
  body.innerHTML = out;
  applyBars(body);
  for (const b of $$('[data-master]', body)) b.onclick = () => useMaster(state.drives[Number(b.dataset.master)].mount_point);
  for (const b of $$('[data-source]', body)) b.onclick = () => addSource(state.drives[Number(b.dataset.source)].mount_point);
}

// ---------------------------------------------------------------------------------------
// Decisions
// ---------------------------------------------------------------------------------------

function breakdownHtml(u) {
  const total = u.bytes || 1;
  const segs = u.breakdown.map((c) => `<i data-w="${((c.bytes / total) * 100).toFixed(2)}" data-bg="${catColor(c.id)}" title="${esc(catById(c.id)?.label || c.id)}"></i>`).join('');
  const legend = u.breakdown.map((c) => `<span data-sw="${catColor(c.id)}">${esc(catById(c.id)?.label || c.id)} ${num(c.files)} · ${bytes(c.bytes)}</span>`).join('');
  return `<div class="bar stacked big">${segs}</div><div class="legend">${legend}</div>`;
}

// `whole`: options that only make sense for a whole item (zip, split), not for one file type.
function destOptions(selected, { whole = true, split = false } = {}) {
  const cats = categories().filter((c) => c.enabled && c.id !== 'drive_archives');
  const opt = (v, l) => `<option value="${v}" ${selected === v ? 'selected' : ''}>${l}</option>`;
  return `${split ? `<optgroup label="By type">${opt('bytype', 'Split by file type…')}</optgroup>` : ''}
    <optgroup label="Categories">${cats.map((c) => opt(`cat:${esc(c.id)}`, esc(c.folder))).join('')}</optgroup>
    <optgroup label="Other">
      ${opt('keep', 'Drive Archives — keep original structure')}
      ${whole ? opt('zip', 'One zip file') : ''}
      ${opt('custom', 'Custom folder…')}
      ${opt('skip', "Skip (don't copy)")}
    </optgroup>`;
}

const ARRANGEMENTS = [['keep_folders', 'Keep folder name'], ['year', 'By year'], ['year_month', 'By year / month']];

function arrOptions(selected) {
  return ARRANGEMENTS.map(([v, l]) => `<option value="${v}" ${selected === v ? 'selected' : ''}>${l}</option>`).join('');
}

// Initial per-type routes: the suggestion's, or every type to its own category. Types with
// no usable category (Other, disabled) follow the item's main type, as the engine does.
function initialRoutes(u) {
  const sug = u.suggestion.action;
  const usable = (id) => { const c = catById(id); return c && c.enabled && id !== 'other' && c.extensions.length > 0; };
  const main = u.breakdown.find((c) => usable(c.id))?.id;
  return u.breakdown.map((b) => {
    const given = sug.type === 'by_type' && sug.routes.find((r) => r.cat === b.id);
    if (given) return given;
    const t = usable(b.id) ? b.id : main;
    return { cat: b.id, action: t ? { type: 'category', id: t, date_mode: catById(t).date_mode } : { type: 'keep_structure' } };
  });
}

// Where an action puts this item's files, as a short example path.
function previewPath(u, a) {
  const base = u.key.dir ? u.key.dir.split('/').pop() : u.source_label;
  const folder = (id) => catById(id)?.folder || id;
  const y = new Date().getFullYear();
  switch (a.type) {
    case 'category':
      if (a.date_mode === 'year') return `${folder(a.id)}/${y}/…`;
      if (a.date_mode === 'year_month') return `${folder(a.id)}/${y}/${y}-07/…`;
      return `${folder(a.id)}/${base}/…`;
    case 'custom': return a.path ? `${a.path}/${base}/…` : '';
    case 'keep_structure': return `${folder('drive_archives')}/${u.source_label}${u.key.dir ? `/${u.key.dir}` : ''}/…`;
    case 'zip': return '';
    default: return 'Not copied';
  }
}

// Reads one destination (select + arrangement + custom path) into an action.
function readAction(v, arr, custom) {
  if (v.startsWith('cat:')) return { type: 'category', id: v.slice(4), date_mode: arr };
  if (v === 'keep') return { type: 'keep_structure' };
  if (v === 'zip') return { type: 'zip' };
  if (v === 'skip') return { type: 'skip' };
  return { type: 'custom', path: custom.trim() };
}

function actionKey(a) {
  switch (a.type) {
    case 'category': return `cat:${a.id}`;
    case 'keep_structure': return 'keep';
    case 'zip': return 'zip';
    case 'custom': return 'custom';
    case 'by_type': return 'bytype';
    default: return 'skip';
  }
}

function renderDecision(s) {
  const body = $('#decision-body');
  $('#pending-count').textContent = s.pending_total ? `(${num(s.pending_total)})` : '';
  $('#btn-accept-all').disabled = s.pending_total === 0;
  const u = s.pending[0];
  if (!u) {
    state.decisionId = null;
    const scanning = s.sources.some((x) => x.status === 'scanning');
    const msg = !s.sources.length
      ? '<p>Add a source to get started. Gecko will suggest where everything should go.</p>'
      : scanning
        ? '<p>Scanning… questions will appear here as soon as groups are found. You can keep working meanwhile.</p>'
        : '<p>All caught up — nothing is waiting for a decision.</p>';
    const out = `<div class="empty">${msg}</div>`;
    if (body.dataset.sig !== out) { body.dataset.sig = out; body.innerHTML = out; }
    return;
  }
  // Keep the form intact while the user is working on the same item.
  if (state.decisionId === u.id) return;
  state.decisionId = u.id;
  body.dataset.sig = '';
  const sug = u.suggestion;
  const sugKey = actionKey(sug.action);
  const kind = KIND[u.kind] || { label: u.kind };
  const sens = u.sensitive_reason;
  const path = u.key.dir ? `${u.source_label}/${u.key.dir}` : u.source_label;
  body.innerHTML = `<div class="decision" id="decision-card">
      <div class="decision-head">
        <div class="kind-icon">${kindIcon(u)}</div>
        <div class="ellipsis-wrap">
          <div class="decision-title">${esc(u.name)}</div>
          <div class="decision-path">${esc(path)}</div>
          <div class="badges"><span class="badge">${esc(kind.label)}</span>
            ${u.parent ? '<span class="badge">inside a project</span>' : ''}
            ${sens ? `<span class="badge warn">${esc(sens)}</span>` : ''}</div>
        </div>
      </div>
      <div class="stats"><span><b>${num(u.file_count)}</b> files</span><span><b>${bytes(u.bytes)}</b></span>
        ${u.sensitive_files ? `<span><b>${num(u.sensitive_files)}</b> look sensitive</span>` : ''}
        <span id="d-excluded" class="${u.excluded_count ? '' : 'hidden'}"><b>${num(u.excluded_count)}</b> excluded</span></div>
      ${breakdownHtml(u)}
      <div class="suggestion">Suggested: <b>${esc(describeDecision(sug))}</b><br><span class="muted">${esc(u.reason)}</span></div>
      <div class="choice-grid">
        <label class="field"><span>Destination</span><select id="d-dest">${destOptions(sugKey, { split: u.breakdown.length > 1 })}</select></label>
        <label class="field" id="d-arr-wrap"><span>Arrangement</span><select id="d-arr">${arrOptions('keep_folders')}</select></label>
        <label class="field hidden" id="d-custom-wrap"><span>Custom folder (inside the master)</span><input type="text" id="d-custom" placeholder="e.g. Family/Grandma's laptop"></label>
        <div class="dest-preview" id="d-preview"></div>
      </div>
      <div class="routes hidden" id="d-routes">
        ${initialRoutes(u).map((r) => {
          const b = u.breakdown.find((x) => x.id === r.cat);
          return `<div class="route" data-cat="${esc(r.cat)}">
            <div class="route-type"><b data-sw="${catColor(r.cat)}">${esc(catById(r.cat)?.label || r.cat)}</b><small>${num(b.files)} files · ${bytes(b.bytes)}</small>
              <button class="btn small ghost r-files" type="button">View files…</button></div>
            <select class="r-dest" aria-label="Destination for ${esc(catById(r.cat)?.label || r.cat)}">${destOptions(actionKey(r.action), { whole: false })}</select>
            <select class="r-arr" aria-label="Arrangement">${arrOptions(r.action.date_mode || 'keep_folders')}</select>
            <input type="text" class="r-custom hidden" placeholder="Folder inside the master" value="${esc(r.action.path || '')}">
            <div class="dest-preview r-preview"></div>
          </div>`;
        }).join('')}
      </div>
      <div class="field"><span>Encryption</span>
        <div class="seg" role="radiogroup" aria-label="Encryption">
          <label><input type="radio" name="enc" value="plain">Plain</label>
          <label><input type="radio" name="enc" value="sensitive_only">Sensitive files only</label>
          <label><input type="radio" name="enc" value="all">Encrypt everything</label>
        </div></div>
      <label class="check"><input type="checkbox" id="d-similar"><span>Apply to similar items from this drive
        <small>Every pending "${esc(kind.label)}" item of the same main type from ${esc(u.source_label)}.</small></span></label>
      <div class="decision-actions">
        <button class="btn primary" id="d-accept">Accept suggestion <span class="kbd">Enter</span></button>
        <button class="btn" id="d-apply">Use my choice <span class="kbd hidden">Enter</span></button>
        <button class="btn" id="d-skip" title="S">Skip <span class="kbd">S</span></button>
        <span class="spacer"></span>
        <button class="btn ghost" id="d-files">Choose files…</button>
      </div>
    </div>`;
  applyBars(body);
  const dest = $('#d-dest', body);
  const arr = $('#d-arr', body);
  const custom = $('#d-custom', body);
  const encAll = $('input[name=enc][value=all]', body);
  if (sug.action.type === 'category') arr.value = sug.action.date_mode;
  for (const r of $$('input[name=enc]', body)) {
    r.checked = r.value === sug.encrypt;
    r.onchange = () => markEdited();
  }
  // Once the form differs from the suggestion, "Use my choice" becomes the primary (Enter) action.
  let initialSig = null;
  const markEdited = () => {
    if (initialSig === null) return;
    const edited = JSON.stringify(readForm(body, true)) !== initialSig;
    for (const [btn, on] of [[$('#d-accept', body), !edited], [$('#d-apply', body), edited]]) {
      btn.classList.toggle('primary', on);
      $('.kbd', btn).classList.toggle('hidden', !on);
    }
  };
  // One destination row: shows the arrangement or custom field it needs and a path preview.
  const syncRow = (sel, arrSel, customInput, preview, changed) => {
    const v = sel.value;
    const isCat = v.startsWith('cat:');
    if (arrSel.classList.contains('r-arr')) {
      arrSel.classList.toggle('hidden', !isCat);
      customInput.classList.toggle('hidden', v !== 'custom');
    }
    if (isCat && changed) {
      const c = catById(v.slice(4));
      if (c) arrSel.value = c.date_mode;
    }
    const p = v === 'bytype' ? '' : previewPath(u, readAction(v, arrSel.value, customInput.value));
    preview.textContent = p && `→ ${p}`;
  };
  const sync = (changed = false) => {
    const split = dest.value === 'bytype';
    $('#d-arr-wrap', body).classList.toggle('hidden', !dest.value.startsWith('cat:'));
    $('#d-custom-wrap', body).classList.toggle('hidden', dest.value !== 'custom');
    $('#d-routes', body).classList.toggle('hidden', !split);
    syncRow(dest, arr, custom, $('#d-preview', body), changed);
    // "Encrypt everything" stores the item as one zip, which can't be split.
    encAll.disabled = split;
    if (split && encAll.checked) $('input[name=enc][value=sensitive_only]', body).checked = true;
    markEdited();
  };
  dest.onchange = () => sync(true);
  arr.onchange = () => sync();
  custom.oninput = () => sync();
  for (const row of $$('.route', body)) {
    const parts = [$('.r-dest', row), $('.r-arr', row), $('.r-custom', row), $('.r-preview', row)];
    const s = (changed) => { syncRow(...parts, changed); markEdited(); };
    parts[0].onchange = () => s(true);
    parts[1].onchange = () => s(false);
    parts[2].oninput = () => s(false);
    s(false);
  }
  sync();
  initialSig = JSON.stringify(readForm(body, true));
  $('#d-accept', body).onclick = () => submitDecision(u, sug);
  $('#d-apply', body).onclick = () => {
    const d = readForm(body);
    if (d) submitDecision(u, d);
  };
  $('#d-skip', body).onclick = () => submitDecision(u, { action: { type: 'skip' }, encrypt: 'plain' });
  // Keeps the card (and any split-by-type edits) and only refreshes the excluded count.
  const files = async (cat) => {
    await filesDialog(u, categories(), cat);
    await refresh();
    const fresh = state.snap?.pending.find((x) => x.id === u.id);
    if (!fresh) return;
    const el = $('#d-excluded', body);
    el.classList.toggle('hidden', !fresh.excluded_count);
    $('b', el).textContent = num(fresh.excluded_count);
  };
  $('#d-files', body).onclick = () => files('');
  for (const row of $$('.route', body)) $('.r-files', row).onclick = () => files(row.dataset.cat);
}

// `quiet` reads the form as-is, without validating (used to tell whether it was edited).
function readForm(root, quiet = false) {
  const v = $('#d-dest', root).value;
  const encrypt = $$('input[name=enc]', root).find((r) => r.checked)?.value || 'plain';
  const missingPath = (input) => { toast('Enter a custom folder name.', 'warning'); input.focus(); return null; };
  if (v === 'bytype') {
    const routes = [];
    for (const row of $$('.route', root)) {
      const input = $('.r-custom', row);
      const action = readAction($('.r-dest', row).value, $('.r-arr', row).value, input.value);
      if (action.type === 'custom' && !action.path && !quiet) return missingPath(input);
      routes.push({ cat: row.dataset.cat, action });
    }
    return { action: { type: 'by_type', routes }, encrypt };
  }
  const input = $('#d-custom', root);
  const action = readAction(v, $('#d-arr', root).value, input.value);
  if (action.type === 'custom' && !action.path && !quiet) return missingPath(input);
  return { action, encrypt };
}

async function submitDecision(u, decision) {
  const similar = $('#d-similar')?.checked || false;
  try {
    const n = await invoke('decide', { unitId: u.id, decision, similar });
    if (n > 1) toast(`Applied to ${n} items.`, 'success', 3000);
    state.decisionId = null;
    const needsKey = decision.encrypt === 'all' || (decision.encrypt === 'sensitive_only' && u.sensitive_files > 0);
    if (needsKey && state.snap?.master && !state.snap.master.unlocked) {
      // Non-blocking: the item is already queued and simply waits for the passphrase.
      passphraseDialog(state.snap.master.encryption_enabled).then(refresh);
    }
    refresh();
  } catch (e) {
    toast(String(e), 'error');
  }
}

function renderUpcoming(s) {
  const body = $('#upcoming-body');
  const rest = s.pending.slice(1, 60);
  const out = rest.length
    ? `<div class="list">${rest.map((u) => `<div class="list-item">
        <div class="mini-icon">${kindIcon(u)}</div>
        <div class="ellipsis"><div class="t ellipsis">${esc(u.name)}</div><div class="s ellipsis">${esc(u.source_label)} · ${num(u.file_count)} files · ${bytes(u.bytes)} → ${esc(describeDecision(u.suggestion))}</div></div>
        <button class="btn small" data-acc="${u.id}" title="Accept suggestion">Accept</button></div>`).join('')}
        ${s.pending_total > 60 ? `<div class="empty">…and ${num(s.pending_total - 60)} more</div>` : ''}</div>`
    : '<p class="empty">Nothing else waiting.</p>';
  if (body.dataset.sig === out) return;
  body.dataset.sig = out;
  body.innerHTML = out;
  for (const b of $$('[data-acc]', body)) b.onclick = async () => { await invoke('accept_suggestions', { unitIds: [Number(b.dataset.acc)] }); refresh(); };
}

// ---------------------------------------------------------------------------------------
// Right column
// ---------------------------------------------------------------------------------------

function renderSpace(s) {
  const body = $('#space-body');
  const e = s.estimate;
  let out;
  if (!e) {
    out = '<p class="empty">Add sources to see whether everything fits on the master.</p>';
  } else {
    const cls = { ok: 'ok', warning: 'warn', error: 'danger' }[e.status] || 'info';
    const scale = Math.max(e.available_bytes, e.needed_max, 1);
    out = `<div class="alert ${cls}">${esc(e.message)}</div>
      <div class="space">
        <div class="space-legend"><span>Certainly new</span><b>${bytes(e.needed_min)}</b></div>
        ${bar(pct(e.needed_min, scale), e.status === 'error' ? 'danger' : '')}
        <div class="space-legend"><span>Worst case (no more duplicates)</span><b>${bytes(e.needed_max)}</b></div>
        ${bar(pct(e.needed_max, scale), e.status === 'warning' ? 'warn' : e.status === 'error' ? 'danger' : '')}
        <div class="space-legend"><span>Available on master</span><b>${bytes(e.available_bytes)}</b></div>
        ${bar(pct(e.available_bytes, scale))}
      </div>
      <dl class="kv">
        <dt>Selected</dt><dd>${bytes(e.selected_bytes)}</dd>
        <dt>Known duplicates</dt><dd>${bytes(e.known_duplicate_bytes)}</dd>
        <dt>Already on master</dt><dd>${bytes(e.already_consolidated_bytes)}</dd>
        <dt>Possible duplicates</dt><dd>${bytes(e.possible_duplicate_bytes)}</dd>
        <dt>Reserve kept free</dt><dd>${bytes(e.reserve_bytes)}</dd>
      </dl>
      ${e.exact ? '<p class="small-text muted">Exact — duplicates fully analyzed.</p>'
        : `<button class="btn small" id="btn-analyze" ${e.analyzing ? 'disabled' : ''}>${e.analyzing ? 'Analyzing duplicates…' : 'Analyze duplicates'}</button>
           <p class="small-text muted">Hashes files that share a size to get an exact figure. The work is reused when copying.</p>`}`;
  }
  if (body.dataset.sig === out) return;
  body.dataset.sig = out;
  body.innerHTML = out;
  applyBars(body);
  $('#btn-analyze', body)?.addEventListener('click', async () => { await guard(invoke('analyze_duplicates')); refresh(); });
}

function renderProgress(s) {
  const body = $('#progress-body');
  const r = s.run;
  const t = r.totals;
  const p = pct(r.bytes_done, r.bytes_total);
  const active = BUSY.has(r.status);
  if (r.status === 'idle' && !r.bytes_total) {
    body.innerHTML = '<p class="empty">Progress appears here once you start.</p>';
    return;
  }
  body.innerHTML = `
    <div class="row gap"><div class="big-number">${p.toFixed(1)}%</div><span class="spacer"></span>
      <div class="muted small-text">${r.dry_run ? '<span class="badge info">dry run</span> ' : ''}${active && r.eta_secs ? `about ${duration(r.eta_secs)} left` : ''}</div></div>
    ${bar(p, 'big')}
    <div class="space-legend"><span>${bytes(r.bytes_done)} of ${bytes(r.bytes_total)}</span><span>${active ? `${bytes(r.speed_bps)}/s` : ''}</span></div>
    <dl class="kv">
      <dt>${r.dry_run ? 'Would copy' : 'Copied'}</dt><dd>${num(t.files_copied)} files · ${bytes(t.bytes_copied)}</dd>
      <dt>Duplicates skipped</dt><dd>${num(t.duplicates + t.already_consolidated)} · ${bytes(t.duplicate_bytes)}</dd>
      <dt>Zipped folders</dt><dd>${num(t.zipped_folders)}</dd>
      <dt>Encrypted items</dt><dd>${num(t.encrypted_items)}</dd>
      <dt>Skipped files</dt><dd>${num(t.skipped_files)}</dd>
      <dt>Errors</dt><dd>${t.errors ? `<a href="#" id="show-errors">${num(t.errors)}</a>` : '0'}</dd>
      <dt>Items</dt><dd>${num(r.units_done)} / ${num(r.units_total)}</dd>
      <dt>Elapsed</dt><dd>${duration(r.elapsed_secs)} · ${r.threads} worker(s)</dd>
    </dl>
    ${r.current.map((c) => `<div class="current-file"><div class="ellipsis mono">${esc(c.name)}</div>${bar(pct(c.done, c.size))}</div>`).join('')}`;
  applyBars(body);
  $('#show-errors', body)?.addEventListener('click', (e) => { e.preventDefault(); showErrors(); });
}

function showErrors() {
  const errs = state.snap?.errors || [];
  modal({
    title: 'Errors',
    wide: true,
    body: errs.length
      ? `<p class="small-text muted">Files that could not be copied were left untouched on their source. The full list is in the session report (History).</p>
         <table class="grid"><thead><tr><th>Source</th><th>Path</th><th>Problem</th></tr></thead><tbody>
         ${errs.map((e) => `<tr><td>${esc(e.source)}</td><td class="mono">${esc(e.path)}</td><td>${esc(e.message)}</td></tr>`).join('')}</tbody></table>`
      : '<p class="empty">No errors.</p>',
    buttons: [{ label: 'Close', cls: 'primary' }],
  });
}

function renderQueue(s) {
  const body = $('#queue-body');
  $('#queue-count').textContent = s.queue_total ? `(${num(s.queue_total)})` : '';
  const item = (u, done) => {
    const p = pct(u.bytes_done, u.bytes);
    const status = {
      queued: '<span class="badge">queued</span>', copying: '<span class="badge info">copying</span>',
      done: '<span class="badge green">done</span>', skipped: '<span class="badge">skipped</span>', failed: '<span class="badge danger">failed</span>',
    }[u.status] || '';
    return `<div class="list-item">
        <div class="mini-icon">${kindIcon(u)}</div>
        <div class="ellipsis"><div class="t ellipsis">${esc(u.name)}</div>
          <div class="s ellipsis">${esc(describeDecision(u.decision))}</div></div>
        <div class="row gap">${status}${!done && u.status === 'queued' ? `<button class="btn small ghost" data-undo="${u.id}" title="Move back to decisions">Change</button>` : ''}</div>
        ${u.status === 'copying' || (done && u.status !== 'skipped') ? `<div class="progress-line">${bar(done ? 100 : p, u.status === 'failed' ? 'danger' : '')}
          <div class="space-legend"><span>${num(u.files_done)} / ${num(u.file_count)} files</span><span>${u.duplicates ? `${num(u.duplicates)} dup` : ''}${u.errors ? ` · ${num(u.errors)} err` : ''}</span></div></div>` : ''}
      </div>`;
  };
  const out = (s.queue.length || s.finished.length)
    ? `<div class="list">${s.queue.map((u) => item(u, false)).join('')}
       ${s.finished.length ? `<h3 class="mt-8">Finished (${num(s.finished_total)})</h3>${s.finished.slice(0, 40).map((u) => item(u, true)).join('')}` : ''}</div>`
    : '<p class="empty">Decided items wait here and copy in order.</p>';
  if (body.dataset.sig === out) return;
  body.dataset.sig = out;
  body.innerHTML = out;
  applyBars(body);
  for (const b of $$('[data-undo]', body)) b.onclick = async () => { await guard(invoke('undecide', { unitId: Number(b.dataset.undo) })); refresh(); };
}

// ---------------------------------------------------------------------------------------
// Startup
// ---------------------------------------------------------------------------------------

const THEMES = {
  system: { icon: '◐', label: 'follow system', next: 'light' },
  light: { icon: '☀', label: 'light', next: 'dark' },
  dark: { icon: '☾', label: 'dark', next: 'system' },
};

function applyTheme(theme) {
  if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme;
  else delete document.documentElement.dataset.theme;
  const t = THEMES[theme] || THEMES.system;
  const btn = $('#btn-theme');
  if (btn) {
    btn.textContent = t.icon;
    btn.title = `Theme: ${t.label} (click for ${THEMES[t.next].label})`;
  }
}

async function cycleTheme() {
  const next = (THEMES[state.settings.theme] || THEMES.system).next;
  state.settings.theme = next;
  applyTheme(next);
  try { state.settings = await invoke('save_settings', { settings: state.settings }); } catch (e) { toast(String(e), 'error'); }
}

async function init() {
  state.info = await invoke('app_info');
  state.settings = await invoke('get_settings');
  applyTheme(state.settings.theme);

  $('#btn-theme').onclick = cycleTheme;
  $('#btn-guide').onclick = () => openGuide();
  $('#btn-history').onclick = () => historyDialog();
  $('#btn-about').onclick = () => aboutDialog();
  $('#btn-settings').onclick = () => settingsDialog((saved) => {
    state.settings = saved;
    applyTheme(saved.theme);
    state.decisionId = null;
    refresh();
  });
  $('#btn-add-source').onclick = async () => {
    const path = await dialog.open({ directory: true, multiple: true, title: 'Add source folders or drives' });
    for (const p of [].concat(path || [])) await addSource(p).catch(() => {});
  };
  $('#btn-refresh-drives').onclick = refreshDrives;
  $('#btn-accept-all').onclick = async () => {
    const n = state.snap?.pending_total || 0;
    if (n > 1 && !(await confirmDialog('Accept all suggestions?', `${num(n)} item(s) will be queued with their suggested destinations. You can still change any of them while they wait in the queue.`, 'Accept all'))) return;
    await invoke('accept_suggestions', { unitIds: [] });
    state.decisionId = null;
    refresh();
  };
  $('#btn-clear-finished').onclick = async () => { await invoke('clear_finished'); refresh(); };

  document.addEventListener('keydown', (e) => {
    if (e.key === 'F1') { e.preventDefault(); openGuide(); return; }
    if (modalOpen() || e.metaKey || e.ctrlKey || e.altKey) return;
    const tag = document.activeElement?.tagName;
    if (tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA') return;
    const primary = $('.decision-actions .btn.primary');
    if (e.key === 'Enter' && primary) { e.preventDefault(); primary.click(); }
    if ((e.key === 's' || e.key === 'S') && $('#d-skip')) { e.preventDefault(); $('#d-skip').click(); }
  });

  await listen('gecko://changed', () => refresh());
  await listen('gecko://close-requested', async () => {
    if (await confirmDialog('Quit while consolidating?', 'Gecko will stop safely: the file being copied is discarded and everything finished stays on the master. You can resume next time.', 'Stop and quit', true)) {
      invoke('quit_app');
    }
  });

  await refresh();
  await refreshDrives();
  setInterval(refreshDrives, 4000);

  if (!state.settings.tutorial_seen) {
    openTour(async () => {
      state.settings.tutorial_seen = true;
      try { state.settings = await invoke('save_settings', { settings: state.settings }); } catch { /* not critical */ }
    });
  }
  if (state.settings.check_updates_on_startup) {
    const u = await checkForUpdate(state.info.version, true);
    if (u) showUpdate(u, state.info.version);
  }
}

init().catch((e) => {
  console.error(e);
  document.body.prepend(html(`<div class="banner warn">Gecko failed to start: ${esc(e)}</div>`));
});
