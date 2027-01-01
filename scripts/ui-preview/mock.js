// Mock of the Tauri bridge + Gecko engine for UI previews in a normal browser.
// Simulates a master, two scanned sources, pending decisions and a running copy.
(function () {
  const GB = 1024 ** 3;
  const MB = 1024 ** 2;
  const now = Math.floor(Date.now() / 1000);
  const xhr = new XMLHttpRequest();
  xhr.open('GET', '/__preview/defaults.json', false);
  xhr.send();
  let settings = JSON.parse(xhr.responseText) || { categories: [], theme: 'system', tutorial_seen: true };
  settings.tutorial_seen = new URLSearchParams(location.search).has('tour') ? false : true;

  const listeners = {};
  let rev = 1;
  const bump = () => { rev++; (listeners['gecko://changed'] || []).forEach((cb) => cb({ payload: rev })); };

  const drives = [
    { name: 'Macintosh HD', mount_point: '/', file_system: 'apfs', total_bytes: 994 * GB, free_bytes: 412 * GB, removable: false, read_only: false, kind: 'ssd', is_system: true, display_name: 'Macintosh HD', master: null, source: null },
    { name: 'Backup Master 4TB', mount_point: '/Volumes/Master 4TB', file_system: 'exfat', total_bytes: 3726 * GB, free_bytes: 3100 * GB, removable: true, read_only: false, kind: 'hdd', is_system: false, display_name: 'Master 4TB', connection: { bus: 'USB', internal: false, link_bps: 5e9, max_bps: 10e9, slow: false, note: 'Connected at 5 Gb/s; the drive supports 10 Gb/s with a faster port or cable.' }, master: { created: now - 86400 * 30 }, source: null },
    { name: 'OLD-BACKUP-2014', mount_point: '/Volumes/OLD-BACKUP-2014', file_system: 'ntfs', total_bytes: 931 * GB, free_bytes: 88 * GB, removable: true, read_only: false, kind: 'hdd', is_system: false, display_name: 'OLD-BACKUP-2014', connection: { bus: 'USB', internal: false, link_bps: 480e6, max_bps: 5e9, solid_state: false, slow: true, note: 'Connected at USB 2.0 speed (480 Mb/s), so copies top out around 40 MB/s. The drive supports 5 Gb/s: try a different cable or port.' }, master: null, source: { last_used: now - 86400 * 400 } },
    { name: 'SD CARD', mount_point: '/Volumes/SD CARD', file_system: 'vfat', total_bytes: 59 * GB, free_bytes: 12 * GB, removable: true, read_only: false, kind: 'unknown', is_system: false, display_name: 'SD CARD', master: null, source: null },
  ];

  let nextId = 100;
  const unit = (o) => ({
    id: nextId++, key: { source_id: o.src || 's1', dir: o.dir, loose_cat: null }, kind: o.kind, source_label: o.label || 'OLD-BACKUP-2014',
    name: o.name, file_count: o.files, bytes: o.bytes, breakdown: o.breakdown, sensitive_files: o.sens || 0, sensitive_reason: o.sensReason || null,
    suggestion: o.sug, reason: o.reason, decision: o.decision || null, status: o.status || 'pending', children_dirs: [], parent: o.parent || null,
    excluded_count: 0, files_done: o.done || 0, bytes_done: o.bdone || 0, duplicates: o.dups || 0, errors: 0,
  });
  const cat = (id, files, bytes) => ({ id, files, bytes });
  const units = [
    unit({ dir: 'Users/Mom/Pictures/Vacation 2013', name: 'Vacation 2013', kind: 'homogeneous', files: 1284, bytes: 6.2 * GB, breakdown: [cat('photos', 1240, 5.1 * GB), cat('videos', 44, 1.1 * GB)], sug: { action: { type: 'by_type', routes: [{ cat: 'photos', action: { type: 'category', id: 'photos', date_mode: 'keep_folders' } }, { cat: 'videos', action: { type: 'category', id: 'videos', date_mode: 'keep_folders' } }] }, encrypt: 'plain' }, reason: '96% photos — belongs in Photos.' }),
    unit({ dir: 'Projects/my-website', name: 'my-website', kind: 'project', files: 412, bytes: 38 * MB, breakdown: [cat('code', 300, 12 * MB), cat('photos', 90, 22 * MB), cat('documents', 22, 4 * MB)], sens: 1, sensReason: 'Credentials or secrets', sug: { action: { type: 'category', id: 'projects', date_mode: 'keep_folders' }, encrypt: 'sensitive_only' }, reason: 'Looks like a project (build or version-control files found) — kept intact.' }),
    unit({ dir: 'Projects/my-website/node_modules', name: 'node_modules', kind: 'package', files: 84210, bytes: 610 * MB, breakdown: [cat('code', 80000, 580 * MB), cat('other', 4210, 30 * MB)], sug: { action: { type: 'zip' }, encrypt: 'plain' }, reason: 'Dependency/build folder with 84210 files — usually regenerable. Zipping keeps it in one fast-to-copy file.', parent: 101 }),
    unit({ dir: 'Users/Dad/.ssh', name: '.ssh', kind: 'sensitive', files: 6, bytes: 14000, breakdown: [cat('other', 6, 14000)], sens: 3, sensReason: 'SSH keys', sug: { action: { type: 'keep_structure' }, encrypt: 'all' }, reason: 'Contains ssh keys — suggested to keep together and encrypt.' }),
    unit({ dir: 'Users/Mom/Documents', name: 'Loose documents in Documents', kind: 'loose', files: 312, bytes: 420 * MB, breakdown: [cat('documents', 312, 420 * MB)], sens: 4, sensReason: 'Tax document', sug: { action: { type: 'category', id: 'documents', date_mode: 'keep_folders' }, encrypt: 'sensitive_only' }, reason: '100% documents — belongs in Documents.' }),
    unit({ dir: 'Backups.backupdb', name: 'Backups.backupdb', kind: 'system_backup', files: 220000, bytes: 410 * GB, breakdown: [cat('other', 220000, 410 * GB)], sensReason: 'System backup', sug: { action: { type: 'category', id: 'system_backups', date_mode: 'keep_folders' }, encrypt: 'plain' }, reason: 'System backup set — kept exactly as found so it stays restorable.' }),
    unit({ dir: 'Alaska Pictures', name: 'Alaska Pictures', kind: 'media', src: 's2', label: 'SD CARD', files: 2210, bytes: 31 * GB, breakdown: [cat('photos', 2000, 18 * GB), cat('videos', 210, 13 * GB)], sug: { action: { type: 'by_type', routes: [{ cat: 'photos', action: { type: 'category', id: 'photos', date_mode: 'keep_folders' } }, { cat: 'videos', action: { type: 'category', id: 'videos', date_mode: 'keep_folders' } }] }, encrypt: 'plain' }, reason: 'Contains photos and videos — each type goes to its own category.' }),
    unit({ dir: 'Music/iTunes', name: 'iTunes', kind: 'homogeneous', files: 8102, bytes: 52 * GB, breakdown: [cat('music', 8000, 51 * GB), cat('other', 102, 1 * GB)], sug: { action: { type: 'category', id: 'music', date_mode: 'keep_folders' }, encrypt: 'plain' }, reason: '98% music — belongs in Music.', status: 'copying', decision: { action: { type: 'category', id: 'music', date_mode: 'keep_folders' }, encrypt: 'plain' }, done: 3120, bdone: 19 * GB, dups: 210 }),
    unit({ dir: 'Movies', name: 'Movies', kind: 'homogeneous', files: 64, bytes: 120 * GB, breakdown: [cat('videos', 64, 120 * GB)], sug: { action: { type: 'category', id: 'videos', date_mode: 'year_month' }, encrypt: 'plain' }, reason: '100% videos — belongs in Videos.', status: 'queued', decision: { action: { type: 'category', id: 'videos', date_mode: 'year_month' }, encrypt: 'plain' } }),
    unit({ dir: 'Scans', name: 'Scans', kind: 'homogeneous', files: 220, bytes: 2 * GB, breakdown: [cat('documents', 220, 2 * GB)], sug: { action: { type: 'category', id: 'documents', date_mode: 'keep_folders' }, encrypt: 'plain' }, reason: '100% documents.', status: 'done', decision: { action: { type: 'category', id: 'documents', date_mode: 'keep_folders' }, encrypt: 'plain' }, done: 220, bdone: 2 * GB, dups: 31 }),
  ];
  units[2].parent = units[1].id;

  let master = {
    root: '/Volumes/Master 4TB/Backup Master', label: 'Master 4TB', master_id: 'cc0ec8fafd6b9ce8', created: now - 86400 * 30,
    total_bytes: 3726 * GB, free_bytes: 3100 * GB, file_system: 'exfat', drive_name: 'Master 4TB', encryption_enabled: true, unlocked: false,
    catalog: { files: 48210, bytes: 610 * GB, origins: 9120, archives: 14 }, known_sources: [{ source_id: 'x', label: 'Laptop 2011' }], max_file_size: null,
  };
  let run = { status: 'running', dry_run: false, elapsed_secs: 1260, bytes_total: 0, bytes_done: 0, files_total: 0, units_done: 1, units_total: 3,
    speed_bps: 142 * MB, eta_secs: 0, threads: 1, current: [{ name: '07 Bohemian Rhapsody.m4a', size: 9 * MB, done: 4 * MB }],
    totals: { files_copied: 3101, bytes_copied: 19 * GB, duplicates: 241, duplicate_bytes: 1.3 * GB, already_consolidated: 0, zipped_folders: 0, encrypted_items: 0, skipped_files: 12, errors: 2 },
    session_dir: '/Volumes/Master 4TB/Backup Master/.gecko/sessions/x' };
  const notices = [];

  function snapshot() {
    const pending = units.filter((u) => u.status === 'pending');
    const queue = units.filter((u) => u.status === 'queued' || u.status === 'copying');
    const finished = units.filter((u) => ['done', 'skipped', 'failed'].includes(u.status));
    const decided = units.filter((u) => u.decision);
    run.bytes_total = decided.reduce((a, u) => a + u.bytes, 0);
    run.bytes_done = decided.reduce((a, u) => a + u.bytes_done, 0);
    run.eta_secs = Math.round((run.bytes_total - run.bytes_done) / run.speed_bps);
    return {
      rev, master,
      sources: [
        { id: 's1', label: 'OLD-BACKUP-2014', root: '/Volumes/OLD-BACKUP-2014', total_bytes: 931 * GB, free_bytes: 88 * GB, used_bytes: 843 * GB, file_system: 'ntfs', status: 'ready', progress: { files: 0, bytes: 0, dirs: 0, current: '' }, files: 412300, bytes: 612 * GB, skipped: null, scan_errors: 3, previous_marker: { first_seen: now - 86400 * 400, last_used: now - 86400 * 400, masters: [{}] }, units: 9, pending: pending.filter((u) => u.key.source_id === 's1').length },
        { id: 's2', label: 'SD CARD', root: '/Volumes/SD CARD', total_bytes: 59 * GB, free_bytes: 12 * GB, used_bytes: 47 * GB, file_system: 'vfat', status: 'scanning', progress: { files: 1840, bytes: 22 * GB, dirs: 12, current: 'DCIM/100CANON/Summer_Trip_To_Grandmas_House_2019_Unsorted_Originals/IMG_20190714_153022_HDR_PORTRAIT.JPG' }, files: 1840, bytes: 22 * GB, skipped: null, scan_errors: 0, previous_marker: null, units: 1, pending: 1 },
      ],
      pending, pending_total: pending.length, queue, queue_total: queue.length, finished, finished_total: finished.length,
      estimate: { selected_bytes: 640 * GB, needed_min: 2400 * GB, needed_max: 3400 * GB, possible_duplicate_bytes: 1000 * GB, known_duplicate_bytes: 1.3 * GB, already_consolidated_bytes: 0, available_bytes: 3099 * GB, reserve_bytes: 1 * GB, status: 'warning',
        message: 'May not fit: 2.3 TB is certainly new, but 1000.0 GB more could be duplicates. Run "Analyze duplicates" for an exact answer.', exact: false, analyzing: false },
      run, notices: notices.splice(0), errors: [{ source: 'OLD-BACKUP-2014', path: 'Users/Mom/AppData/locked.db', message: 'Permission denied (os error 13)', ts: now }],
      resume: null,
    };
  }

  setInterval(() => {
    if (run.status !== 'running') return;
    const u = units.find((x) => x.status === 'copying');
    if (u) {
      u.bytes_done = Math.min(u.bytes, u.bytes_done + run.speed_bps * 0.5);
      u.files_done = Math.min(u.file_count, u.files_done + 7);
      run.current[0].done = (run.current[0].done + 2 * MB) % run.current[0].size;
      run.totals.bytes_copied += run.speed_bps * 0.5;
      run.totals.files_copied += 7;
      run.elapsed_secs += 0.5;
      bump();
    }
  }, 500);

  const handlers = {
    app_info: () => ({ name: 'Gecko Backup Consolidator', version: '0.1.0', repository: 'https://github.com/nberryman/gecko-backup-consolidator', os: 'preview', arch: 'browser', settings_path: '(preview)', licenses: [{ name: 'Tauri', license: 'MIT OR Apache-2.0' }, { name: 'BLAKE3', license: 'CC0-1.0 OR Apache-2.0' }] }),
    get_settings: () => settings,
    default_settings: () => JSON.parse(xhr.responseText),
    save_settings: ({ settings: s }) => { settings = s; return s; },
    list_drives: () => drives,
    snapshot,
    inspect_master: ({ path }) => ({ chosen: path, root: `${path}/Backup Master`, initialized: false, info: null, space: { total_bytes: 3726 * GB, free_bytes: 3100 * GB, file_system: 'exfat', drive_name: 'Master 4TB', is_system: path === '/' }, is_system_drive: path === '/', blocked_reason: path === '/' ? 'This location is on the drive that runs your operating system (or holds your home folder). Choose an external or secondary drive, or enable "Allow system drive as master" in Settings if you really mean it.' : null, existing_entries: 12, encryption_enabled: false, has_unfinished_session: false }),
    open_master: () => ({}),
    decide: ({ unitId, decision, similar }) => { const u = units.find((x) => x.id === unitId); u.decision = decision; u.status = 'queued'; bump(); return 1; },
    accept_suggestions: ({ unitIds }) => { let n = 0; for (const u of units) if (u.status === 'pending' && (!unitIds.length || unitIds.includes(u.id))) { u.decision = u.suggestion; u.status = 'queued'; n++; } bump(); return n; },
    undecide: ({ unitId }) => { const u = units.find((x) => x.id === unitId); u.decision = null; u.status = 'pending'; bump(); },
    unit_files: ({ filter, category }) => {
      const all = [{ rel: 'Users/Mom/Pictures/Vacation 2013/IMG_0001.jpg', size: 4.1 * MB, mtime: now - 86400 * 4000, category: 'photos', sensitive: false, excluded: false }, { rel: 'Users/Mom/Pictures/Vacation 2013/IMG_0001.thm', size: 9000, mtime: now - 86400 * 4000, category: 'photos', sensitive: false, excluded: false }, { rel: 'Users/Mom/Pictures/Vacation 2013/MVI_0002.mp4', size: 80 * MB, mtime: now - 86400 * 4000, category: 'videos', sensitive: false, excluded: true }];
      const rows = all.filter((r) => (!category || r.category === category) && r.rel.toLowerCase().includes((filter || '').toLowerCase()));
      const ext = (r) => r.rel.split('.').pop();
      const exts = [...new Set(rows.map(ext))].map((e) => ({ ext: e, files: rows.filter((r) => ext(r) === e).length, bytes: rows.filter((r) => ext(r) === e).reduce((a, r) => a + r.size, 0) }));
      return { total: rows.length, excluded: rows.filter((r) => r.excluded).length, rows, extensions: exts };
    },
    set_matching_excluded: () => 0,
    set_files_excluded: () => null,
    pause: () => { run.status = 'paused'; bump(); },
    resume: () => { run.status = 'running'; bump(); },
    finish: () => { run.status = 'done'; bump(); },
    cancel: () => { run.status = 'cancelled'; bump(); },
    start: ({ dryRun }) => { run.status = 'running'; run.dry_run = dryRun; bump(); },
    set_passphrase: ({ passphrase }) => { if (passphrase.length < 10) throw 'Passphrase too weak: use at least 10 characters'; master = { ...master, unlocked: true }; bump(); },
    lock_encryption: () => { master = { ...master, unlocked: false }; bump(); },
    sessions: () => [{ dir: 'x', session_id: 'abcdef1234', started: now - 3600, updated: now, status: 'running', dry_run: false, sources: ['OLD-BACKUP-2014', 'SD CARD'] }, { dir: 'y', session_id: '99887766', started: now - 86400 * 30, updated: now - 86400 * 30, status: 'completed', dry_run: false, sources: ['Laptop 2011'] }],
    session_duplicates: () => ({ total: 2, total_bytes: 8.2 * MB, rows: [
      { source: 'SD CARD', path: 'DCIM/100CANON/IMG_0001.JPG', size: 4.1 * MB, hash: '9f2c4be1a7d03e55c1f0aa21b6e98d4c7b1e0f2a3c4d5e6f708192a3b4c5d6e7', kept_at: 'Photos/Vacation 2013/IMG_0001.jpg', first_source: 'OLD-BACKUP-2014', first_path: 'Users/Mom/Pictures/Vacation 2013/IMG_0001.jpg', ts: now - 600 },
      { source: 'SD CARD', path: 'DCIM/100CANON/IMG_0002.JPG', size: 4.1 * MB, hash: null, kept_at: 'Photos/Vacation 2013/IMG_0002.jpg', first_source: null, first_path: null, ts: now - 590 }] }),
    report_summary: () => ({ session_id: 'abcdef1234', sources: [{ label: 'OLD-BACKUP-2014', copied: 3101, copied_bytes: 19 * GB, duplicates: 241, already: 0, zipped: 0, skipped: 12, errors: 2 }] }),
  };

  window.__TAURI__ = {
    core: {
      invoke: (cmd, args) => new Promise((resolve, reject) => {
        setTimeout(() => {
          try {
            const h = handlers[cmd];
            resolve(h ? h(args || {}) : null);
          } catch (e) { reject(e); }
        }, 30);
      }),
    },
    event: { listen: (ev, cb) => { (listeners[ev] = listeners[ev] || []).push(cb); return Promise.resolve(() => {}); } },
    dialog: { open: async () => prompt('Path (preview):', '/Volumes/OLD-BACKUP-2014'), save: async () => '/tmp/report.html' },
  };
})();
