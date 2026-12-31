// Dialogs: master safety notice, passphrase, file chooser, settings, history, about/updates.

import { invoke, dialog, esc, bytes, num, date, modal, toast, guard, $, $$, html, compareVersions, applyBars, bar, pct } from './lib.js';

const REPO_API = 'https://api.github.com/repos/nberryman/gecko-backup-consolidator/releases/latest';

// ---------------------------------------------------------------------------------------
// Master safety notice
// ---------------------------------------------------------------------------------------

export async function confirmMaster(insp) {
  if (insp.blocked_reason) {
    await modal({
      title: 'This location cannot be the master',
      body: `<div class="alert danger">${esc(insp.blocked_reason)}</div>
        <p class="muted small-text mt-10">${esc(insp.chosen)}</p>`,
      buttons: [{ label: 'OK', cls: 'primary' }],
    }).result;
    return false;
  }
  const used = insp.space.total_bytes - insp.space.free_bytes;
  const p = pct(used, insp.space.total_bytes);
  const reuse = insp.initialized;
  const m = modal({
    title: reuse ? 'Continue with this master?' : 'Use this drive as the master?',
    body: `
      <div class="alert ${reuse ? 'info' : 'warn'}">
        ${reuse
          ? `This is an existing Gecko master (created ${esc(date(insp.info?.created))}). New files will be added alongside what is already there.`
          : `<b>Gecko will store data on this drive.</b> Existing files are never modified or deleted, but new folders will be added and free space will be used.
             Make sure you have what you need off this drive first, and that this is the drive you intend.`}
      </div>
      <dl class="kv my-14">
        <dt>Drive</dt><dd>${esc(insp.space.drive_name || '—')} (${esc(insp.space.file_system || '?')})</dd>
        <dt>Content folder</dt><dd class="mono">${esc(insp.root)}</dd>
        <dt>Existing items in chosen folder</dt><dd>${num(insp.existing_entries)}</dd>
        <dt>Free space</dt><dd>${bytes(insp.space.free_bytes)} of ${bytes(insp.space.total_bytes)}</dd>
      </dl>
      ${bar(p, p > 90 ? 'danger' : p > 75 ? 'warn' : '')}
      ${insp.has_unfinished_session ? '<div class="alert info mt-12">An interrupted session was found on this master. You can resume it after opening.</div>' : ''}
      ${reuse ? '' : `<label class="check mt-14"><input type="checkbox" id="ack">
        <span>I understand that data will be written to this drive and I have what I need off it.</span></label>`}`,
    buttons: [
      { label: 'Cancel', value: false },
      { label: reuse ? 'Open master' : 'Use as master', cls: 'primary', id: 'btn-confirm-master', value: true },
    ],
    onOpen(el) {
      const ack = $('#ack', el);
      const btn = $('#btn-confirm-master', el);
      if (ack) {
        btn.disabled = true;
        ack.onchange = () => { btn.disabled = !ack.checked; };
      }
    },
  });
  return (await m.result) === true;
}

// ---------------------------------------------------------------------------------------
// Passphrase
// ---------------------------------------------------------------------------------------

export function passphraseDialog(existing) {
  const m = modal({
    title: existing ? 'Unlock encryption' : 'Set an encryption passphrase',
    body: existing
      ? `<p>This master already uses encryption. Enter its passphrase to encrypt new items in this session.</p>
         <label class="field"><span>Passphrase</span><input type="password" id="pp1" autocomplete="off" spellcheck="false"></label>
         <div id="pp-err"></div>`
      : `<div class="alert warn"><b>Write this passphrase down and keep it safe.</b> It is never stored by Gecko.
           If it is lost, encrypted files <b>cannot be recovered by anyone</b>.</div>
         <p class="small-text muted mt-10">Use at least 10 characters — a few random words make a strong, memorable passphrase.
           Encrypted items are standard AES-256 zip files that open in 7-Zip, Keka, WinZip or PeaZip.</p>
         <label class="field"><span>Passphrase</span><input type="password" id="pp1" autocomplete="new-password" spellcheck="false"></label>
         <label class="field"><span>Repeat passphrase</span><input type="password" id="pp2" autocomplete="new-password" spellcheck="false"></label>
         <label class="check"><input type="checkbox" id="pp-ack"><span>I have written down this passphrase.</span></label>
         <div id="pp-err"></div>`,
    buttons: [
      { label: 'Cancel' },
      {
        label: existing ? 'Unlock' : 'Set passphrase',
        cls: 'primary',
        close: false,
        async onClick(btn) {
          const p1 = $('#pp1', m.el).value;
          const err = $('#pp-err', m.el);
          err.innerHTML = '';
          if (!existing) {
            if (p1 !== $('#pp2', m.el).value) { err.innerHTML = '<div class="alert danger">The passphrases do not match.</div>'; return false; }
            if (!$('#pp-ack', m.el).checked) { err.innerHTML = '<div class="alert danger">Please confirm you have written it down.</div>'; return false; }
          }
          btn.disabled = true;
          btn.textContent = 'Checking…';
          try {
            await invoke('set_passphrase', { passphrase: p1 });
            m.close(true);
          } catch (e) {
            err.innerHTML = `<div class="alert danger">${esc(e)}</div>`;
            btn.disabled = false;
            btn.textContent = existing ? 'Unlock' : 'Set passphrase';
          } finally {
            for (const id of ['#pp1', '#pp2']) { const i = $(id, m.el); if (i) i.value = ''; }
          }
          return false;
        },
      },
    ],
  });
  return m.result;
}

// ---------------------------------------------------------------------------------------
// File chooser (exclude individual files)
// ---------------------------------------------------------------------------------------

// `cats`: the category list (for labels). `category`: start filtered to one file type.
export function filesDialog(unit, cats, category = '') {
  const PAGE = 200;
  let offset = 0;
  let filter = '';
  let page = { total: 0, excluded: 0, rows: [], extensions: [] };
  const label = (id) => cats.find((c) => c.id === id)?.label || id;
  const typeOpts = `<option value="">All types (${num(unit.file_count)})</option>`
    + unit.breakdown.map((b) => `<option value="${esc(b.id)}" ${b.id === category ? 'selected' : ''}>${esc(label(b.id))} (${num(b.files)})</option>`).join('');
  const m = modal({
    title: `Choose files — ${unit.name}`,
    wide: true,
    body: `<div class="row gap mb-10">
        <select id="f-cat" aria-label="File type">${typeOpts}</select>
        <input class="flex-1" type="text" id="f-filter" placeholder="Filter by name, path or extension (e.g. .thm)…">
      </div>
      <div class="ext-chips mb-10" id="f-exts"></div>
      <div class="row gap wrap mb-10">
        <span class="small-text muted flex-1" id="f-summary"></span>
        <button class="btn small" id="f-ex-all">Exclude all matching</button>
        <button class="btn small" id="f-in-all">Include all matching</button>
      </div>
      <div class="scroll-52"><table class="grid"><thead><tr><th></th><th>File</th><th>Type</th><th class="num">Size</th><th>Modified</th></tr></thead><tbody id="f-rows"></tbody></table></div>
      <div class="row gap mt-10"><span class="muted small-text" id="f-range"></span><span class="spacer"></span>
        <button class="btn small" id="f-prev">Previous</button><button class="btn small" id="f-next">Next</button></div>`,
    buttons: [{ label: 'Done', cls: 'primary' }],
  });
  const query = () => ({ unitId: unit.id, filter, category: category || null });
  function summary() {
    const what = category ? `${label(category)} files` : 'files';
    $('#f-summary', m.el).textContent = `${num(page.total)} ${what}${filter ? ' matching' : ''} · ${num(page.excluded)} excluded (unchecked files are skipped)`;
    $('#f-ex-all', m.el).disabled = page.total === 0 || page.excluded === page.total;
    $('#f-in-all', m.el).disabled = page.excluded === 0;
  }
  async function load() {
    page = await guard(invoke('unit_files', { ...query(), offset, limit: PAGE }));
    const tb = $('#f-rows', m.el);
    tb.innerHTML = page.rows.map((r, i) => `<tr class="${r.excluded ? 'excluded' : ''}">
        <td><input type="checkbox" data-i="${i}" ${r.excluded ? '' : 'checked'} aria-label="Include file"></td>
        <td class="mono">${esc(r.rel)} ${r.sensitive ? '<span class="badge warn">sensitive</span>' : ''}</td>
        <td>${esc(label(r.category))}</td><td class="num">${bytes(r.size)}</td><td>${esc(date(r.mtime))}</td></tr>`).join('')
      || '<tr><td colspan="5" class="empty">No files match.</td></tr>';
    $('#f-exts', m.el).innerHTML = page.extensions.map((e) => {
      const ext = e.ext ? `.${e.ext}` : '(no extension)';
      return `<button class="chip ${filter === ext ? 'on' : ''}" data-ext="${esc(e.ext ? ext : '')}" ${e.ext ? '' : 'disabled'} title="${bytes(e.bytes)}">${esc(ext)} <b>${num(e.files)}</b></button>`;
    }).join('');
    $('#f-range', m.el).textContent = page.total ? `${num(offset + 1)}–${num(Math.min(offset + PAGE, page.total))} of ${num(page.total)}` : '';
    $('#f-prev', m.el).disabled = offset === 0;
    $('#f-next', m.el).disabled = offset + PAGE >= page.total;
    summary();
    for (const cb of $$('input[data-i]', tb)) {
      cb.onchange = async () => {
        const r = page.rows[Number(cb.dataset.i)];
        await guard(invoke('set_files_excluded', { unitId: unit.id, rels: [r.rel], excluded: !cb.checked }));
        r.excluded = !cb.checked;
        cb.closest('tr').classList.toggle('excluded', r.excluded);
        page.excluded += r.excluded ? 1 : -1;
        summary();
      };
    }
    for (const b of $$('[data-ext]', m.el)) {
      b.onclick = () => { filter = filter === b.dataset.ext ? '' : b.dataset.ext; $('#f-filter', m.el).value = filter; offset = 0; load(); };
    }
  }
  async function setAll(excluded) {
    await guard(invoke('set_matching_excluded', { ...query(), excluded }));
    await load();
  }
  let t;
  $('#f-filter', m.el).oninput = (e) => { clearTimeout(t); t = setTimeout(() => { filter = e.target.value; offset = 0; load(); }, 250); };
  $('#f-cat', m.el).onchange = (e) => { category = e.target.value; offset = 0; load(); };
  $('#f-prev', m.el).onclick = () => { offset = Math.max(0, offset - PAGE); load(); };
  $('#f-next', m.el).onclick = () => { offset += PAGE; load(); };
  $('#f-ex-all', m.el).onclick = () => setAll(true);
  $('#f-in-all', m.el).onclick = () => setAll(false);
  load();
  return m.result;
}

// ---------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------

export async function settingsDialog(onSaved) {
  let s = await invoke('get_settings');
  const info = await invoke('app_info');
  let tab = 'general';
  const tabs = [
    ['general', 'General'], ['organization', 'Organization'], ['detection', 'Detection'],
    ['performance', 'Performance'], ['safety', 'Safety'], ['updates', 'Updates'],
  ];
  const m = modal({
    title: 'Settings',
    wide: true,
    body: `<div class="tabs" id="s-tabs">${tabs.map(([k, l]) => `<button data-tab="${k}">${l}</button>`).join('')}</div>
           <div class="pt-14" id="s-body"></div>`,
    buttons: [
      { label: 'Restore defaults', cls: 'ghost', close: false, async onClick() {
        s = await invoke('default_settings');
        s.tutorial_seen = true;
        render();
        toast('Defaults restored. Press Save to keep them.');
        return false;
      } },
      { label: 'Cancel' },
      { label: 'Save', cls: 'primary', close: false, async onClick() {
        collect();
        try {
          const saved = await invoke('save_settings', { settings: s });
          toast('Settings saved.', 'success');
          onSaved && onSaved(saved);
          m.close(true);
        } catch (e) { toast(String(e), 'error'); }
        return false;
      } },
    ],
  });
  // Tabs sit at the very top of the modal body; pull them flush.
  $('.modal-body', m.el).style.padding = '0 0 16px';
  $('#s-body', m.el).style.padding = '14px 18px 0';

  const chk = (key, label, help) => `<label class="check"><input type="checkbox" data-k="${key}" ${s[key] ? 'checked' : ''}>
      <span><b>${label}</b><small>${help}</small></span></label>`;
  const numField = (key, label, help, attrs = '') => `<label class="field"><span>${label}</span>
      <input type="number" data-k="${key}" value="${esc(s[key])}" ${attrs}><small>${help}</small></label>`;
  const sel = (key, label, opts, help) => `<label class="field"><span>${label}</span><select data-k="${key}">
      ${opts.map(([v, l]) => `<option value="${v}" ${s[key] === v ? 'selected' : ''}>${l}</option>`).join('')}</select>
      ${help ? `<small>${help}</small>` : ''}</label>`;

  function render() {
    for (const b of $$('#s-tabs button', m.el)) b.classList.toggle('active', b.dataset.tab === tab);
    const body = $('#s-body', m.el);
    if (tab === 'general') {
      body.innerHTML = `
        <label class="field"><span>Master folder name</span><input type="text" data-k="master_folder_name" value="${esc(s.master_folder_name)}">
          <small>Created inside the location you choose as master. Leave empty to use the chosen folder directly.</small></label>
        ${sel('theme', 'Appearance', [['system', 'Match system'], ['light', 'Light'], ['dark', 'Dark']])}
        ${chk('auto_accept_suggestions', 'Accept suggestions automatically', 'Queue every item with its suggested destination as soon as a scan finishes. You can still change queued items before they copy.')}
        ${chk('write_source_markers', 'Leave a marker file on source drives', 'Writes a small Gecko-Source-Info.json at the source root so the drive is recognised later. Never touches existing files; skipped on read-only media.')}
        ${chk('write_source_duplicate_reports', 'Save a duplicate report on source drives', 'After each run, writes Gecko-Duplicates-….csv at the root of every source that had duplicates: each file, its hash, and the copy already on the master. Never replaces files; skipped on read-only media and in dry runs. The report is always in History too.')}
        <p class="muted small-text">Settings file: <span class="mono">${esc(info.settings_path)}</span></p>`;
    } else if (tab === 'organization') {
      body.innerHTML = `<p class="small-text muted">Rename folders, choose date organization, change which extensions belong where, or add your own categories.
          Extensions are matched in list order (the first category listing an extension wins).</p>
        <div class="scroll-46"><table class="grid"><thead><tr><th>On</th><th>Name</th><th>Folder on master</th><th>Arrangement</th><th>Extensions</th><th></th></tr></thead>
        <tbody>${s.categories.map((c, i) => `<tr>
          <td><input type="checkbox" data-c="${i}" data-f="enabled" ${c.enabled ? 'checked' : ''} aria-label="Enabled"></td>
          <td><input type="text" data-c="${i}" data-f="label" value="${esc(c.label)}"></td>
          <td><input type="text" data-c="${i}" data-f="folder" value="${esc(c.folder)}"></td>
          <td><select data-c="${i}" data-f="date_mode">
            ${[['keep_folders', 'Keep folder names'], ['year', 'By year'], ['year_month', 'By year / month']].map(([v, l]) => `<option value="${v}" ${c.date_mode === v ? 'selected' : ''}>${l}</option>`).join('')}
          </select></td>
          <td>${c.extensions.length || !c.builtin ? `<input type="text" data-c="${i}" data-f="extensions" value="${esc(c.extensions.join(' '))}" title="${esc(c.extensions.join(' '))}">` : '<span class="muted small-text">(structural)</span>'}</td>
          <td>${c.builtin ? '' : `<button class="btn small danger" data-del="${i}">Remove</button>`}</td></tr>`).join('')}</tbody></table></div>
        <div class="row gap mt-10"><button class="btn small" id="s-add-cat">Add category</button></div>`;
      $('#s-add-cat', body).onclick = () => {
        collect();
        const n = s.categories.filter((c) => !c.builtin).length + 1;
        // Insert before the structural categories so extensions take effect.
        const at = s.categories.findIndex((c) => c.id === 'projects');
        s.categories.splice(at < 0 ? s.categories.length : at, 0, {
          id: `custom_${Date.now().toString(36)}`, label: `Custom ${n}`, folder: `Custom ${n}`,
          extensions: [], date_mode: 'keep_folders', enabled: true, builtin: false,
        });
        render();
      };
      for (const b of $$('[data-del]', body)) b.onclick = () => { collect(); s.categories.splice(Number(b.dataset.del), 1); render(); };
    } else if (tab === 'detection') {
      body.innerHTML = `
        <label class="field"><span>Same-type threshold: <b id="ht-v">${Math.round(s.homogeneous_threshold * 100)}%</b></span>
          <input type="range" min="50" max="100" step="1" data-k="homogeneous_threshold" data-scale="100" value="${Math.round(s.homogeneous_threshold * 100)}">
          <small>How much of a folder must be one type (e.g. photos) to send it to that category as a whole.</small></label>
        ${numField('max_split_depth', 'Maximum split depth', 'Mixed folders are examined this many levels deep; deeper mixed folders are kept intact under Drive Archives.', 'min="1" max="12"')}
        ${numField('zip_suggest_file_count', 'Suggest zipping folders with at least this many small files', 'Copying huge numbers of tiny files is slow; one zip is much faster.', 'min="100" step="100"')}
        ${sel('package_policy', 'Dependency folders (node_modules, target, .venv…)', [['ask', 'Ask (suggest zip)'], ['zip', 'Always zip'], ['copy', 'Copy files'], ['skip', 'Skip (they can be regenerated)']])}
        ${sel('zip_compression', 'Zip compression', [['store', 'None — fastest'], ['fast', 'Fast (recommended)'], ['balanced', 'Balanced — smaller']])}
        ${chk('use_exif_dates', 'Use photo capture dates (EXIF)', 'When organizing photos by date, use the date the photo was taken instead of the file date.')}
        ${chk('suggest_encryption', 'Suggest encryption for sensitive items', 'Keys, password databases, credentials, identity/tax documents and system backups are suggested for encryption.')}
        ${chk('skip_hidden', 'Skip hidden files and folders', 'Version-control folders such as .git are always kept.')}
        <label class="field"><span>Exclude patterns</span><textarea data-k="exclude_patterns" rows="4">${esc(s.exclude_patterns.join('\n'))}</textarea>
          <small>One per line. <code>*.tmp</code> matches names anywhere; <code>**/cache/**</code> matches paths. System junk (Thumbs.db, .DS_Store, $RECYCLE.BIN…) is always skipped.</small></label>
        ${numField('min_file_size', 'Ignore files smaller than (bytes)', '0 keeps everything.', 'min="0"')}`;
      const r = $('input[type=range]', body);
      r.oninput = () => { $('#ht-v', body).textContent = `${r.value}%`; };
    } else if (tab === 'performance') {
      body.innerHTML = `
        ${sel('io_profile', 'Drive speed profile', [['auto', 'Automatic (detect SSD / spinning disk)'], ['sequential', 'Sequential — spinning disks, SD cards, USB sticks'], ['parallel', 'Parallel — SSD / NVMe']],
          'Spinning disks slow down dramatically with parallel access; SSDs speed up with it.')}
        ${numField('copy_threads', 'Parallel workers for fast drives', '0 = automatic (4). Only used in parallel mode.', 'min="0" max="16"')}
        ${chk('verify_after_copy', 'Verify after copy', 'Re-read every copied file and compare its hash. Strongly recommended.')}
        ${chk('fsync_each_file', 'Flush each file to disk', 'Guarantees each recorded file is physically on the master even after power loss. Slower with many small files on spinning disks.')}
        ${chk('preserve_timestamps', 'Preserve modification dates', 'Copied files keep their original modified time.')}`;
    } else if (tab === 'safety') {
      body.innerHTML = `
        <label class="field"><span>Always keep free on the master (GB)</span>
          <input type="number" data-k="free_space_reserve" data-scale="1073741824" min="0" step="0.5" value="${(s.free_space_reserve / 1073741824).toFixed(1)}">
          <small>Copying pauses before the master gets fuller than this.</small></label>
        ${chk('allow_system_drive_as_master', 'Allow system drive as master', 'Off by default. The drive that runs your operating system (or holds your home folder) is normally blocked as a master to prevent filling it up.')}
        <div class="alert info">Regardless of settings, Gecko never deletes or overwrites files on the master and only reads from sources.</div>`;
    } else if (tab === 'updates') {
      body.innerHTML = `
        ${chk('check_updates_on_startup', 'Check for updates on startup', 'Asks GitHub for the latest release number. No personal data is sent. Off by default.')}
        <p class="small-text muted">You can also check manually from <b>About</b>, or compare against a version manifest file.</p>`;
    }
    for (const b of $$('#s-tabs button', m.el)) b.onclick = () => { collect(); tab = b.dataset.tab; render(); };
  }

  function collect() {
    for (const el of $$('[data-k]', m.el)) {
      const k = el.dataset.k;
      if (el.type === 'checkbox') s[k] = el.checked;
      else if (k === 'exclude_patterns') s[k] = el.value.split('\n').map((x) => x.trim()).filter(Boolean);
      else if (el.type === 'number' || el.type === 'range') {
        const scale = Number(el.dataset.scale || 1);
        const v = Number(el.value) || 0;
        s[k] = k === 'homogeneous_threshold' ? v / scale : Math.round(v * scale);
      } else s[k] = el.value;
    }
    for (const el of $$('[data-c]', m.el)) {
      const c = s.categories[Number(el.dataset.c)];
      const f = el.dataset.f;
      if (!c) continue;
      if (el.type === 'checkbox') c[f] = el.checked;
      else if (f === 'extensions') c[f] = el.value.split(/[\s,;]+/).map((x) => x.replace(/^\./, '').toLowerCase()).filter(Boolean);
      else c[f] = el.value;
    }
  }
  render();
  return m.result;
}

// ---------------------------------------------------------------------------------------
// History & reports
// ---------------------------------------------------------------------------------------

async function exportAs(s, format) {
  const stamp = new Date(s.started * 1000).toISOString().slice(0, 19).replace(/[:T]/g, '-');
  const name = format === 'duplicates_csv' ? `gecko-duplicates-${stamp}.csv` : `gecko-report-${stamp}.${format}`;
  const ext = name.split('.').pop();
  const path = await dialog.save({ defaultPath: name, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] });
  if (!path) return;
  await guard(invoke('export_report', { sessionDir: s.dir, path, format }), `Report saved to ${path}`);
}

// Files a session didn't copy because identical content was already on the master.
function duplicatesDialog(session) {
  const PAGE = 200;
  let offset = 0;
  let filter = '';
  const m = modal({
    title: `Duplicates — ${date(session.started)}`,
    wide: true,
    body: `<div class="row gap mb-10">
        <input class="flex-1" type="text" id="dp-filter" placeholder="Filter by file, drive, kept copy or hash…">
        <button class="btn small" id="dp-csv">Export CSV</button>
      </div>
      <p class="small-text muted" id="dp-summary">Loading…</p>
      <div class="scroll-52"><table class="grid dups"><thead><tr><th>Duplicate found</th><th class="num">Size</th><th>Hash (BLAKE3)</th><th>Kept copy on master</th><th>First found on</th></tr></thead><tbody id="dp-rows"></tbody></table></div>
      <div class="row gap mt-10"><span class="muted small-text" id="dp-range"></span><span class="spacer"></span>
        <button class="btn small" id="dp-prev">Previous</button><button class="btn small" id="dp-next">Next</button></div>`,
    buttons: [{ label: 'Close', cls: 'primary' }],
  });
  async function load() {
    const page = await guard(invoke('session_duplicates', { sessionDir: session.dir, offset, limit: PAGE, filter }));
    if (!page) return;
    $('#dp-summary', m.el).textContent = page.total
      ? `${num(page.total)} duplicate${page.total === 1 ? '' : 's'}${filter ? ' matching' : ''} · ${bytes(page.total_bytes)} not copied again. Each was identical (same content hash) to a file already on the master.`
      : filter ? 'No duplicates match.' : 'No duplicates in this run.';
    $('#dp-rows', m.el).innerHTML = page.rows.map((r) => `<tr>
        <td><b>${esc(r.source)}</b><div class="mono">${esc(r.path)}</div></td>
        <td class="num">${bytes(r.size)}</td>
        <td class="mono hash" title="${esc(r.hash || 'Not recorded for encrypted items or zipped folders')}">${r.hash ? `${esc(r.hash.slice(0, 16))}…` : '—'}</td>
        <td class="mono">${esc(r.kept_at)}</td>
        <td>${r.first_source ? `<b>${esc(r.first_source)}</b><div class="mono">${esc(r.first_path || '')}</div>` : '<span class="muted">—</span>'}</td></tr>`).join('');
    $('#dp-range', m.el).textContent = page.total ? `${num(offset + 1)}–${num(Math.min(offset + PAGE, page.total))} of ${num(page.total)}` : '';
    $('#dp-prev', m.el).disabled = offset === 0;
    $('#dp-next', m.el).disabled = offset + PAGE >= page.total;
  }
  let t;
  $('#dp-filter', m.el).oninput = (e) => { clearTimeout(t); t = setTimeout(() => { filter = e.target.value.trim(); offset = 0; load(); }, 250); };
  $('#dp-prev', m.el).onclick = () => { offset = Math.max(0, offset - PAGE); load(); };
  $('#dp-next', m.el).onclick = () => { offset += PAGE; load(); };
  $('#dp-csv', m.el).onclick = () => exportAs(session, 'duplicates_csv');
  load();
}

export async function historyDialog() {
  const sessions = await guard(invoke('sessions'));
  const m = modal({
    title: 'History',
    wide: true,
    body: sessions.length
      ? `<p class="small-text muted">Every consolidation run on this master is logged in <code>.gecko/sessions</code>. Export a report to see which drive each file came from.</p>
         <table class="grid"><thead><tr><th>Started</th><th>Status</th><th>Sources</th><th></th></tr></thead><tbody>
         ${sessions.map((s, i) => `<tr><td>${esc(date(s.started))}</td>
           <td><span class="badge ${s.status === 'completed' ? 'green' : s.status === 'running' ? 'info' : 'warn'}">${esc(s.status)}</span>${s.dry_run ? ' <span class="badge">dry run</span>' : ''}</td>
           <td>${esc(s.sources.join(', ') || '—')}</td>
           <td class="num"><button class="btn small" data-sum="${i}">Summary</button>
             <button class="btn small" data-html="${i}">HTML report</button>
             <button class="btn small" data-csv="${i}">CSV</button>
             <button class="btn small" data-dups="${i}">Duplicates</button></td></tr>`).join('')}
         </tbody></table><div class="mt-14" id="h-sum"></div>`
      : '<p class="empty">No sessions yet. Open a master to see its history.</p>',
    buttons: [{ label: 'Close', cls: 'primary' }],
  });
  for (const b of $$('[data-dups]', m.el)) b.onclick = () => duplicatesDialog(sessions[Number(b.dataset.dups)]);
  for (const b of $$('[data-html]', m.el)) b.onclick = () => exportAs(sessions[Number(b.dataset.html)], 'html');
  for (const b of $$('[data-csv]', m.el)) b.onclick = () => exportAs(sessions[Number(b.dataset.csv)], 'csv');
  for (const b of $$('[data-sum]', m.el)) b.onclick = async () => {
    const sum = await guard(invoke('report_summary', { sessionDir: sessions[Number(b.dataset.sum)].dir }));
    $('#h-sum', m.el).innerHTML = `<h3 class="mb-6">Session ${esc(sum.session_id.slice(0, 8))}</h3>
      <table class="grid"><thead><tr><th>Source</th><th class="num">Copied</th><th class="num">Size</th><th class="num">Duplicates</th><th class="num">Already on master</th><th class="num">Zipped</th><th class="num">Skipped</th><th class="num">Errors</th></tr></thead><tbody>
      ${sum.sources.map((x) => `<tr><td>${esc(x.label)}</td><td class="num">${num(x.copied)}</td><td class="num">${bytes(x.copied_bytes)}</td><td class="num">${num(x.duplicates)}</td><td class="num">${num(x.already)}</td><td class="num">${num(x.zipped)}</td><td class="num">${num(x.skipped)}</td><td class="num">${num(x.errors)}</td></tr>`).join('')}
      </tbody></table>`;
  };
}

// ---------------------------------------------------------------------------------------
// About & updates
// ---------------------------------------------------------------------------------------

export async function checkForUpdate(current, quiet = false) {
  try {
    const res = await fetch(REPO_API, { headers: { Accept: 'application/vnd.github+json' } });
    if (res.status === 404) {
      if (!quiet) toast('No releases have been published yet.', 'info');
      return null;
    }
    if (!res.ok) throw new Error(`GitHub responded ${res.status}`);
    const rel = await res.json();
    const latest = String(rel.tag_name || '').replace(/^v/, '');
    const url = typeof rel.html_url === 'string' ? rel.html_url : null;
    if (latest && compareVersions(latest, current) > 0) {
      return { version: latest, url, notes: String(rel.body || '').slice(0, 2000) };
    }
    if (!quiet) toast(`You are up to date (version ${current}).`, 'success');
    return null;
  } catch (e) {
    if (!quiet) toast(`Could not check for updates: ${e.message || e}`, 'error');
    return null;
  }
}

export function showUpdate(info, current) {
  modal({
    title: 'Update available',
    body: `<p>Version <b>${esc(info.version)}</b> is available (you have ${esc(current)}).</p>
      ${info.notes ? `<h3 class="sec-h">Release notes</h3><div class="tree pre-wrap">${esc(info.notes)}</div>` : ''}
      <p class="small-text muted mt-10">Downloads open in your browser. Nothing is installed automatically.</p>`,
    buttons: [
      { label: 'Later' },
      { label: 'Open download page', cls: 'primary', onClick: () => guard(invoke('open_project_url', { url: info.url || 'https://github.com/nberryman/gecko-backup-consolidator/releases' })) },
    ],
  });
}

export async function aboutDialog() {
  const info = await invoke('app_info');
  const m = modal({
    title: 'About Gecko',
    body: `<div class="row gap items-start">
        <img class="about-icon" src="icon.png" alt="">
        <div><h2 class="fs-18">${esc(info.name)}</h2>
          <p class="muted">Version ${esc(info.version)} · ${esc(info.os)} ${esc(info.arch)}</p>
          <p>Copyright © 2026 Nate Berryman. Released under the MIT License.</p>
          <p><a href="#" id="a-repo">${esc(info.repository)}</a></p></div></div>
      <h3 class="sec-h">Updates</h3>
      <div class="row gap wrap"><button class="btn" id="a-check">Check GitHub for updates</button>
        <button class="btn" id="a-manifest">Compare with a manifest file…</button></div>
      <p class="small-text muted mt-6">A manifest is a small JSON file such as <code>{"version":"1.2.0","url":"…","notes":"…"}</code>,
        useful for offline comparison.</p>
      <h3 class="sec-h">Open-source components</h3>
      <table class="grid"><tbody>${info.licenses.map((l) => `<tr><td>${esc(l.name)}</td><td>${esc(l.license)}</td></tr>`).join('')}</tbody></table>
      <p class="small-text muted mt-6">The complete list with license texts ships as THIRD_PARTY_LICENSES.md in the source repository.</p>`,
    buttons: [{ label: 'Close', cls: 'primary' }],
  });
  $('#a-repo', m.el).onclick = (e) => { e.preventDefault(); guard(invoke('open_project_url', { url: info.repository })); };
  $('#a-check', m.el).onclick = async () => {
    const u = await checkForUpdate(info.version);
    if (u) showUpdate(u, info.version);
  };
  $('#a-manifest', m.el).onclick = async () => {
    const path = await dialog.open({ multiple: false, filters: [{ name: 'Manifest', extensions: ['json'] }] });
    if (!path) return;
    const man = await guard(invoke('read_update_manifest', { path }));
    const cmp = compareVersions(man.version, info.version);
    if (cmp > 0) showUpdate(man, info.version);
    else toast(cmp === 0 ? `This is the manifest's version (${man.version}).` : `Manifest version ${man.version} is older than this app (${info.version}).`, 'info');
  };
}

export { html, applyBars };
