// Record audio: one button, the time and a level meter. The Windows page for RecordAudioTool in
// CreativeTools.swift; the work is in crates/tools-capture/src/voice.rs.
import { h, replace, icon, css, setting, progressBar, panel, mediaPreview, savedResult, infoBar, toast, settings, formatTime, baseName, folderName, reveal } from '../kit.js';

css(`
.record-audio-card { display: flex; align-items: center; gap: 24px; padding: 24px; }
.record-audio-button { display: grid; place-items: center; width: 72px; height: 72px; flex: none; border-radius: 50%; border: 1px solid rgba(255, 255, 255, 0.08); background: var(--accent); color: var(--on-accent); transition: background var(--fast), transform var(--fast) var(--ease); }
.record-audio-button:hover { background: var(--accent-hover); }
.record-audio-button:active { background: var(--accent-pressed); transform: scale(0.94); }
.record-audio-button:disabled { background: var(--text-disabled); }
.record-audio-button:focus-visible { border-radius: 50%; outline-offset: 3px; }
.record-audio-button.on { background: var(--bad); }
.record-audio-time { font: 600 28px/36px var(--font-display); }
.record-audio-meter { max-width: 280px; margin-top: 8px; }
.record-audio-meter .progress { height: 6px; border-radius: 3px; }
`);

export default function recordAudio(root, api) {
  // "idle" → "starting" → "recording" → "stopping" → "idle"
  let phase = 'idle';
  let file = null, defaultFolder = '';
  let starting = null, generation = 0, closed = false;

  const action = h('button.record-audio-button', { type: 'button', onclick: () => toggle() });
  const time = h('div.record-audio-time.num', { role: 'timer' }, 'Ready');
  const meter = progressBar();
  meter.set(0);
  meter.el.setAttribute('aria-label', 'Microphone level');
  const microphone = h('select.input', { 'aria-label': 'Microphone', style: { maxWidth: '340px' }, onchange: (e) => api.set('device', e.target.value) }, h('option', { value: '' }, 'Default microphone'));
  const errorHost = h('div');
  const where = h('div.caption');
  const resultHost = h('div');

  root.append(
    h('section.card.record-audio-card', action, h('div.grow', time, h('div.record-audio-meter', meter.el))),
    errorHost,
    setting({ title: 'Microphone', icon: 'ui.mic' }, microphone),
    where,
    resultHost,
  );

  function paint() {
    const live = phase === 'recording' || phase === 'stopping';
    const label = live ? 'Stop recording' : 'Start recording';
    replace(action, icon(live ? 'ui.stop' : 'ui.mic', 32));
    action.classList.toggle('on', live);
    action.setAttribute('aria-label', label);
    action.title = `${label} (Ctrl+Enter)`;
    delete action.dataset.tip; // the tooltip re-reads the title
    action.disabled = phase === 'starting' || phase === 'stopping';
    microphone.disabled = phase !== 'idle';
    if (phase === 'idle') { time.textContent = 'Ready'; meter.set(0); }
    const folder = settings.saveFolder || defaultFolder;
    where.textContent = folder ? `Saved to ${baseName(folder)}.` : '';
    where.title = folder;
  }

  function fail(message) {
    replace(errorHost, message ? infoBar('error', '', message) : null);
  }

  const toggle = () => (phase === 'recording' ? stop() : start());

  async function start() {
    if (phase !== 'idle') return;
    fail('');
    phase = 'starting';
    replace(resultHost);
    paint();
    time.textContent = formatTime(0);
    starting = api.call('start', { device: microphone.value, folder: settings.saveFolder || undefined });
    try {
      await starting;
    } catch (e) {
      phase = 'idle';
      fail(e.message);
      paint();
      return;
    } finally { starting = null; }
    if (!closed) follow();
  }

  /** Shows a running recording, and notices when it ends by itself (an unplugged microphone). */
  function follow() {
    phase = 'recording';
    const mine = ++generation;
    paint();
    api.call('watch')
      .then((status) => { if (mine === generation && phase === 'recording' && !status.recording) stop(status.error); })
      .catch(() => {});
  }

  async function stop(why) {
    if (phase !== 'recording') return;
    phase = 'stopping';
    paint();
    try {
      const { file: saved } = await api.call('stop');
      if (saved) {
        file = saved;
        api.recordSave(file);
        showResult();
      }
      if (typeof why === 'string') fail(why);
    } catch (e) { fail(e.message); }
    phase = 'idle';
    paint();
  }

  function showResult() {
    replace(resultHost, file && panel('Result', mediaPreview(file, { height: 80 }), savedResult(file, { onMoved: (path) => { file = path; } })));
  }

  api.on('record-level', ({ level, elapsed }) => {
    if (phase !== 'recording') return;
    meter.set(Math.min(1, Math.max(0, level)));
    time.textContent = formatTime(elapsed);
  });

  // Nothing could stop it once this page is gone.
  const leave = async () => {
    try {
      const { file: saved } = await api.call('stop');
      if (!saved) return;
      api.recordSave(saved);
      toast(`Saved ${baseName(saved)} in ${folderName(saved)}.`, { kind: 'success', action: { label: 'Show in File Explorer', onClick: () => reveal(saved) } });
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

  api.primary = toggle;
  paint();
  api.call('status').then((status) => {
    if (closed) return;
    defaultFolder = status.folder;
    const chosen = api.get('device', '');
    replace(microphone, h('option', { value: '' }, 'Default microphone'),
      status.devices.map((d) => h('option', { value: d.id, selected: d.id === chosen }, d.default ? `${d.name} (default)` : d.name)));
    if (!status.devices.length) fail('No microphone found. Connect one, then open this page again.');
    if (status.recording && phase === 'idle') follow();
    else paint();
  }).catch((e) => fail(e.message));
}
