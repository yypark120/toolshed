// Scan Document: pages from a scanner, or from photos of pages, saved as one PDF (searchable if
// asked). The Windows page for ScanDocumentTool in DocTools.swift, which borrows an iPhone's camera;
// the work is in crates/tools-docs/src/scan.rs.
import { h, replace, button, panel, setting, form, fileDrop, progressBar, spinner, infoBar, dialog, confirmDialog, toast, savedResult, invoke, fileUrl, plural, settings, css } from '../kit.js';

css(`
.scan-document-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(148px, 1fr)); gap: 8px; }
.scan-document-page { display: flex; flex-direction: column; align-items: center; gap: 6px; padding: 10px 6px 6px; border: 1px solid var(--card-stroke); border-radius: var(--radius); background: var(--card); transition: background var(--fast); touch-action: none; }
.scan-document-page:hover { background: var(--control-hover); }
.scan-document-page.moving { opacity: 0.45; }
.scan-document-thumb { display: grid; place-items: center; width: 130px; height: 160px; cursor: grab; }
.scan-document-thumb img { max-width: 100%; max-height: 100%; background: #fff; box-shadow: 0 1px 4px rgba(0, 0, 0, 0.3); }
.scan-document-crop { position: relative; align-self: center; line-height: 0; touch-action: none; }
.scan-document-crop img { display: block; max-width: 100%; max-height: calc(100vh - 360px); min-height: 120px; }
.scan-document-crop svg { position: absolute; inset: 0; width: 100%; height: 100%; overflow: visible; pointer-events: none; }
.scan-document-crop polygon { fill: color-mix(in srgb, var(--accent) 16%, transparent); stroke: var(--accent); stroke-width: 2; vector-effect: non-scaling-stroke; }
.scan-document-handle { position: absolute; width: 20px; height: 20px; margin: -10px 0 0 -10px; padding: 0; border-radius: 50%; border: 3px solid var(--accent); background: #fff; cursor: move; }
`);

const IMAGES = ['jpg', 'jpeg', 'png', 'heic', 'heif', 'tif', 'tiff', 'bmp', 'webp'];
const ENHANCE = [{ value: 'color', label: 'Color' }, { value: 'gray', label: 'Grayscale' }, { value: 'bw', label: 'Black and white' }, { value: 'original', label: 'Original' }];
const CORNERS = ['Top left', 'Top right', 'Bottom right', 'Bottom left'];

export default function scanDocument(root, api) {
  // `pages` is the order of the PDF. `busy` is the running call's label; one call at a time.
  const state = { scanners: null, device: api.get('device', ''), lookError: '', pages: [], busy: '', call: null, fraction: null, saved: null, unsaved: false };

  const picks = (key, fallback) => api.get(key, fallback);
  const scanOptions = form([
    { id: 'source', type: 'select', segmented: true, label: 'Source', default: 'auto', options: [{ value: 'auto', label: 'Automatic' }, { value: 'flatbed', label: 'Flatbed' }, { value: 'feeder', label: 'Feeder' }] },
    { id: 'color', type: 'select', label: 'Scan in', default: 'color', options: [{ value: 'color', label: 'Color' }, { value: 'gray', label: 'Grayscale' }, { value: 'bw', label: 'Black and white' }] },
    { id: 'dpi', type: 'select', label: 'Resolution', default: '300', options: ['150', '200', '300', '600'].map((d) => ({ value: d, label: `${d} dpi` })) },
  ], (values, id) => api.set(id, values[id]), { source: picks('source', 'auto'), color: picks('color', 'color'), dpi: picks('dpi', '300') });
  const pageOptions = form([
    { id: 'enhance', type: 'select', label: 'Cleanup', help: 'Removes shadows and makes the paper white. Applies to every page.', default: 'color', options: ENHANCE },
  ], (values) => { api.set('enhance', values.enhance); cleanAll(); }, { enhance: picks('enhance', 'color') });

  const scanRows = [...scanOptions.el.children]; // they move into the scanner's group when there is one
  const scannerHost = h('div.rows');
  const scanRow = h('div.row');
  const progressHost = h('div');
  const drop = fileDrop(root, { accepts: IMAGES, multiple: true, label: 'Drop photos of pages here', hint: 'The page is found, straightened and cleaned. A plain, darker surface behind the paper works best.', onFiles: importPhotos });
  const pagesHost = h('div.col', { style: { gap: '12px' } });
  const resultHost = h('div');
  root.append(
    h('div.group-head', 'From a scanner'), scannerHost, scanRow,
    h('div.group-head', 'From photos'), drop.el,
    h('div.group-head', 'Pages'), pageOptions.el, progressHost, pagesHost, resultHost);

  // MARK: Scanners

  async function look() {
    Object.assign(state, { scanners: null, lookError: '' });
    paintScanner();
    try {
      const { scanners } = await api.call('devices');
      state.scanners = scanners;
      if (!scanners.some((s) => s.id === state.device)) state.device = scanners[0]?.id ?? '';
    } catch (e) {
      Object.assign(state, { scanners: [], lookError: e.message });
    }
    paintScanner();
    paintFooter();
  }

  function paintScanner() {
    const again = button('Look again', { icon: 'ui.refresh', onClick: look, disabled: !!state.busy });
    if (!state.scanners) {
      replace(scannerHost, setting('Scanner', h('span.row', spinner(), h('span.dim', 'Looking for scanners…'))));
    } else if (!state.scanners.length) {
      replace(scannerHost, infoBar('info', 'No scanner found.', state.lookError || 'Connect one, or add it in Settings › Bluetooth & devices › Printers & scanners. Photos of pages work without one.', again));
    } else {
      const select = h('select.input', { 'aria-label': 'Scanner', disabled: !!state.busy, onchange: (e) => { state.device = e.target.value; api.set('device', state.device); } },
        state.scanners.map((s) => h('option', { value: s.id, selected: s.id === state.device }, s.name)));
      replace(scannerHost, setting('Scanner', select, again), ...scanRows);
    }
    replace(scanRow, h('div.grow'), state.scanners?.length
      ? button('Scan', { icon: 'ui.print', accent: !state.pages.length, large: true, title: state.pages.length ? undefined : 'Ctrl+Enter', disabled: !!state.busy, onClick: scan })
      : null);
    scanRow.hidden = !state.scanners?.length;
  }

  // MARK: Getting pages

  function addPage(page) {
    const at = state.pages.findIndex((p) => p.id === page.id);
    if (at < 0) state.pages.push(page); else state.pages[at] = page;
    Object.assign(state, { saved: null, unsaved: true });
    paintPages();
  }
  api.on('page', addPage);

  async function work(label, action, args) {
    if (state.busy) return null;
    Object.assign(state, { busy: label, fraction: null });
    state.call = api.call(action, args, { onProgress: (fraction) => { state.fraction = fraction; paintProgress(); } });
    paintAll();
    let result = null;
    try {
      result = await state.call;
    } catch (e) {
      if (!e.cancelled) toast(e.message, { kind: 'error', duration: 7000 });
    }
    Object.assign(state, { busy: '', call: null });
    paintAll();
    return result;
  }

  async function scan() {
    const v = scanOptions.values;
    const result = await work('Scanning…', 'scan', { device: state.device, source: v.source, color: v.color, dpi: Number(v.dpi), enhance: pageOptions.values.enhance });
    result?.pages.forEach(addPage);
    if (result?.message) toast(result.message, { kind: 'warning', duration: 7000 });
  }

  async function importPhotos(paths) {
    if (state.busy) { toast('Wait for the current pages to finish, then add these.', { kind: 'warning' }); return; }
    const result = await work('Reading the photos…', 'import', { paths, enhance: pageOptions.values.enhance });
    result?.pages.forEach(addPage);
  }

  async function adjust(id, change) {
    const result = await work('Updating the page…', 'adjust', { id, ...change });
    if (result) addPage(result.page);
  }

  async function cleanAll() {
    for (const page of state.pages.slice()) await adjust(page.id, { enhance: pageOptions.values.enhance });
  }

  // MARK: Adjusting one page

  async function edit(page) {
    const [w, height] = [page.original_width, page.original_height];
    let corners = (page.corners ?? [[0, 0], [w - 1, 0], [w - 1, height - 1], [0, height - 1]]).map((p) => p.slice());
    let touched = false, whole = false;

    const shape = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    shape.setAttribute('viewBox', `0 0 ${w} ${height}`);
    shape.setAttribute('preserveAspectRatio', 'none');
    const polygon = document.createElementNS('http://www.w3.org/2000/svg', 'polygon');
    shape.append(polygon);

    const handles = corners.map((_, i) => h('button.scan-document-handle', { type: 'button', 'aria-label': `${CORNERS[i]} corner. Arrow keys move it.` }));
    const box = h('div.scan-document-crop', h('img', { src: fileUrl(page.original), alt: 'The picture before cropping', draggable: false }), shape, handles);
    const draw = () => {
      polygon.setAttribute('points', corners.map((p) => p.join(',')).join(' '));
      handles.forEach((el, i) => { el.style.left = `${(corners[i][0] / w) * 100}%`; el.style.top = `${(corners[i][1] / height) * 100}%`; });
    };
    const move = (i, x, y) => {
      corners[i] = [Math.round(Math.min(w - 1, Math.max(0, x))), Math.round(Math.min(height - 1, Math.max(0, y)))];
      touched = true;
      whole = false;
      draw();
    };
    handles.forEach((el, i) => {
      el.addEventListener('pointerdown', (down) => {
        down.preventDefault();
        el.setPointerCapture(down.pointerId);
        const drag = (e) => { const r = box.getBoundingClientRect(); move(i, ((e.clientX - r.left) / r.width) * w, ((e.clientY - r.top) / r.height) * height); };
        const up = () => { el.removeEventListener('pointermove', drag); el.removeEventListener('pointerup', up); };
        el.addEventListener('pointermove', drag);
        el.addEventListener('pointerup', up);
      });
      el.addEventListener('keydown', (e) => {
        const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
        if (!step) return;
        e.preventDefault();
        const size = (e.shiftKey ? 0.002 : 0.01) * Math.max(w, height);
        move(i, corners[i][0] + step[0] * size, corners[i][1] + step[1] * size);
      });
    });
    draw();

    const cleanup = h('select.input', { 'aria-label': 'Cleanup for this page' }, ENHANCE.map((o) => h('option', { value: o.value, selected: o.value === page.enhance }, o.label)));
    const ok = await dialog({
      title: 'Adjust page',
      body: h('div.col', { style: { gap: '12px' } },
        h('div.caption', 'Drag the corners to the edges of the paper.'),
        box,
        h('div.row', button('Use the whole picture', { onClick: () => { corners = [[0, 0], [w - 1, 0], [w - 1, height - 1], [0, height - 1]]; whole = true; touched = true; draw(); } }), h('div.grow'), h('span', 'Cleanup'), cleanup)),
      buttons: [{ label: 'Apply', value: true, accent: true }, { label: 'Cancel', value: false }],
    });
    if (!ok) return;
    // Leaving `corners` out keeps the crop as it is.
    await adjust(page.id, { enhance: cleanup.value, ...(touched && { corners: whole ? null : corners }) });
  }

  // MARK: The page list

  function tile(page, index) {
    const el = h('div.scan-document-page', { tabIndex: 0, 'data-id': page.id, 'aria-label': `Page ${index + 1}. Ctrl+Left and Ctrl+Right move it.` },
      h('div.scan-document-thumb', { title: 'Drag to reorder' }, h('img', { src: fileUrl(page.path), alt: '', draggable: false })),
      h('div.caption', `Page ${index + 1}`),
      h('div.row', { style: { gap: '2px' } },
        button('', { icon: 'ui.rotate-left', subtle: true, small: true, title: 'Rotate left', disabled: !!state.busy, onClick: () => adjust(page.id, { rotate: -1 }) }),
        button('', { icon: 'ui.rotate-right', subtle: true, small: true, title: 'Rotate right', disabled: !!state.busy, onClick: () => adjust(page.id, { rotate: 1 }) }),
        button('', { icon: 'ui.crop', subtle: true, small: true, title: 'Adjust corners and cleanup', disabled: !!state.busy, onClick: () => edit(page) }),
        button('', { icon: 'ui.trash', subtle: true, small: true, title: 'Remove page', disabled: !!state.busy, onClick: () => { state.pages.splice(state.pages.indexOf(page), 1); state.saved = null; paintAll(); } })));
    el.addEventListener('keydown', (e) => {
      const step = e.ctrlKey && e.key === 'ArrowLeft' ? -1 : e.ctrlKey && e.key === 'ArrowRight' ? 1 : 0;
      const to = index + step;
      if (!step || to < 0 || to >= state.pages.length || state.busy) return;
      e.preventDefault();
      state.pages.splice(to, 0, ...state.pages.splice(index, 1));
      state.saved = null;
      paintPages();
      pagesHost.querySelector(`[data-id="${page.id}"]`)?.focus();
    });
    draggable(el);
    return el;
  }

  // As in Organize PDF: pointer events, since HTML drag and drop is off inside the window.
  function draggable(el) {
    const grip = el.querySelector('.scan-document-thumb');
    grip.addEventListener('pointerdown', (down) => {
      if (down.button !== 0 || state.busy) return;
      down.preventDefault();
      grip.setPointerCapture(down.pointerId);
      let moved = false;
      const move = (e) => {
        const over = document.elementFromPoint(e.clientX, e.clientY)?.closest('.scan-document-page');
        if (!over || over === el || over.parentNode !== el.parentNode) return;
        moved = true;
        el.classList.add('moving');
        const tiles = [...el.parentNode.children];
        el.parentNode.insertBefore(el, tiles.indexOf(over) > tiles.indexOf(el) ? over.nextSibling : over);
      };
      const up = () => {
        grip.removeEventListener('pointermove', move);
        grip.removeEventListener('pointerup', up);
        if (!moved) return;
        state.pages = [...el.parentNode.children].map((t) => state.pages.find((p) => p.id === +t.dataset.id));
        state.saved = null;
        paintAll();
      };
      grip.addEventListener('pointermove', move);
      grip.addEventListener('pointerup', up);
    });
  }

  // MARK: Saving

  async function save(searchable) {
    if (!state.pages.length) return;
    const result = await work(searchable ? 'Reading the text and saving…' : 'Saving…', 'save', { ids: state.pages.map((p) => p.id), searchable, folder: settings.saveFolder || undefined });
    if (!result) return;
    Object.assign(state, { saved: result.path, unsaved: false });
    api.recordSave(result.path);
    paintResult();
  }

  async function clear() {
    if (state.unsaved && !await confirmDialog({ title: `Clear ${plural(state.pages.length, 'page')}?`, body: 'They haven’t been saved to a PDF.', confirm: 'Clear' })) return;
    await api.call('clear').catch(() => {});
    Object.assign(state, { pages: [], saved: null, unsaved: false });
    paintAll();
  }

  // MARK: Painting

  function paintProgress() {
    if (!state.busy) { replace(progressHost); return; }
    const bar = progressBar();
    bar.set(state.fraction);
    replace(progressHost, h('div.row', h('div.col.grow', { style: { gap: '6px' } }, bar.el, h('div.caption', state.busy)), button('Cancel', { title: 'Esc', onClick: () => state.call?.cancel() })));
  }

  const footer = h('div.row');
  function paintFooter() {
    replace(footer, state.pages.length ? [
      button('Clear', { disabled: !!state.busy, onClick: clear }), h('div.grow'),
      button('Save PDF', { icon: 'ui.save', disabled: !!state.busy, onClick: () => save(false) }),
      button('Save searchable PDF', { accent: true, large: true, title: 'Ctrl+Enter', disabled: !!state.busy, onClick: () => save(true) }),
    ] : null);
  }

  function paintPages() {
    paintFooter();
    replace(pagesHost, state.pages.length
      ? [panel({ title: plural(state.pages.length, 'page'), actions: state.pages.length > 1 && h('span.dim', 'Drag to reorder') }, h('div.scan-document-grid', state.pages.map(tile))), footer]
      : h('div.caption', 'No pages yet.'));
  }

  function paintResult() {
    replace(resultHost, state.saved && panel('Result', savedResult(state.saved, { onMoved: (path) => { state.saved = path; } })));
  }

  function paintAll() {
    paintScanner();
    paintProgress();
    paintPages();
    paintResult();
  }

  const undone = (e) => { if (e.detail.includes(state.saved)) { Object.assign(state, { saved: null, unsaved: true }); paintResult(); } };
  window.addEventListener('toolshed:undone', undone);
  api.onClose(() => {
    window.removeEventListener('toolshed:undone', undone);
    api.call('clear').catch(() => {});
  });
  api.primary = () => (state.pages.length ? save(true) : state.scanners?.length ? scan() : drop.choose());
  api.escape = () => state.call?.cancel();

  paintAll();
  // Photos handed to the page don't wait for the search for scanners.
  if (api.files.length) drop.take(api.files);
  look();
}
