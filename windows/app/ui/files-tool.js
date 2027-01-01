// Drop files → set options → run. The page behind every `Ui::Files` tool: each input becomes one
// output (or all become one, or each is read and reported on). Ported from FileBatchView.swift.
import { announce, h, icon, append, replace, button, panel, form, rememberedOptions, progressBar, invoke, listen, onDrop, pickFiles, pickFolder, fileInfo, formatBytes, baseName, folderName, plural, beforeAfter, dragOut, menu, reveal, openPath, sendToButton, toast, valueRow, copyButton } from './kit.js';

let jobCounter = 0;

/**
 * `hooks` lets a tool's own view (tools/<id>.js) build on this page:
 *   onOptions(values, id)   an option changed
 *   onFiles(files, shown)   the file list, or the file being previewed, changed
 *   ownPreview: true        the view shows the file itself (in `slot`), so the standard
 *                           "Original" preview stays away until there is a result
 * Returns `{ add, run, state, options, slot }`; `slot` is an empty element between the options
 * and the action button.
 */
export default function filesTool(root, api, ui, hooks = {}) {
  const combine = ui.mode === 'combine';
  const inspect = ui.mode === 'inspect';
  const state = {
    files: [], sizes: new Map(), outcomes: [], running: false, job: null, current: 0, progress: null,
    selectedInput: null, selectedOutput: null, trashed: [], moveError: '',
  };

  const listPanel = h('section.card');
  const progress = progressBar();
  const status = h('div.caption.num');
  const actionRow = h('div.row', { style: { minHeight: '40px' } });
  const previewHost = h('div');
  const trashedHost = h('div');
  const resultsHost = h('div');
  const remembered = rememberedOptions(api, ui.options);
  const options = ui.options.length ? form(ui.options, (values, id) => { remembered.save(values); hooks.onOptions?.(values, id); }, remembered.initial) : null;
  const slot = h('div');
  append(root, [listPanel, options && [h('div.group-head', { style: { marginTop: '10px' } }, 'Options'), options.el], ui.note && h('div.caption', ui.note), slot, actionRow, previewHost, trashedHost, resultsHost]);

  const successes = () => state.outcomes.filter((o) => o.output).map((o) => o.output);
  const outputFor = (input) => state.outcomes.find((o) => o.input === input && o.output)?.output ?? null;
  /** Results that are new files (never an original a tool changed in place), with their inputs. */
  const trashable = () => (ui.movesInputs ? [] : state.outcomes.filter((o) => o.output && o.output !== o.input));
  const shownInput = () => (state.files.includes(state.selectedInput) ? state.selectedInput : state.files.find((f) => outputFor(f)) ?? state.files[0] ?? null);
  const shownOutput = () => {
    if (!combine) { const input = shownInput(); return input ? outputFor(input) : null; }
    const all = successes();
    return all.includes(state.selectedOutput) ? state.selectedOutput : all[0] ?? null;
  };

  // MARK: The file list

  /** Files dropped on the page. A result dragged out and let go over it again isn't a new input. */
  const dropped = (paths) => {
    const made = new Set(successes().map((p) => p.toLowerCase()));
    const fresh = paths.filter((p) => !made.has(p.toLowerCase()));
    if (fresh.length) add(fresh);
  };

  async function add(paths) {
    if (state.running) return;
    const ok = await invoke('expand_files', { paths, accepts: ui.accepts });
    if (!ok.length) { // an unsupported drop leaves what's loaded alone
      if (paths.length) toast(ui.accepts.length ? `This tool takes ${describeTypes()} files.` : 'Those files can’t be used here.', { kind: 'warning' });
      return;
    }
    state.files = ui.multiple ? [...state.files, ...ok.filter((f) => !state.files.includes(f))] : ok.slice(0, 1);
    state.outcomes = [];
    for (const info of await fileInfo(state.files)) state.sizes.set(info.path, info);
    paint();
  }

  function describeTypes() {
    const types = ui.accepts.filter((a) => a !== 'folder').map((a) => a.toUpperCase());
    return types.length > 4 ? `${types.slice(0, 4).join(', ')}…` : types.join(', ');
  }

  const choose = async () => add(await pickFiles({ multiple: ui.multiple, accepts: ui.accepts }));

  function select(path) {
    state.selectedInput = path;
    state.selectedOutput = outputFor(path);
    paint();
  }

  /** Up and Down move between the rows of a list, and show the file they land on. */
  function rowKeys(e, list, pick) {
    const by = { ArrowUp: -1, ArrowDown: 1 }[e.key];
    if (!by || e.target !== e.currentTarget || e.altKey) return;
    e.preventDefault();
    const rows = [...list.querySelectorAll('[data-path][tabindex]')];
    const next = rows[rows.indexOf(e.currentTarget) + by];
    if (!next) return;
    const at = next.dataset.path;
    pick(at);
    [...list.querySelectorAll('[data-path][tabindex]')].find((row) => row.dataset.path === at)?.focus();
  }

  /** A row's keys: Up and Down move, Enter shows the file's preview (Space enlarges it). */
  function rowKey(e, list, pick, path) {
    if (e.key !== 'Enter' || e.ctrlKey || e.target !== e.currentTarget) { rowKeys(e, list, pick); return; }
    // When there is no inline preview to switch to, let Enter open Quick Look.
    if (!previewHost.childElementCount) return;
    e.preventDefault();
    pick(path);
    [...list.querySelectorAll('[data-path][tabindex]')].find((row) => row.dataset.path === path)?.focus({ preventScroll: true });
    previewHost.scrollIntoView({ block: 'nearest' });
  }

  function fileRow(path, index) {
    const info = state.sizes.get(path);
    const bold = state.files.length > 1 && path === shownInput();
    const row = h(`div.file${bold ? '.on' : ''}`, { 'data-index': index, 'data-path': path, title: path, tabIndex: 0, role: 'group', 'aria-label': `${baseName(path)}. Enter shows its preview, Space enlarges it.`, 'aria-current': bold ? 'true' : null,
      onclick: () => select(path), onkeydown: (e) => rowKey(e, listPanel, select, path) },
      combine && state.files.length > 1 && h('span.grip', { title: 'Drag to reorder', tabIndex: 0, role: 'button', 'aria-label': `Move ${baseName(path)}: press Up or Down`, onkeydown: (e) => moveByKey(e, index) }, icon('ui.more', 14)),
      icon(info?.isDir ? 'ui.folder' : 'ui.document', 18), h('span.name.clip.grow', baseName(path)),
      h('span.dim.num', info && !info.isDir ? formatBytes(info.size) : ''),
      button('', { icon: 'ui.close', subtle: true, small: true, title: 'Remove', disabled: state.running, onClick: (e) => { e.stopPropagation(); state.files = state.files.filter((f) => f !== path); state.outcomes = []; paint(); } }));
    row.lastChild.classList.add('x');
    if (combine && !state.running) reorderable(row, index);
    return row;
  }

  function moveByKey(e, from) {
    const to = from + ({ ArrowUp: -1, ArrowDown: 1 }[e.key] || 0);
    if (to === from || state.running) return;
    e.preventDefault();
    if (to < 0 || to >= state.files.length) return;
    const [moved] = state.files.splice(from, 1);
    state.files.splice(to, 0, moved);
    paint();
    listPanel.querySelectorAll('.grip')[to]?.focus();
    announce(`${baseName(moved)} is now number ${to + 1}.`);
  }

  // Reordering by dragging a row (HTML drag and drop is off inside the window, since Windows
  // hands file drops to the app).
  function reorderable(row, index) {
    const grip = row.querySelector('.grip');
    if (!grip) return;
    grip.addEventListener('pointerdown', (down) => {
      down.preventDefault();
      grip.setPointerCapture(down.pointerId);
      row.classList.add('moving');
      let from = index;
      const move = (e) => {
        const over = document.elementFromPoint(e.clientX, e.clientY)?.closest('.file');
        if (!over || over === row || over.parentNode !== row.parentNode) return;
        const to = +over.dataset.index;
        const [moved] = state.files.splice(from, 1);
        state.files.splice(to, 0, moved);
        from = to;
        const rows = [...row.parentNode.children];
        row.parentNode.insertBefore(row, rows.indexOf(over) > rows.indexOf(row) ? over.nextSibling : over);
        [...row.parentNode.children].forEach((r, i) => { r.dataset.index = i; });
      };
      const up = () => { grip.removeEventListener('pointermove', move); grip.removeEventListener('pointerup', up); row.classList.remove('moving'); paint(); };
      grip.addEventListener('pointermove', move);
      grip.addEventListener('pointerup', up);
    });
  }

  function paintList() {
    // A workspace has one file, named in its title; only a tool that joins files lists them.
    listPanel.hidden = !!api.workspace && !combine;
    if (!state.files.length) {
      listPanel.className = 'drop';
      replace(listPanel, h('div.big', icon('arrow.down.doc', 36)), h('div.subtitle', { style: { fontSize: '16px' } }, ui.multiple ? 'Drop files here' : 'Drop a file here'),
        button(ui.multiple ? 'Choose files…' : 'Choose file…', { onClick: choose }));
      return;
    }
    listPanel.className = 'card';
    replace(listPanel,
      h('div.head', h('span.strong', plural(state.files.length, 'file')), combine && state.files.length > 1 && h('span.dim', '· drag to reorder'), h('div.grow'),
        button(ui.multiple ? 'Add…' : 'Replace…', { onClick: choose, disabled: state.running }), button('Clear', { disabled: state.running, onClick: () => { state.files = []; state.outcomes = []; state.trashed = []; paint(); } })),
      h('div.files', state.files.map(fileRow)));
  }

  // MARK: Running

  function statusText() {
    const parts = [];
    if (!combine && state.files.length > 1) parts.push(`File ${Math.min(state.current + 1, state.files.length)} of ${state.files.length}`);
    if (state.progress !== null) parts.push(`${Math.floor(state.progress * 100)}%`);
    const name = !combine && state.running && state.inputs?.[state.current] ? baseName(state.inputs[state.current]) : '';
    return [parts.join(' · ') || 'Working…', state.files.length > 1 && name].filter(Boolean).join(' · ');
  }

  function paintAction() {
    if (state.running) {
      status.textContent = statusText();
      progress.set(state.progress);
      replace(actionRow, h('div.col.grow', { style: { gap: '6px' } }, progress.el, status), button('Cancel', { title: 'Esc', onClick: cancel }));
    } else {
      replace(actionRow, h('div.grow'), button(api.workspace && ui.action === 'Save' ? 'Apply' : ui.action, { accent: true, large: true, title: 'Ctrl+Enter', disabled: !state.files.length, onClick: run }));
    }
  }

  const cancel = () => { if (state.job) invoke('cancel', { id: state.job }); };

  function run() {
    if (state.running || !state.files.length) return;
    const inputs = [...state.files]; // a snapshot: the list can't change mid-run
    const job = `job-${api.tool.id}-${++jobCounter}`;
    Object.assign(state, { running: true, job, outcomes: [], trashed: [], moveError: '', selectedOutput: null, current: 0, progress: null });
    state.inputs = inputs;
    paint();
    announce(`${ui.action}: working.`);
    if (api.workspace) api.workspace.run(job, inputs, options ? options.values : {}); // the result becomes the next version
    else invoke('run_files', { job, id: api.tool.id, files: inputs, opts: options ? options.values : {} });
  }

  function onJob(event) {
    const e = event.payload;
    if (e.job !== state.job) return;
    if (e.type === 'file') { state.current = e.index; state.progress = null; paintAction(); paintPreview(); }
    else if (e.type === 'progress') { state.progress = e.fraction; if (e.done !== undefined) state.current = e.done; paintAction(); }
    else if (e.type === 'outcome') {
      state.outcomes.push({ index: e.index, input: e.input, output: e.output ?? null, isDir: !!e.isDir, report: e.report ?? null, error: e.error ?? null, cancelled: !!e.cancelled });
      state.outcomes.sort((a, b) => a.index - b.index);
      if (e.output) fileInfo([e.output]).then(([info]) => { if (info) { state.sizes.set(info.path, info); paintResults(); } });
      paintResults();
    } else if (e.type === 'done') {
      if (e.error) toast(e.error, { kind: 'error' });
      if (ui.movesInputs) {
        // The files now go by their new names, in the list and in the results.
        const renamed = new Map(state.outcomes.filter((o) => o.output).map((o) => [o.input, o.output]));
        state.files = state.files.map((f) => renamed.get(f) ?? f);
        state.outcomes = state.outcomes.map((o) => (o.output ? { ...o, input: o.output } : o));
        fileInfo(state.files).then((infos) => { for (const info of infos) state.sizes.set(info.path, info); paint(); });
      }
      Object.assign(state, { running: false, job: null, progress: null });
      paint();
      // The results are below the action button, often below the window's edge.
      resultsHost.scrollIntoView({ block: 'nearest', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
      const failed = state.outcomes.filter((o) => o.error).length;
      announce(state.outcomes.some((o) => o.cancelled) ? 'Cancelled.' : failed ? `Finished. ${plural(failed, 'file')} failed.` : 'Finished. The results are below.');
    }
  }

  // MARK: Results

  function sizeChange(outcome) {
    if (outcome.isDir) return '';
    const before = state.sizes.get(outcome.input)?.size ?? 0, after = state.sizes.get(outcome.output)?.size ?? 0;
    if (!after) return '';
    if (!before || outcome.input === outcome.output || combine) return formatBytes(after);
    const pct = Math.trunc((after / before - 1) * 100);
    return `${formatBytes(before)} → ${formatBytes(after)} (${pct > 0 ? '+' : ''}${pct}%)`;
  }

  function outcomeRow(outcome) {
    if (outcome.report) return reportBlock(outcome);
    if (!outcome.output) {
      return h('div.outcome', h('span', { style: { color: outcome.cancelled ? 'var(--text-3)' : 'var(--warn)' } }, icon(outcome.cancelled ? 'ui.stop' : 'ui.warning', 18)),
        h('span.clip', { style: { flex: 'none', maxWidth: '40%' } }, baseName(outcome.input)), h('span.dim.grow.selectable', outcome.cancelled ? 'Cancelled' : outcome.error));
    }
    const out = outcome.output;
    const handle = h('div.handle', { title: out }, icon(outcome.isDir ? 'ui.folder' : 'ui.document', 18), h('span.clip', baseName(out)));
    dragOut(handle, () => out);
    handle.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      menu({ x: e.clientX, y: e.clientY }, [{ label: 'Open', icon: 'ui.open', onClick: () => openPath(out) }, { label: 'Show in File Explorer', icon: 'ui.folder-open', onClick: () => reveal(out) }]);
    });
    handle.addEventListener('dblclick', () => openPath(out));
    const pick = (path) => { const found = state.outcomes.find((o) => o.output === path); if (found) { state.selectedOutput = path; state.selectedInput = found.input; paintPreview(); paintResults(); paintList(); } };
    const on = out === shownOutput() && successes().length > 1;
    return h(`div.outcome${on ? '.on' : ''}`, { tabIndex: 0, role: 'group', 'aria-label': `${baseName(out)}. Enter shows its preview, Space enlarges it.`, 'aria-current': on ? 'true' : null, 'data-path': out,
      onclick: () => pick(out), onkeydown: (e) => rowKey(e, resultsHost, pick, out) },
      handle, h('span.dim.num', { style: { whiteSpace: 'nowrap' } }, sizeChange(outcome)), h('div.grow'),
      button('Show in File Explorer', { onClick: (e) => { e.stopPropagation(); reveal(out); } }), outcome.isDir ? null : sendToButton(() => out));
  }

  function reportBlock(outcome) {
    const { text, rows } = outcome.report;
    const all = [text, ...rows.map((r) => (r.value ? `${r.label}: ${r.value}` : `\n${r.label}`))].filter(Boolean).join('\n').trim();
    return h('div.report', h('div.row', { style: { marginBottom: '6px' } }, icon('ui.document', 18), h('span.strong.clip.grow', baseName(outcome.input)), copyButton(all, { subtle: true })),
      text && h('pre.code.selectable', text), rows.length ? h('div', rows.map((r) => valueRow(r.label, r.value, { secret: r.secret }))) : null);
  }

  function paintResults() {
    if (!state.outcomes.length) { replace(resultsHost); return; }
    const fresh = trashable();
    const one = fresh.length === 1;
    const saved = fresh[0]?.output;
    replace(resultsHost, panel({
      title: inspect ? 'Details' : 'Results',
      actions: [
        fresh.length ? button(one ? 'Move to…' : 'Move all to…', { icon: 'ui.folder', disabled: state.running, onClick: moveResults }) : null,
        fresh.length ? button(one ? 'Move to Recycle Bin' : 'Move all to Recycle Bin', { icon: 'ui.trash', disabled: state.running, title: `Throw away ${one ? 'this result' : 'these results'}; the originals aren’t touched`, onClick: trashResults }) : null,
        successes().length > 1 ? sendToButton(successes, 'Send all to') : null,
      ],
    },
    h('div.col', { style: { gap: '2px' } }, state.outcomes.map(outcomeRow)),
    state.moveError && h('div.caption.bad', state.moveError),
    saved && h('div.caption', { style: { marginTop: '10px' } }, `Saved in ${folderName(saved)}.`),
    !inspect && successes().length ? h('div.caption', state.outcomes.length > 1 ? 'Click a result to preview it, or drag it to File Explorer or another app.' : 'Drag the result to File Explorer or another app.') : null));
  }

  async function trashResults() {
    const pairs = trashable();
    const gone = new Set(await invoke('trash', { paths: pairs.map((o) => o.output) }));
    if (gone.size) invoke('record_save', { paths: [], replaced: true });
    state.trashed.push(...pairs.filter((o) => gone.has(o.output)));
    state.outcomes = state.outcomes.filter((o) => !gone.has(o.output));
    state.selectedOutput = null;
    paint();
  }

  async function putBack() {
    const back = new Set(await invoke('restore', { paths: state.trashed.map((o) => o.output) }));
    state.outcomes.push(...state.trashed.filter((o) => back.has(o.output)));
    if (back.size < state.trashed.length) toast('Some results couldn’t be put back. They are still in the Recycle Bin.', { kind: 'warning' });
    state.trashed = [];
    paint();
  }

  async function moveResults() {
    const folder = await pickFolder('Move the results to');
    if (!folder) return;
    state.moveError = '';
    for (const outcome of trashable()) {
      try {
        const [moved] = await invoke('move_results', { paths: [outcome.output], folder });
        const info = state.sizes.get(outcome.output);
        if (info) state.sizes.set(moved, { ...info, path: moved });
        if (state.selectedOutput === outcome.output) state.selectedOutput = moved;
        outcome.output = moved;
      } catch (e) { state.moveError = String(e); break; }
    }
    paint();
  }

  function paintTrashed() {
    if (!state.trashed.length) { replace(trashedHost); return; }
    replace(trashedHost, h('div.infobar.info', icon('ui.trash', 18), h('div.msg', `Moved ${state.trashed.length === 1 ? 'the result' : `${state.trashed.length} results`} to the Recycle Bin.`), button('Put back', { onClick: putBack })));
  }

  let previewKey = '';
  function paintPreview() {
    // A workspace shows the file being edited instead of originals beside results.
    if (api.workspace) {
      if (!hooks.ownPreview && !previewKey) { previewKey = 'workspace'; replace(previewHost, api.workspace.preview()); }
      return;
    }
    const working = state.running && !combine ? state.inputs?.[state.current] : null;
    const input = working ?? shownInput(), output = state.running ? null : shownOutput();
    const show = ui.preview !== 'none' && (input || output) && !(hooks.ownPreview && !output);
    const key = show ? `${input}|${output}|${ui.preview}` : '';
    if (key === previewKey) return;
    previewKey = key;
    replace(previewHost, show ? beforeAfter(input, output && !state.outcomes.find((o) => o.output === output)?.isDir ? output : null, ui.preview) : null);
  }

  let filesKey = null;
  function paint() {
    const key = `${state.files.join('|')}>${shownInput()}`;
    if (key !== filesKey) { filesKey = key; hooks.onFiles?.(state.files, shownInput()); }
    paintList();
    paintAction();
    paintPreview();
    paintTrashed();
    paintResults();
  }

  // MARK: Wiring

  let offJob = null;
  listen('job', onJob).then((off) => { offJob = off; });
  api.onClose(() => { offJob?.(); cancel(); });
  api.primary = run;
  api.choose = () => { if (!state.running) choose(); };
  api.shown = () => (state.running ? null : shownOutput() ?? shownInput());
  api.escape = () => { if (state.running) cancel(); };
  onDrop(root.closest('.page') || root, dropped);

  // Ctrl+Z threw away some of these results: offer the same Put Back as the Recycle Bin button.
  const undone = (e) => {
    const gone = new Set(e.detail);
    const hit = state.outcomes.filter((o) => gone.has(o.output));
    if (!hit.length) return;
    state.trashed.push(...hit);
    state.outcomes = state.outcomes.filter((o) => !gone.has(o.output));
    state.selectedOutput = null;
    paint();
  };
  const restored = (e) => {
    const back = new Set(e.detail);
    state.outcomes.push(...state.trashed.filter((o) => back.has(o.output)));
    state.trashed = state.trashed.filter((o) => !back.has(o.output));
    paint();
  };
  window.addEventListener('toolshed:undone', undone);
  window.addEventListener('toolshed:restored', restored);
  api.onClose(() => { window.removeEventListener('toolshed:undone', undone); window.removeEventListener('toolshed:restored', restored); });

  paint();
  if (api.files.length) add(api.files);
  return { add, run, state, options, slot };
}
