// Read QR Code: the text of the codes in a picture or on the clipboard. The port of ReadQRTool in
// MoreTools.swift; the reading is in crates/tools-images/src/qr.rs.
import { h, replace, button, panel, css, fileDrop, fileUrl, copyButton, openUrl, baseName, infoBar, spinner } from '../kit.js';

css(`
.read-qr-picture { display: block; max-width: 100%; max-height: 280px; margin: 0 auto; border-radius: var(--radius); }
.read-qr-text { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 240px; overflow: auto; }
`);

const ACCEPTS = ['jpg', 'jpeg', 'png', 'heic', 'heif', 'tif', 'tiff', 'webp', 'gif', 'bmp', 'avif', 'ico'];

export default function readQr(root, api) {
  let turn = 0;
  const paste = () => read('paste', {});
  const drop = fileDrop(root, { accepts: ACCEPTS, label: 'Drop a picture of a code', onFiles: (files) => read('read', { path: files[0] }, baseName(files[0])) });
  const pasteButton = button('Paste image', { icon: 'ui.clipboard', title: 'Ctrl+V', onClick: paste });
  const bar = h('div.row', h('div.grow'), pasteButton);
  const host = h('div.stack', { 'aria-live': 'polite' });
  root.append(drop.el, bar, host);

  async function read(action, args, name) {
    const mine = ++turn;
    const slow = setTimeout(() => { if (mine === turn) replace(host, spinner()); }, 250);
    try {
      const out = await api.call(action, args);
      if (mine !== turn) return;
      show(out, name || (out.path ? baseName(out.path) : 'From the clipboard'));
    } catch (e) {
      if (mine === turn) replace(host, infoBar('error', '', e.message || String(e)));
    } finally {
      clearTimeout(slow);
    }
  }

  function show({ image, codes }, name) {
    drop.el.hidden = true;
    replace(host,
      panel({ title: name, actions: button('Choose image…', { onClick: drop.choose }) },
        h('img.read-qr-picture', { src: fileUrl(image), alt: name, draggable: false })),
      codes.length ? codes.map(({ text, link }) => panel(null,
        h('div.read-qr-text.selectable', text),
        h('div.row', { style: { marginTop: '10px' } }, h('div.grow'), copyButton(text),
          // Only web links: other schemes can start apps or actions.
          link && button('Open link', { icon: 'ui.open', onClick: () => openUrl(link) }))))
        : infoBar('info', '', 'No QR code or barcode in this picture.'));
  }

  const onKey = (e) => {
    if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'v' && !e.target.closest?.('input, textarea, [contenteditable]')) {
      e.preventDefault();
      paste();
    }
  };
  addEventListener('keydown', onKey);
  api.onClose(() => { turn++; removeEventListener('keydown', onKey); });
  api.primary = drop.choose;
  if (api.files.length) drop.take(api.files);
}
