// Web Page to PDF: a link, Letter pages or one long page. The Windows page for WebPageToPDFTool in
// DocTools.swift; the work is in crates/tools-docs/src/web.rs.
import { h, replace, button, setting, toggleSwitch, progressBar, infoBar, resultPanel, settings } from '../kit.js';

export default function webpageToPdf(root, api) {
  const state = { call: null, fraction: null, saved: null, error: '' };

  const link = h('input.input', {
    type: 'text', placeholder: 'https://example.com/article', spellcheck: false, 'aria-label': 'Web page address', style: { width: '100%' },
    oninput: () => { state.error = ''; paintAction(); },
    onkeydown: (e) => { if (e.key === 'Enter' && !e.ctrlKey) { e.preventDefault(); run(); } },
  });
  const paginate = toggleSwitch(api.get('paginate', true), (on) => api.set('paginate', on));
  paginate.input.setAttribute('aria-label', 'Split into Letter-size pages');

  const errorHost = h('div');
  const actionRow = h('div.row', { style: { minHeight: '40px' } });
  const resultHost = h('div');
  root.append(
    h('div.rows',
      setting({ title: 'Web page address', tall: true }, link),
      setting({ title: 'Split into Letter-size pages', caption: 'Off saves one long page.', icon: 'ui.pdf' }, paginate.el)),
    h('div.caption', 'Pages behind a login won’t render, since this browser isn’t signed in.'),
    errorHost, actionRow, resultHost);

  function paintAction() {
    replace(errorHost, state.error && infoBar('error', '', state.error));
    if (state.call) {
      const bar = progressBar();
      bar.set(state.fraction);
      replace(actionRow, h('div.col.grow', { style: { gap: '6px' } }, bar.el, h('div.caption', 'Loading the page…')), button('Cancel', { title: 'Esc', onClick: cancel }));
    } else {
      replace(actionRow, h('div.grow'), button('Save as PDF', { accent: true, large: true, title: 'Ctrl+Enter', disabled: !link.value.trim(), onClick: run }));
    }
  }

  function paintResult() {
    replace(resultHost, state.saved && resultPanel(state.saved, { onMoved: (path) => { state.saved = path; } }));
  }

  const cancel = () => state.call?.cancel();

  async function run() {
    if (state.call || !link.value.trim()) return;
    Object.assign(state, { fraction: null, saved: null, error: '' });
    paintResult();
    // Straight into the chosen save folder; Downloads when there is none.
    state.call = api.call('save', { link: link.value, paginate: paginate.input.checked, folder: settings.saveFolder || undefined },
      { onProgress: (fraction) => { state.fraction = fraction; paintAction(); } });
    link.disabled = true;
    paintAction();
    try {
      const { path } = await state.call;
      state.saved = path;
      api.recordSave(path);
    } catch (e) {
      if (!e.cancelled) state.error = e.message;
    }
    state.call = null;
    link.disabled = false;
    paintAction();
    paintResult();
  }

  const undone = (e) => { if (e.detail.includes(state.saved)) { state.saved = null; paintResult(); } };
  window.addEventListener('toolshed:undone', undone);
  api.onClose(() => window.removeEventListener('toolshed:undone', undone));
  api.primary = run;
  api.escape = cancel;
  paintAction();
  link.focus();
}
