// Sign PDF: draw or type a signature, click to place it, save a signed copy.
// The Windows page for SignPDFTool (DocTools.swift); the work is in
// crates/tools-ocr/src/tools/sign_pdf.rs.
import { h, replace, button, css, panel, form, fileDrop, infoBar, toast, savedResult, fileUrl, plural } from '../kit.js';
import { place, pointOn, pageViewer, pdfCard, askBeforeReplacing } from './ocr-pages.js';

// A signature is dark ink on paper, so the places that show it stay white in either theme.
css(`
.sign-pdf-pad { position: relative; width: 360px; max-width: 100%; height: 130px; background: #fff; border: 1px solid var(--control-stroke); border-radius: var(--radius); overflow: hidden; }
.sign-pdf-pad canvas { position: absolute; inset: 0; width: 100%; height: 100%; cursor: crosshair; touch-action: none; }
.sign-pdf-pad .line { position: absolute; left: 20px; right: 20px; bottom: 30px; height: 1px; background: rgba(0, 0, 0, 0.2); pointer-events: none; }
.sign-pdf-pad .hint { position: absolute; inset: 0; display: grid; place-items: center; color: #767676; pointer-events: none; }
.sign-pdf-styles { display: grid; grid-template-columns: repeat(4, minmax(0, 132px)); gap: 8px; }
.sign-pdf-style { display: grid; place-items: center; height: 44px; padding: 4px 8px; background: #fff; color: #000; font: inherit; border: 2px solid transparent; border-radius: var(--radius); }
.sign-pdf-style[aria-checked="true"] { border-color: var(--accent); }
.sign-pdf-style img, .sign-pdf-shown img { max-width: 100%; max-height: 100%; }
.sign-pdf-shown { display: flex; align-items: center; justify-content: center; height: 56px; width: fit-content; min-width: 140px; max-width: 360px; padding: 6px 12px; background: #fff; border-radius: var(--radius); }
.sign-pdf-big { height: 100px; width: 360px; max-width: 100%; }
.sign-pdf-stamp { position: absolute; cursor: move; touch-action: none; outline: 1px dashed rgba(0, 95, 184, 0.6); }
.sign-pdf-stamp > img { width: 100%; height: 100%; display: block; pointer-events: none; }
.sign-pdf-stamp:focus-visible { outline: 2px solid var(--accent); }
.sign-pdf-placing .ocr-layer { cursor: crosshair; }
`);

const INK = 'rgb(13, 26, 89)';
const SCALE = 3;

export default function signPdf(root, api) {
  const state = {
    path: null, pages: [], stamps: [], placing: false, busy: false, saved: null,
    mode: api.get('mode', 'draw'), style: api.get('style', 'script'), name: api.get('name', ''), width: api.get('width', 180),
    styles: [], signature: null, strokes: [],
  };
  let viewer = null, ui = null, previewTimer = null, previewTurn = 0;

  // MARK: The signature

  const canvas = h('canvas', { width: 360 * SCALE, height: 130 * SCALE, role: 'img', 'aria-label': 'Drawing area. To sign with the keyboard, use Type your name.' });
  const hint = h('div.hint', 'Sign here with your mouse or pen');
  const pad = h('div.sign-pdf-pad', h('div.line'), hint, canvas);
  const body = h('div.col', { style: { gap: '12px' } });
  const current = h('div.col');
  const modes = h('div.segmented', { role: 'radiogroup', 'aria-label': 'How to sign' });
  const signaturePanel = panel({ title: 'Your signature', actions: modes }, h('div.col', { style: { gap: '12px' } }, body, current));

  const nameInput = h('input.input', { type: 'text', placeholder: 'Your full name', 'aria-label': 'Your full name', spellcheck: false, style: { width: '360px', maxWidth: '100%' }, oninput: () => { state.name = nameInput.value; api.set('name', state.name); updateSign(); previewSoon(); } });
  const tiles = h('div.sign-pdf-styles', { role: 'radiogroup', 'aria-label': 'Handwriting style' });
  const big = h('div.sign-pdf-shown.sign-pdf-big');
  const use = button('Use this signature', { onClick: adopt });
  const clear = button('Clear', { onClick: () => { state.strokes = []; drawStrokes(); } });

  function drawStrokes() {
    const g = canvas.getContext('2d');
    g.clearRect(0, 0, canvas.width, canvas.height);
    g.strokeStyle = INK;
    g.fillStyle = INK;
    g.lineWidth = 2.6 * SCALE;
    g.lineCap = g.lineJoin = 'round';
    for (const stroke of state.strokes) {
      if (stroke.length === 1) { g.beginPath(); g.arc(stroke[0].x, stroke[0].y, 1.3 * SCALE, 0, Math.PI * 2); g.fill(); continue; }
      g.beginPath();
      g.moveTo(stroke[0].x, stroke[0].y);
      for (const p of stroke.slice(1)) g.lineTo(p.x, p.y);
      g.stroke();
    }
    hint.hidden = !!state.strokes.length;
    updateSign();
  }

  canvas.addEventListener('pointerdown', (down) => {
    if (down.button !== 0) return;
    down.preventDefault();
    canvas.setPointerCapture(down.pointerId);
    const at = (e) => {
      const r = canvas.getBoundingClientRect();
      return { x: ((e.clientX - r.left) / r.width) * canvas.width, y: ((e.clientY - r.top) / r.height) * canvas.height };
    };
    const stroke = [at(down)];
    state.strokes.push(stroke);
    drawStrokes();
    const move = (e) => { stroke.push(at(e)); drawStrokes(); };
    const up = () => {
      canvas.removeEventListener('pointermove', move);
      canvas.removeEventListener('pointerup', up);
      canvas.removeEventListener('pointercancel', up);
    };
    canvas.addEventListener('pointermove', move);
    canvas.addEventListener('pointerup', up);
    canvas.addEventListener('pointercancel', up);
  });

  function paintModes() {
    replace(modes, [['draw', 'Draw'], ['type', 'Type your name']].map(([id, label]) => h(`button${state.mode === id ? '.on' : ''}`, {
      type: 'button', role: 'radio', 'aria-checked': String(state.mode === id),
      onclick: () => { state.mode = id; api.set('mode', id); paintModes(); },
    }, label)));
    if (state.mode === 'draw') {
      replace(body, pad, h('div.row', use, clear));
    } else {
      replace(body, nameInput, tiles, big, h('div.row', use));
      previewSoon();
    }
    updateSign();
  }

  function updateSign() {
    use.disabled = state.mode === 'draw' ? !state.strokes.length : !state.name.trim();
    clear.disabled = !state.strokes.length;
  }

  function previewSoon() {
    clearTimeout(previewTimer);
    previewTimer = setTimeout(previews, 250);
  }

  /** The name in each handwriting style, and large in the chosen one. */
  async function previews() {
    const turn = ++previewTurn;
    const name = state.name.trim() || 'Signature';
    try {
      const made = await Promise.all(state.styles.map((style) => api.call('preview', { name, style: style.id })));
      if (turn !== previewTurn) return;
      const chosen = made[Math.max(0, state.styles.findIndex((s) => s.id === state.style))];
      replace(tiles, state.styles.map((style, i) => h('button.sign-pdf-style', {
        type: 'button', role: 'radio', title: style.title, 'aria-label': style.title, 'aria-checked': String(style.id === state.style),
        onclick: () => { state.style = style.id; api.set('style', style.id); previews(); },
      }, h('img', { src: fileUrl(made[i].path), alt: '' }))));
      replace(big, state.name.trim() && chosen && h('img', { src: fileUrl(chosen.path), alt: `${name}, as a signature` }));
    } catch (e) {
      if (turn === previewTurn) replace(big, h('span.caption', { style: { color: '#c42b1c' } }, e.message));
    }
  }

  function paintCurrent() {
    const s = state.signature;
    replace(current, s && [h('div.sign-pdf-shown', h('img', { src: fileUrl(s.copy), alt: 'The signature that will be placed' })), h('div.caption', 'Saved on this PC for next time.')]);
  }

  async function adopt() {
    use.disabled = true;
    try {
      state.signature = await api.call('use', state.mode === 'draw' ? { png: canvas.toDataURL('image/png') } : { name: state.name.trim(), style: state.style });
      state.placing = true;
      paintCurrent();
      update();
    } catch (e) {
      toast(e.message, { kind: 'error' });
    }
    updateSign();
  }

  // MARK: The document

  const drop = fileDrop(root, { accepts: ['pdf'], label: 'Drop a PDF to sign here', onFiles: ([path]) => open(path), onDropped: askBeforeReplacing(state) });
  const host = h('div.col', { style: { gap: '12px' } });
  const size = form([{ type: 'slider', id: 'width', label: 'Size', help: 'How wide the next signature you place will be.', min: 80, max: 320, step: 1, default: 180, unit: 'pt' }],
    (values) => { state.width = values.width; api.set('width', values.width); }, { width: state.width });
  root.append(signaturePanel, drop.el, host);

  async function open(path) {
    if (state.busy) return;
    let opened;
    try { opened = await api.call('open', { path }); } catch (e) { toast(e.message, { kind: 'error' }); return; }
    Object.assign(state, { path, pages: opened.pages, stamps: [], saved: null, placing: !!state.signature });
    build();
  }

  function build() {
    viewer?.close();
    viewer = pageViewer(api, {
      path: state.path, pages: state.pages,
      actions: (page) => button('Place here', { icon: 'ui.add', subtle: true, small: true, title: 'Put your signature on this page, then move it with the arrow keys', onClick: () => placeInMiddle(page) }),
    });
    viewer.layers.forEach((layer, page) => layer.addEventListener('click', (e) => {
      if (!state.placing || !state.signature || e.target !== layer || state.busy) return;
      const at = pointOn(layer, state.pages[page], e);
      stamp(page, at.x, at.y);
    }));
    ui = {
      placing: button('Click the page to place signature', { icon: 'ui.signature', onClick: () => { state.placing = !state.placing; update(); } }),
      undo: button('Undo', { icon: 'ui.undo', onClick: () => { state.stamps.pop()?.el.remove(); changed(); } }),
      count: h('span.dim.num'),
      save: button(api.workspace ? 'Apply signature' : 'Save signed PDF', { accent: true, large: true, title: 'Ctrl+Enter', onClick: save }),
      result: h('div'),
    };
    replace(host,
      size.el,
      ui.result,
      pdfCard(state.path, state.pages, !api.workspace && drop.choose,
        h('div.col', h('div.row.wrap', ui.placing, ui.undo, ui.count, h('div.grow'), ui.save), viewer.el)));
    drop.el.hidden = true;
    update();
  }

  function update() {
    if (!ui) return;
    const placing = state.placing && !!state.signature;
    ui.placing.disabled = !state.signature;
    ui.placing.setAttribute('aria-pressed', String(placing));
    ui.placing.style.boxShadow = placing ? 'inset 0 -2px 0 var(--accent)' : '';
    viewer.el.classList.toggle('sign-pdf-placing', placing);
    for (const b of viewer.el.querySelectorAll('.ocr-sheet-head button')) b.disabled = !state.signature;
    ui.undo.disabled = state.busy || !state.stamps.length;
    ui.save.disabled = state.busy || !state.stamps.length;
    ui.count.textContent = state.stamps.length ? `${plural(state.stamps.length, 'signature')} placed` : '';
  }

  function changed() {
    state.saved = null;
    replace(ui.result);
    update();
  }

  /** Places the signature centered on a point of a page. */
  function stamp(page, cx, cy) {
    const signature = state.signature;
    const w = state.width, ht = (w * signature.height) / signature.width;
    const item = { page, signature, rect: { x: cx - w / 2, y: cy - ht / 2, w, h: ht } };
    const pageSize = state.pages[page];
    const el = h('div.sign-pdf-stamp', { tabIndex: 0, role: 'group', 'aria-label': `Signature on page ${page + 1}. Arrow keys move it, Delete removes it.` },
      h('img', { src: fileUrl(signature.copy), alt: '', draggable: false }));
    item.el = el;
    const moveTo = (x, y) => {
      // At least a corner stays on the page.
      item.rect.x = Math.min(pageSize.width - 8, Math.max(8 - item.rect.w, x));
      item.rect.y = Math.min(pageSize.height - 8, Math.max(8 - item.rect.h, y));
      place(el, item.rect, pageSize);
    };
    el.addEventListener('keydown', (e) => {
      if (state.busy) return;
      if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); state.stamps.splice(state.stamps.indexOf(item), 1); el.remove(); changed(); viewer.el.focus(); return; }
      const [dx, dy] = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key] || [0, 0];
      if ((!dx && !dy) || e.altKey) return;
      e.preventDefault();
      const step = e.ctrlKey ? 10 : 2;
      moveTo(item.rect.x + dx * step, item.rect.y + dy * step);
      changed();
    });
    el.addEventListener('pointerdown', (down) => {
      if (state.busy || down.button !== 0) return;
      down.preventDefault();
      el.focus({ preventScroll: true });
      el.setPointerCapture(down.pointerId);
      const layer = viewer.layers[page];
      const from = pointOn(layer, pageSize, down), start = { ...item.rect };
      const move = (e) => {
        const to = pointOn(layer, pageSize, e);
        moveTo(start.x + to.x - from.x, start.y + to.y - from.y);
        changed();
      };
      const up = () => {
        el.removeEventListener('pointermove', move);
        el.removeEventListener('pointerup', up);
        el.removeEventListener('pointercancel', up);
      };
      el.addEventListener('pointermove', move);
      el.addEventListener('pointerup', up);
      el.addEventListener('pointercancel', up);
    });
    place(el, item.rect, pageSize);
    state.stamps.push(item);
    viewer.layers[page].append(el);
    api.recordSave([], true); // Ctrl+Z is for the signatures now, not for the last saved file
    changed();
    return item;
  }

  function placeInMiddle(page) {
    if (!state.signature || state.busy) return;
    const { width, height } = state.pages[page];
    stamp(page, width / 2, viewer.middle(page) * height).el.focus();
  }

  async function save() {
    if (state.busy || !state.stamps.length) return;
    state.busy = true;
    replace(ui.result);
    update();
    try {
      const placements = state.stamps.map((s) => ({ page: s.page, x: s.rect.x, y: s.rect.y, width: s.rect.w, height: s.rect.h, signature: s.signature.copy }));
      const out = await api.call('save', { path: state.path, placements });
      state.saved = await api.place(out.path); // into the default save folder, if one is set
      api.recordSave(state.saved);             // so Ctrl+Z can take it back
      replace(ui.result, panel('Result', savedResult(state.saved, { onMoved: (p) => { state.saved = p; } })));
      ui.result.scrollIntoView({ block: 'nearest' });
    } catch (e) {
      replace(ui.result, infoBar('error', 'The PDF couldn’t be signed.', e.message));
    }
    state.busy = false;
    update();
  }

  async function start() {
    try {
      const started = await api.call('start', {});
      state.styles = started.styles;
      state.signature = started.saved;
      if (!state.name) state.name = started.name;
    } catch (e) {
      toast(e.message, { kind: 'error' });
    }
    nameInput.value = state.name;
    paintModes();
    paintCurrent();
    state.placing = !!state.signature;
    update();
  }

  api.primary = save;
  api.onClose(() => { clearTimeout(previewTimer); viewer?.close(); });
  paintModes();
  start().then(() => { if (api.files.length) drop.take(api.files); });
}
