// Eject all disks. The page for EjectDisksTool (SystemTools.swift).
import { h, replace, button, setting, infoBar, openUrl } from '../kit.js';
import { section, working, ask, refreshButton } from './_system.js';

export default function ejectDisks(root, api) {
  const host = section(working('Looking for drives…'));
  root.append(host);
  let volumes = [], busy = false, outcome = null;

  async function load() {
    try {
      const list = await api.call('list');
      volumes = list.volumes;
      paint(list.note);
    } catch (e) { replace(host, infoBar('error', '', e.message, refreshButton(load))); }
  }

  async function eject(action, args) {
    if (busy) return;
    busy = true; outcome = null;
    paint();
    try {
      const result = await api.call(action, args);
      volumes = result.volumes;
      outcome = infoBar(result.failed.length ? 'warning' : 'success', '', result.message);
    } catch (e) { outcome = infoBar('error', '', e.message); }
    busy = false;
    paint();
  }

  async function ejectAll() {
    if (!volumes.length) return;
    const names = volumes.map((v) => `${v.name} (${v.path})`).join(', ');
    if (!await ask('Eject all drives?', `Close anything that is open from these first: ${names}.`, 'Eject all')) return;
    eject('eject_all');
  }

  function paint(note) {
    const rows = volumes.map((v) => setting({ title: `${v.name} (${v.path})`, caption: v.kind, icon: v.kind === 'USB drive' ? 'ui.usb' : 'ui.drive' },
      button('Eject', { icon: 'ui.eject', disabled: busy, onClick: () => eject('eject', { path: v.path }) })));
    replace(host,
      outcome && h('div', { style: { marginBottom: '12px' } }, outcome),
      volumes.length ? h('div.rows', rows) : infoBar('info', '', note || 'No external drives or disk images are mounted.'),
      busy && h('div', { style: { marginTop: '12px' } }, working('Ejecting…')),
      h('div.row', { style: { marginTop: '12px' } },
        button('Open in Settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:disksandvolumes') }),
        h('div.grow'), refreshButton(load),
        button('Eject all', { accent: true, icon: 'ui.eject', disabled: busy || !volumes.length, title: 'Ctrl+Enter', onClick: ejectAll })));
  }

  api.primary = ejectAll;
  load();
}
