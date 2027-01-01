// Find Duplicates: pick a folder, choose which copy of each set to keep, and move the rest to the
// Recycle Bin. The Windows page for FindDuplicatesTool in FileTools.swift; the work is in
// crates/tools-files/src/duplicates.rs.
import { h, replace, button, panel, progressBar, infoBar, confirmDialog, toast, invoke, reveal, plural, formatBytes, css } from '../kit.js';
import { folderCard } from './folder-card.js';

css(`
.find-duplicates-list { display: flex; flex-direction: column; max-height: 460px; overflow-y: auto; margin: 12px -8px 0; }
.find-duplicates-set { padding: 8px; }
.find-duplicates-set + .find-duplicates-set { border-top: 1px solid var(--divider); }
.find-duplicates-file { display: flex; align-items: center; gap: 10px; min-height: 32px; padding: 0 4px 0 8px; border-radius: var(--radius); }
.find-duplicates-file:hover { background: var(--subtle-hover); }
.find-duplicates-file label { display: flex; align-items: center; gap: 10px; flex: 1; min-width: 0; align-self: stretch; }
.find-duplicates-file input { width: 16px; height: 16px; margin: 0; flex: none; accent-color: var(--accent); }
`);

const SHOWN_SETS = 200;

export default function findDuplicates(root, api) {
  // `kept` is the file to keep in each set; `removed` is what the last move took, for Put back.
  const state = { folder: null, call: null, trashing: false, count: 0, fraction: null, groups: [], kept: new Map(), scanned: false, message: '', removed: [], shown: SHOWN_SETS };

  const picker = folderCard(root, { placeholder: 'Choose a folder to scan (subfolders included)', onPick: (path) => { state.folder = path; reset(); paint(); } });
  const actionRow = h('div.row', { style: { minHeight: '40px' } });
  const status = h('div.caption.num');
  const bar = progressBar();
  const noticeHost = h('div');
  const resultsHost = h('div.col', { style: { gap: '12px' } });
  root.append(picker.el, actionRow, noticeHost, resultsHost);

  function reset() {
    Object.assign(state, { groups: [], kept: new Map(), scanned: false, message: '', removed: [], shown: SHOWN_SETS });
    paintNotice();
    paintResults();
  }

  api.on('scanned', ({ count }) => { state.count = count; paintStatus(); });

  async function scan() {
    if (!state.folder || state.call || state.trashing) return;
    reset();
    Object.assign(state, { count: 0, fraction: null });
    state.call = api.call('scan', { folder: state.folder }, { onProgress: (fraction) => { state.fraction = fraction; paintStatus(); } });
    picker.lock(true);
    paint();
    try {
      const result = await state.call;
      state.groups = result.groups;
      state.kept = new Map(result.groups.map((g) => [g.id, g.keep]));
      state.scanned = true;
    } catch (e) {
      if (!e.cancelled) toast(e.message, { kind: 'error' });
    }
    state.call = null;
    picker.lock(false);
    paint();
    paintResults();
  }

  const cancel = () => state.call?.cancel();

  const extras = () => state.groups.flatMap((g) => g.files.filter((f) => f.path !== state.kept.get(g.id)).map((f) => ({ ...f, size: g.size })));

  async function moveExtras() {
    if (state.call || state.trashing) return;
    const going = extras();
    if (!going.length) return;
    const bytes = going.reduce((sum, f) => sum + f.size, 0);
    const ok = await confirmDialog({
      title: `Move ${plural(going.length, 'file')} to the Recycle Bin?`,
      body: h('div.col',
        h('div', `The selected copy in each set stays. This frees ${formatBytes(bytes)} once the Recycle Bin is emptied.`),
        h('div.selectable.caption', { style: { maxHeight: '220px', overflowY: 'auto' } }, going.slice(0, 500).map((f) => h('div.clip', { title: f.path }, f.display)), going.length > 500 && h('div', `…and ${going.length - 500} more`))),
      confirm: 'Move to Recycle Bin',
    });
    if (!ok) return;
    state.trashing = true;
    picker.lock(true);
    paint();
    try {
      const result = await api.call('trash', { groups: state.groups.map((g) => ({ keep: state.kept.get(g.id), files: g.files.map((f) => f.path) })) });
      Object.assign(state, { groups: [], kept: new Map(), scanned: false, message: result.message, removed: result.paths });
      // Files left this way aren't a save: Ctrl+Z mustn't reach past it to an older one.
      if (result.paths.length) api.recordSave([], true);
    } catch (e) {
      toast(e.message, { kind: 'error' });
    }
    state.trashing = false;
    picker.lock(false);
    paint();
    paintNotice();
    paintResults();
  }

  async function putBack() {
    const back = await invoke('restore', { paths: state.removed });
    state.message = back.length === state.removed.length ? `Put ${plural(back.length, 'file')} back.` : `Put ${plural(back.length, 'file')} back. The rest are still in the Recycle Bin.`;
    state.removed = [];
    paintNotice();
  }

  function paintStatus() {
    bar.set(state.fraction);
    status.textContent = state.trashing ? 'Moving to the Recycle Bin…' : `Checked ${plural(state.count, 'file')}…`;
  }

  function paint() {
    if (state.call || state.trashing) {
      paintStatus();
      replace(actionRow, h('div.col.grow', { style: { gap: '6px' } }, bar.el, status), state.call && button('Cancel', { title: 'Esc', onClick: cancel }));
    } else {
      replace(actionRow, h('div.grow'), button('Find duplicates', { accent: !state.groups.length, large: true, title: state.groups.length ? undefined : 'Ctrl+Enter', disabled: !state.folder, onClick: scan }));
    }
  }

  function paintNotice() {
    replace(noticeHost,
      state.message && infoBar(state.removed.length ? 'success' : 'info', '', state.message, state.removed.length && button('Put back', { icon: 'ui.undo', onClick: putBack })),
      !state.message && state.scanned && !state.groups.length && infoBar('success', '', 'No duplicates found.'));
  }

  function setView(group) {
    const name = `find-duplicates-${group.id}`;
    return h('div.find-duplicates-set', { role: 'radiogroup', 'aria-label': `${group.files.length} copies, ${group.size_text} each` },
      h('div.caption', `${plural(group.files.length, 'copy', 'copies')} · ${group.size_text} each`),
      group.files.map((file) => h('div.find-duplicates-file',
        h('label', { title: file.path },
          h('input', { type: 'radio', name, checked: state.kept.get(group.id) === file.path, onchange: () => state.kept.set(group.id, file.path) }),
          h('span.clip.grow', file.display)),
        button('', { icon: 'ui.folder-open', subtle: true, small: true, title: 'Show in File Explorer', onClick: () => reveal(file.path) }))));
  }

  function paintResults() {
    paintNotice();
    if (!state.groups.length) { replace(resultsHost); return; }
    const wasted = state.groups.reduce((sum, g) => sum + g.size * (g.files.length - 1), 0);
    replace(resultsHost,
      panel(`${plural(state.groups.length, 'set')} of duplicates · ${formatBytes(wasted)} reclaimable`,
        h('div.caption', 'The selected file in each set is kept. Everything else moves to the Recycle Bin, so you can put it back.'),
        h('div.find-duplicates-list', state.groups.slice(0, state.shown).map(setView),
          state.groups.length > state.shown && button(`Show ${Math.min(SHOWN_SETS, state.groups.length - state.shown)} more sets`, { subtle: true, onClick: () => { state.shown += SHOWN_SETS; paintResults(); } }))),
      h('div.row', h('div.grow'), button('Move extras to Recycle Bin', { icon: 'ui.trash', accent: true, large: true, onClick: moveExtras })));
  }

  api.primary = () => { if (!state.groups.length) scan(); }; // Ctrl+Enter never moves files
  api.escape = cancel;
  paint();
  if (api.files.length) {
    invoke('expand_files', { paths: api.files, accepts: ['folder'] }).then(([folder]) => {
      if (folder) { state.folder = folder; picker.set(folder); paint(); }
    });
  }
}
