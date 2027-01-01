// What BPM Finder and Track Quality Check share: choose tracks, listen to the first one, measure
// them one after another and show a card for each. Nothing is saved by the run itself.
import { h, replace, button, icon, css, fileDrop, progressBar, plural, baseName, invoke, onDrop, pickFiles, announce, infoBar } from '../kit.js';
import { audioPlayer } from '../audio-player.js';

css(`
.audio-batch-card { animation: audio-batch-in var(--slow) var(--ease) backwards; }
@keyframes audio-batch-in { from { opacity: 0; transform: translateY(8px); } }
.audio-batch-files { max-height: 190px; overflow: auto; }
`);

/**
 * `run(path, onProgress)` returns a call with `.cancel()`; `card(path, result)` draws one result.
 * `actions(results)` are extra buttons beside the main one. Returns `{ results, repaint }`.
 */
export default function audioBatch(root, api, ui, { working, run, card, actions, below }) {
  let files = [];
  let running = null;      // the call in flight
  let busy = false;
  let stopped = false;
  let at = 0;
  let progress = null;
  let player = null;
  let playing = '';
  let closed = false;
  const results = new Map(); // path → { data } or { error }

  const drop = fileDrop(root, { accepts: ui.accepts, multiple: true, label: 'Drop tracks here', onFiles: add });
  const list = h('section.card', { hidden: true });
  const stage = h('div');
  const actionRow = h('div.row.wrap', { style: { minHeight: '40px' } });
  const extra = h('div');
  const cards = h('div.rows');
  const bar = progressBar();
  const status = h('div.caption.num', { role: 'status' });
  root.append(drop.el, list, stage, actionRow, extra, h('div.caption', ui.note), cards);

  function add(paths) {
    if (busy) return;
    files = [...files, ...paths.filter((p) => !files.includes(p))];
    paint();
  }

  const done = () => files.filter((f) => results.get(f)?.data).map((f) => [f, results.get(f).data]);

  function paintList() {
    drop.el.hidden = !!files.length;
    list.hidden = !files.length || !!api.workspace; // a workspace has the one file, named in its title
    replace(list,
      h('div.head', h('span.strong.grow', plural(files.length, 'file')),
        button('Add…', { disabled: busy, onClick: async () => add(await invoke('expand_files', { paths: await pickFiles({ accepts: ui.accepts }), accepts: ui.accepts })) }),
        button('Clear', { disabled: busy, onClick: () => { files = []; results.clear(); paint(); } })),
      h('div.files.audio-batch-files', files.map((path) => h('div.file', { title: path, tabIndex: 0, role: 'group', 'aria-label': `${baseName(path)}. Enter or Space previews it.`, 'data-path': path }, icon('ui.audio', 18), h('span.name.clip.grow', baseName(path)),
        button('', { icon: 'ui.close', subtle: true, small: true, title: 'Remove', disabled: busy, onClick: () => { files = files.filter((f) => f !== path); results.delete(path); paint(); } })))));
  }

  // The first track can be played until there are results.
  function paintStage() {
    const want = files.length && !done().length ? files[0] : '';
    if (want === playing) return;
    playing = want;
    player?.destroy();
    player = want ? audioPlayer(want) : null;
    replace(stage, player && h('section.card', h('div.strong.clip', { style: { marginBottom: '10px' } }, baseName(want)), player.el));
  }

  function paintAction() {
    if (busy) {
      bar.set(progress);
      status.textContent = files.length > 1 ? `${working} ${at + 1} of ${files.length}` : working;
      replace(actionRow, h('div.col.grow', { style: { gap: '6px' } }, bar.el, status), button('Cancel', { title: 'Esc', onClick: cancel }));
    } else {
      replace(actionRow, actions?.(done()), h('div.grow'), button(ui.action, { accent: true, large: true, title: 'Ctrl+Enter', disabled: !files.length, onClick: start }));
    }
    replace(extra, below?.());
  }

  function paintCards() {
    replace(cards, files.filter((f) => results.has(f)).map((f) => {
      const result = results.get(f);
      return result.data ? card(f, result.data) : infoBar('warning', baseName(f), result.error);
    }));
  }

  function paint() {
    paintList();
    paintStage();
    paintAction();
    paintCards();
  }

  async function start() {
    if (busy || !files.length) return;
    busy = true;
    stopped = false;
    results.clear();
    paint();
    const inputs = [...files];
    for (at = 0; at < inputs.length && !stopped && !closed; at++) {
      progress = null;
      paintAction();
      try {
        running = run(inputs[at], (f) => { progress = f; bar.set(f); });
        results.set(inputs[at], { data: await running });
      } catch (e) {
        if (e.cancelled) break;
        results.set(inputs[at], { error: e.message });
      }
      if (closed) return;
      paintStage();
      paintCards();
    }
    running = null;
    busy = false;
    paint();
    announce(stopped ? 'Cancelled.' : 'Finished. The results are below.');
  }

  function cancel() {
    stopped = true;
    running?.cancel();
  }

  onDrop(root.closest('.page') || root, drop.take);
  api.primary = start;
  api.escape = cancel;
  api.onClose(() => { closed = true; cancel(); player?.destroy(); });
  paint();
  if (api.files.length) drop.take(api.files);
  return { results: done, repaint: paintAction };
}
