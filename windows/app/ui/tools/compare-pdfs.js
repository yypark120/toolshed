// Compare PDFs: choose an older and a newer file, see every page of both side by side with the
// differences tinted on the newer. The Windows page for ComparePDFsTool (NewTools.swift); the work
// is in crates/tools-ocr/src/tools/compare_pdfs.rs.
import { h, replace, button, css, panel, setting, onDrop, pickFiles, invoke, fileUrl, baseName, plural, infoBar, toggleSwitch, progressBar, icon, announce, toast } from '../kit.js';

css(`
.compare-pdfs-page { padding: 12px 0; border-top: 1px solid var(--control-stroke); }
.compare-pdfs-page:first-child { border-top: 0; padding-top: 0; }
.compare-pdfs-pair { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; align-items: start; margin-top: 8px; }
.compare-pdfs-pair img { display: block; width: 100%; height: auto; background: #fff; border: 1px solid var(--control-stroke); }
.compare-pdfs-none { display: grid; place-items: center; min-height: 120px; background: var(--control-pressed); border: 1px solid var(--control-stroke); }
`);

export default function comparePdfs(root, api) {
  const state = { old: null, new: null, pages: null, onlyChanged: true, busy: null, error: '' };
  const files = h('div.rows');
  const actions = h('div.row', { style: { minHeight: '40px' } });
  const results = h('div');
  const drop = h('section.drop', h('div.big', icon('arrow.down.doc', 36)), h('div.strong', { style: { fontSize: '16px' } }, 'Choose two PDFs'),
    h('div.caption', 'Drop both here, or choose the older and newer one.'));
  root.append(drop, files, actions, results);

  /** The first PDF given fills the older slot, the next the newer. */
  async function take(paths) {
    if (state.busy) return;
    const pdfs = await invoke('expand_files', { paths, accepts: ['pdf'] });
    if (!pdfs.length) { if (paths.length) toast('This tool takes PDF files.', { kind: 'warning' }); return; }
    for (const path of pdfs) {
      if (!state.old) state.old = path; else state.new = path;
    }
    reset();
  }

  async function choose(slot) {
    const [path] = await pickFiles({ multiple: false, accepts: ['pdf'] });
    if (!path || state.busy) return;
    state[slot] = path;
    reset();
  }

  function reset() {
    state.pages = null;
    state.error = '';
    paint();
  }

  const row = (slot, title) => setting({ title, caption: state[slot] ? baseName(state[slot]) : 'No PDF chosen' },
    button(state[slot] ? 'Replace…' : 'Choose…', { disabled: !!state.busy, 'aria-label': `Choose the ${title.toLowerCase()} PDF`, onClick: () => choose(slot) }));

  function paintPages() {
    if (!state.pages) { replace(results, state.error && infoBar('error', 'The PDFs couldn’t be compared.', state.error)); return; }
    const changed = state.pages.filter((p) => p.changed).length;
    const only = toggleSwitch(state.onlyChanged, (on) => { state.onlyChanged = on; paintPages(); });
    const page = (path, label) => path
      ? h('img', { src: fileUrl(path), alt: label, loading: 'lazy', draggable: false })
      : h('div.compare-pdfs-none.dim', 'No such page');
    const shown = state.pages.map((p, i) => ({ ...p, number: i + 1 })).filter((p) => !state.onlyChanged || p.changed);
    replace(results,
      h('div.rows', setting({ title: `${changed} of ${plural(state.pages.length, 'page')} ${changed === 1 ? 'differs' : 'differ'}`, caption: 'Differences are tinted red on the newer page.' },
        h('label.row', h('span', 'Show changed pages only'), only.el))),
      panel('Older and newer',
        shown.length ? shown.map((p) => h('div.compare-pdfs-page',
          h('div.strong', `Page ${p.number}${p.changed ? '' : ' · same'}`),
          h('div.compare-pdfs-pair', page(p.old, `Older, page ${p.number}`), page(p.new, `Newer, page ${p.number}${p.changed ? ', with changes tinted' : ''}`))))
          : h('div.dim', 'The pages look the same.')));
  }

  function paint() {
    drop.hidden = !!(state.old || state.new);
    replace(files, row('old', 'Older'), row('new', 'Newer'));
    if (state.busy) {
      const bar = progressBar();
      state.bar = bar;
      replace(actions, h('div.col.grow', { style: { gap: '6px' } }, bar.el, h('div.caption', 'Comparing…')), button('Cancel', { title: 'Esc', onClick: () => state.busy?.cancel() }));
    } else {
      replace(actions,
        button('Swap', { icon: 'ui.swap', disabled: !state.old && !state.new, onClick: () => { [state.old, state.new] = [state.new, state.old]; reset(); } }),
        h('div.grow'),
        button('Compare', { accent: true, large: true, title: 'Ctrl+Enter', disabled: !state.old || !state.new, onClick: run }));
    }
    paintPages();
  }

  async function run() {
    if (state.busy || !state.old || !state.new) return;
    state.pages = null;
    state.error = '';
    state.busy = api.call('compare', { old: state.old, new: state.new }, { onProgress: (f) => state.bar?.set(f) });
    paint();
    try {
      state.pages = (await state.busy).pages;
      const changed = state.pages.filter((p) => p.changed).length;
      announce(`${changed} of ${plural(state.pages.length, 'page')} differ.`);
    } catch (e) {
      if (!e.cancelled) state.error = e.message;
    }
    state.busy = null;
    paint();
  }

  onDrop(root.closest('.page') || root, take);
  api.primary = run;
  api.escape = () => state.busy?.cancel();
  paint();
  if (api.files.length) take(api.files);
}
