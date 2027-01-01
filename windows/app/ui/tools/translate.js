// Translate: offline translation, with the language models downloaded when first needed.
// The Windows page for TranslateTool (CreativeTools.swift); the work is in
// crates/tools-text/src/translate.rs.
import { h, replace, button, panel, group, setting, copyButton, infoBar, progressBar, spinner, onDrop, toast, confirmDialog, formatBytes, css } from '../kit.js';
import { textCard, slot } from './_text-card.js';

css(`
.translate-bar { flex-wrap: wrap; row-gap: 8px; }
.translate-bar select.input { min-width: 160px; }
`);

export default function translate(root, api, ui) {
  let names = new Map();
  let busy = null; // the running call, so it can be cancelled

  const from = h('select.input', { 'aria-label': 'From', onchange: () => { api.set('from', from.value); changed(); } });
  const to = h('select.input', { 'aria-label': 'To', onchange: () => { api.set('to', to.value); changed(); } });
  const swap = button('', { icon: 'ui.swap', subtle: true, title: 'Swap languages', onClick: () => swapLanguages() });
  const go = button('Translate', { icon: 'ui.translate', accent: true, title: 'Ctrl+Enter', disabled: true, onClick: () => run() });
  const detected = h('span.caption');
  const top = h('section.card',
    h('div.row.translate-bar', h('label.row', h('span.dim', 'From'), from), swap, h('label.row', h('span.dim', 'To'), to), h('div.grow'), go),
    h('div.caption', { style: { marginTop: '10px' } }, 'Runs on this PC. The first time you use a language pair, Toolshed asks before downloading it. ', detected));

  const input = textCard({ title: 'Text', accepts: ui.accepts, rows: 7, mono: false, onChange: () => changed() });
  const need = slot();
  const problem = slot();
  const output = h('div.output.selectable', { tabIndex: 0, 'aria-label': 'Translation', style: { whiteSpace: 'pre-wrap' } }, '\u00a0');
  const working = spinner();
  working.hidden = true;
  const copy = copyButton(() => output.textContent.trim() && output.textContent);
  copy.disabled = true;
  const cancel = button('Cancel', { title: 'Esc', onClick: () => busy?.cancel() });
  cancel.hidden = true;
  const result = panel({ title: h('span.row', 'Translation', working), actions: h('div.row', cancel, copy) }, output);
  const packs = h('div.col', { style: { gap: '12px' } });
  root.append(top, input.el, need, problem, result, packs);

  const setOutput = (text) => { output.textContent = text || '\u00a0'; copy.disabled = !text; };

  /** The one accent button is Translate, except while a download is the next step. */
  function accentOn(downloading) {
    go.classList.toggle('accent', !downloading);
  }

  function changed() {
    go.disabled = !!busy || !input.value().trim();
    swap.disabled = !from.value;
    replace(need);
    replace(problem);
    detected.textContent = '';
    accentOn(false);
  }

  function swapLanguages() {
    if (!from.value) return;
    [from.value, to.value] = [to.value, from.value];
    api.set('from', from.value);
    api.set('to', to.value);
    // The translation becomes the text to translate back.
    const back = output.textContent.trim() ? output.textContent : null;
    setOutput('');
    if (back) input.set(back);
    else changed();
  }

  function setBusy(on) {
    working.hidden = cancel.hidden = !on;
    go.disabled = on || !input.value().trim();
  }

  async function run() {
    if (busy || !input.value().trim()) return;
    replace(need);
    replace(problem);
    accentOn(false);
    const call = (busy = api.call('translate', { from: from.value, to: to.value, text: input.value() }));
    setBusy(true);
    try {
      const out = await call;
      detected.textContent = out.detected ? `Detected ${names.get(out.from) || out.from}.` : '';
      if (out.ready) setOutput(out.text);
      else { setOutput(''); askDownload(out); }
    } catch (e) {
      if (!e.cancelled) replace(problem, infoBar('error', '', e.message));
    }
    busy = null;
    setBusy(false);
  }

  function askDownload(wanted) {
    const bar = progressBar();
    const percent = h('span.caption.num');
    const start = button(`Download ${formatBytes(wanted.bytes)}`, { icon: 'ui.download', accent: true, onClick: () => fetchModels() });
    const stop = button('Cancel', { onClick: () => busy?.cancel() });
    const progress = h('div.row', { hidden: true }, h('div.grow', bar.el), percent, stop);
    accentOn(true);
    replace(need, panel({ title: `${names.get(wanted.from) || wanted.from} to ${names.get(wanted.to) || wanted.to} needs a download`, actions: start },
      h('div.col', wanted.downloads.map((d) => h('div.row', h('span.grow', d.name), h('span.dim.num', formatBytes(d.bytes)), h('span.dim', { style: { minWidth: '150px', textAlign: 'right' } }, d.license))),
        h('div.caption', 'Downloaded once from GitHub and Hugging Face, then used offline.'), progress)));

    async function fetchModels() {
      if (busy) return;
      const call = (busy = api.call('download', { from: wanted.from, to: wanted.to, text: input.value() }, {
        onProgress: (f) => { bar.set(f); percent.textContent = `${Math.round(f * 100)}%`; },
      }));
      start.disabled = true;
      progress.hidden = false;
      go.disabled = true;
      try {
        await call;
        busy = null;
        replace(need);
        accentOn(false);
        paintPacks();
        run();
      } catch (e) {
        busy = null;
        start.disabled = false;
        progress.hidden = true;
        go.disabled = !input.value().trim();
        if (!e.cancelled) replace(problem, infoBar('error', 'The download didn’t finish.', e.message));
      }
    }
  }

  async function paintPacks() {
    const { packs: list } = await api.call('installed');
    if (!list.length) { replace(packs); return; }
    replace(packs, group('Downloaded languages', list.map((p) => setting({ title: p.name, caption: p.size, icon: 'translate' },
      button('Remove', {
        onClick: async () => {
          const ok = await confirmDialog({ title: `Remove ${p.name}?`, body: `This frees ${p.size}. You can download it again later.`, confirm: 'Remove' });
          if (!ok) return;
          try { await api.call('remove', { pack: p.pack }); } catch (e) { toast(e.message, { kind: 'error' }); }
          paintPacks();
        },
      })))));
  }

  async function start() {
    const { languages, default_target: fallback } = await api.call('languages');
    const sorted = [...languages].sort((a, b) => a.name.localeCompare(b.name));
    names = new Map(sorted.map((l) => [l.code, l.name]));
    const options = () => sorted.map((l) => h('option', { value: l.code }, l.name));
    replace(from, h('option', { value: '' }, 'Detect'), options());
    replace(to, options());
    from.value = names.has(api.get('from')) ? api.get('from') : '';
    to.value = names.has(api.get('to')) ? api.get('to') : fallback;
    changed();
    paintPacks();
    if (api.files.length) input.load(api.files[0]);
  }

  onDrop(root.closest('.page') || root, ([path]) => input.load(path));
  api.primary = run;
  api.escape = () => busy?.cancel();
  start().catch((e) => replace(problem, infoBar('error', '', e.message)));
  input.area.focus();
}
