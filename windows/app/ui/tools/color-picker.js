// Color Picker: take a color from anywhere on screen, or from a picture's main colors, and copy it
// in the format you need.
// The Windows page for ColorPickerTool in ImageTools.swift; the formats and the history are in
// crates/tools-images/src/color.rs.
import { h, replace, button, panel, css, valueRow, pickScreen, toast, onDrop, pickFiles, fileUrl, baseName, spinner } from '../kit.js';

css(`
.color-picker-body { display: flex; gap: 16px; align-items: flex-start; }
.color-picker-swatch { width: 112px; height: 112px; flex: none; border-radius: var(--radius); border: 1px solid var(--control-stroke-bottom); transition: background-color var(--normal) var(--ease); }
.color-picker-swatch.empty { background: var(--control-pressed); }
.color-picker-history { display: flex; flex-wrap: wrap; gap: 8px; }
.color-picker-image { display: block; max-width: 100%; max-height: 220px; margin: 0 auto 12px; border-radius: var(--radius); }
.color-picker-palette { display: grid; grid-template-columns: repeat(6, minmax(0, 1fr)); gap: 10px; min-height: 64px; }
.color-picker-chip { display: flex; flex-direction: column; gap: 4px; padding: 0; border: 0; background: none; color: inherit; align-items: stretch; min-width: 0; }
.color-picker-chip > i { height: 44px; border-radius: var(--radius); border: 1px solid var(--control-stroke-bottom); }
.color-picker-chip > span { font-size: 12px; text-align: center; }
.color-picker-dot { width: 28px; height: 28px; padding: 0; border-radius: 50%; border: 1px solid var(--control-stroke-bottom); }
.color-picker-dot.on { box-shadow: 0 0 0 2px var(--solid), 0 0 0 4px var(--accent); }
`);

const ACCEPTS = ['jpg', 'jpeg', 'png', 'heic', 'heif', 'tif', 'tiff', 'webp', 'gif', 'bmp', 'avif', 'ico'];

export default function colorPicker(root, api) {
  // `palette` is null while the picture's colors are being worked out.
  const state = { color: null, history: [], picking: false, path: null, image: null, palette: null };
  const imageHost = h('div');
  const colorCard = h('section.card');
  const historyHost = h('div');
  const pickButton = button('Pick color', { accent: true, large: true, icon: 'ui.eyedropper', title: 'Ctrl+Enter', onClick: pick });
  const chooseButton = button('Choose image…', { icon: 'ui.image', large: true, onClick: async () => use(await pickFiles({ multiple: false, accepts: ACCEPTS })) });
  root.append(imageHost, colorCard, h('div.row', h('div.grow'), chooseButton, pickButton), historyHost);
  onDrop(root.closest('.page') || root, (paths) => use(paths));

  async function use(paths) {
    const path = paths.find((p) => ACCEPTS.includes(p.split('.').pop().toLowerCase()));
    if (!path) {
      if (paths.length) toast('This tool takes pictures.', { kind: 'warning' });
      return;
    }
    Object.assign(state, { path, image: null, palette: null });
    paintImage();
    try {
      const out = await api.call('colors', { path });
      if (path !== state.path) return;
      Object.assign(state, { image: out.image, palette: out.colors });
      if (out.colors.length) state.color = out.colors[0];
    } catch (e) {
      if (path !== state.path) return;
      state.palette = [];
      toast(e.message || String(e), { kind: 'error' });
    }
    paintImage();
    paint();
  }

  function paintImage() {
    if (!state.path) { replace(imageHost); return; }
    replace(imageHost, panel({ title: 'Main colors', actions: h('span.dim.clip', { title: state.path }, baseName(state.path)) },
      state.image && h('img.color-picker-image', { src: fileUrl(state.image), alt: baseName(state.path), draggable: false }),
      !state.palette ? h('div.color-picker-palette', spinner())
        : !state.palette.length ? h('div.dim', 'Couldn’t read any colors from that image.')
        : h('div.color-picker-palette', state.palette.map((entry) => h('button.color-picker-chip', {
          type: 'button', title: `Use ${entry.hex}`, 'aria-label': entry.hex, onclick: () => add(entry),
        }, h('i', { style: { backgroundColor: entry.hex } }), h('span.mono', entry.hex))))));
  }

  /** Shows a color and remembers it. */
  async function add({ r, g, b }) {
    try {
      Object.assign(state, await api.call('pick', { r, g, b }));
      paint();
    } catch (e) {
      toast(e.message || String(e), { kind: 'error' });
    }
  }

  async function pick() {
    if (state.picking) return;
    state.picking = true;
    pickButton.disabled = true;
    try {
      const picked = await pickScreen('color');
      if (picked) await add(picked);
    } catch (e) {
      toast(e.message || String(e), { kind: 'error' });
    }
    state.picking = false;
    pickButton.disabled = false;
    pickButton.focus();
  }

  async function clear() {
    try { state.history = await api.call('clear'); } catch (e) { toast(e.message, { kind: 'error' }); }
    paint();
    pickButton.focus();
  }

  function paint() {
    const color = state.color;
    replace(colorCard, h('div.color-picker-body',
      color
        ? h('div.color-picker-swatch', { role: 'img', 'aria-label': `Color ${color.hex}`, style: { backgroundColor: color.hex } })
        : h('div.color-picker-swatch.empty'),
      color
        ? h('div.grow', color.rows.map((row) => valueRow(row.label, row.value)))
        : h('div.grow.dim', 'Click Pick color, then click anywhere on screen. Or drop an image to see its main colors.')));

    if (!state.history.length) { replace(historyHost); return; }
    replace(historyHost, panel({ title: 'Recent colors', actions: button('Clear', { subtle: true, onClick: clear }) },
      h('div.color-picker-history', state.history.map((entry) => h(`button.color-picker-dot${entry.hex === color?.hex ? '.on' : ''}`, {
        type: 'button', title: entry.hex, 'aria-label': `Show ${entry.hex}`, style: { backgroundColor: entry.hex },
        onclick: (e) => {
          const at = [...e.currentTarget.parentNode.children].indexOf(e.currentTarget);
          state.color = entry;
          paint();
          historyHost.querySelectorAll('.color-picker-dot')[at]?.focus(); // repainting must not drop the focus
        },
      })))));
  }

  api.primary = pick;
  paint();
  if (api.files.length) use(api.files);
  // The colors picked earlier in this run of the app.
  api.call('history').then((history) => {
    state.history = history;
    if (!state.path) state.color ??= history[0] ?? null;
    paint();
  }).catch(() => {});
}
