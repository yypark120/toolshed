// Network speed test. The page for SpeedTestTool (MacTools.swift).
import { h, replace, button, setting, progressBar, infoBar, openUrl } from '../kit.js';
import { section, stat } from './_system.js';

const PHASES = { latency: 'Measuring delay…', download: 'Downloading…', upload: 'Uploading…' };

export default function speedTest(root, api) {
  const down = stat('Download'), up = stat('Upload'), rpm = stat('Responsiveness');
  const latency = stat('Idle delay'), loaded = stat('Delay under load'), jitter = stat('Jitter');
  const note = h('div');
  const foot = h('div.row', { style: { marginTop: '12px' } });
  const bar = progressBar();
  const phase = h('span.dim', { role: 'status' });
  let running = null, done = false;

  const mbps = (v) => `${v < 10 ? v.toFixed(1) : Math.round(v).toLocaleString()} Mbps`;
  const ms = (v) => `${Math.round(v)} ms`;

  api.on('progress', (p) => {
    if (!running) return;
    phase.textContent = PHASES[p.phase] || '';
    if (p.phase === 'latency') latency.set(p.latency_ms ? ms(p.latency_ms) : null);
    else (p.phase === 'download' ? down : up).set(mbps(p.current_mbps ?? p.mbps));
  });

  function paintFoot() {
    replace(foot, running
      ? [h('div.grow', phase, bar.el), button('Cancel', { onClick: () => running?.cancel() })]
      : [h('div.grow'), button(done ? 'Test again' : 'Start test', { accent: true, large: true, title: 'Ctrl+Enter', onClick: start })]);
  }

  async function start() {
    if (running) return;
    for (const s of [down, up, rpm, latency, loaded, jitter]) s.set(null);
    replace(note); bar.set(null); phase.textContent = 'Connecting…';
    running = api.call('run', {}, { onProgress: (f) => bar.set(f) });
    paintFoot();
    try {
      const r = await running;
      down.set(mbps(r.down_mbps)); up.set(mbps(r.up_mbps));
      rpm.set(r.rpm ? `${Math.round(r.rpm).toLocaleString()} RPM` : null);
      latency.set(ms(r.latency_ms)); jitter.set(ms(r.jitter_ms));
      loaded.set(r.loaded_latency_ms ? ms(r.loaded_latency_ms) : null);
      done = true;
    } catch (e) {
      for (const s of [down, up, latency]) s.set(null);
      if (!e.cancelled) replace(note, infoBar('error', '', e.message));
    }
    running = null;
    paintFoot();
  }

  api.primary = start;
  api.escape = () => running?.cancel();
  root.append(section(
    h('div.sys-stats', down.el, up.el, rpm.el),
    h('div.sys-stats', { style: { marginTop: '4px' } }, latency.el, loaded.el, jitter.el),
    h('div', { style: { marginTop: '12px' } }, note), foot,
    h('div.rows', { style: { marginTop: '12px' } },
      setting({ title: 'How it’s measured', caption: 'Takes about 20 seconds against Cloudflare’s speed test servers (speed.cloudflare.com), which see your IP address. A fast connection uses a few hundred MB of data. Responsiveness is round trips per minute while the line is busy; higher is better.', icon: 'ui.globe' },
        button('Network settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:network-status') })))));
  paintFoot();
}
