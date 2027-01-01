// Battery health. The page for BatteryHealthTool (MacTools.swift).
import { h, replace, button, setting, panel, valueRow, infoBar, openUrl, openPath } from '../kit.js';
import { section, working, oops, meter, refreshButton } from './_system.js';

const COLORS = { good: 'var(--ok)', fair: 'var(--warn)', poor: 'var(--bad)' };

export default function batteryHealth(root, api) {
  const host = section(working('Reading the battery…'));
  root.append(host);

  async function load() {
    let read;
    try { read = await api.call('read'); } catch (e) { replace(host, infoBar('error', '', e.message, refreshButton(load))); return; }
    const report = button('Full report', {
      icon: 'ui.document', title: 'Windows’ own report: capacity over time and recent use',
      onClick: async () => { try { openPath((await api.call('report')).path); } catch (e) { oops(e); } },
    });
    const settings = setting({ title: 'Power and battery', caption: 'Battery saver and what has been using the battery.', icon: 'ui.battery' },
      read.present && report, button('Open in Settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:batterysaver') }));
    if (!read.present) {
      replace(host, infoBar('info', '', read.note, refreshButton(load)), h('div.rows', { style: { marginTop: '12px' } }, settings));
      return;
    }
    const batteries = read.batteries.flatMap((b) => [
      h('div.group-head', h('span.grow', [b.manufacturer, b.name].filter(Boolean).join(' ') || 'Battery')),
      h('div.rows',
        h('div.setting.tall', h('div.row', { style: { gap: '20px' } },
          h('div', { style: { font: '600 40px/52px var(--font-display)', color: COLORS[b.color] || 'var(--text-2)' } }, b.health === null ? '–' : `${b.health}%`),
          h('div', h('div.strong', 'Maximum capacity'), b.condition && h('div.dim', `Condition: ${b.condition}`), b.capacity_text && h('div.dim', b.capacity_text))),
          b.health !== null && meter(b.health / 100, { color: COLORS[b.color], label: 'Maximum capacity' })),
        panel('Details', b.rows.map((r) => valueRow(r.label, r.value)),
          read.minutes_left ? valueRow('Time left', `${Math.floor(read.minutes_left / 60)} h ${read.minutes_left % 60} min`) : null)),
    ]);
    replace(host, batteries, h('div.group-head', h('span.grow', 'More'), refreshButton(load)), h('div.rows', settings));
  }

  load();
}
