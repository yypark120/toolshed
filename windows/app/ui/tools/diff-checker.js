// Diff Checker: two texts side by side and the lines that differ, as you type.
// The Windows page for DiffCheckerTool (DevTools.swift); the work is in crates/tools-dev/src/diff.rs.
import { h, replace, panel, toggleSwitch, infoBar, spinner, onDrop, toast, css } from '../kit.js';
import { textCard, slot } from './_text-card.js';

css(`
.diff-checker-sides { display: grid; grid-template-columns: repeat(auto-fit, minmax(320px, 1fr)); gap: 12px; }
.diff-checker-sides > * { min-width: 0; }
.output.diff-checker-lines { max-height: 420px; padding: 6px 0; }
.diff-checker-chunk { content-visibility: auto; contain-intrinsic-size: auto 4000px; }
.diff-checker-line { display: flex; gap: 8px; padding: 0 10px; }
.diff-checker-line > span:first-child { width: 12px; flex: none; color: var(--text-2); user-select: none; -webkit-user-select: none; }
.diff-checker-line > span:last-child { flex: 1; min-width: 0; }
.output .diff-checker-line.del { text-decoration: none; }
`);

const CHUNK = 200;

export default function diffChecker(root, api, ui) {
  const state = { running: false, pending: false, call: null };
  const read = async (path) => (await api.call('load', { path })).text;
  const left = textCard({ title: 'Original', accepts: ui.accepts, rows: 9, read, onChange: () => compare() });
  const right = textCard({ title: 'Changed', accepts: ui.accepts, rows: 9, read, onChange: () => compare() });

  const added = h('span.num', { style: { color: 'var(--ok)' } }, '+0');
  const removed = h('span.num', { style: { color: 'var(--bad)' } }, '−0');
  const busy = spinner();
  busy.hidden = true;
  const ignore = toggleSwitch(api.get('ignoreWhitespace', false), (on) => { api.set('ignoreWhitespace', on); compare(); });
  ignore.input.setAttribute('aria-label', 'Ignore whitespace');
  const same = slot();
  const lines = h('div.output.code.selectable.diff-checker-lines', { tabIndex: 0, 'aria-label': 'Differences', hidden: true });
  const results = panel({ title: h('span.row', 'Differences', added, removed, busy), actions: h('label.row', h('span', 'Ignore whitespace'), ignore.el) },
    h('div.col', same, lines));
  root.append(h('div.diff-checker-sides', left.el, right.el), results);

  const row = (line) => h(`div.diff-checker-line${line.kind === 'add' ? '.add' : line.kind === 'del' ? '.del' : ''}`,
    h('span', line.kind === 'add' ? '+' : line.kind === 'del' ? '−' : ' '), h('span', line.text || '\u00a0'));

  function paint(result) {
    added.textContent = `+${result.added}`;
    removed.textContent = `−${result.removed}`;
    const empty = !left.value() && !right.value();
    replace(same, !empty && result.identical ? infoBar('success', 'Identical.', ignore.input.checked ? 'Only whitespace can differ.' : '') : null);
    lines.hidden = empty;
    // Blocks of lines the browser can skip while they are off screen, for long files.
    const blocks = [];
    for (let i = 0; !empty && i < result.lines.length; i += CHUNK) blocks.push(h('div.diff-checker-chunk', result.lines.slice(i, i + CHUNK).map(row)));
    replace(lines, blocks);
  }

  // One comparison at a time; one that is already out of date is cancelled.
  async function compare() {
    if (state.running) { state.pending = true; state.call?.cancel(); return; }
    state.running = true;
    const slow = setTimeout(() => { busy.hidden = false; }, 200);
    do {
      state.pending = false;
      try {
        state.call = api.call('diff', { left: left.value(), right: right.value(), ignore_whitespace: ignore.input.checked });
        const result = await state.call;
        if (!state.pending) paint(result);
      } catch (e) {
        if (!e.cancelled) toast(e.message, { kind: 'error' });
      }
    } while (state.pending);
    clearTimeout(slow);
    busy.hidden = true;
    state.running = false;
  }

  onDrop(left.el, ([path, second]) => { left.load(path); if (second) right.load(second); });
  onDrop(right.el, ([path]) => right.load(path));
  api.primary = compare;
  if (api.files.length) { left.load(api.files[0]); if (api.files[1]) right.load(api.files[1]); }
  compare();
  left.area.focus();
}
