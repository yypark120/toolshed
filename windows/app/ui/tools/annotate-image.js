// Annotate Image: draw arrows, boxes, highlights and text on a picture, then save a copy. The
// canvas shows the marks as you draw them; crates/tools-images/src/annotate.rs draws the same
// shapes into the saved file at full size. The port of AnnotateImageTool in NewTools.swift.
import { h, replace, button, panel, css, fileDrop, fileUrl, form, baseName, savedResult, infoBar, confirmDialog, toast } from '../kit.js';

css(`
.annotate-image-stage { display: grid; place-items: center; }
.annotate-image-stage canvas { touch-action: none; cursor: crosshair; border-radius: var(--radius); box-shadow: 0 0 0 1px var(--control-stroke-bottom); max-width: 100%; }
`);

const ACCEPTS = ['jpg', 'jpeg', 'png', 'heic', 'heif', 'tif', 'tiff', 'webp', 'gif', 'bmp', 'avif', 'ico'];
const FIELDS = [
  { id: 'shape', label: 'Draw', type: 'select', segmented: true, default: 'arrow',
    options: [{ value: 'arrow', label: 'Arrow' }, { value: 'box', label: 'Box' }, { value: 'highlight', label: 'Highlight' }, { value: 'text', label: 'Text' }] },
  { id: 'text', label: 'Text', type: 'text', default: '', placeholder: 'Type, then click the picture', help: '', showIf: { field: 'shape', anyOf: ['text'] } },
  { id: 'color', label: 'Color', type: 'color', default: '#ff3b30' },
  { id: 'thickness', label: 'Thickness', type: 'slider', min: 0.5, max: 3, step: 0.1, default: 1, unit: '×' },
];

export default function annotateImage(root, api) {
  const state = { path: null, width: 0, height: 0, img: null, marks: [], live: null, saved: false, saving: false, turn: 0 };
  const drop = fileDrop(root, { accepts: ACCEPTS, label: 'Drop an image here', onFiles: (files) => open(files[0]) });
  const editor = h('div.stack');
  const result = h('div');
  const name = h('span.clip.dim');
  const canvas = h('canvas', { role: 'img' });
  const stage = h('div.annotate-image-stage', canvas);
  const saved = api.get('thickness');
  const options = form(FIELDS, (values, id) => { if (id === 'thickness') api.set('thickness', values.thickness); }, typeof saved === 'number' ? { thickness: saved } : {});
  const undo = button('Undo mark', { icon: 'ui.undo', onClick: () => change(state.marks.slice(0, -1)) });
  const clear = button('Clear', { onClick: () => change([]) });
  const save = button('Save copy', { accent: true, large: true, title: 'Ctrl+Enter', onClick: write });
  editor.append(
    panel({ title: 'Picture', actions: h('div.row', name, button('Choose image…', { onClick: drop.choose })) }, stage),
    options.el,
    h('div.row', undo, clear, h('div.grow'), save),
    result,
  );
  editor.hidden = true;
  root.append(drop.el, editor);

  function change(marks) {
    state.marks = marks;
    state.saved = false;
    replace(result);
    paint();
  }

  async function open(path) {
    if (!path || path === state.path) return;
    if (state.marks.length && !state.saved && !(await confirmDialog({ title: `Open “${baseName(path)}” instead?`, body: 'Marks you haven’t saved will be lost.', confirm: 'Open' }))) return;
    const mine = ++state.turn;
    try {
      const info = await api.call('open', { path });
      const img = new Image();
      img.src = fileUrl(info.image);
      await img.decode();
      if (mine !== state.turn) return;
      Object.assign(state, { path, img, width: info.width, height: info.height, marks: [], live: null, saved: false });
      name.textContent = baseName(path);
      name.title = path;
      canvas.setAttribute('aria-label', `${baseName(path)}, with your marks`);
      drop.el.hidden = true;
      editor.hidden = false;
      replace(result);
      fit();
    } catch (e) {
      toast(e.message || String(e), { kind: 'error' });
    }
  }

  /** The canvas as large as the card allows, but never taller than most of the window. */
  function fit() {
    if (!state.img || !stage.clientWidth) return;
    const scale = Math.min(stage.clientWidth / state.width, (innerHeight * 0.55) / state.height, 1);
    const width = Math.max(1, state.width * scale), height = Math.max(1, state.height * scale);
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    canvas.width = Math.round(width * devicePixelRatio);
    canvas.height = Math.round(height * devicePixelRatio);
    paint();
  }

  function paint() {
    undo.disabled = clear.disabled = !state.marks.length;
    save.disabled = !state.marks.length || state.saving;
    if (!state.img) return;
    const ctx = canvas.getContext('2d');
    ctx.setTransform(canvas.width / state.width, 0, 0, canvas.height / state.height, 0, 0);
    ctx.imageSmoothingQuality = 'high';
    ctx.clearRect(0, 0, state.width, state.height);
    ctx.drawImage(state.img, 0, 0, state.width, state.height);
    for (const mark of state.live ? [...state.marks, state.live] : state.marks) drawMark(ctx, mark);
  }

  function drawMark(ctx, { shape, start, end, color, width, text }) {
    ctx.save();
    ctx.strokeStyle = ctx.fillStyle = color;
    ctx.lineWidth = width;
    ctx.lineCap = ctx.lineJoin = 'round';
    const x = Math.min(start[0], end[0]), y = Math.min(start[1], end[1]);
    const w = Math.abs(end[0] - start[0]), t = Math.abs(end[1] - start[1]);
    if (shape === 'box') {
      ctx.strokeRect(x, y, w, t);
    } else if (shape === 'highlight') {
      ctx.globalCompositeOperation = 'multiply';
      ctx.globalAlpha = 0.4;
      ctx.fillRect(x, y, w, t);
    } else if (shape === 'arrow') {
      const angle = Math.atan2(end[1] - start[1], end[0] - start[0]);
      const head = width * 4;
      const back = (turn, length) => [end[0] - length * Math.cos(angle + turn), end[1] - length * Math.sin(angle + turn)];
      ctx.beginPath();
      ctx.moveTo(...start);
      ctx.lineTo(...back(0, head * 0.7)); // stops inside the head, so the tip stays sharp
      ctx.stroke();
      ctx.beginPath();
      ctx.moveTo(...end);
      ctx.lineTo(...back(Math.PI / 7, head));
      ctx.lineTo(...back(-Math.PI / 7, head));
      ctx.closePath();
      ctx.fill();
    } else {
      const size = width * 6;
      ctx.font = `bold ${size}px "Segoe UI"`;
      ctx.fillText(text, end[0], end[1] + size * 1.079); // Segoe UI's ascent: the click is the top left
    }
    ctx.restore();
  }

  // MARK: Drawing

  function markFrom(a, b) {
    const unit = Math.max(2, Math.max(state.width, state.height) / 250);
    const { shape, color, thickness, text } = options.values;
    return { shape, start: a, end: b, color, width: unit * thickness, text };
  }
  const point = (e) => {
    const r = canvas.getBoundingClientRect();
    return [(e.clientX - r.left) * (state.width / r.width), (e.clientY - r.top) * (state.height / r.height)];
  };
  let press = null;
  canvas.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    canvas.setPointerCapture(e.pointerId);
    press = { at: point(e), x: e.clientX, y: e.clientY };
    state.live = markFrom(press.at, press.at);
    paint();
  });
  canvas.addEventListener('pointermove', (e) => {
    if (!press) return;
    state.live = markFrom(press.at, point(e));
    paint();
  });
  canvas.addEventListener('pointerup', (e) => {
    if (!press) return;
    const mark = markFrom(press.at, point(e));
    // A click places text; the shapes need a drag.
    const keep = mark.shape === 'text' ? !!mark.text : Math.hypot(e.clientX - press.x, e.clientY - press.y) > 3;
    press = state.live = null;
    if (keep) change([...state.marks, mark]); else paint();
  });
  const abandon = () => { press = state.live = null; paint(); };
  canvas.addEventListener('pointercancel', abandon);

  async function write() {
    if (!state.marks.length || state.saving) return;
    state.saving = true;
    paint();
    const { path, marks } = state, mine = state.turn;
    try {
      const { output } = await api.call('save', { path, marks });
      const out = await api.place(output);
      await api.recordSave(out);
      if (mine === state.turn && marks === state.marks) {
        state.saved = true;
        replace(result, panel('Result', savedResult(out), h('div.caption', 'Drag the result to File Explorer or another app. Ctrl+Z moves it to the Recycle Bin.')));
        result.scrollIntoView({ block: 'nearest' });
      }
    } catch (e) {
      replace(result, infoBar('error', '', e.message || String(e)));
    }
    state.saving = false;
    paint();
  }

  const observer = new ResizeObserver(() => fit());
  observer.observe(stage);
  addEventListener('resize', fit);
  api.onClose(() => { state.turn++; observer.disconnect(); removeEventListener('resize', fit); });
  api.primary = write;
  api.escape = abandon;
  if (api.files.length) drop.take(api.files);
}
