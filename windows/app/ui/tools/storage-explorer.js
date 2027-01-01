// Storage explorer: what takes up space. The page for StorageExplorerTool (SystemTools.swift).
import { h, replace, button, icon, fileIcon, setting, formatBytes, reveal, pickFolder, infoBar, onDrop, openUrl, toast, css } from '../kit.js';
import { section, working, meter, oops, ask, refreshButton } from './_system.js';

css(`
.storage-explorer-size { width: 80px; text-align: right; }
.storage-explorer-name { font: inherit; color: var(--text); background: none; border: 0; padding: 0; max-width: 100%; text-align: left; }
button.storage-explorer-name:hover { text-decoration: underline; }
`);

export default function storageExplorer(root, api) {
  const host = section();
  root.append(host);
  let folder = api.files[0] || '';
  const history = [];
  let listing = null, running = null;
  const status = h('span.dim.num', { role: 'status' });

  api.on('progress', ({ done, of, files }, call) => {
    if (running && call === running.id) status.textContent = `${done} of ${of} items · ${files.toLocaleString()} files`;
  });

  async function scan(refresh = false) {
    running?.cancel();
    const mine = api.call('scan', { path: folder, refresh });
    running = mine;
    status.textContent = '';
    paint();
    try {
      const found = await mine;
      if (running !== mine) return;
      listing = found;
      folder = found.path;
      running = null;
      paint();
    } catch (e) {
      if (running !== mine) return;
      running = null;
      oops(e);
      // Back to where the last good scan was.
      if (listing) folder = listing.path;
      paint();
    }
  }

  function open(path) {
    if (listing && path !== listing.path) history.push(listing.path);
    folder = path;
    listing = null;
    scan();
  }

  function back() {
    if (!history.length) return;
    folder = history.pop();
    listing = null;
    scan();
  }

  async function choose() {
    const picked = await pickFolder('Choose a folder');
    if (picked) open(picked);
  }

  async function trash(entry) {
    const what = entry.is_folder ? 'folder' : 'file';
    if (!await ask(`Move “${entry.name}” to the Recycle Bin?`, `This ${what} takes up ${formatBytes(entry.size)}. You can restore it from the Recycle Bin.`, 'Move to Recycle Bin')) return;
    try {
      await api.call('trash', { path: entry.path });
      // Files left this way aren't a save: Ctrl+Z mustn't reach past it to an older one.
      api.recordSave([], true);
      toast(`Moved ${entry.name} to the Recycle Bin.`, { kind: 'success' });
      scan(true);
    } catch (e) { oops(e); }
  }

  function row(entry) {
    const share = entry.size / Math.max(1, listing.total);
    const name = entry.is_folder
      ? h('button.storage-explorer-name.clip', { type: 'button', onclick: () => open(entry.path) }, entry.name)
      : h('div.clip', entry.name);
    return h('div.setting.compact.sys-row', fileIcon(entry.path, entry.is_folder ? 'ui.folder' : entry.is_link ? 'ui.link' : 'ui.document'),
      h('div.what', { title: entry.path }, name, entry.is_link && h('div.caption', 'Link to another folder, not counted')),
      meter(share, { width: '120px', label: `${entry.name}, share of this folder` }),
      h('span.num.storage-explorer-size', formatBytes(entry.size)),
      h('div.row', { style: { gap: '2px' } },
        button('', { icon: 'ui.folder-open', subtle: true, title: 'Show in File Explorer', onClick: () => reveal(entry.path) }),
        button('', { icon: 'ui.trash', subtle: true, title: 'Move to Recycle Bin', onClick: () => trash(entry) }),
        entry.is_folder ? button('', { icon: 'ui.chevron-right', subtle: true, title: `Open ${entry.name}`, onClick: () => open(entry.path) }) : h('span', { style: { width: '32px' } })));
  }

  function paint() {
    const disk = listing?.disk;
    const head = h('div.rows',
      setting({ title: 'Folder', caption: folder || 'Your user folder', icon: 'ui.folder-open' }, button('Choose…', { onClick: choose })),
      disk && h('div.setting.tall',
        h('div.row', h('span.strong.grow', `Drive: ${formatBytes(disk.free)} free of ${formatBytes(disk.total)}`),
          button('Storage settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:storagesense') })),
        meter(1 - disk.free / disk.total, { label: 'Used space' })));
    const toolbar = h('div.group-head',
      history.length > 0 && button('Back', { icon: 'ui.back', title: 'Alt+Left', onClick: back }),
      h('span.grow.clip', listing ? `Largest items in ${listing.name}` : ''),
      running ? [status, button('Cancel', { onClick: () => running?.cancel() })] : refreshButton(() => scan(true)));
    let body;
    if (!listing) body = running ? working('Measuring…') : infoBar('info', '', 'Nothing was measured. Choose a folder, or press Refresh.');
    else if (!listing.entries.length) body = h('div.note', 'This folder is empty.');
    else {
      body = [h('div.sys-list', listing.entries.map(row)),
        listing.more.items > 0 && h('div.note', `${listing.more.items.toLocaleString()} smaller items, ${formatBytes(listing.more.size)} together`),
        h('div.caption', { style: { marginTop: '8px' } }, `${formatBytes(listing.total)} on disk in ${listing.files.toLocaleString()} files. Folders Windows won’t let you open aren’t counted.`)];
    }
    replace(host, head, toolbar, body);
  }

  const alt = (e) => { if (e.altKey && e.key === 'ArrowLeft' && history.length) { e.preventDefault(); e.stopPropagation(); back(); } };
  addEventListener('keydown', alt, true);
  const undrop = onDrop(root.closest('.page') || root, ([path]) => open(path));
  api.escape = () => running?.cancel();
  scan();
  return () => { removeEventListener('keydown', alt, true); undrop(); };
}
