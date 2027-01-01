// Disk speed test. The page for DiskSpeedTool (SystemTools.swift).
import { h, replace, button, setting, progressBar, formatBytes, infoBar } from '../kit.js';
import { section, stat, working } from './_system.js';

export default async function diskSpeed(root, api) {
  const host = section(working('Looking for drives…'));
  root.append(host);
  const { drives, sizes_gb: sizes, default_gb: fallback } = await api.call('drives');
  let size = api.get('sizeGB', fallback);
  let running = null;

  const drive = h('select.input', { 'aria-label': 'Drive' }, drives.map((d) => h('option', { value: d.path }, `${d.name} (${formatBytes(d.free)} free)`)));
  const remembered = api.get('drive', null);
  if (drives.some((d) => d.path === remembered)) drive.value = remembered;
  drive.addEventListener('change', () => api.set('drive', drive.value));

  const sizePick = h('div.segmented', { role: 'radiogroup', 'aria-label': 'Test size' }, sizes.map((gb) => h(`button${gb === size ? '.on' : ''}`, {
    type: 'button', role: 'radio', onclick: (e) => {
      sizePick.querySelector('.on')?.classList.remove('on');
      e.currentTarget.classList.add('on');
      size = gb;
      api.set('sizeGB', gb);
    },
  }, `${gb} GB`)));

  const write = stat('Write'), read = stat('Read');
  const note = h('div');
  const foot = h('div.row', { style: { marginTop: '12px' } });
  const bar = progressBar();
  const phase = h('span.dim');
  const speed = (mbps) => `${Math.round(mbps).toLocaleString()} MB/s`;

  api.on('progress', ({ phase: at, mbps }) => {
    if (!running) return;
    phase.textContent = at === 'write' ? 'Writing…' : 'Reading…';
    (at === 'write' ? write : read).set(speed(mbps));
  });

  function paintFoot() {
    replace(foot, running
      ? [h('div.grow', phase, bar.el), button('Cancel', { onClick: () => running?.cancel() })]
      : [h('div.grow'), button('Start test', { accent: true, large: true, title: 'Ctrl+Enter', disabled: !drives.length, onClick: start })]);
    drive.disabled = !!running;
    for (const b of sizePick.children) b.disabled = !!running;
  }

  async function start() {
    if (running || !drives.length) return;
    write.set(null); read.set(null); replace(note); bar.set(null); phase.textContent = 'Preparing…';
    running = api.call('run', { drive: drive.value, size_gb: size }, { onProgress: (f) => bar.set(f) });
    paintFoot();
    try {
      const result = await running;
      write.set(speed(result.write));
      read.set(speed(result.read));
    } catch (e) {
      write.set(null); read.set(null);
      if (!e.cancelled) replace(note, infoBar('error', '', e.message));
    }
    running = null;
    paintFoot();
  }

  api.primary = start;
  api.escape = () => running?.cancel();
  replace(host,
    h('div.rows',
      setting({ title: 'Drive', icon: 'ui.drive' }, drive),
      setting({ title: 'Test size', caption: 'Writes a temporary file, reads it back with caching off, then deletes it.', icon: 'ui.document' }, sizePick)),
    h('div.sys-stats', { style: { marginTop: '12px' } }, write.el, read.el),
    h('div', { style: { marginTop: '12px' } }, note), foot);
  paintFoot();
}
