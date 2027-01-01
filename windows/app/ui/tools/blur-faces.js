// Blur Faces: the standard file page with a live preview of the first (or selected) photo: how
// many faces were found, where they are, and the photo with them covered.
// The Windows page for BlurFacesTool in ImageTools.swift; the work is in
// crates/tools-images/src/faces.rs.
import filesTool from '../files-tool.js';
import { h, replace, panel, css, fileUrl, extension, baseName, plural, progressBar, toggleSwitch, infoBar } from '../kit.js';

css(`
.blur-faces-compare { margin-left: 8px; }
.blur-faces-stage { display: grid; grid-template-columns: 100%; place-items: center; min-height: 160px; }
.blur-faces-photo { position: relative; overflow: hidden; border-radius: var(--radius); }
.blur-faces-photo > img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; }
.blur-faces-photo > img.effect { opacity: 0; transition: opacity var(--slower) var(--ease); }
.blur-faces-photo.applied > img.effect { opacity: 1; }
.blur-faces-photo.applied.original > img.effect { opacity: 0; transition-duration: var(--fast); }
.blur-faces-photo > .dimmer-layer { position: absolute; inset: 0; background: #000; opacity: 0; transition: opacity var(--slow) linear; }
.blur-faces-photo.scanning > .dimmer-layer { opacity: 0.18; }
.blur-faces-box { position: absolute; animation: blur-faces-found var(--slower) var(--ease) backwards; transition: opacity var(--slow) linear; filter: drop-shadow(0 0 3px rgba(0, 0, 0, 0.35)); }
.blur-faces-photo.applied .blur-faces-box { opacity: 0; }
.blur-faces-box > i { position: absolute; width: 24%; height: 24%; border: 0 solid #fff; }
.blur-faces-box > i:nth-child(1) { left: 0; top: 0; border-width: 2px 0 0 2px; border-top-left-radius: 50%; }
.blur-faces-box > i:nth-child(2) { right: 0; top: 0; border-width: 2px 2px 0 0; border-top-right-radius: 50%; }
.blur-faces-box > i:nth-child(3) { right: 0; bottom: 0; border-width: 0 2px 2px 0; border-bottom-right-radius: 50%; }
.blur-faces-box > i:nth-child(4) { left: 0; bottom: 0; border-width: 0 0 2px 2px; border-bottom-left-radius: 50%; }
@keyframes blur-faces-found { from { opacity: 0; transform: scale(1.12); } }
`);

const SHOWN = new Set(['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'avif']);
// As tall as the Mac's, but short enough to stay on screen with the options that change it.
const HEIGHT = 'min(420px, 44vh)';
const OPTIONS = ['style', 'strength', 'feather'];

const loadImage = (src) => new Promise((resolve, reject) => {
  const img = new Image();
  img.onload = () => resolve(img);
  img.onerror = () => reject(new Error('The preview couldn’t be shown.'));
  img.alt = '';
  img.draggable = false;
  img.src = src;
});

export default function blurFaces(root, api, ui) {
  // `data` is what `detect` found in `path`; `applied` once the covered photo is on screen.
  const view = { path: null, data: null, applied: false, error: '', original: false };
  let busy = false, again = false, timer = 0, closed = false;
  let stage = null, photo = null;

  const status = h('span.dim.num', { role: 'status' });
  const toggle = toggleSwitch(false, (on) => { view.original = on; photo?.classList.toggle('original', on); });
  const compare = h('label.row.blur-faces-compare', h('span', 'Show original'), toggle.el);
  const host = h('div');

  const page = filesTool(root, api, ui, {
    ownPreview: true,
    onOptions(values, id) {
      api.set(id, values[id]);
      clearTimeout(timer);
      timer = setTimeout(pump, 150);
    },
    onFiles(files, shown) {
      if (shown === view.path) return;
      Object.assign(view, { path: shown, data: null, applied: false, error: '', original: false });
      toggle.set(false);
      paint();
      pump();
    },
  });
  page.slot.append(host);

  for (const id of OPTIONS) {
    const saved = api.get(id);
    if (saved !== undefined) page.options.set(id, saved);
  }
  // One call at a time. Anything that changes meanwhile is picked up on the next turn.
  async function pump() {
    if (closed) return;
    if (busy) { again = true; return; }
    busy = true;
    do {
      again = false;
      const path = view.path;
      if (!path) break;
      const stale = () => closed || path !== view.path;
      if (view.error) { // try again, from a clean card
        Object.assign(view, { error: '', data: null, applied: false });
        paint();
      }
      try {
        let found = 0;
        if (!view.data) {
          const data = await api.call('detect', { path });
          if (stale()) { again = true; continue; }
          view.data = data;
          showFaces();
          found = performance.now();
        }
        if (!view.data.faces.length) continue;
        const result = await api.call('preview', { path, ...page.options.values });
        if (stale()) { again = true; continue; }
        const img = await loadImage(fileUrl(result.image));
        // Long enough to see which faces were found before they are covered.
        if (found) await new Promise((done) => setTimeout(done, Math.max(0, 900 - (performance.now() - found))));
        if (stale()) { again = true; continue; }
        showEffect(img);
      } catch (e) {
        if (stale()) { again = true; continue; }
        if (!e.cancelled) { view.error = e.message || String(e); paint(); }
      }
    } while (again);
    busy = false;
  }

  function statusText() {
    if (view.error) return '';
    if (!view.data) return 'Looking for faces…';
    const n = view.data.faces.length;
    return n ? `${plural(n, 'face')} found` : 'No faces found';
  }

  function paintStatus() {
    status.textContent = statusText();
    toggle.input.disabled = !view.applied;
  }

  /** The card for the current file: the photo, dimmed with a progress bar while it is searched. */
  function paint() {
    paintStatus();
    if (!view.path) { replace(host); stage = photo = null; return; }
    stage = h('div.blur-faces-stage');
    const bar = view.data || view.error ? null : progressBar().el;
    replace(host, panel({ title: 'Preview', actions: [status, compare] },
      view.error ? infoBar('error', '', view.error) : h('div.col', stage, bar)));
    photo = null;
    // While the search runs, show the photo itself if the window can (HEIC and TIFF wait for the copy).
    if (!view.error && SHOWN.has(extension(view.path))) {
      const path = view.path;
      loadImage(fileUrl(path)).then((img) => {
        if (path !== view.path || view.data || photo) return;
        photo = frame(img, img.naturalWidth, img.naturalHeight);
        photo.classList.add('scanning');
        replace(stage, photo);
      }).catch(() => {});
    }
  }

  function frame(img, width, height) {
    const ratio = width / height;
    return h('div.blur-faces-photo', { role: 'img', 'aria-label': `Preview of ${baseName(view.path)}`, style: { aspectRatio: `${width} / ${height}`, width: `min(100%, calc(${HEIGHT} * ${ratio}))` } },
      img, h('div.dimmer-layer'));
  }

  /** `detect` is back: the photo with corner brackets on each face. */
  function showFaces() {
    paintStatus();
    stage.nextElementSibling?.remove(); // the progress bar
    const { original, width, height, faces } = view.data;
    const path = view.path;
    loadImage(fileUrl(original)).then((img) => {
      if (path !== view.path || photo?.classList.contains('applied')) return;
      photo = frame(img, width, height);
      faces.forEach((face, index) => {
        // A little larger than the detector's box, as the oval is.
        const dx = face.width * 0.18, dy = face.height * 0.22;
        photo.append(h('div.blur-faces-box', { style: {
          left: `${(face.x - dx) * 100}%`, top: `${(face.y - dy) * 100}%`,
          width: `${(face.width + 2 * dx) * 100}%`, height: `${(face.height + 2 * dy) * 100}%`,
          animationDelay: `${Math.min(index, 12) * 60}ms`,
        } }, h('i'), h('i'), h('i'), h('i')));
      });
      replace(stage, photo);
    }).catch((e) => { view.error = e.message; paint(); });
  }

  /** Lays the covered photo over the original; the last one stays until this one has loaded. */
  function showEffect(img) {
    if (!photo) {
      const { width, height } = view.data;
      photo = frame(img.cloneNode(), width, height);
      replace(stage, photo);
    }
    img.className = 'effect';
    const old = photo.querySelector('img.effect');
    if (old) {
      old.replaceWith(img);
    } else {
      photo.querySelector('.dimmer-layer').before(img);
      img.getBoundingClientRect(); // so the first one fades in
    }
    photo.classList.remove('scanning');
    photo.classList.add('applied');
    photo.classList.toggle('original', view.original);
    view.applied = true;
    paintStatus();
  }

  api.onClose(() => { closed = true; clearTimeout(timer); });
}
