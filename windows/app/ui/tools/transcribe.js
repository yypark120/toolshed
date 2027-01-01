// Transcribe: choose a recording, recognize it, correct the text, and copy or save it. The Windows
// page for TranscribeTool in CreativeTools.swift; the work is in crates/tools-capture/src/transcribe.rs.
import { h, replace, button, css, fileDrop, setting, group, progressBar, spinner, panel, mediaPreview, savedResult, infoBar, copyButton, confirmDialog, toast, baseName, extension } from '../kit.js';

css(`
.transcribe-text { font-size: 14px; }
.transcribe-select { max-width: 340px; }
`);

const AUDIO = new Set(['mp3', 'm4a', 'wav', 'flac', 'aac', 'ogg', 'opus', 'wma', 'aiff', 'aif']);
const languageName = (code) => {
  try { return new Intl.DisplayNames(undefined, { type: 'language' }).of(code) || code; } catch { return code; }
};

export default function transcribe(root, api, ui) {
  let path = null;          // the chosen recording
  let status = null;        // models and languages
  let engine = api.get('engine', 'whisper');
  let model = api.get('model', '');
  let running = null;       // the transcription
  let fetching = null;      // the model download: { call, id, fraction }
  let busy = false;         // the whole run, from the click to the result
  let progress = null;
  // The transcript as recognized, and the file it came from (a newer drop replaces `path`).
  let result = null;        // { source, recognized, words }
  let saved = null;
  let closed = false;

  const drop = fileDrop(root, { accepts: ui.accepts, label: 'Drop an audio or video file here', onFiles: ([file]) => choose(file) });
  const fileHost = h('div');
  const optionsHost = h('div.col', { style: { gap: '0' } }, h('div.row', spinner(), h('span.dim', 'Checking what this PC can do…')));
  const actionRow = h('div.row', { style: { minHeight: '40px' } });
  const errorHost = h('div');
  const transcriptHost = h('div');
  const savedHost = h('div');
  const text = h('textarea.input.transcribe-text', { rows: 12, spellcheck: true, 'aria-label': 'Transcript', style: { width: '100%', minHeight: '260px', maxHeight: '55vh' } });
  const runBar = progressBar();
  const runStatus = h('div.caption.num', { role: 'status' });
  const modelBar = progressBar();
  const modelStatus = h('div.caption.num', { role: 'status' });
  root.append(drop.el, fileHost, optionsHost, actionRow, errorHost, transcriptHost, savedHost);

  function fail(message, kind = 'error') {
    replace(errorHost, message ? infoBar(kind, '', message) : null);
  }

  function choose(file) {
    if (busy) { toast('Cancel the transcription that’s running first.', { kind: 'warning' }); return; }
    path = file;
    fail('');
    paintFile();
    paintAction();
  }

  function paintFile() {
    drop.el.hidden = !!path;
    replace(fileHost, path && panel({ title: baseName(path), actions: !api.workspace && button('Replace…', { onClick: drop.choose, disabled: busy }) },
      mediaPreview(path, { height: AUDIO.has(extension(path)) ? 80 : 240 })));
  }

  // MARK: Options

  const chosenModel = () => status.models.find((m) => m.id === model) || status.models.find((m) => m.id === status.defaultModel) || status.models[0];

  function select(label, value, options, onChange) {
    return h('select.input.transcribe-select', { 'aria-label': label, disabled: busy || !!fetching, onchange: (e) => onChange(e.target.value) },
      options.map(([v, t]) => h('option', { value: v, selected: v === value }, t)));
  }

  function engineRow() {
    const choices = [['whisper', 'Whisper', !status.whisper], ['windows', 'Windows dictation', !status.windowsLanguages.length]];
    const caption = engine === 'whisper'
      ? 'Punctuated, and far more accurate. Runs on this PC.'
      : 'No download. Less accurate, and without punctuation. Runs on this PC.';
    return setting({ title: 'Engine', caption, icon: 'ui.cpu' }, h('div.segmented', { role: 'radiogroup', 'aria-label': 'Engine' },
      choices.map(([value, label, off]) => h(`button${value === engine ? '.on' : ''}`, {
        type: 'button', role: 'radio', 'aria-checked': String(value === engine), disabled: off || busy || !!fetching,
        onclick: () => { engine = value; api.set('engine', value); paintOptions(); paintAction(); },
      }, label))));
  }

  function modelRow() {
    const current = chosenModel();
    const picker = select('Speech model', current.id, status.models.map((m) => [m.id, `${m.name} · ${m.size}${m.installed ? ' · downloaded' : ''}`]),
      (value) => { model = value; api.set('model', value); paintOptions(); });
    if (fetching) {
      return h('div.setting.tall',
        h('div.what', h('div', `Downloading the ${fetching.id} model`), modelStatus),
        modelBar.el,
        h('div.control', button('Cancel download', { title: 'Esc', onClick: cancel })));
    }
    const action = current.installed
      ? button('Delete', { icon: 'ui.trash', disabled: busy, title: `Delete the ${current.size} model from this PC`, onClick: () => deleteModel(current) })
      : button(`Download (${current.size})`, { icon: 'ui.download', disabled: busy, onClick: () => downloadModel(current) });
    return setting({ title: 'Speech model', caption: current.installed ? 'On this PC. Bigger models are more accurate and slower.' : `Not downloaded yet. It is ${current.size}, fetched once from huggingface.co (MIT license).`, icon: 'ui.box' }, picker, action);
  }

  function languageRow() {
    if (engine === 'whisper') {
      const known = status.languages.map((l) => l.code);
      const current = [api.get('language', ''), status.defaultLanguage].find((c) => known.includes(c)) || 'auto';
      return setting({ title: 'Language', icon: 'ui.translate' }, select('Language', current, status.languages.map((l) => [l.code, l.name]), (v) => api.set('language', v)));
    }
    const known = status.windowsLanguages;
    const current = [api.get('windowsLanguage', ''), status.systemLanguage].find((c) => known.includes(c)) || known[0];
    return setting({ title: 'Language', caption: 'Add more in Windows Settings → Time & language.', icon: 'ui.translate' },
      select('Language', current, known.map((code) => [code, languageName(code)]), (v) => api.set('windowsLanguage', v)));
  }

  const chosenLanguage = () => optionsHost.querySelector('select[aria-label="Language"]')?.value ?? '';

  function paintOptions() {
    if (!status) return;
    const focused = optionsHost.contains(document.activeElement) ? document.activeElement.getAttribute('aria-label') || document.activeElement.textContent : null;
    const none = !status.whisper && !status.windowsLanguages.length;
    replace(optionsHost,
      !status.whisper && status.ffmpeg && infoBar('info', '', 'This copy of FFmpeg has no Whisper support. Install the full build for the more accurate engine.'),
      none ? null : group('Options', [engineRow(), engine === 'whisper' && status.whisper ? modelRow() : null, languageRow()]),
      none && status.ffmpeg && infoBar('warning', '', 'Windows has no speech recognizer installed. Add a language with speech recognition in Settings → Time & language.'));
    // Repainting must not lose a keyboard user's place.
    if (focused) [...optionsHost.querySelectorAll('select, button')].find((el) => (el.getAttribute('aria-label') || el.textContent) === focused)?.focus();
  }

  async function loadStatus() {
    try {
      status = await api.call('status');
    } catch (e) {
      replace(optionsHost, infoBar('error', '', e.message, button('Try again', { icon: 'ui.refresh', onClick: loadStatus })));
      return;
    }
    if (closed) return;
    if (!status.whisper) engine = 'windows';
    else if (engine === 'windows' && !status.windowsLanguages.length) engine = 'whisper';
    // Until one is chosen, the most accurate model that is already here, else the default one.
    if (!status.models.some((m) => m.id === model)) model = [...status.models].reverse().find((m) => m.installed)?.id ?? status.defaultModel;
    paintOptions();
    paintAction();
  }

  // MARK: The speech model

  function paintModelProgress() {
    if (!fetching) return;
    const m = status.models.find((entry) => entry.id === fetching.id);
    modelBar.set(fetching.fraction);
    modelStatus.textContent = fetching.fraction === null ? `Starting… ${m.size}` : `${Math.floor(fetching.fraction * 100)}% of ${m.size}`;
  }

  /** True once the model is on this PC. */
  async function downloadModel(entry) {
    if (fetching) return false;
    fail('');
    const call = api.call('download_model', { model: entry.id }, { onProgress: (f) => { if (fetching) { fetching.fraction = f; paintModelProgress(); } } });
    fetching = { call, id: entry.id, fraction: null };
    paintOptions();
    paintModelProgress();
    paintAction();
    let ok = false;
    try { await call; ok = true; } catch (e) { fail(e.cancelled ? 'Download cancelled.' : e.message, e.cancelled ? 'info' : 'error'); }
    fetching = null;
    if (closed) return false;
    await loadStatus();
    return ok;
  }

  async function deleteModel(entry) {
    const yes = await confirmDialog({ title: 'Delete the speech model?', body: `The ${entry.id} model (${entry.size}) will be removed from this PC. You can download it again.`, confirm: 'Delete', cancel: 'Cancel' });
    if (!yes) return;
    try { await api.call('delete_model', { model: entry.id }); } catch (e) { fail(e.message); }
    await loadStatus();
  }

  // MARK: Running

  function paintAction() {
    if (running) {
      runBar.set(progress);
      runStatus.textContent = progress === null ? 'Transcribing… long recordings take a while' : `Transcribing… ${Math.floor(progress * 100)}%`;
      replace(actionRow, h('div.col.grow', { style: { gap: '6px' } }, runBar.el, runStatus), button('Cancel', { title: 'Esc', onClick: cancel }));
    } else {
      const ready = path && status && (status.whisper || status.windowsLanguages.length) && !busy && !fetching;
      // One accent button: once there is a transcript, saving it is the main action.
      replace(actionRow, h('div.grow'), button(result ? 'Transcribe again' : 'Transcribe', { accent: !result, large: true, title: 'Ctrl+Enter', disabled: !ready, onClick: run }));
    }
  }

  function cancel() {
    fetching?.call.cancel();
    running?.cancel();
  }

  async function run() {
    if (busy || fetching || !path || !status || !(status.whisper || status.windowsLanguages.length)) return;
    const input = path, language = chosenLanguage(), use = engine;
    const entry = use === 'whisper' ? chosenModel() : null;
    busy = true;
    fail('');
    paintFile();
    paintOptions();
    paintAction();
    let ready = true;
    if (entry && !entry.installed) {
      ready = await confirmDialog({ title: 'Download the speech model?', body: `Transcribing needs the ${entry.id} Whisper model (${entry.size}). It is downloaded once from huggingface.co and kept on this PC. Your recording stays on this PC.`, confirm: 'Download', cancel: 'Cancel' })
        && await downloadModel(entry);
    }
    if (ready && !closed) {
      progress = null;
      running = api.call('transcribe', { path: input, engine: use, model: entry?.id ?? '', language, download: false }, { onProgress: (f) => { progress = f; paintAction(); } });
      paintAction();
      try {
        const got = await running;
        result = { source: input, recognized: got.text, words: got.words };
        text.value = got.text;
        saved = null;
        paintTranscript();
        paintSaved();
      } catch (e) { if (!e.cancelled) fail(e.message); }
      running = null;
    }
    busy = false;
    if (closed) return;
    paintFile();
    paintOptions();
    paintAction();
  }

  // MARK: The transcript

  async function save(format) {
    if (!result) return;
    try {
      const { path: written } = await api.call('save', { source: result.source, format, text: text.value, words: result.words, recognized: result.recognized });
      saved = await api.place(written); // into the default save folder, if one is set
      api.recordSave(saved);            // so Ctrl+Z can take it back
      paintSaved();
      savedHost.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
    } catch (e) { fail(e.message); }
  }

  function paintTranscript() {
    replace(transcriptHost, result && panel({
      title: 'Transcript',
      actions: [
        copyButton(() => text.value),
        button('Save .txt', { icon: 'ui.save', onClick: () => save('txt') }),
        button('Save subtitles (.srt)', { accent: true, icon: 'ui.save', disabled: !result.words.length, onClick: () => save('srt') }),
      ],
    }, h('div.caption', { style: { marginBottom: '8px' }, title: result.source }, `From ${baseName(result.source)}. Corrections you make here are saved, and keep their timing in subtitles.`), text));
  }

  function paintSaved() {
    replace(savedHost, saved && panel('Result', savedResult(saved, { onMoved: (moved) => { saved = moved; } })));
  }

  const undone = (e) => { if (saved && e.detail.includes(saved)) replace(savedHost); };
  const restored = (e) => { if (saved && e.detail.includes(saved)) paintSaved(); };
  window.addEventListener('toolshed:undone', undone);
  window.addEventListener('toolshed:restored', restored);
  api.onClose(() => {
    closed = true;
    window.removeEventListener('toolshed:undone', undone);
    window.removeEventListener('toolshed:restored', restored);
  });

  api.primary = run;
  api.escape = cancel;
  paintAction();
  if (api.files.length) drop.take(api.files);
  loadStatus();
}
