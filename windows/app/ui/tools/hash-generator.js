// Hash Generator: hashes of text as you type, or of a file, with a checksum to verify against.
// The Windows page for HashTool (DeveloperTools.swift); the work is in crates/tools-dev/src/hash.rs.
import { h, replace, button, panel, textArea, valueRow, infoBar, progressBar, setting, onDrop, pickFiles, toast, baseName, css } from '../kit.js';
import { slot } from './_text-card.js';

css(`
.hash-generator-verify { flex: 1; font-family: var(--mono); }
`);

export default function hashGenerator(root, api) {
  const state = { path: null, size: '', rows: [], call: null, seq: 0, checking: 0 };
  const bar = progressBar();

  const area = textArea({ rows: 5, placeholder: 'Type or paste text, or drop a file here', onInput: () => hashText() });
  area.setAttribute('aria-label', 'Text');
  const title = h('span', 'Text');
  const name = h('span.clip.dim', { style: { maxWidth: '320px' } });
  const clear = button('Clear', { onClick: () => useText() });
  const choose = button('Hash a file…', { icon: 'ui.folder-open', accent: true, title: 'Ctrl+Enter', onClick: async () => { const [path] = await pickFiles({ multiple: false }); if (path) hashFile(path); } });
  const source = panel({ title, actions: h('div.row', name, clear, choose) }, area);

  const list = h('div');
  const expected = h('input.input.hash-generator-verify', { type: 'text', spellcheck: false, placeholder: 'Paste an expected checksum to verify', 'aria-label': 'Expected checksum', oninput: () => verify() });
  const verdict = slot();
  root.append(source, panel('Hashes', list), setting({ title: 'Verify a checksum', tall: true }, expected), verdict);

  function paintSource() {
    const file = !!state.path;
    title.textContent = file ? 'File' : 'Text';
    area.hidden = file;
    name.hidden = clear.hidden = !file;
    name.textContent = file ? baseName(state.path) + (state.size ? ` · ${state.size}` : '') : '';
    name.title = state.path || '';
  }

  function paintRows() {
    replace(list, state.rows.map((r) => valueRow(r.label, r.value)));
  }

  async function verify() {
    const want = expected.value.trim();
    const mine = ++state.checking;
    if (!want || !state.rows.length) { replace(verdict); return; }
    const result = await api.call('verify', { rows: state.rows, verify: want });
    if (mine !== state.checking) return;
    replace(verdict, infoBar(result.ok ? 'success' : 'error', result.ok ? result.text : 'No match.', result.ok ? '' : 'None of these hashes is the one you pasted.'));
  }

  function stop() {
    state.call?.cancel();
    state.call = null;
  }

  // Only the newest text's hashes are shown.
  async function hashText() {
    const mine = ++state.seq;
    try {
      const out = await api.call('text', { text: area.value });
      if (mine !== state.seq || state.path) return;
      state.rows = out.rows;
      paintRows();
      verify();
    } catch (e) { if (!e.cancelled) toast(e.message, { kind: 'error' }); }
  }

  function useText() {
    stop();
    state.path = null;
    state.size = '';
    paintSource();
    hashText();
    area.focus();
  }

  async function hashFile(path) {
    stop();
    const mine = ++state.seq;
    // Never show one file's hashes under another's name.
    Object.assign(state, { path, size: '', rows: [] });
    paintSource();
    replace(verdict);
    bar.set(0);
    replace(list, h('div.row', h('div.grow', bar.el), button('Cancel', { onClick: () => useText() })));
    const call = (state.call = api.call('file', { path }, { onProgress: (f) => { if (mine === state.seq) bar.set(f); } }));
    try {
      const out = await call;
      if (mine !== state.seq) return;
      Object.assign(state, { rows: out.rows, size: out.size });
      paintSource();
      paintRows();
      verify();
    } catch (e) {
      if (mine !== state.seq || e.cancelled) return;
      replace(list, infoBar('error', 'Couldn’t read that file.', e.message));
    }
  }

  onDrop(root.closest('.page') || root, ([path]) => hashFile(path));
  api.primary = () => choose.click();
  api.escape = () => { if (state.call && !state.rows.length) useText(); };
  paintSource();
  if (api.files.length) hashFile(api.files[0]);
  else { hashText(); area.focus(); }
}
