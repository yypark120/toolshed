// Organize PDF: drag pages into a new order, turn or delete them, and save a copy.
// The Windows page for OrganizePDFView.swift; the work is in crates/tools-pdf/src/organize.rs.
import { h, replace, button, css, fileDrop, fileUrl, baseName, plural, infoBar, toast, savedResult, panel, progressBar, askPassword, spinner } from '../kit.js';
import { askBeforeReplacing } from './ocr-pages.js';

css(`
.organize-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(124px, 1fr)); gap: 8px; }
.organize-page { display: flex; flex-direction: column; align-items: center; gap: 6px; padding: 10px 6px 6px; border: 1px solid var(--card-stroke); border-radius: var(--radius); background: var(--card); transition: background var(--fast); touch-action: none; }
.organize-page:hover { background: var(--control-hover); }
.organize-page.moving { opacity: 0.45; }
.organize-thumb { display: grid; place-items: center; width: 90px; height: 120px; cursor: grab; }
.organize-thumb img { max-width: 100%; max-height: 100%; background: #fff; box-shadow: 0 1px 4px rgba(0, 0, 0, 0.3); transition: transform var(--normal) var(--point); }
.organize-thumb.side img { max-width: 120px; max-height: 90px; }
`);

export default function organizePdf(root, api) {
  // `pages` is the new order: each entry is a page of the original and the degrees added to it.
  const state = { path: null, password: '', pages: [], thumbs: new Map(), loading: null, saving: false, saved: null };
  const drop = fileDrop(root, { accepts: ['pdf'], label: 'Drop a PDF here', onFiles: ([path]) => open(path), onDropped: askBeforeReplacing(state) });
  const host = h('div.col', { style: { gap: '12px' } });
  root.append(drop.el, host);

  async function open(path, password = '') {
    try {
      const opened = await api.call('open', { path, password });
      // Only now: until the new file has opened, the old one is still on the page and loading.
      state.loading?.cancel();
      Object.assign(state, { path, password, pages: opened.pages.map((p) => ({ page: p.page, rotation: 0 })), thumbs: new Map(), saved: null });
    } catch (e) {
      if (/password/i.test(e.message)) {
        const typed = await askPassword(e.message, baseName(path));
        if (typed !== null) return open(path, typed);
      } else toast(e.message, { kind: 'error' });
      return;
    }
    paint();
    // Thumbnails arrive one at a time as `thumbnail` events, so a long PDF fills in as it goes.
    state.loading = api.call('thumbnails', { path, password, size: 240 });
    state.loading.catch((e) => { if (!e.cancelled) toast(e.message, { kind: 'error' }); });
  }

  api.on('thumbnail', ({ page, path }, call) => {
    // One from the file that was open before must not land on this one.
    if (call !== state.loading?.id) return;
    state.thumbs.set(page, path);
    for (const img of host.querySelectorAll(`img[data-page="${page}"]`)) { img.src = fileUrl(path); img.hidden = false; img.previousSibling?.remove(); }
  });

  function tile(entry, index) {
    const thumb = state.thumbs.get(entry.page);
    const image = h('img', { 'data-page': entry.page, alt: '', draggable: false, hidden: !thumb, src: thumb ? fileUrl(thumb) : undefined, style: { transform: `rotate(${entry.rotation}deg)` } });
    const el = h('div.organize-page', { tabIndex: 0, 'data-index': index, 'aria-label': `Page ${index + 1}` },
      h(`div.organize-thumb${entry.rotation % 180 ? '.side' : ''}`, { title: 'Drag to reorder' }, !thumb && spinner(), image),
      h('div.caption', `Page ${index + 1}`),
      h('div.row', { style: { gap: '2px' } },
        button('', { icon: 'ui.rotate-left', subtle: true, small: true, title: 'Rotate left', onClick: () => turn(index, -90) }),
        button('', { icon: 'ui.rotate-right', subtle: true, small: true, title: 'Rotate right', onClick: () => turn(index, 90) }),
        button('', { icon: 'ui.trash', subtle: true, small: true, title: 'Delete page', disabled: state.pages.length < 2, onClick: () => { state.pages.splice(index, 1); changed(); } })));
    // Ctrl+Left / Ctrl+Right moves the page for people who don't drag.
    el.addEventListener('keydown', (e) => {
      const step = e.ctrlKey && e.key === 'ArrowLeft' ? -1 : e.ctrlKey && e.key === 'ArrowRight' ? 1 : 0;
      const to = index + step;
      if (!step || to < 0 || to >= state.pages.length) return;
      e.preventDefault();
      state.pages.splice(to, 0, ...state.pages.splice(index, 1));
      changed();
      host.querySelector(`[data-index="${to}"]`)?.focus();
    });
    draggable(el);
    return el;
  }

  function turn(index, by) {
    state.pages[index].rotation = (state.pages[index].rotation + by + 360) % 360;
    changed();
  }

  // HTML drag and drop is off inside the window (Windows hands file drops to the app), so a
  // page is moved with pointer events: it takes the place of whichever page it is dragged over.
  function draggable(el) {
    const grip = el.querySelector('.organize-thumb');
    grip.addEventListener('pointerdown', (down) => {
      if (down.button !== 0 || state.saving) return;
      down.preventDefault();
      grip.setPointerCapture(down.pointerId);
      let moved = false;
      const move = (e) => {
        const over = document.elementFromPoint(e.clientX, e.clientY)?.closest('.organize-page');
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
        state.pages = [...el.parentNode.children].map((t) => state.pages[+t.dataset.index]);
        changed();
      };
      grip.addEventListener('pointermove', move);
      grip.addEventListener('pointerup', up);
    });
  }

  function changed() {
    state.saved = null;
    paint();
  }

  async function save() {
    if (state.saving || !state.pages.length) return;
    state.saving = true;
    paint();
    const saving = api.call('save', { path: state.path, password: state.password, pages: state.pages });
    api.escape = () => saving.cancel(); // Esc and the Cancel button
    try {
      const { path } = await saving;
      state.saved = await api.place(path); // into the default save folder, if one is set
      api.recordSave(state.saved);       // so Ctrl+Z can take it back
    } catch (e) {
      if (!e.cancelled) toast(e.message, { kind: 'error' });
    }
    api.escape = null;
    state.saving = false;
    paint();
  }

  function paint() {
    drop.el.hidden = !!state.path;
    if (!state.path) { replace(host); return; }
    const bar = progressBar();
    replace(host,
      panel({ title: baseName(state.path), actions: [h('span.dim', `${plural(state.pages.length, 'page')} · drag to reorder`), !api.workspace && button('Replace…', { onClick: drop.choose, disabled: state.saving })] },
        h('div.organize-grid', state.pages.map(tile))),
      h('div.row', state.saving ? [h('div.grow', bar.el), button('Cancel', { onClick: () => api.escape?.() })] : [h('div.grow'), button(api.workspace ? 'Apply changes' : 'Save copy', { accent: true, large: true, title: 'Ctrl+Enter', onClick: save })]),
      state.saved && panel('Result', savedResult(state.saved, { onMoved: (path) => { state.saved = path; } })));
  }

  api.primary = save;
  api.onClose(() => api.call('close').catch(() => {}));
  if (api.files.length) drop.take(api.files);
  paint();
}
