// Display control: brightness, contrast and volume. The page for DisplayControlTool (SystemTools.swift).
import { h, replace, button, icon, infoBar, openUrl } from '../kit.js';
import { section, working, oops, refreshButton } from './_system.js';

const FEATURES = [['brightness', 'Brightness', 'ui.brightness'], ['contrast', 'Contrast', 'ui.eye'], ['volume', 'Volume', 'ui.speaker']];

export default function displayControl(root, api) {
  const host = section();
  root.append(host);

  function slider(display, [feature, label, glyph]) {
    const shown = h('span.num.dim', { style: { minWidth: '44px', textAlign: 'right' } });
    const range = h('input', { type: 'range', min: 0, max: 100, step: 1, value: display[feature], 'aria-label': `${label}, ${display.name}`, style: { width: '240px' } });
    const paint = () => { shown.textContent = `${range.value}%`; range.style.setProperty('--fill', `${range.value}%`); };
    // A monitor takes a moment for each change, so one goes at a time and the latest wins.
    let sending = false, next = null;
    const send = async () => {
      if (sending) return;
      sending = true;
      while (next !== null) {
        const value = next;
        next = null;
        try { await api.call('set', { id: display.id, feature, value }); } catch (e) { oops(e); }
      }
      sending = false;
    };
    range.addEventListener('input', paint);
    range.addEventListener('change', () => { next = +range.value; send(); });
    paint();
    return h('div.setting', icon(glyph, 20), h('div.what', label), h('div.control', range, shown));
  }

  async function load() {
    replace(host, working('Looking for displays…'));
    let list;
    try { list = await api.call('list'); } catch (e) { replace(host, infoBar('error', '', e.message, refreshButton(load))); return; }
    const cards = list.displays.map((d) => {
      const sliders = FEATURES.filter(([f]) => d[f] !== undefined).map((f) => slider(d, f));
      return [
        h('div.group-head', d.internal ? `${d.name} (built in)` : d.name),
        h('div.rows', sliders.length ? sliders : h('div.note', d.internal ? 'This screen’s brightness can’t be set from here.' : 'This display doesn’t accept these controls.')),
      ];
    });
    replace(host,
      list.note && infoBar('info', '', list.note),
      cards,
      h('div.row', { style: { marginTop: '12px' } },
        button('Display settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:display') }),
        h('div.grow'), refreshButton(load)),
      h('div.note.caption', 'External monitors are controlled over DDC/CI. Some docks, adapters and TVs don’t pass it through.'));
  }

  load();
}
