// Record screen: a whole display or one window, with system audio, the microphone and the pointer.
// The Windows page for RecordScreenTool in CreativeTools.swift; the work is in
// crates/tools-capture/src/recording.rs.
import { h, replace, icon, button, css, setting, group, toggleSwitch, panel, resultPanel, infoBar, toast, settings, formatTime, baseName, folderName, reveal } from '../kit.js';

css(`
.record-screen-status { display: flex; align-items: center; gap: 16px; }
.record-screen-dot { width: 14px; height: 14px; border-radius: 50%; flex: none; border: 2px solid var(--text-3); transition: background var(--normal) var(--ease), border-color var(--normal) var(--ease); }
.record-screen-dot.on { background: var(--bad); border-color: var(--bad); animation: record-screen-pulse 1.4s var(--point) infinite; }
@keyframes record-screen-pulse { 50% { opacity: 0.35; } }
.record-screen-time { font: 600 28px/36px var(--font-display); }
.record-screen-pick { width: 320px; }
`);

export default function recordScreen(root, api) {
  // "idle" → "starting" → "recording" → "stopping" → "idle"
  let phase = 'idle';
  let source = 'display';
  let displays = [], windows = [], microphones = 0, defaultFolder = '';
  let displayId = null, windowId = null;
  let file = null;          // the last finished recording
  let starting = null;      // the `start` call while it runs
  let generation = 0;       // tells one recording's `watch` from the next one's
  let closed = false;

  // MARK: Status card

  const dot = h('div.record-screen-dot', { 'aria-hidden': 'true' });
  const time = h('div.record-screen-time.num', { role: 'timer' }, '0:00');
  const state = h('div.caption', { role: 'status' }, 'Ready to record');
  const action = button('Start recording', { accent: true, large: true, icon: 'ui.record', title: 'Ctrl+Enter', onClick: () => (phase === 'recording' ? stop() : start()) });
  const errorHost = h('div');
  const resultHost = h('div');

  // MARK: Options

  const sources = [['display', 'Whole display'], ['window', 'One window']].map(([value, label]) =>
    h(`button${value === source ? '.on' : ''}`, { type: 'button', role: 'radio', 'aria-checked': String(value === source), 'data-value': value, onclick: () => chooseSource(value) }, label));
  const displaySelect = h('select.input.record-screen-pick', { 'aria-label': 'Display', onchange: (e) => { displayId = +e.target.value; } });
  const windowSelect = h('select.input.record-screen-pick', { 'aria-label': 'Window', onchange: (e) => { windowId = +e.target.value; } });
  const refresh = button('Refresh', { icon: 'ui.refresh', onClick: () => load() });
  const displayRow = setting({ title: 'Display', icon: 'ui.monitor' }, displaySelect);
  const windowCaption = h('div.caption', 'No windows found. Open the window you want, then select Refresh.');
  const windowRow = setting({ title: 'Window', icon: 'ui.window' }, windowSelect, refresh);
  windowRow.querySelector('.what').append(windowCaption);
  const systemAudio = toggleSwitch(true);
  const microphone = toggleSwitch(false);
  const pointer = toggleSwitch(true);
  systemAudio.input.setAttribute('aria-label', 'Record system audio');
  microphone.input.setAttribute('aria-label', 'Record microphone');
  pointer.input.setAttribute('aria-label', 'Show the pointer');
  const microphoneRow = setting({ title: 'Record microphone', icon: 'ui.mic' }, microphone.el);
  const where = h('div.caption');

  root.append(
    h('section.card.record-screen-status', dot, h('div.grow', time, state), action),
    errorHost,
    h('div', group('What to record', [
      setting({ title: 'Record', icon: 'ui.record' }, h('div.segmented', { role: 'radiogroup', 'aria-label': 'Record' }, sources)),
      displayRow,
      windowRow,
    ])),
    h('div', group('Options', [
      setting({ title: 'Record system audio', caption: 'Everything you hear from the speakers', icon: 'ui.speaker' }, systemAudio.el),
      microphoneRow,
      setting({ title: 'Show the pointer', icon: 'ui.cursor' }, pointer.el),
    ])),
    where,
    resultHost,
  );

  function paint() {
    const busy = phase !== 'idle';
    const live = phase === 'recording';
    dot.classList.toggle('on', live);
    state.textContent = { idle: 'Ready to record', starting: 'Starting…', recording: 'Recording', stopping: 'Saving…' }[phase];
    replace(action, icon(live || phase === 'stopping' ? 'ui.stop' : 'ui.record', 16), live || phase === 'stopping' ? 'Stop recording' : 'Start recording');
    action.disabled = phase === 'starting' || phase === 'stopping';
    for (const control of [...sources, displaySelect, windowSelect, refresh, systemAudio.input, pointer.input]) control.disabled = busy;
    microphone.input.disabled = busy || !microphones;
    displayRow.hidden = source !== 'display';
    windowRow.hidden = source !== 'window';
    windowCaption.hidden = windows.length > 0;
    windowSelect.hidden = !windows.length;
    const folder = settings.saveFolder || defaultFolder;
    where.textContent = `Toolshed’s own window is hidden from recordings.${folder ? ` Files are saved to ${baseName(folder)}.` : ''}`;
    where.title = folder;
  }

  function fail(message) {
    replace(errorHost, message ? infoBar('error', '', message) : null);
  }

  function chooseSource(value) {
    source = value;
    for (const option of sources) {
      const on = option.dataset.value === value;
      option.classList.toggle('on', on);
      option.setAttribute('aria-checked', String(on));
    }
    fail('');
    paint();
    if (value === 'window') load(); // windows come and go, so the list is read again
  }

  /** The displays and windows that can be recorded now, keeping the choice if it is still there. */
  async function load() {
    try {
      const list = await api.call('list');
      ({ displays, windows } = list);
      microphones = list.microphones;
      defaultFolder = list.folder;
    } catch (e) { fail(e.message); return; }
    if (!displays.some((d) => d.id === displayId)) displayId = displays[0]?.id ?? null;
    if (!windows.some((w) => w.id === windowId)) windowId = windows[0]?.id ?? null;
    replace(displaySelect, displays.map((d) => h('option', { value: d.id, selected: d.id === displayId }, d.label)));
    replace(windowSelect, windows.map((w) => h('option', { value: w.id, selected: w.id === windowId }, `${w.app} — ${w.title || 'Untitled'}`)));
    microphoneRow.querySelector('.what .caption')?.remove();
    if (!microphones) {
      microphone.set(false);
      microphoneRow.querySelector('.what').append(h('div.caption', 'No microphone found'));
    }
    paint();
  }

  // MARK: Recording

  async function start() {
    if (phase !== 'idle') return;
    fail('');
    if (source === 'window' && windowId === null) { fail('Choose a window to record.'); return; }
    phase = 'starting';
    time.textContent = '0:00';
    replace(resultHost);
    paint();
    starting = api.call('start', {
      source,
      display: displayId ?? 0,
      window: windowId ?? 0,
      systemAudio: systemAudio.input.checked,
      microphone: microphone.input.checked,
      showCursor: pointer.input.checked,
      folder: settings.saveFolder || undefined,
    });
    try {
      await starting;
    } catch (e) {
      phase = 'idle';
      fail(e.message);
      paint();
      load(); // the display or window may have gone
      return;
    } finally { starting = null; }
    if (!closed) follow();
  }

  /** Shows a running recording, and notices when it ends by itself (a closed window). */
  function follow() {
    phase = 'recording';
    const mine = ++generation;
    paint();
    api.call('watch')
      .then((status) => { if (mine === generation && phase === 'recording' && !status.recording) stop(); })
      .catch(() => {});
  }

  function finished(result) {
    if (!result.file) return;
    file = result.file;
    api.recordSave(file);
  }

  async function stop() {
    if (phase !== 'recording') return;
    phase = 'stopping';
    paint();
    try {
      const result = await api.call('stop');
      finished(result);
      if (result.file) showResult();
      if (result.error) fail(result.error);
    } catch (e) { fail(e.message); }
    phase = 'idle';
    paint();
  }

  function showResult() {
    replace(resultHost, file && resultPanel(file, { onMoved: (path) => { file = path; } }));
  }

  api.on('record-state', ({ elapsed }) => { if (phase === 'recording') time.textContent = formatTime(Math.floor(elapsed)); });

  // Nothing could stop it once this page is gone.
  const leave = async () => {
    try {
      const result = await api.call('stop');
      finished(result);
      if (result.file) toast(`Saved ${baseName(result.file)} in ${folderName(result.file)}.`, { kind: 'success', action: { label: 'Show in File Explorer', onClick: () => reveal(result.file) } });
    } catch (e) { toast(e.message, { kind: 'error' }); }
  };

  const undone = (e) => { if (file && e.detail.includes(file)) replace(resultHost); };
  const restored = (e) => { if (file && e.detail.includes(file) && phase === 'idle') showResult(); };
  window.addEventListener('toolshed:undone', undone);
  window.addEventListener('toolshed:restored', restored);
  api.onClose(() => {
    closed = true;
    window.removeEventListener('toolshed:undone', undone);
    window.removeEventListener('toolshed:restored', restored);
    if (phase === 'recording') leave();
    else if (starting) starting.then(leave, () => {});
  });

  api.primary = () => (phase === 'recording' ? stop() : start());
  paint();
  load().then(async () => {
    const status = await api.call('status').catch(() => null);
    if (status?.recording && phase === 'idle' && !closed) { time.textContent = formatTime(Math.floor(status.elapsed)); follow(); }
  });
}
