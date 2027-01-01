// Redact PDF: draw boxes or mark every match of words and patterns, then remove what's under them.
// The Windows page for RedactPDFTool (PDFMarkupTools.swift); the work is in
// crates/tools-ocr/src/tools/redact_pdf.rs.
import { h, replace, button, css, panel, setting, fileDrop, infoBar, toast, toggleSwitch, progressBar, savedResult, baseName, plural, formatBytes } from '../kit.js';
import { place, pointOn, pageViewer, pdfCard, downloadCard, askBeforeReplacing } from './ocr-pages.js';

css(`
.redact-pdf-presets { display: flex; flex-wrap: wrap; gap: 8px 20px; }
.redact-pdf-presets label { display: flex; align-items: center; gap: 8px; min-height: 32px; }
.redact-pdf-presets input { width: 18px; height: 18px; margin: 0; accent-color: var(--accent); }
.redact-pdf-box { position: absolute; background: #000; outline: 1px solid rgba(255, 255, 255, 0.7); touch-action: none; }
.redact-pdf-box:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
.redact-pdf-box > button { position: absolute; right: -10px; top: -10px; display: none; place-items: center; width: 20px; height: 20px; padding: 0; border: 1px solid #fff; border-radius: 50%; background: #c42b1c; color: #fff; font: 12px/1 var(--font); }
.redact-pdf-box:hover > button, .redact-pdf-box:focus-within > button { display: grid; }
.redact-pdf-drawing .ocr-layer { cursor: crosshair; touch-action: none; }
`);

const PRESETS = [['emails', 'Email addresses'], ['phones', 'Phone numbers'], ['ssn', 'Social Security numbers'], ['cards', 'Card numbers']];

export default function redactPdf(root, api) {
  const state = { path: null, pages: [], marks: [], drawing: true, terms: '', presets: new Set(), keep: api.get('keep_searchable', true), download: 0, busy: null, starting: false, saved: null };
  let viewer = null, ui = null;
  const drop = fileDrop(root, { accepts: ['pdf'], label: 'Drop a PDF here', onFiles: ([path]) => open(path), onDropped: askBeforeReplacing(state) });
  const host = h('div.col', { style: { gap: '12px' } });
  const download = downloadCard();
  root.append(drop.el, host);
  api.on('download', (p) => download.update(p));

  async function open(path) {
    if (state.busy) return;
    let opened;
    try { opened = await api.call('open', { path }); } catch (e) { toast(e.message, { kind: 'error' }); return; }
    Object.assign(state, { path, pages: opened.pages, marks: [], saved: null, download: 0 });
    build();
    refresh();
  }

  /** What the first find or save would have to download. */
  async function refresh() {
    const path = state.path;
    try {
      const status = await api.call('status', { path });
      if (path !== state.path) return;
      state.download = status.download_bytes;
      replace(ui.notice, state.download > 0 && infoBar('info', `A ${formatBytes(state.download)} text recognition model is downloaded the first time.`,
        status.scanned_pages ? 'It reads the scanned pages and keeps redacted pages searchable. It stays on this PC.' : 'It keeps redacted pages searchable, and stays on this PC.'));
    } catch { /* the page still works; the download shows its progress when it starts */ }
  }

  function build() {
    viewer?.close();
    viewer = pageViewer(api, {
      path: state.path, pages: state.pages,
      actions: (page) => button('Add box', { icon: 'ui.add', subtle: true, small: true, title: 'Add a box you can move with the arrow keys', onClick: () => addInMiddle(page) }),
    });
    viewer.layers.forEach((layer, page) => drawable(layer, page));

    const terms = h('input.input.grow', { type: 'text', value: state.terms, placeholder: 'Words or names, separated by commas', 'aria-label': 'Words or names to black out', spellcheck: false });
    terms.addEventListener('input', () => { state.terms = terms.value; update(); });
    terms.addEventListener('keydown', (e) => { if (e.key === 'Enter' && !e.ctrlKey) { e.preventDefault(); mark(); } });
    const presets = h('div.redact-pdf-presets', PRESETS.map(([id, label]) => h('label',
      h('input', { type: 'checkbox', checked: state.presets.has(id), onchange: (e) => { e.target.checked ? state.presets.add(id) : state.presets.delete(id); update(); } }), label)));

    ui = {
      notice: h('div'),
      message: h('div'),
      mark: button('Mark matches', { onClick: mark }),
      drawing: button('Draw boxes', { icon: 'ui.select-area', title: 'Drag on a page to draw a box', onClick: () => { state.drawing = !state.drawing; update(); } }),
      undo: button('Undo', { icon: 'ui.undo', onClick: () => { state.marks.pop()?.el.remove(); changed(); } }),
      clear: button('Clear', { onClick: () => { state.marks.splice(0).forEach((m) => m.el.remove()); changed(); } }),
      count: h('span.dim.num'),
      save: button('Save redacted PDF', { accent: true, large: true, title: 'Ctrl+Enter', onClick: save }),
      working: h('div'),
      result: h('div'),
    };
    const keep = toggleSwitch(state.keep, (on) => { state.keep = on; api.set('keep_searchable', on); });

    replace(host,
      ui.notice,
      panel('Find and black out', h('div.col', h('div.row', terms, ui.mark), presets, ui.message)),
      download.el,
      h('div.rows', setting({ title: 'Keep the rest searchable', caption: 'Text left visible on a blacked-out page can still be selected and found.' }, keep.el)),
      ui.working,
      ui.result,
      pdfCard(state.path, state.pages, !api.workspace && drop.choose,
        h('div.col',
          h('div.row.wrap', ui.drawing, ui.undo, ui.clear, ui.count, h('div.grow'), ui.save),
          viewer.el,
          h('div.caption', 'Pages with boxes are rebuilt as images, so the hidden text is truly gone, not just covered. Other pages look the same. Bookmarks are removed, since they can repeat what you blacked out.'))));
    drop.el.hidden = true;
    update();
  }

  function update() {
    const busy = !!state.busy;
    ui.mark.disabled = busy || (!state.terms.trim() && !state.presets.size);
    ui.drawing.setAttribute('aria-pressed', state.drawing);
    ui.drawing.style.boxShadow = state.drawing ? 'inset 0 -2px 0 var(--accent)' : '';
    viewer.el.classList.toggle('redact-pdf-drawing', state.drawing);
    ui.undo.disabled = ui.clear.disabled = busy || !state.marks.length;
    ui.count.textContent = plural(state.marks.length, 'box', 'boxes');
    ui.save.disabled = busy || !state.marks.length;
  }

  function changed() {
    state.saved = null;
    replace(ui.result);
    update();
  }

  /** Adds a box, unless one is already exactly there. */
  function add(page, rect) {
    const same = (m) => m.page === page && ['x', 'y', 'w', 'h'].every((k) => Math.abs(m.rect[k] - rect[k]) < 0.01);
    if (state.marks.some(same)) return null;
    const mark = { page, rect };
    const remove = () => { state.marks.splice(state.marks.indexOf(mark), 1); mark.el.remove(); changed(); };
    const el = h('div.redact-pdf-box', { tabIndex: 0, role: 'group', 'aria-label': `Box on page ${page + 1}. Arrow keys move it, Shift and arrows resize it, Delete removes it.` },
      h('button', { type: 'button', 'aria-label': 'Remove box', onclick: remove, onpointerdown: (e) => e.stopPropagation() }, '✕'));
    mark.el = el;
    place(el, rect, state.pages[page]);
    el.addEventListener('keydown', (e) => {
      if (state.busy) return;
      if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); remove(); viewer.el.focus(); return; }
      const [dx, dy] = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key] || [0, 0];
      if ((!dx && !dy) || e.altKey) return;
      e.preventDefault();
      const size = state.pages[page], step = e.ctrlKey ? 10 : 2, r = mark.rect;
      if (e.shiftKey) {
        r.w = Math.min(size.width - r.x, Math.max(4, r.w + dx * step));
        r.h = Math.min(size.height - r.y, Math.max(4, r.h + dy * step));
      } else {
        r.x = Math.min(size.width - r.w, Math.max(0, r.x + dx * step));
        r.y = Math.min(size.height - r.h, Math.max(0, r.y + dy * step));
      }
      place(el, r, size);
      changed();
    });
    state.marks.push(mark);
    viewer.layers[page].append(el);
    api.recordSave([], true); // Ctrl+Z is for the boxes now, not for the last saved file
    return mark;
  }

  function addInMiddle(page) {
    if (state.busy) return;
    const { width, height } = state.pages[page];
    // Each new one a little lower, so they don't stack out of sight.
    const nth = state.marks.filter((m) => m.page === page).length % 10;
    const y = Math.min(height - 24, Math.max(0, viewer.middle(page) * height - 12 + nth * 30));
    const mark = add(page, { x: width / 2 - 75, y, w: 150, h: 24 });
    if (mark) { changed(); mark.el.focus(); }
  }

  function drawable(layer, page) {
    layer.addEventListener('pointerdown', (down) => {
      if (!state.drawing || state.busy || down.button !== 0 || down.target !== layer) return;
      down.preventDefault();
      layer.setPointerCapture(down.pointerId);
      const size = state.pages[page], from = pointOn(layer, size, down);
      const live = h('div.redact-pdf-box');
      let rect = { x: from.x, y: from.y, w: 0, h: 0 };
      layer.append(live);
      place(live, rect, size);
      const move = (e) => {
        const to = pointOn(layer, size, e);
        rect = { x: Math.min(from.x, to.x), y: Math.min(from.y, to.y), w: Math.abs(to.x - from.x), h: Math.abs(to.y - from.y) };
        place(live, rect, size);
      };
      const done = () => {
        layer.removeEventListener('pointermove', move);
        layer.removeEventListener('pointerup', done);
        layer.removeEventListener('pointercancel', done);
        live.remove();
        if (rect.w > 3 && rect.h > 3 && add(page, rect)) changed();
      };
      layer.addEventListener('pointermove', move);
      layer.addEventListener('pointerup', done);
      layer.addEventListener('pointercancel', done);
    });
  }

  /** Runs one long action with a progress bar and Cancel. */
  async function working(title, action, args) {
    const bar = progressBar();
    replace(ui.working, panel({ title, actions: button('Cancel', { onClick: () => state.busy?.cancel() }) }, bar.el));
    state.busy = api.call(action, args, { onProgress: (f) => bar.set(f) });
    update();
    try {
      return await state.busy;
    } finally {
      state.busy = null;
      replace(ui.working);
      download.hide();
      update();
    }
  }

  async function mark() {
    if (state.busy || state.starting || (!state.terms.trim() && !state.presets.size)) return;
    const path = state.path;
    replace(ui.message);
    state.starting = true;
    try {
      const status = await api.call('status', { path });
      if (status.scanned_pages && status.download_bytes) download.show(status.download_bytes);
      const found = await working('Looking for matches…', 'find', { path, terms: state.terms, presets: [...state.presets], ocr: true });
      let added = 0;
      for (const m of found.marks) added += add(m.page, m.rect) ? 1 : 0;
      changed();
      replace(ui.message, h('div.caption', { role: 'status' }, added ? `Marked ${plural(added, 'match', 'matches')}.` : found.marks.length ? 'Those matches are already marked.' : 'No matches found.'));
      if (added) {
        const first = state.marks[state.marks.length - added];
        viewer.show(first.page, first.rect.y / state.pages[first.page].height);
      }
      refresh();
    } catch (e) {
      download.hide();
      if (!e.cancelled) replace(ui.message, infoBar('error', '', e.message));
    }
    state.starting = false;
  }

  async function save() {
    if (state.busy || !state.marks.length) return;
    const path = state.path;
    replace(ui.result);
    if (state.keep && state.download) download.show(state.download);
    try {
      const out = await working(`Redacting ${baseName(path)}…`, 'save', { path, keep_searchable: state.keep, marks: state.marks.map(({ page, rect }) => ({ page, rect })) });
      state.saved = await api.place(out.path); // into the default save folder, if one is set
      api.recordSave(state.saved);             // so Ctrl+Z can take it back
      replace(ui.result, panel('Result', savedResult(state.saved, { onMoved: (p) => { state.saved = p; } })));
      ui.result.scrollIntoView({ block: 'nearest' });
      refresh();
    } catch (e) {
      download.hide();
      if (!e.cancelled) replace(ui.result, infoBar('error', 'The PDF couldn’t be redacted.', e.message));
    }
  }

  api.primary = save;
  api.escape = () => state.busy?.cancel();
  api.onClose(() => viewer?.close());
  if (api.files.length) drop.take(api.files);
}
