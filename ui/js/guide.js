// In-app documentation: a replayable step-by-step tour and a full reference guide.

import { modal, $ } from './lib.js';

const STEPS = [
  {
    title: 'Welcome to Gecko',
    body: `<p>Gecko gathers the files scattered across your old backup drives onto <b>one master drive</b>,
      skipping duplicates and sorting everything into tidy folders.</p>
      <p><b>Your data is safe:</b></p>
      <ul>
        <li>Source drives are only ever <b>read</b>. The only things written to a source are a tiny
          <code>Gecko-Source-Info.json</code> note so the drive can be recognised later, and after a run a
          <code>Gecko-Duplicates-….csv</code> listing its files that were already on the master. Both can be
          turned off, and neither ever replaces an existing file.</li>
        <li>Nothing on the master is ever overwritten or deleted. New files are written under a temporary
          name and moved into place only when complete and verified.</li>
        <li>If the app or computer crashes, you can resume exactly where you left off.</li>
      </ul>`,
  },
  {
    title: '1 · Choose the master',
    body: `<p>Plug in the drive that will become your new <b>Master Backup</b> and pick it under
      <b>Detected drives → Use as master</b> (or choose any folder on it).</p>
      <p>Gecko shows a reminder that data will be stored there. Existing files stay untouched, but make sure
      you have what you need off that drive and that it is the drive you mean.</p>
      <p>Drives that run your operating system are blocked as masters by default.</p>`,
  },
  {
    title: '2 · Add your old drives',
    body: `<p>Plug in each old backup drive, memory card or folder and click <b>Add as source</b>.
      You can add as many as you like, at any time — even while copying is underway.</p>
      <p>Each source is scanned in the background. Gecko groups what it finds: a folder full of photos,
      a software project, a <code>node_modules</code> folder with 80,000 tiny files, loose documents, and so on.</p>`,
  },
  {
    title: '3 · Answer questions — or don’t',
    body: `<p>For each group, Gecko suggests a destination (for example <b>Photos → Alaska Pictures</b>)
      in the <b>Decisions</b> panel. Accept it, pick another folder, split it by file type, zip it, encrypt it
      or skip it.</p>
      <p>Answering never blocks anything: decided items go to the <b>Queue</b> and start copying while you
      keep answering. Use <b>Apply to similar</b> or <b>Accept all suggestions</b> to go fast, and
      <b>Choose files…</b> to leave out individual files.</p>`,
  },
  {
    title: '4 · Check the space',
    body: `<p>The <b>Space check</b> panel compares what you selected with the free space on the master.</p>
      <ul>
        <li><b>Green</b> — it fits even if nothing is a duplicate.</li>
        <li><b>Amber</b> — it fits only if enough files are duplicates. Click <b>Analyze duplicates</b> to know for sure.</li>
        <li><b>Red</b> — even the files that are certainly new will not fit. Skip some items or use a bigger master.</li>
      </ul>`,
  },
  {
    title: '5 · Encrypt sensitive data',
    body: `<p>Gecko spots things like SSH keys, password databases, tax documents and system backups, and
      offers to store them as <b>AES-256 encrypted zip files</b> that open in 7-Zip, WinZip, Keka or PeaZip.</p>
      <p>You set one passphrase per master. It is never stored anywhere — <b>if you forget it, the encrypted
      files cannot be recovered</b>. Write it down somewhere safe.</p>`,
  },
  {
    title: '6 · Start, pause, resume',
    body: `<p>Press <b>Start</b> to copy, or <b>Dry run</b> to see exactly what would happen without writing anything.
      You can <b>Pause</b>, <b>Resume</b> or <b>Stop</b> at any time.</p>
      <p>Every copy is hashed (BLAKE3) and, by default, read back to verify it. Every session is logged on the
      master, so <b>History</b> can always tell you which drive a file came from and export HTML/CSV reports.</p>
      <p>You can replay this tour any time from <b>Guide</b>.</p>`,
  },
];

export function openTour(onDone) {
  let i = 0;
  const m = modal({
    title: 'How to use Gecko',
    body: '<div id="tour"></div>',
    dismissable: true,
    buttons: [
      { label: 'Full guide', cls: 'ghost', close: false, onClick: () => { m.close(); openGuide(); } },
      { label: 'Back', id: 'tour-back', close: false, onClick: () => { if (i > 0) { i--; render(); } } },
      {
        label: 'Next', id: 'tour-next', cls: 'primary', close: false,
        onClick: () => {
          if (i < STEPS.length - 1) { i++; render(); } else { m.close(true); }
        },
      },
    ],
  });
  function render() {
    const s = STEPS[i];
    $('#tour', m.el).innerHTML = `<div class="guide-step">
        <div class="guide-num">${i === 0 ? '🦎' : i}</div>
        <div><h2>${s.title}</h2><div class="guide-doc">${s.body}</div></div>
      </div>
      <div class="guide-dots">${STEPS.map((_, k) => `<i class="${k === i ? 'on' : ''}"></i>`).join('')}</div>`;
    $('#tour-back', m.el).disabled = i === 0;
    $('#tour-next', m.el).textContent = i === STEPS.length - 1 ? 'Get started' : 'Next';
  }
  render();
  m.result.then(() => onDone && onDone());
  return m;
}

export function openGuide() {
  modal({
    title: 'Gecko guide',
    wide: true,
    buttons: [
      { label: 'Replay the tour', cls: 'ghost', close: true, onClick: () => setTimeout(() => openTour(), 0) },
      { label: 'Close', cls: 'primary' },
    ],
    body: `<div class="guide-doc">
<h2>What Gecko does</h2>
<p>Gecko Backup Consolidator copies everything from many old backup drives onto a single <b>master</b>,
stores each unique file once (comparing contents by BLAKE3 hash, not just names), and organizes the result.
It never modifies or deletes anything on your sources and never overwrites anything on the master.</p>

<h2>Typical workflow</h2>
<ol>
  <li><b>Choose a master</b> — an empty or spare drive is ideal. Gecko creates a <code>Backup Master</code> folder on it
    (rename or disable this in Settings → General).</li>
  <li><b>Add sources</b> — drives, memory cards, or any folders. Scanning happens in the background.</li>
  <li><b>Decide</b> — accept or change suggestions in the Decisions panel. Decided items join the queue immediately.</li>
  <li><b>Start</b> (or <b>Dry run</b> first). Watch progress, pause or stop at any time.</li>
  <li><b>Review</b> — History shows every session; export reports as HTML or CSV.</li>
</ol>

<h2>How the master is organized</h2>
<div class="tree">Backup Master/
├─ Photos/Alaska Pictures/IMG_0001.jpg   ← named after the source folder, or by date (optional)
├─ Videos/Alaska Pictures/clip.mov       ← videos from the same folder, split by type
├─ Music/  Audio/  Documents/  eBooks/  Design/  3D &amp; CAD/
├─ Projects/my-website/…                 ← software projects kept intact
│  └─ node_modules.zip                   ← dependency folders zipped (optional)
├─ Applications/  Games/  Archives &amp; Disk Images/  Email &amp; Contacts/  Fonts/  Data/  Code/
├─ System Backups/                       ← Time Machine, Windows Image Backup… kept as-is
├─ Drive Archives/&lt;drive name&gt;/…        ← mixed folders with their original structure
├─ Other/
├─ Gecko-Master-Info.json                ← "this is a Gecko master"
└─ .gecko/                               ← catalog, session history, crash-recovery data</div>
<p>Every folder name can be changed, categories can be disabled, and you can add your own categories with their
own file extensions in <b>Settings → Organization</b>. Any item can also be sent to a <b>custom folder</b>.</p>

<h2>How decisions work</h2>
<ul>
  <li><b>Same-type folders</b> (e.g. 95% photos) go to that category. Folders with a mix of HTML, JavaScript,
    images and a <code>package.json</code> are recognised as <b>projects</b> and kept together.</li>
  <li><b>Mixed folders</b> are split: loose files are grouped by type and subfolders are examined individually,
    down to a depth you can set. Below that depth they are kept as-is under <b>Drive Archives</b>.</li>
  <li><b>Dependency and cache folders</b> (<code>node_modules</code>, <code>target</code>, <code>.venv</code>…) and
    any folder with thousands of tiny files can be stored as one <b>zip</b> — dramatically faster than millions of copies.</li>
  <li><b>Apply to similar</b> uses your answer for every pending item of the same kind from the same drive.</li>
  <li><b>Choose files…</b> lets you exclude individual files. Global exclude patterns live in Settings.</li>
</ul>

<h2>Duplicates</h2>
<p>A file whose content already exists on the master is not copied again; instead its origin (drive and path) is
recorded in the catalog. Re-running Gecko on a drive it has seen before skips already-consolidated files without
even reading them. Files with the same name but different content are both kept (<code>name (2).ext</code>).</p>

<h2>Space check</h2>
<p>Because duplicates are common, a source larger than the free space may still fit. Gecko counts files whose size
is unique as certainly new, and files that share a size with another file as possible duplicates. <b>Analyze duplicates</b>
hashes those to give an exact answer (the hashes are reused during copying, so the time is not wasted).</p>

<h2>Encryption</h2>
<ul>
  <li>Choose <b>Encrypt everything</b> to store an item as one AES-256 zip, or <b>Sensitive files only</b> to encrypt just
    files that look sensitive (keys, password exports, tax/identity documents…).</li>
  <li>The passphrase is set once per master and never saved. Gecko keeps only a verifier so it can tell you if you mistype it.</li>
  <li>Open encrypted zips with 7-Zip (Windows/Linux), Keka (macOS), WinZip or PeaZip. macOS Archive Utility and Windows
    Explorer cannot open AES zips. File names inside a zip are visible; contents are not.</li>
</ul>

<h2>Speed tips</h2>
<ul>
  <li>Gecko detects SSDs and spinning disks. Spinning disks and SD cards are read sequentially (one stream) to avoid
    seeking; SSDs use several parallel workers. Override this in Settings → Performance.</li>
  <li>Turning off <b>Verify after copy</b> or <b>Flush each file</b> is faster but less safe.</li>
  <li>Zipping dependency folders often turns hours into minutes.</li>
</ul>

<h2>Crashes and power loss</h2>
<p>Each completed file is recorded in the catalog the moment it is in place. Unfinished copies live only in
<code>.gecko/tmp</code> and are cleaned up automatically. Reopen the master and Gecko offers to resume the interrupted
session with all your decisions intact.</p>

<h2>FAQ</h2>
<p><b>Can I delete my old drives afterwards?</b> Gecko does not delete anything for you. Check the History report,
spot-check the master, and keep the old drives until you are comfortable.</p>
<p><b>What is <code>.gecko</code>?</b> The catalog of everything on the master and where it came from. Keep it if you plan
to add more drives later; without it Gecko cannot recognise duplicates already on the master.</p>
<p><b>Which file systems work?</b> Anything your OS can mount: NTFS, exFAT, FAT32, APFS, HFS+, ext4, Btrfs, XFS, ZFS and more.
File names are made safe for the most restrictive system, and FAT32's 4 GB file limit is checked.</p>
<p><b>Does Gecko send any data anywhere?</b> No. The only network request is the optional update check, which asks
GitHub for the latest release number. It is off unless you enable it.</p>
</div>`,
  });
}
