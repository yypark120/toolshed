// Organize Downloads: see which folders the loose files would go into, then move them, with Undo.
// The Windows page for OrganizeDownloadsTool in FileTools.swift; the work is in
// crates/tools-files/src/organize.rs.
import { h, icon, replace, button, panel, form, infoBar, confirmDialog, toast, invoke, spinner, plural, css } from '../kit.js';
import { folderCard } from './folder-card.js';

css(`
.organize-downloads-list { display: flex; flex-direction: column; max-height: 420px; overflow-y: auto; margin: 0 -8px; }
.organize-downloads-group { display: flex; align-items: center; gap: 10px; flex: none; width: 100%; height: 36px; padding: 0 8px; font: inherit; color: var(--text); text-align: left; background: transparent; border: 0; border-radius: var(--radius); }
.organize-downloads-group:hover { background: var(--subtle-hover); }
.organize-downloads-files { padding: 0 8px 6px 44px; }
`);

const SHOWN_FILES = 100;

export default function organizeDownloads(root, api) {
  // `folder` null means Downloads (the first plan says where that is).
  const state = { folder: null, plan: null, error: '', loading: false, working: false, canUndo: false, message: '', open: new Set(), seq: 0 };

  const picker = folderCard(root, { placeholder: 'Choose a folder', onPick: (path) => { state.folder = path; Object.assign(state, { canUndo: false, message: '' }); state.open.clear(); load(); } });
  const options = form([{
    id: 'mode', type: 'select', segmented: true, label: 'Sort into folders', default: 'type',
    options: [{ value: 'type', label: 'By kind' }, { value: 'month', label: 'By month' }, { value: 'source', label: 'By website' }],
  }], (values) => { api.set('mode', values.mode); state.open.clear(); load(); }, { mode: api.get('mode', 'type') });

  const previewHost = h('div');
  const noticeHost = h('div');
  const actionRow = h('div.row', { style: { minHeight: '40px' } });
  root.append(h('div.rows', picker.el, ...options.el.children), h('div.caption', 'Only loose files at the top level are moved. Existing folders are left alone.'), noticeHost, previewHost, actionRow);

  async function load() {
    const seq = ++state.seq;
    Object.assign(state, { loading: true, error: '' });
    paint();
    try {
      const plan = await api.call('plan', { folder: state.folder ?? '', mode: options.values.mode });
      if (seq !== state.seq) return;
      state.plan = plan;
      picker.set(plan.folder);
    } catch (e) {
      if (seq !== state.seq) return;
      Object.assign(state, { plan: null, error: e.message });
    }
    state.loading = false;
    paint();
  }

  async function organize() {
    const plan = state.plan;
    if (!plan?.total || state.loading || state.working) return;
    const ok = await confirmDialog({
      title: `Move ${plural(plan.total, 'file')} into ${plural(plan.groups.length, 'folder')}?`,
      body: h('div.col',
        h('div.selectable', `Inside ${plan.folder}:`),
        h('div', { style: { maxHeight: '240px', overflowY: 'auto' } }, plan.groups.map((g) => h('div.row', h('span.grow.clip', g.name), h('span.dim.num', plural(g.count, 'file'))))),
        h('div.caption', 'Nothing is overwritten, and Undo puts the files back.')),
      confirm: 'Organize',
    });
    if (!ok) return;
    await act('organize', { folder: plan.folder, mode: options.values.mode, files: plan.moves.map((m) => m.path) });
  }

  async function act(action, args) {
    state.working = true;
    picker.lock(true);
    paint();
    try {
      const result = await api.call(action, args);
      Object.assign(state, { message: result.message, canUndo: result.can_undo, failed: result.failed ?? [] });
    } catch (e) {
      toast(e.message, { kind: 'error' });
    }
    state.working = false;
    picker.lock(false);
    await load();
  }

  const undo = () => act('undo', {});

  function groupRows(group) {
    const open = state.open.has(group.name);
    const files = open ? state.plan.moves.filter((m) => m.group === group.name) : [];
    return [
      h('button.organize-downloads-group', { type: 'button', 'aria-expanded': String(open), onclick: () => { open ? state.open.delete(group.name) : state.open.add(group.name); paintPreview(); previewHost.querySelector(`[data-group="${CSS.escape(group.name)}"]`)?.focus(); }, 'data-group': group.name },
        icon(open ? 'ui.chevron-down' : 'ui.chevron-right', 12), icon('ui.folder', 18), h('span.clip.grow', group.name), h('span.dim.num', group.count)),
      open && h('div.organize-downloads-files.selectable', files.slice(0, SHOWN_FILES).map((f) => h('div.clip.dim', { title: f.path }, f.name)), files.length > SHOWN_FILES && h('div.caption', `…and ${files.length - SHOWN_FILES} more`)),
    ];
  }

  function paintPreview() {
    const plan = state.plan;
    const list = previewHost.querySelector('.organize-downloads-list');
    const scrolled = list?.scrollTop ?? 0;
    replace(previewHost,
      state.error ? infoBar('error', '', state.error)
        : state.loading && !plan ? panel(null, h('div.row', spinner(), h('span.dim', 'Looking in the folder…')))
          : !plan?.total ? panel(null, h('div.dim', 'There are no loose files to organize here.'))
            : panel(`${plural(plan.total, 'file')} → ${plural(plan.groups.length, 'folder')}`, h('div.organize-downloads-list', plan.groups.map(groupRows))));
    const fresh = previewHost.querySelector('.organize-downloads-list');
    if (fresh) fresh.scrollTop = scrolled;
  }

  function paint() {
    paintPreview();
    replace(noticeHost, state.message && infoBar(state.failed?.length ? 'warning' : 'success', '', state.message, state.canUndo && button('Undo', { icon: 'ui.undo', disabled: state.working, onClick: undo })));
    replace(actionRow, state.working && spinner(), h('div.grow'),
      button('Refresh', { icon: 'ui.refresh', disabled: state.working, onClick: load }),
      button('Organize', { accent: true, large: true, title: 'Ctrl+Enter', disabled: state.working || state.loading || !state.plan?.total, onClick: organize }));
  }

  api.primary = organize;
  if (api.files.length) {
    invoke('expand_files', { paths: api.files, accepts: ['folder'] }).then(([folder]) => {
      state.folder = folder ?? null;
      load();
    });
  } else load();
}
