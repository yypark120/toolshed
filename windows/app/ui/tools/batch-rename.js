// Batch Rename: the standard file page, plus the old → new list the Mac shows under the options
// (BatchRenameTool in FileTools.swift) and a question before the files are renamed.
import { h, icon, replace, button, panel, confirmDialog, plural, css } from '../kit.js';
import filesTool from '../files-tool.js';

css(`
.batch-rename-row { display: grid; grid-template-columns: minmax(0, 1fr) 16px minmax(0, 1fr); gap: 10px; align-items: center; min-height: 28px; }
.batch-rename-list { max-height: 360px; overflow-y: auto; }
`);

// The Mac lists every rename; past this many, a button shows the rest.
const SHOWN = 500;

export default function batchRename(root, api, ui) {
  const state = { preview: null, all: false, seq: 0 };
  let page = null;

  page = filesTool(root, api, ui, { onOptions: () => refresh(), onFiles: () => refresh() });
  const host = h('div');
  page.slot.append(host);

  async function refresh() {
    if (!page) return; // the file page paints once while it is still being built
    const seq = ++state.seq;
    const files = page.state.files;
    if (!files.length) { state.preview = null; paint(); return; }
    try {
      const preview = await api.call('preview', { files, options: page.options.values });
      if (seq !== state.seq) return;
      state.preview = preview;
    } catch {
      if (seq !== state.seq) return;
      state.preview = null;
    }
    paint();
  }

  function row(entry) {
    return h('div',
      h('div.batch-rename-row',
        h('span.clip.dim', { title: entry.from }, entry.from), icon('ui.arrow-right', 12),
        h(`span.clip${entry.error ? '.bad' : entry.changed ? '' : '.dim'}`, { title: entry.to }, entry.to)),
      entry.error && h('div.caption.bad', entry.error));
  }

  function paint() {
    const preview = state.preview;
    if (!preview) { replace(host); return; }
    const rows = state.all ? preview.rows : preview.rows.slice(0, SHOWN);
    replace(host, panel('Preview',
      h('div.batch-rename-list.selectable', rows.map(row)),
      preview.rows.length > SHOWN && button(state.all ? 'Show fewer' : `…and ${preview.rows.length - SHOWN} more`, { subtle: true, small: true, onClick: () => { state.all = !state.all; paint(); } })));
  }

  // Renaming changes the files themselves, so ask first. The standard page has no hook for that:
  // this catches its action button on the way down.
  let asking = false;
  async function guardedRun() {
    if (asking || page.state.running || !page.state.files.length) return;
    asking = true;
    await refresh();
    const changes = state.preview?.rows.filter((r) => r.changed && !r.error) ?? [];
    const ok = changes.length > 0 && await confirmDialog({
      title: `Rename ${plural(changes.length, 'item')}?`,
      body: h('div.col',
        h('div', 'These are renamed where they are.'),
        h('div.caption.selectable', { style: { maxHeight: '220px', overflowY: 'auto' } }, changes.slice(0, 200).map((r) => h('div.clip', `${r.from} → ${r.to}`)), changes.length > 200 && h('div', `…and ${changes.length - 200} more`))),
      confirm: 'Rename',
    });
    asking = false;
    // With nothing to change (or only errors), let the page run and report it per file.
    if (ok || !changes.length) page.run();
  }
  root.addEventListener('click', (e) => {
    const main = e.target.closest?.('.btn.accent');
    if (!main || !root.contains(main)) return;
    e.stopPropagation();
    e.preventDefault();
    guardedRun();
  }, true);
  api.primary = guardedRun;
  refresh();
}
