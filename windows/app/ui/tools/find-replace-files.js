// Find & Replace in Files: choose files or folders, preview every change, then apply it, with Undo.
// The Windows page for FindReplaceFilesTool in TextTransformTools.swift; the work is in
// crates/tools-files/src/replace.rs.
import { h, icon, replace, button, panel, setting, toggleSwitch, infoBar, confirmDialog, toast, onDrop, pickFiles, pickFolder, baseName, plural, progressBar, css } from '../kit.js';

css(`
.find-replace-list { display: flex; flex-direction: column; max-height: 460px; overflow-y: auto; margin: 0 -8px; }
.find-replace-file { padding: 8px; flex: none; }
.find-replace-file + .find-replace-file { border-top: 1px solid var(--divider); }
.find-replace-line { display: flex; gap: 8px; font-size: 12px; line-height: 18px; white-space: nowrap; overflow: hidden; }
.find-replace-line > span { overflow: hidden; text-overflow: ellipsis; min-width: 0; }
.find-replace-was { color: var(--bad); text-decoration: line-through; }
.find-replace-now { color: var(--ok); }
`);

const TOGGLES = [
  ['matchCase', 'match_case', 'Match case'],
  ['wholeWords', 'whole_words', 'Whole words'],
  ['regex', 'regex', 'Regular expression'],
  ['hidden', 'include_hidden', 'Include hidden files'],
];

export default function findReplaceFiles(root, api) {
  // `found` is the last preview; any change to the inputs throws it away.
  const state = { paths: api.files.slice(), found: null, call: null, busy: '', canUndo: false, message: '', kind: 'info', fraction: null };

  const targetName = h('div.clip');
  const chooseFiles = button('Choose files…', { onClick: async () => { const picked = await pickFiles({ multiple: true }); if (picked.length) use(picked); } });
  const chooseFolder = button('Choose folder…', { onClick: async () => { const folder = await pickFolder('Choose a folder'); if (folder) use([folder]); } });
  const target = h('div.setting', icon('ui.folder', 20), h('div.what', targetName), h('div.control', chooseFiles, chooseFolder));

  const field = (label, placeholder) => h('input.input', {
    type: 'text', placeholder, spellcheck: false, 'aria-label': label, style: { width: '360px', maxWidth: '100%' },
    oninput: () => stale(),
    onkeydown: (e) => { if (e.key === 'Enter' && !e.ctrlKey) { e.preventDefault(); preview(); } },
  });
  const find = field('Find', '');
  const replacement = field('Replace with', '');
  const extensions = field('Only these extensions', 'all text files (e.g. txt, md, html)');
  extensions.value = api.get('extensions', '');
  extensions.addEventListener('input', () => api.set('extensions', extensions.value));

  const toggles = TOGGLES.map(([key, arg, label]) => {
    const toggle = toggleSwitch(api.get(key, false), (on) => { api.set(key, on); stale(); });
    toggle.input.setAttribute('aria-label', label);
    return { arg, label, toggle };
  });

  const noticeHost = h('div');
  const actionRow = h('div.row', { style: { minHeight: '40px' } });
  const resultsHost = h('div');
  root.append(
    target,
    h('div.rows', setting('Find', find), setting('Replace with', replacement)),
    h('div.rows', toggles.map((t) => setting(t.label, t.toggle.el)), setting('Only these extensions', extensions)),
    noticeHost, actionRow, resultsHost);

  function use(paths) {
    if (state.busy) return;
    state.paths = paths;
    targetName.textContent = paths.length ? paths.map(baseName).join(', ') : 'Drop a folder or files here';
    targetName.title = paths.join('\n');
    stale();
  }

  function stale() {
    state.found = null;
    state.message = '';
    paint();
  }

  const args = () => ({
    paths: state.paths, find: find.value, replace: replacement.value, extensions: extensions.value,
    ...Object.fromEntries(toggles.map((t) => [t.arg, t.toggle.input.checked])),
  });

  async function work(label, action, payload, done) {
    state.busy = label;
    state.fraction = null;
    state.message = '';
    state.call = api.call(action, payload, { onProgress: (fraction) => { state.fraction = fraction; paintAction(); } });
    lock(true);
    paint();
    try {
      done(await state.call);
    } catch (e) {
      if (!e.cancelled) Object.assign(state, { message: e.message, kind: 'error' });
    }
    state.busy = '';
    state.call = null;
    lock(false);
    paint();
  }

  function lock(on) {
    for (const el of [find, replacement, extensions, chooseFiles, chooseFolder, ...toggles.map((t) => t.toggle.input)]) el.disabled = on;
  }

  async function preview() {
    if (state.busy || !state.paths.length || !find.value) return;
    state.found = null;
    await work('Looking for matches…', 'preview', args(), (result) => {
      state.found = result.files.length ? result : null;
      Object.assign(state, { message: result.message ?? '', kind: 'info' });
    });
  }

  async function apply() {
    const found = state.found;
    if (state.busy || !found) return;
    const ok = await confirmDialog({
      title: `Replace in ${plural(found.matched_files, 'file')}?`,
      body: h('div.col',
        h('div', `${plural(found.matches, 'match', 'matches')} of “${find.value}” will become “${replacement.value}”. The files change in place; the originals are saved so Undo can put them back.`),
        h('div.caption.selectable', { style: { maxHeight: '200px', overflowY: 'auto' } }, found.files.map((f) => h('div.clip', { title: f.path }, f.path)), found.matched_files > found.files.length && h('div', `…and ${found.matched_files - found.files.length} more`))),
      confirm: 'Replace',
    });
    if (!ok || state.found !== found) return;
    await work('Replacing…', 'apply', {}, (result) => {
      state.found = null;
      state.canUndo = result.can_undo;
      Object.assign(state, { message: result.message, kind: result.failed?.length ? 'warning' : 'success' });
      // Files were changed in place, so Ctrl+Z must not reach past this.
      api.recordSave([], true);
    });
  }

  const undo = () => work('Restoring…', 'undo', {}, (result) => {
    state.canUndo = result.can_undo;
    Object.assign(state, { message: result.message, kind: 'success' });
  });

  function paintAction() {
    const found = state.found;
    if (state.busy) {
      const bar = progressBar();
      bar.set(state.fraction);
      replace(actionRow, h('div.col.grow', { style: { gap: '6px' } }, bar.el, h('div.caption', state.busy)), button('Cancel', { title: 'Esc', onClick: () => state.call?.cancel() }));
      return;
    }
    replace(actionRow, h('div.grow'),
      state.canUndo && button('Undo last replace', { icon: 'ui.undo', onClick: undo }),
      button('Preview', { icon: 'ui.eye', accent: !found, large: !found, title: found ? undefined : 'Ctrl+Enter', disabled: !state.paths.length || !find.value, onClick: preview }),
      found && button(`Replace in ${plural(found.matched_files, 'file')}`, { accent: true, large: true, onClick: apply }));
  }

  function fileRows(file) {
    return h('div.find-replace-file',
      h('div.row', h('span.strong', { style: { whiteSpace: 'nowrap' } }, file.name), h('span.dim.clip.grow', { title: file.path }, file.folder), h('span.dim.num', file.count)),
      file.samples.map((s) => h('div.find-replace-line.mono.selectable', h('span.dim', { style: { flex: 'none' } }, `${s.line}:`), h('span.find-replace-was', s.before.trim()), h('span.dim', { style: { flex: 'none' } }, '→'), h('span.find-replace-now', s.after.trim()))));
  }

  function paint() {
    replace(noticeHost, state.message && infoBar(state.kind, '', state.message));
    paintAction();
    replace(resultsHost, state.found && panel(state.found.title, h('div.find-replace-list', state.found.files.map(fileRows))));
  }

  onDrop(root.closest('.page') || root, use);
  api.primary = () => { if (!state.found) preview(); }; // Ctrl+Enter never rewrites files
  api.escape = () => state.call?.cancel();
  use(state.paths);
  find.focus();
}
