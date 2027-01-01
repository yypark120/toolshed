// What the redact, fill and sign pages share: a scrolling view of a PDF's pages with a layer
// over each for boxes, fields or signatures, and the card shown while the text model downloads.
import { h, replace, button, css, panel, progressBar, fileUrl, baseName, formatBytes, plural, toast, confirmDialog } from '../kit.js';

css(`
.ocr-scroll { max-height: calc(100vh - 280px); min-height: 360px; overflow: auto; padding: 12px; background: var(--control-pressed); border: 1px solid var(--control-stroke); border-radius: var(--radius); }
.ocr-sheet { width: 100%; max-width: 760px; margin: 0 auto 12px; }
.ocr-sheet:last-child { margin-bottom: 0; }
.ocr-sheet-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-height: 28px; }
.ocr-page { position: relative; width: 100%; background: #fff; box-shadow: 0 1px 4px rgba(0, 0, 0, 0.3); container-type: inline-size; }
.ocr-page > img { position: absolute; inset: 0; width: 100%; height: 100%; display: block; }
.ocr-page > .spinner { position: absolute; left: calc(50% - 8px); top: calc(50% - 8px); }
.ocr-layer { position: absolute; inset: 0; overflow: hidden; }
`);

/** Where a rectangle in page points sits on a page of `size`, as percentages. */
export function place(el, rect, size) {
  Object.assign(el.style, {
    left: `${(rect.x / size.width) * 100}%`,
    top: `${(rect.y / size.height) * 100}%`,
    width: `${(rect.w / size.width) * 100}%`,
    height: `${(rect.h / size.height) * 100}%`,
  });
  return el;
}

/**
 * `onDropped` for the pages that edit one PDF: edits live only on the page, so a drop that would
 * replace the open file asks first, and dropping that file (or its saved copy) does nothing.
 */
export const askBeforeReplacing = (state) => {
  let asking = false;
  return async (paths, take) => {
    const pdf = paths.find((p) => /\.pdf$/i.test(p));
    if (!state.path || !pdf) return take(paths);
    const is = (other) => other && other.toLowerCase() === pdf.toLowerCase();
    if (asking || is(state.path) || is(state.saved)) return;
    asking = true;
    const open = await confirmDialog({ title: `Open “${baseName(pdf)}” instead?`, body: 'Changes you haven’t saved to the current PDF will be lost.', confirm: 'Open' });
    asking = false;
    if (open) take([pdf]);
  };
};

/** The page point under the pointer. */
export function pointOn(layer, size, e) {
  const box = layer.getBoundingClientRect();
  const clamp = (v, max) => Math.min(max, Math.max(0, v));
  return { x: clamp(((e.clientX - box.left) / box.width) * size.width, size.width), y: clamp(((e.clientY - box.top) / box.height) * size.height, size.height) };
}

/**
 * Every page of the PDF, drawn as it scrolls into view. `layers[i]` covers page i exactly;
 * `actions(i)` gives the buttons beside a page's number.
 */
export function pageViewer(api, { path, pages, args = {}, actions }) {
  const el = h('div.ocr-scroll', { tabIndex: -1 });
  const layers = [];
  const waiting = [];
  let busy = 0, closed = false;

  const sheets = pages.map((size, index) => {
    const layer = h('div.ocr-layer');
    const page = h('div.ocr-page', { style: { aspectRatio: `${size.width} / ${size.height}` } }, h('div.spinner'), layer);
    layers.push(layer);
    const sheet = h('div.ocr-sheet',
      h('div.ocr-sheet-head', h('span.caption.num', `Page ${index + 1} of ${pages.length}`), h('div.row', actions?.(index))),
      page);
    sheet.dataset.page = index;
    el.append(sheet);
    return { sheet, page, index, asked: false };
  });

  async function pump() {
    while (!closed && busy < 2 && waiting.length) {
      const entry = waiting.shift();
      busy++;
      const width = Math.round(Math.min(1600, Math.max(600, (entry.page.clientWidth || 760) * devicePixelRatio)));
      api.call('render_page', { path, page: entry.index, width, ...args }).then(({ image }) => {
        const img = h('img', { src: fileUrl(image), alt: `Page ${entry.index + 1}`, draggable: false });
        entry.page.querySelector('.spinner')?.remove();
        entry.page.prepend(img);
      }).catch((e) => {
        entry.page.querySelector('.spinner')?.remove();
        if (!e.cancelled && !closed) toast(e.message, { kind: 'error' });
      }).finally(() => { busy--; pump(); });
    }
  }

  const seen = new IntersectionObserver((found) => {
    for (const item of found) {
      const entry = sheets[+item.target.dataset.page];
      if (item.isIntersecting && !entry.asked) {
        entry.asked = true;
        waiting.push(entry);
      }
    }
    pump();
  }, { root: el, rootMargin: '600px 0px' });
  sheets.forEach((s) => seen.observe(s.sheet));

  return {
    el,
    layers,
    close() { closed = true; waiting.length = 0; seen.disconnect(); },
    /** Scrolls the viewer (not the whole page) to a height on a page, given as a fraction of it. */
    show(index, fraction = 0) {
      const box = sheets[index].page.getBoundingClientRect();
      el.scrollTop += box.top - el.getBoundingClientRect().top + box.height * fraction - 80;
    },
    /** The middle of the part of a page now on screen, as a fraction of its height. */
    middle(index) {
      const box = sheets[index].page.getBoundingClientRect(), view = el.getBoundingClientRect();
      const top = Math.max(box.top, view.top, 0), bottom = Math.min(box.bottom, view.bottom, innerHeight);
      return bottom > top && box.height ? ((top + bottom) / 2 - box.top) / box.height : 0.5;
    },
  };
}

/** The card a loaded PDF sits in: its name, page count and Replace. */
export function pdfCard(path, pages, onReplace, ...children) {
  return panel({ title: h('span.clip', { title: path }, baseName(path)), actions: h('div.row', h('span.dim.num', plural(pages.length, 'page')), onReplace && button('Replace…', { onClick: onReplace })) }, ...children);
}

/** "Downloading the text recognition model", with how much has arrived. */
export function downloadCard(onCancel) {
  const bar = progressBar();
  const amount = h('div.caption.num');
  const el = panel({ title: 'Downloading the text recognition model', actions: onCancel && button('Cancel', { onClick: onCancel }) }, h('div.col', amount, bar.el));
  el.hidden = true;
  return {
    el,
    show(total) {
      bar.set(0);
      replace(amount, `0 of ${formatBytes(total)} · needed once, then everything stays on this PC`);
      el.hidden = false;
    },
    update({ received, total }) {
      bar.set(received / total);
      replace(amount, `${formatBytes(received)} of ${formatBytes(total)} · needed once, then everything stays on this PC`);
      if (received >= total) el.hidden = true;
    },
    hide() { el.hidden = true; },
  };
}
