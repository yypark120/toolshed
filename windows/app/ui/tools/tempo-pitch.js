// Tempo and Pitch (DJTools.swift): the standard page with a slider and a box for each value, a
// target BPM to match, and a preview that sounds like the saved file. The preview is made a
// stretch at a time by the same filter the save uses (crates/tools-media/src/dj.rs).
import filesTool from '../files-tool.js';
import { h, replace, button, icon, css, setting, fileUrl, baseName, formatTime, toast } from '../kit.js';

css(`
.tempo-pitch-readouts { display: flex; flex-wrap: wrap; justify-content: center; gap: 12px; }
.tempo-pitch-readout { min-width: 110px; padding: 10px 14px; text-align: center; background: var(--control); border: 1px solid var(--control-stroke); border-radius: var(--radius); }
.tempo-pitch-readout b { display: block; font-size: 28px; font-weight: 600; }
.tempo-pitch-view .setting input[type=range] { width: 220px; }
.tempo-pitch-view .setting input.tempo-pitch-box { width: 84px; text-align: right; }
.tempo-pitch-unit { width: 18px; }
/* The standard rows for these two are replaced by the dials above. */
.tempo-pitch-view .rows.tempo-pitch-standard > .setting:nth-child(-n+2) { display: none; }
`);

const LENGTH = 20; // seconds of preview made at a time
const plain = (v) => String(Math.round(v * 100) / 100);
const tempoText = (bpm) => (bpm === Math.round(bpm) ? String(bpm) : bpm.toFixed(1));

export default function tempoPitch(root, api, ui) {
  let page = null;
  let file = null;
  let sourceBPM = null;
  let analysis = null;
  const value = { percent: 100, semitones: 0 };

  // MARK: The two dials

  function dial(id, title, min, max, snap, unit) {
    const range = h('input', { type: 'range', min, max, step: snap, 'aria-label': title });
    const box = h('input.input.num.tempo-pitch-box', { type: 'number', min, max, step: 'any', 'aria-label': `${title}, exact value` });
    // Dragging lands on round steps; typing can be as exact as it likes.
    range.addEventListener('input', () => set(id, +range.value, range));
    box.addEventListener('input', () => { if (box.value !== '' && isFinite(+box.value)) set(id, Math.min(max, Math.max(min, +box.value)), box); });
    box.addEventListener('blur', () => { box.value = plain(value[id]); });
    const show = (from) => {
      if (from !== range) range.value = value[id];
      if (from !== box) box.value = plain(value[id]);
      range.style.setProperty('--fill', `${((value[id] - min) / (max - min)) * 100}%`);
    };
    return { el: setting(title, range, box, h('span.dim.tempo-pitch-unit', unit)), show };
  }

  const dials = { percent: dial('percent', 'Tempo', 50, 150, 0.5, '%'), semitones: dial('semitones', 'Pitch', -12, 12, 1, 'st') };

  function set(id, to, from) {
    value[id] = Math.round(to * 100) / 100;
    if (page) page.options.values[id] = value[id];
    dials[id].show(from);
    reset.disabled = value.percent === 100 && value.semitones === 0;
    paintStage();
    changed();
  }

  const target = h('input.input.num', { type: 'number', min: 1, step: 'any', style: { width: '100px' }, 'aria-label': 'Target BPM', oninput: () => { match.disabled = !(+target.value > 0); }, onkeydown: (e) => { if (e.key === 'Enter' && !e.ctrlKey) matchBPM(); } });
  const match = button('Match', { disabled: true, onClick: matchBPM });
  const matchRow = setting({ title: 'Target BPM', caption: 'Sets the tempo that brings this track to it.' }, target, match);
  const reset = button('Reset', { disabled: true, onClick: () => { set('percent', 100); set('semitones', 0); } });

  function matchBPM() {
    const wanted = +target.value;
    if (!(wanted > 0) || !sourceBPM) return;
    set('percent', Math.min(150, Math.max(50, Math.round((wanted / sourceBPM) * 10000) / 100)));
  }

  // MARK: The preview

  const name = h('div.strong.clip');
  const readouts = h('div.tempo-pitch-readouts');
  const previewButton = button('Preview', { icon: 'ui.play', large: true, onClick: () => (playing ? stop() : start(0)) });
  const clock = h('span.caption.num');
  const problem = h('div.caption.bad', { hidden: true });
  const stage = h('section.card.col', { hidden: true, style: { alignItems: 'center', gap: '14px' } }, name, readouts, h('div.row', previewButton, clock), problem);

  let playing = false;
  let audio = null;
  let clip = null;     // { from, next, path, percent }
  let call = null;
  let turn = 0;
  let timer = null;

  function paintPlaying() {
    replace(previewButton, icon(playing ? 'ui.stop' : 'ui.play', 16), playing ? 'Stop' : 'Preview');
    if (!playing) clock.textContent = '';
  }

  /** Where the preview is, in seconds of the original. */
  const position = () => (clip && audio ? clip.from + (audio.currentTime * clip.percent) / 100 : 0);

  async function render(from) {
    const percent = value.percent;
    call = api.call('preview', { path: file, from, percent, semitones: value.semitones, length: LENGTH });
    const got = await call;
    return { from, next: got.next, path: got.path, percent };
  }

  async function start(from) {
    const mine = ++turn;
    call?.cancel();
    playing = true;
    problem.hidden = true;
    paintPlaying();
    try {
      const made = await render(from);
      if (mine !== turn) return;
      audio?.pause();
      clip = made;
      audio = new Audio(fileUrl(made.path));
      audio.addEventListener('timeupdate', () => { if (mine === turn) clock.textContent = formatTime(Math.floor(position())); });
      audio.addEventListener('ended', () => { if (mine !== turn) return; if (clip.next === null) stop(); else start(clip.next); });
      await audio.play();
    } catch (e) {
      if (mine !== turn || e.cancelled) return;
      stop();
      problem.textContent = e.message || 'Can’t preview this format.';
      problem.hidden = false;
    }
  }

  function stop() {
    turn++;
    clearTimeout(timer);
    call?.cancel();
    audio?.pause();
    audio = null;
    clip = null;
    playing = false;
    paintPlaying();
  }

  // Moving a slider while it plays carries on from the same spot with the new sound.
  function changed() {
    if (!playing) return;
    clearTimeout(timer);
    timer = setTimeout(() => { if (playing) start(position()); }, 250);
  }

  function readout(text, label) {
    return h('div.tempo-pitch-readout', h('b.num', text), h('span.caption', label));
  }

  function paintStage() {
    replace(readouts, readout(`${plain(value.percent)}%`, 'tempo'),
      sourceBPM && readout(tempoText(Math.round(sourceBPM * value.percent) / 100), 'BPM'),
      readout(`${value.semitones > 0 ? '+' : ''}${plain(value.semitones)}`, 'semitones'));
  }

  function load(files) {
    const first = files[0] ?? null;
    stage.hidden = !first;
    matchRow.hidden = !sourceBPM;
    if (first === file) { caption(files); return; }
    stop();
    analysis?.cancel();
    file = first;
    sourceBPM = null;
    matchRow.hidden = true;
    name.textContent = first ? baseName(first) : '';
    caption(files);
    paintStage();
    if (!first) return;
    analysis = api.call('analyze', { path: first });
    analysis.then((track) => {
      if (file !== first) return;
      sourceBPM = track.bpm;
      matchRow.hidden = false;
      paintStage();
    }, () => { /* no beat to measure: tempo and pitch still work */ });
  }

  function caption(files) {
    matchRow.querySelector('.what .caption').textContent = files.length > 1 ? 'The BPM shown is the first file’s.' : 'Sets the tempo that brings this track to it.';
  }

  root.classList.add('tempo-pitch-view');
  page = filesTool(root, api, ui, { ownPreview: true, onFiles: load });
  page.options.el.classList.add('tempo-pitch-standard');
  page.options.el.before(h('div.rows', dials.percent.el, dials.semitones.el, matchRow));
  page.slot.append(h('div.row', h('div.grow'), reset), stage);
  // Each visit starts at the original; only the format is remembered.
  set('percent', 100);
  set('semitones', 0);
  matchRow.hidden = true;
  load(page.state.files);

  const save = page.run;
  api.primary = () => { stop(); save(); };
  api.onClose(() => { stop(); analysis?.cancel(); });
}
