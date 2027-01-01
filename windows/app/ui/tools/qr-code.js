// QR Code: type a link or text, see the code, copy it or save it. The Windows page for QRCodeTool in
// MacTools.swift; the work is in crates/tools-files/src/qr.rs.
import { h, replace, button, setting, form, panel, infoBar, toast, saveDialog, fileInfo, settings, css } from '../kit.js';

css(`
.qr-code-preview { display: flex; align-items: center; justify-content: center; flex-wrap: wrap; gap: 24px; }
.qr-code-picture { display: grid; place-items: center; width: 244px; height: 244px; padding: 12px; border: 1px solid var(--card-stroke); border-radius: var(--radius); }
.qr-code-picture.full { background: #fff; }
.qr-code-picture img { width: 220px; height: 220px; image-rendering: pixelated; }
.qr-code-actions { display: flex; flex-direction: column; gap: 8px; }
`);

export default function qrCode(root, api) {
  const state = { image: null, error: '', seq: 0, copied: false };

  const text = h('textarea.input', {
    value: 'https://', rows: 3, spellcheck: false, placeholder: 'https://example.com', 'aria-label': 'Link or text', style: { width: '100%' },
    oninput: () => render(),
  });
  const options = form([{
    id: 'correction', type: 'select', segmented: true, label: 'Error correction', default: 'M',
    options: [{ value: 'L', label: 'Low' }, { value: 'M', label: 'Medium' }, { value: 'Q', label: 'High' }, { value: 'H', label: 'Max' }],
  }], (values) => { api.set('correction', values.correction); render(); }, { correction: api.get('correction', 'M') });

  const errorHost = h('div');
  const preview = h('div');
  root.append(h('div.rows', setting({ title: 'Link or text', tall: true }, text), ...options.el.children), errorHost, preview);

  const args = () => ({ text: text.value, correction: options.values.correction });

  async function render() {
    const seq = ++state.seq;
    try {
      const result = await api.call('render', args());
      if (seq !== state.seq) return;
      Object.assign(state, { image: result.empty ? null : result.data_url, error: '' });
    } catch (e) {
      if (seq !== state.seq) return;
      Object.assign(state, { image: null, error: e.message });
    }
    paint();
  }

  async function copy() {
    if (!state.image) return;
    try { await api.call('copy', args()); toast('Copied the picture.', { kind: 'success' }); }
    catch (e) { toast(e.message, { kind: 'error' }); }
  }

  async function save() {
    if (!state.image) return;
    // The dialog opens in the default save folder from Setup, when there is one.
    const name = settings.saveFolder ? `${settings.saveFolder.replace(/[\\/]+$/, '')}\\QR Code.png` : 'QR Code.png';
    const path = await saveDialog({ name, accepts: ['png'] });
    if (!path) return;
    try {
      const [before] = await fileInfo([path]);
      const replacing = before?.modified != null; // the dialog has already asked about replacing it
      const saved = await api.call('save', { ...args(), path });
      api.recordSave(saved.path, replacing);
      toast('Saved the picture.', { kind: 'success', action: { label: 'Show in File Explorer', onClick: () => window.__TAURI__.core.invoke('reveal', { path: saved.path }) } });
    } catch (e) {
      toast(e.message, { kind: 'error' });
    }
  }

  function paint() {
    replace(errorHost, state.error && infoBar('error', '', state.error));
    const off = !state.image;
    replace(preview, panel(null, h('div.qr-code-preview',
      h(`div.qr-code-picture${state.image ? '.full' : ''}`, state.image ? h('img', { src: state.image, alt: `QR code for ${text.value.slice(0, 80)}`, draggable: false }) : h('div.caption', 'Type something to make a code.')),
      h('div.qr-code-actions',
        button('Copy image', { icon: 'ui.copy', disabled: off, onClick: copy }),
        button('Save PNG…', { icon: 'ui.save', accent: true, large: true, title: 'Ctrl+Enter', disabled: off, onClick: save })))));
  }

  api.primary = save;
  paint();
  render();
  text.focus();
  text.setSelectionRange(text.value.length, text.value.length);
}
