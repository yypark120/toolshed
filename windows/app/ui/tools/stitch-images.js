// Stitch Images: the standard combine page with a live preview of the layout, redrawn as pictures
// are reordered and options change. The port of StitchPreview in StitchImagesTool.swift; the
// layout itself comes from crates/tools-images/src/stitch.rs, which also saves the picture.
import filesTool from '../files-tool.js';
import { h, replace, panel, css, fileUrl, spinner, infoBar, plural } from '../kit.js';

css(`
.stitch-images-stage { position: relative; margin: 0 auto; }
.stitch-images-stage > img { position: absolute; transition: left var(--slower) var(--ease), top var(--slower) var(--ease), width var(--slower) var(--ease), height var(--slower) var(--ease); }
.stitch-images-wait { display: grid; place-items: center; min-height: 160px; }
@media (prefers-reduced-motion: reduce) { .stitch-images-stage > img { transition: none; } }
`);

const HEIGHT = 'min(420px, 44vh)';

export default function stitchImages(root, api, ui) {
  let files = [], pictures = new Map(), turn = 0, loading = null;
  const host = h('div');
  const size = h('span.dim.num', { role: 'status' });
  const stage = h('div.stitch-images-stage', { role: 'img' });
  let card = null;

  const page = filesTool(root, api, ui, {
    ownPreview: true,
    onFiles(list) {
      if (list.join('|') === files.join('|')) return;
      files = [...list];
      load();
    },
    onOptions: () => draw(),
  });
  page.slot.append(host);

  async function load() {
    const mine = ++turn;
    loading?.cancel();
    if (files.length < 2) { replace(host); card = null; return; }
    const missing = files.filter((f) => !pictures.has(f));
    if (missing.length) {
      if (!card) show(h('div.stitch-images-wait', spinner()));
      loading = api.call('pictures', { files: missing });
      try {
        for (const p of await loading) pictures.set(p.path, p);
      } catch (e) {
        if (mine === turn && !e.cancelled) { size.textContent = ''; show(infoBar('error', '', e.message || String(e))); card = null; }
        return;
      }
    }
    if (mine === turn) draw();
  }

  function show(body) {
    replace(host, panel({ title: 'Preview', actions: size }, body));
  }

  async function draw() {
    const mine = turn, list = files.map((f) => pictures.get(f));
    if (files.length < 2 || list.some((p) => !p)) return;
    const { layout, gap } = page.options.values;
    const plan = await api.call('arrange', { sizes: list.map((p) => [p.width, p.height]), layout, gap });
    if (mine !== turn || layout !== page.options.values.layout || gap !== page.options.values.gap) return;

    // Kept by path, so a picture slides to its new place.
    const old = new Map([...stage.children].map((img) => [img.dataset.path, img]));
    const percent = (v, of) => `${(v / of) * 100}%`;
    replace(stage, list.map((p, i) => {
      const img = old.get(p.path) || h('img', { src: fileUrl(p.image), alt: '', draggable: false, 'data-path': p.path });
      const f = plan.frames[i];
      Object.assign(img.style, { left: percent(f.x, plan.width), top: percent(f.y, plan.height), width: percent(f.width, plan.width), height: percent(f.height, plan.height) });
      return img;
    }));
    const ratio = plan.width / plan.height;
    stage.style.aspectRatio = `${plan.width} / ${plan.height}`;
    stage.style.width = `min(100%, ${plan.width}px, calc(${HEIGHT} * ${ratio}))`;
    stage.setAttribute('aria-label', `Preview of ${plural(list.length, 'picture')}`);
    size.textContent = `${Math.round(plan.width)} × ${Math.round(plan.height)} pixels${plan.tooBig ? ' · too big to save' : ''}`;
    if (!card || !stage.isConnected) { card = stage; show(stage); }
  }

  api.onClose(() => { turn++; loading?.cancel(); api.call('clear').catch(() => {}); });
}
