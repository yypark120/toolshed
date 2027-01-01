// Loop Chopper (DJTools.swift): the beat is found, the cuts are drawn on the waveform, each loop
// can be auditioned round and round, and they are saved as 24-bit WAV.
import { h, replace, button, icon, css, setting, fileDrop, form, progressBar, savedResult, panel, infoBar, baseName, formatTime, onDrop, plural } from '../kit.js';
import { audioPlayer } from '../audio-player.js';

css(`
.loop-chopper-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(92px, 1fr)); gap: 8px; max-height: 300px; overflow: auto; }
.loop-chopper-grid .btn { flex-direction: column; height: auto; padding: 8px; gap: 4px; }
.loop-chopper-box { width: 100px; }
`);

export default function loopChopper(root, api, ui) {
  let file = null;
  let player = null;
  let bpm = 0;
  let first = 0;
  let duration = 0;
  let listening = null;
  let auditioning = -1;
  let saving = null;
  let saved = null;
  let closed = false;
  let bars = String(api.get('bars', '4'));

  const drop = fileDrop(root, { accepts: ui.accepts, label: 'Drop a track here', onFiles: ([path]) => open(path) });
  const head = h('div.row');
  const playerHost = h('section.card');
  const busy = h('div.row', { hidden: true }, h('div.spinner', { role: 'progressbar', 'aria-label': 'Working' }), h('span.dim', 'Finding the beat…'));
  const grid = h('div.loop-chopper-grid');
  const barsForm = form([ui.options.find((f) => f.id === 'bars')], (v) => { bars = v.bars; api.set('bars', bars); stopAudition(); paint(); }, { bars });
  const bpmBox = h('input.input.num.loop-chopper-box', { type: 'number', min: 0, step: 'any', 'aria-label': 'BPM', oninput: () => setBPM(+bpmBox.value || 0, bpmBox) });
  const firstBox = h('input.input.num.loop-chopper-box', { type: 'number', min: 0, step: 0.01, 'aria-label': 'First beat, in seconds', oninput: () => { first = Math.min(duration, Math.max(0, +firstBox.value || 0)); stopAudition(); paint(); } });
  const options = h('div.rows', barsForm.el,
    setting('BPM', bpmBox, button('½', { title: 'Half tempo', onClick: () => setBPM(bpm / 2) }), button('×2', { title: 'Double tempo', onClick: () => setBPM(bpm * 2) })),
    setting('First beat at', firstBox, h('span.dim', 's')));
  const summary = h('div.caption');
  const problem = h('div');
  const actionRow = h('div.row', { style: { minHeight: '40px' } });
  const resultHost = h('div');
  const work = h('div.col', { hidden: true, style: { gap: '12px' } }, head, playerHost, busy, grid, options, summary, problem, actionRow, resultHost);
  root.append(drop.el, work);

  const length = () => (bpm > 0 ? (Number(bars) * 4 * 60) / bpm : 0);
  // Whole loops only, four beats to a bar: as dj::loop_starts.
  function starts() {
    const size = length(), out = [];
    if (!(size > 0 && isFinite(size) && duration > 0)) return out;
    for (let i = 0; i < 500 && first + size * i < duration - size + 0.05; i++) out.push(first + size * i);
    return out;
  }

  function setBPM(next, from) {
    bpm = next;
    if (from !== bpmBox) bpmBox.value = next ? Math.round(next * 100) / 100 : 0;
    stopAudition();
    paint();
  }

  function paint() {
    const cuts = starts(), size = length();
    const all = cuts.length ? [...cuts, cuts[cuts.length - 1] + size] : [];
    player?.setMarks(duration > 0 ? all.map((t) => t / duration) : []);
    replace(grid, cuts.map((start, i) => {
      const el = button(`Loop ${i + 1}`, { icon: i === auditioning ? 'ui.speaker' : 'ui.refresh', accent: i === auditioning, title: `Play from ${formatTime(Math.round(start))}`, onClick: () => audition(i, start) });
      el.setAttribute('aria-pressed', String(i === auditioning));
      return el;
    }));
    summary.textContent = `${plural(cuts.length, 'loop')} of ${size.toFixed(1)} s, saved as 24-bit WAV.`;
    paintAction(cuts.length);
  }

  function paintAction(count = starts().length) {
    if (saving) {
      replace(actionRow, h('div.col.grow', saving.bar.el), button('Cancel', { title: 'Esc', onClick: () => saving.call.cancel() }));
    } else {
      replace(actionRow, h('div.grow'), button('Export loops', { accent: true, large: true, title: 'Ctrl+Enter', disabled: !count, onClick: save }));
    }
  }

  function audition(index, start) {
    if (!player) return;
    const again = auditioning === index;
    stopAudition();
    if (!again) {
      player.loop(start, start + length());
      auditioning = index;
    }
    paint();
  }

  function stopAudition() {
    if (auditioning < 0) return;
    auditioning = -1;
    player?.stopLoop();
  }

  async function open(path) {
    if (saving) return;
    listening?.cancel();
    stopAudition();
    player?.destroy();
    file = path;
    bpm = 0; first = 0; duration = 0; saved = null;
    drop.el.hidden = true;
    work.hidden = false;
    replace(head, h('span.strong.clip.grow', { title: path }, baseName(path)), !api.workspace && button('Replace…', { onClick: drop.choose }));
    player = audioPlayer(path);
    // Pausing or scrubbing the player ends the audition.
    player.onChange(() => { if (auditioning >= 0 && !player.playing) { auditioning = -1; paint(); } });
    replace(playerHost, player.el);
    replace(resultHost);
    replace(problem);
    bpmBox.value = 0;
    firstBox.value = 0;
    busy.hidden = false;
    paint();
    const call = (listening = api.call('analyze', { path }));
    try {
      const found = await call;
      if (file !== path) return;
      duration = found.duration;
      first = Math.round(found.firstBeat * 100) / 100;
      firstBox.value = first;
      bpm = found.bpm;
      bpmBox.value = bpm;
    } catch (e) {
      if (file !== path || e.cancelled) return;
      replace(problem, infoBar('warning', null, `${e.message} Type the BPM to cut anyway.`));
      duration = await api.call('duration', { path }).catch(() => 0);
    }
    if (file !== path || closed) return;
    busy.hidden = true;
    paint();
  }

  async function save() {
    if (saving || !starts().length) return;
    stopAudition();
    replace(problem);
    const bar = progressBar();
    const call = api.call('export', { path: file, bpm, bars: Number(bars), firstBeat: first }, { onProgress: (f) => bar.set(f) });
    saving = { call, bar };
    paint();
    try {
      const { path } = await call;
      saved = await api.place(path); // into the default save folder, if one is set
      api.recordSave(saved);
      paintSaved();
    } catch (e) { if (!e.cancelled) replace(problem, infoBar('error', null, e.message)); }
    saving = null;
    if (!closed) paintAction();
  }

  function paintSaved() {
    replace(resultHost, saved && panel('Result', savedResult(saved, { onMoved: (moved) => { saved = moved; } })));
    resultHost.scrollIntoView({ block: 'nearest' });
  }

  const undone = (e) => { if (saved && e.detail.includes(saved)) replace(resultHost); };
  const restored = (e) => { if (saved && e.detail.includes(saved)) paintSaved(); };
  window.addEventListener('toolshed:undone', undone);
  window.addEventListener('toolshed:restored', restored);
  onDrop(root.closest('.page') || root, drop.take);
  api.primary = save;
  api.escape = () => saving?.call.cancel();
  api.onClose(() => {
    closed = true;
    listening?.cancel();
    player?.destroy();
    window.removeEventListener('toolshed:undone', undone);
    window.removeEventListener('toolshed:restored', restored);
  });
  if (api.files.length) drop.take(api.files);
}
