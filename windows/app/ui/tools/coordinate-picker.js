// Coordinate Picker: click a point on screen to record it, or drag to measure.
// The Windows page for CoordinatePickerTool (DevTools.swift); the history is in
// crates/tools-dev/src/coords.rs, and the overlay is the app's screen picker.
import { h, replace, button, setting, group, valueRow, pickScreen, copyText, toast } from '../kit.js';

export default function coordinatePicker(root, api) {
  let picking = false;
  const pick = button('Pick', { accent: true, large: true, icon: 'ui.target', title: 'Ctrl+Enter', onClick: () => start() });
  const history = h('div.col', { style: { gap: '12px' } });
  root.append(
    setting({ title: 'Pick a point anywhere on screen', caption: 'Click to record its coordinates (screen pixels, from the top left). Drag to measure a width and height, which is also copied. Esc cancels.', icon: 'scope' }, pick),
    h('div.note.caption', 'The picker covers the screen the pointer is on. For another screen, move the pointer there and press Ctrl+Enter.'),
    history);

  function paint(rows) {
    if (!rows.length) { replace(history); return; }
    replace(history, group('Picked', [h('section.card', rows.map((r) => valueRow(r.label, r.value)))],
      button('Clear', { subtle: true, onClick: async () => paint((await api.call('clear')).rows) })));
  }

  async function start() {
    if (picking) return;
    picking = true;
    try {
      const picked = await pickScreen('measure');
      if (picked) {
        const out = await api.call('add', picked);
        paint(out.rows);
        if (out.copy && (await copyText(out.copy))) toast(`Copied ${out.copy}.`, { kind: 'success' });
      }
    } catch (e) {
      toast(e.message || String(e), { kind: 'error' });
    }
    picking = false;
  }

  api.primary = start;
  api.call('list').then((out) => paint(out.rows)).catch((e) => toast(e.message, { kind: 'error' }));
  pick.focus();
}
