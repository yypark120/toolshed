// Text to Speech: read text aloud with any Windows voice or a downloaded neural voice, or save it
// as audio. The Windows page for TextToSpeechTool (CreativeTools.swift); the work is in
// crates/tools-text/src/speech.rs.
import { h, icon, replace, button, panel, setting, form, progressBar, infoBar, onDrop, saveDialog, savedResult, fileUrl, invoke, toast, confirmDialog, settings, css } from '../kit.js';
import { textCard, slot } from './_text-card.js';

css(`
.text-to-speech-voice { max-width: 320px; }
.text-to-speech-result audio { width: 100%; margin-bottom: 8px; }
`);

export default function textToSpeech(root, api, ui) {
  let voices = [];
  let reading = null; // the speak call
  let saving = null;
  let fetching = null;

  const input = textCard({ title: 'Text', accepts: ui.accepts, rows: 10, mono: false, placeholder: 'Type or paste what to read', onChange: () => paintButtons() });
  const select = h('select.input.text-to-speech-voice', { 'aria-label': 'Voice', onchange: () => { api.set('voice', select.value); paintVoice(); } });
  const remove = button('Remove', { title: 'Delete this downloaded voice', onClick: () => removeVoice() });
  const voiceCard = setting({ title: 'Voice', caption: 'Neural voices sound more natural and also run on this PC.', icon: 'ui.speaker' }, remove, select);
  const speed = form([{ id: 'rate', type: 'slider', label: 'Speed', min: 0.5, max: 2, step: 0.1, default: 1, unit: '×' }], (values) => api.set('rate', values.rate), { rate: api.get('rate', 1) });
  const more = setting({ title: 'Windows voices', caption: 'Add more languages and voices in Windows Settings.' },
    button('Add voices', { icon: 'ui.open', onClick: () => api.call('add_voices').catch((e) => toast(e.message, { kind: 'error' })) }));
  const need = slot();
  const problem = slot();

  const status = h('span.dim', { role: 'status' });
  const working = h('div.spinner', { role: 'progressbar', 'aria-label': 'Working', hidden: true });
  const save = button('Save as audio', { icon: 'ui.save', large: true, onClick: () => saveAudio() });
  const speak = button('Speak', { icon: 'ui.play', accent: true, large: true, title: 'Ctrl+Enter', onClick: () => (reading ? stop() : play()) });
  const saved = slot();
  root.append(input.el, h('div.rows', voiceCard, speed.el, more), need, problem, h('div.row', working, status, h('div.grow'), save, speak), saved);

  const chosen = () => voices.find((v) => v.id === select.value);

  function paintButtons() {
    const ready = !!input.value().trim() && chosen()?.installed;
    speak.disabled = !reading && !ready;
    save.disabled = !ready || !!saving;
  }

  function paintSpeak() {
    replace(speak, icon(reading ? 'ui.stop' : 'ui.play', 16), reading ? 'Stop' : 'Speak');
    working.hidden = !reading && !saving;
    paintButtons();
  }

  function paintVoice() {
    const voice = chosen();
    remove.hidden = !(voice?.engine === 'neural' && voice.installed);
    replace(need);
    if (voice && !voice.installed) askDownload(voice);
    speak.classList.toggle('accent', !voice || voice.installed);
    paintButtons();
  }

  function askDownload(voice) {
    const bar = progressBar();
    const percent = h('span.caption.num');
    const start = button(`Download ${voice.size}`, { icon: 'ui.download', accent: true, onClick: () => fetchVoice() });
    const progress = h('div.row', { hidden: true }, h('div.grow', bar.el), percent, button('Cancel', { onClick: () => fetching?.cancel() }));
    replace(need, panel({ title: `Download ${voice.name}`, actions: start },
      h('div.col',
        h('div', `Voice licence: ${voice.license}. Downloaded from Hugging Face, then used offline.`),
        voice.engineNeeded && h('div.caption', 'The first neural voice also downloads the Piper program from GitHub (MIT licence, includes espeak-ng under GPL-3). The size above includes it.'),
        progress)));

    async function fetchVoice() {
      if (fetching) return;
      const call = (fetching = api.call('download', { voice: voice.id }, { onProgress: (f) => { bar.set(f); percent.textContent = `${Math.round(f * 100)}%`; } }));
      start.disabled = select.disabled = true;
      progress.hidden = false;
      try {
        await call;
        fetching = null;
        await loadVoices(voice.id);
      } catch (e) {
        fetching = null;
        start.disabled = false;
        progress.hidden = true;
        if (!e.cancelled) replace(problem, infoBar('error', 'The download didn’t finish.', e.message));
      }
      select.disabled = false;
    }
  }

  async function removeVoice() {
    const voice = chosen();
    if (!voice || !(await confirmDialog({ title: `Remove ${voice.name}?`, body: 'You can download it again later.', confirm: 'Remove' }))) return;
    try { await api.call('remove', { voice: voice.id }); } catch (e) { toast(e.message, { kind: 'error' }); }
    await loadVoices(voice.id);
  }

  /** Installed voices first, grouped, then the neural voices that can be downloaded. */
  async function loadVoices(prefer) {
    const out = await api.call('voices');
    voices = out.voices;
    const option = (v) => h('option', { value: v.id }, `${v.name} (${v.languageName})${v.installed ? '' : ` · ${v.size}`}`);
    const of = (test) => voices.filter(test).map(option);
    const groups = [
      ['Windows voices', of((v) => v.engine !== 'neural')],
      ['Neural voices', of((v) => v.engine === 'neural' && v.installed)],
      ['Neural voices to download', of((v) => !v.installed)],
    ];
    replace(select, groups.filter(([, list]) => list.length).map(([label, list]) => h('optgroup', { label }, list)));
    const wanted = [prefer, api.get('voice'), out.default].find((id) => voices.some((v) => v.id === id));
    select.value = wanted || voices[0]?.id || '';
    paintVoice();
  }

  async function play() {
    if (!input.value().trim() || !chosen()?.installed) return;
    replace(problem);
    const call = (reading = api.call('speak', { text: input.value(), voice: select.value, rate: speed.values.rate }));
    status.textContent = 'Preparing…';
    paintSpeak();
    try { await call; } catch (e) { if (!e.cancelled) replace(problem, infoBar('error', '', e.message)); }
    if (reading !== call) return;
    reading = null;
    status.textContent = '';
    paintSpeak();
  }

  function stop() {
    api.call('stop').catch(() => {});
  }

  async function saveAudio() {
    if (saving || !input.value().trim() || !chosen()?.installed) return;
    // The dialog opens in the default save folder from Setup, when there is one.
    const name = settings.saveFolder ? `${settings.saveFolder}\\Speech.m4a` : 'Speech.m4a';
    const path = await saveDialog({ name, accepts: ['m4a', 'mp3', 'wav'], title: 'Save as audio' });
    if (!path) return;
    replace(problem);
    replace(saved); // the same name again: the player has to reload
    // The save dialog can replace a file, and undo mustn't throw away a name the user already had.
    const [before] = await invoke('file_info', { paths: [path] });
    saving = api.call('save', { text: input.value(), voice: select.value, rate: speed.values.rate, path });
    status.textContent = 'Saving…';
    paintSpeak();
    try {
      const out = await saving;
      await api.recordSave(out.path, !!before?.exists);
      replace(saved, h('section.card.text-to-speech-result', h('div.head', h('div.subtitle', 'Result')),
        h('audio', { controls: true, preload: 'metadata', src: `${fileUrl(out.path)}?t=${Date.now()}` }),
        savedResult(out.path)));
      saved.scrollIntoView({ block: 'nearest' });
    } catch (e) {
      if (!e.cancelled) replace(problem, infoBar('error', 'Couldn’t save the audio.', e.message));
    }
    saving = null;
    status.textContent = '';
    paintSpeak();
  }

  api.on('speaking', ({ index, total }) => { if (reading) status.textContent = total > 1 ? `Reading part ${index + 1} of ${total}` : 'Reading…'; });
  // Voices can be added or removed in Windows Settings while the page is open.
  const refresh = () => { if (!fetching && !reading && !saving) loadVoices(select.value).catch(() => {}); };
  window.addEventListener('focus', refresh);
  api.onClose(() => window.removeEventListener('focus', refresh));
  api.onClose(() => { if (reading) stop(); });
  onDrop(root.closest('.page') || root, ([path]) => input.load(path));
  api.primary = () => speak.click();
  api.escape = () => { if (reading) stop(); saving?.cancel(); fetching?.cancel(); };
  paintSpeak();
  loadVoices().then(() => { if (api.files.length) input.load(api.files[0]); }).catch((e) => replace(problem, infoBar('error', 'Couldn’t list the voices.', e.message)));
  input.area.focus();
}
