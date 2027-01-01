// Beautify Screenshot: the standard file page with a live preview and background swatches.
// The Windows page for BeautifyScreenshotTool in CreativeTools.swift; the drawing is in
// crates/tools-images/src/beautify.rs.
import filesTool from '../files-tool.js';
import { h, replace, panel, css, fileUrl, baseName, spinner, infoBar } from '../kit.js';

css(`
.beautify-screenshot-swatches { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; }
.beautify-screenshot-swatch { width: 30px; height: 30px; padding: 0; border-radius: 50%; border: 1px solid var(--control-stroke-bottom); transition: box-shadow var(--fast); }
.beautify-screenshot-swatch.on { box-shadow: 0 0 0 2px var(--solid), 0 0 0 5px var(--accent); }
.beautify-screenshot-stage { display: grid; grid-template-columns: 100%; grid-template-rows: min(300px, 36vh); place-items: center; }
.beautify-screenshot-stage > img { max-width: 100%; max-height: min(300px, 36vh); min-height: 0; border-radius: var(--radius); }
`);

const OPTIONS = ['background', 'padding', 'radius', 'shadow'];

const loadImage = (src) => new Promise((resolve, reject) => {
  const img = new Image();
  img.onload = () => resolve(img);
  img.onerror = () => reject(new Error('The preview couldn’t be shown.'));
  img.draggable = false;
  img.src = src;
});

export default function beautifyScreenshot(root, api, ui) {
  let current = null;
  let busy = false, again = false, timer = 0, closed = false;
  const stage = h('div.beautify-screenshot-stage');
  const problem = h('div');
  const card = panel('Preview', stage, problem);
  card.hidden = true;

  const page = filesTool(root, api, ui, {
    ownPreview: true,
    onOptions: (values, id) => changed(id),
    onFiles(files, shown) {
      if (shown === current) return;
      current = shown;
      card.hidden = !shown;
      replace(problem);
      replace(stage, shown ? spinner() : null); // never another file's picture
      pump();
    },
  });
  page.slot.append(card);

  for (const id of OPTIONS) {
    const saved = api.get(id);
    if (saved !== undefined) page.options.set(id, saved);
  }
  swatches();

  function changed(id) {
    api.set(id, page.options.values[id]);
    clearTimeout(timer);
    timer = setTimeout(pump, 150);
  }

  // One preview at a time; the last good one stays up until the next has loaded.
  async function pump() {
    if (closed) return;
    if (busy) { again = true; return; }
    busy = true;
    do {
      again = false;
      const path = current;
      if (!path) break;
      try {
        const result = await api.call('preview', { path, ...page.options.values });
        const img = await loadImage(fileUrl(result.image));
        if (closed || path !== current) { again = true; continue; }
        img.alt = `Preview of ${baseName(path)}`;
        replace(problem);
        replace(stage, img);
      } catch (e) {
        if (closed || path !== current) { again = true; continue; }
        if (!e.cancelled) { replace(stage); replace(problem, infoBar('error', '', e.message || String(e))); }
      }
    } while (again);
    busy = false;
  }

  /** The Background list, drawn as the gradients themselves. */
  async function swatches() {
    const select = page.options.el.querySelector('select');
    if (!select) return;
    let list;
    try { list = await api.call('backgrounds'); } catch { return; } // the plain list stays
    const group = h('div.beautify-screenshot-swatches', { role: 'radiogroup', 'aria-label': 'Background' });
    const pick = (button) => {
      for (const other of group.children) {
        const on = other === button;
        other.classList.toggle('on', on);
        other.setAttribute('aria-checked', String(on));
        other.tabIndex = on ? 0 : -1;
      }
    };
    for (const entry of list) {
      group.append(h('button.beautify-screenshot-swatch', {
        type: 'button', role: 'radio', title: entry.name, 'aria-label': entry.name, 'data-id': entry.id,
        style: { background: `linear-gradient(135deg, ${entry.from}, ${entry.to})` },
        onclick: (e) => { pick(e.currentTarget); page.options.values.background = entry.id; changed('background'); },
      }));
    }
    // One Tab stop; the arrow keys move along the swatches, as in any set of radio buttons.
    group.addEventListener('keydown', (e) => {
      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      if (!step) return;
      e.preventDefault();
      const buttons = [...group.children];
      const next = buttons[(buttons.indexOf(document.activeElement) + step + buttons.length) % buttons.length];
      next.focus();
      next.click();
    });
    pick(group.querySelector(`[data-id="${page.options.values.background}"]`) || group.firstChild);
    select.replaceWith(group);
  }

  api.onClose(() => { closed = true; clearTimeout(timer); });
}
