// Capture text: drag over any part of the screen and its words are copied.
// The Windows page for CaptureTextTool (CreativeTools.swift); the work is in
// crates/tools-ocr/src/tools/capture_text.rs.
import { h, replace, button, setting, group, panel, infoBar, textArea, copyButton, copyText, progressBar, pickScreen, formatBytes, toast } from '../kit.js';
import { downloadCard } from './ocr-pages.js';

const SCRIPTS = [['auto', 'Automatic'], ['en', 'English and other Latin-script'], ['zh-Hans', 'Chinese and Japanese'], ['ko', 'Korean'], ['ru', 'Russian and Ukrainian']];

export default function captureText(root, api) {
  const state = { engine: api.get('engine', 'accurate'), script: api.get('script', 'auto'), language: api.get('language', 'auto'), languages: [], download: 0, busy: null, result: null };
  const options = () => ({ engine: state.engine, script: state.script, language: state.language });
  const download = downloadCard(() => state.busy?.cancel());
  const notice = h('div');
  const output = h('div.col', { style: { gap: '12px' } });
  const engineRow = h('div');
  const select = button('Select area', { accent: true, large: true, icon: 'ui.select-area', title: 'Ctrl+Enter', onClick: capture });

  root.append(
    h('div.rows', setting({ title: 'Drag over any part of the screen', caption: 'The text in that area is copied to your clipboard. Press Esc to cancel.' }, select)),
    notice, download.el, output, engineRow);

  api.on('download', (p) => download.update(p));

  function choose(key, value) {
    state[key] = value;
    api.set(key, value);
    paintOptions();
    refresh();
  }

  function paintOptions() {
    const pick = (key, choices, label) => h('select.input', { 'aria-label': label, onchange: (e) => choose(key, e.target.value) },
      choices.map(([value, name]) => h('option', { value, selected: state[key] === value }, name)));
    const accurate = state.engine === 'accurate';
    replace(engineRow, group('Recognition', [
      setting({ title: 'Engine', caption: 'Accurate reads small print and mixed languages better. Windows built-in needs no download.' },
        pick('engine', [['accurate', 'Accurate'], ['windows', 'Windows built-in']], 'Engine')),
      setting('Language', accurate ? pick('script', SCRIPTS, 'Language') : pick('language', [['auto', 'Automatic'], ...state.languages], 'Language')),
    ]));
  }

  /** Whether the next capture has something to download first. */
  async function refresh() {
    try {
      const status = await api.call('status', options());
      state.download = status.download_bytes;
      state.languages = status.windows_languages.map((l) => [l.tag, l.name]);
    } catch (e) {
      toast(e.message, { kind: 'error' });
      return;
    }
    if (state.engine === 'windows') paintOptions();
    replace(notice, state.download > 0 && infoBar('info', `The first capture downloads a ${formatBytes(state.download)} text recognition model.`,
      'It is needed once and stays on this PC.', button('Download now', { onClick: prepare })));
  }

  async function prepare() {
    if (state.busy) return;
    replace(notice);
    download.show(state.download);
    state.busy = api.call('prepare', options());
    select.disabled = true;
    try { await state.busy; } catch (e) { if (!e.cancelled) toast(e.message, { kind: 'error' }); }
    state.busy = null;
    select.disabled = false;
    download.hide();
    refresh();
  }

  async function capture() {
    if (state.busy || select.disabled) return; // already reading, or the picker is open
    select.disabled = true;
    let region = null;
    try { region = await pickScreen('region'); } catch (e) { toast(String(e?.message || e), { kind: 'error' }); }
    if (!region) { select.disabled = false; return; }
    if (state.download > 0) { replace(notice); download.show(state.download); }
    const bar = progressBar();
    replace(output, panel({ title: 'Reading the text…', actions: button('Cancel', { onClick: () => state.busy?.cancel() }) }, bar.el));
    state.busy = api.call('read', { path: region.path, delete: true, ...options() });
    try {
      const read = await state.busy;
      state.result = { ...read, copied: read.found && await copyText(read.text) };
      paintResult();
    } catch (e) {
      replace(output, !e.cancelled && infoBar('error', 'The text couldn’t be read.', e.message));
    }
    state.busy = null;
    select.disabled = false;
    download.hide();
    refresh();
  }

  function paintResult() {
    const { text, found, copied, note } = state.result;
    if (!found) {
      replace(output, note && infoBar('warning', '', note), infoBar('warning', 'No text found in that area.', 'Try a larger area, or zoom in first.'));
      return;
    }
    let edited = text;
    replace(output,
      note && infoBar('warning', '', note),
      panel({ title: copied ? 'Copied to clipboard' : 'Text', actions: copyButton(() => edited) },
        textArea({ value: text, rows: 9, mono: false, onInput: (v) => { edited = v; } })));
  }

  api.primary = capture;
  api.escape = () => state.busy?.cancel();
  paintOptions();
  refresh();
}
