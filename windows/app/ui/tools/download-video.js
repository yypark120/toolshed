// Download video: a link, a format, and the files yt-dlp saved. The Windows page for
// DownloadVideoTool in FFmpegTools.swift; the work is in crates/tools-capture/src/download.rs.
import { h, replace, button, css, setting, toggleSwitch, progressBar, panel, mediaPreview, savedResult, infoBar, copyButton, settings, baseName, plural } from '../kit.js';

css(`
.download-video-link { width: 100%; }
.download-video-update { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
`);

const FORMATS = [['best', 'Best quality (MP4)'], ['1080p', '1080p max'], ['720p', '720p max'], ['audio', 'Audio only (MP3)']];

export default function downloadVideo(root, api) {
  let format = api.get('format', 'best');
  if (!FORMATS.some(([value]) => value === format)) format = 'best';
  let running = null;       // the download call
  let saved = [];           // newest first
  let removed = new Set();  // undone, kept so Ctrl+Z's "Put back" can show them again
  let defaultFolder = '', update = '';
  let item = '', fraction = null, detail = {};
  let closed = false;

  const link = h('input.input.download-video-link', { type: 'url', placeholder: 'https://www.youtube.com/watch?v=…', spellcheck: false, autocomplete: 'off', 'aria-label': 'Link', oninput: () => paintAction(), onkeydown: (e) => { if (e.key === 'Enter' && !e.ctrlKey) { e.preventDefault(); download(); } } });
  const formats = FORMATS.map(([value, label]) =>
    h(`button${value === format ? '.on' : ''}`, { type: 'button', role: 'radio', 'aria-checked': String(value === format), onclick: (e) => {
      format = value;
      api.set('format', value);
      for (const other of formats) { const on = other === e.currentTarget; other.classList.toggle('on', on); other.setAttribute('aria-checked', String(on)); }
    } }, label));
  const playlist = toggleSwitch(api.get('playlist', false), (on) => api.set('playlist', on));
  playlist.input.setAttribute('aria-label', 'Download the whole playlist if the link is one');

  const progress = progressBar();
  const status = h('div.caption.num.clip', { role: 'status' });
  const actionRow = h('div.row', { style: { minHeight: '40px' } });
  const errorHost = h('div');
  const noteHost = h('div.download-video-update.caption');
  const resultHost = h('div');

  root.append(
    h('div.rows',
      setting({ title: 'Link', tall: true }, link),
      setting({ title: 'Format', icon: 'ui.video' }, h('div.segmented', { role: 'radiogroup', 'aria-label': 'Format' }, formats)),
      setting({ title: 'Download the whole playlist if the link is one', icon: 'ui.list' }, playlist.el)),
    noteHost,
    actionRow,
    errorHost,
    resultHost,
  );

  const valid = () => /^https?:\/\/\S+/i.test(link.value.trim());

  function statusText() {
    if (fraction === null) return item ? `Starting ${item}…` : 'Starting…';
    const parts = [`${Math.floor(fraction * 100)}%`];
    if (detail.items > 1) parts.push(`Item ${detail.item} of ${detail.items}`);
    // yt-dlp says "Unknown" or "NA" until it can tell.
    if (detail.speed && !/unknown|^na$/i.test(detail.speed)) parts.push(detail.speed);
    if (detail.eta && !/unknown|^na$/i.test(detail.eta)) parts.push(`${detail.eta} left`);
    if (item) parts.push(item);
    return parts.join(' · ');
  }

  function paintProgress() {
    progress.set(fraction);
    status.textContent = statusText();
    status.title = item;
  }

  function paintAction() {
    if (running) {
      paintProgress();
      replace(actionRow, h('div.col.grow', { style: { gap: '6px' } }, progress.el, status), button('Cancel', { title: 'Esc', onClick: cancel }));
    } else {
      const folder = settings.saveFolder || defaultFolder;
      replace(actionRow, h('div.caption.grow.clip', { title: folder }, folder ? `Saved to ${baseName(folder)}.` : ''),
        button('Download', { accent: true, large: true, icon: 'ui.download', title: 'Ctrl+Enter', disabled: !valid(), onClick: download }));
    }
  }

  function fail(message, kind = 'error') {
    replace(errorHost, message ? infoBar(kind, '', message) : null);
  }

  const cancel = () => running?.cancel();

  async function download() {
    // Enter in the field also lands here, so a running download must block a second one.
    if (running || !valid()) return;
    item = '';
    fraction = null;
    detail = {};
    fail('');
    running = api.call('download', { url: link.value.trim(), format, playlist: playlist.input.checked, folder: settings.saveFolder || undefined },
      { onProgress: (value) => { fraction = value; paintProgress(); } });
    link.disabled = true;
    paintAction();
    try {
      const { files, newFiles } = await running;
      // Only what is new can be undone; a file downloaded again was already there.
      if (newFiles.length) api.recordSave(newFiles);
      saved = [...files, ...saved.filter((f) => !files.includes(f))];
      if (!closed) paintSaved();
    } catch (e) {
      if (e.cancelled) fail('Cancelled. Unfinished files were removed.', 'info');
      else fail(e.message);
    }
    running = null;
    link.disabled = false;
    if (!closed) paintAction();
  }

  function paintSaved() {
    replace(resultHost, saved.length ? panel({ title: 'Saved', actions: h('span.dim', plural(saved.length, 'file')) },
      mediaPreview(saved[0], { height: /\.mp3$/i.test(saved[0]) ? 80 : undefined }),
      h('div.col', { style: { gap: '2px', marginTop: '8px' } }, saved.map((path, index) => savedResult(path, { onMoved: (moved) => { saved[index] = moved; } }))),
      h('div.caption', 'Drag a file to File Explorer or another app. Ctrl+Z moves new downloads to the Recycle Bin.')) : null);
  }

  api.on('download-item', ({ name }, call) => { if (call === running?.id) { item = name || ''; paintProgress(); } });
  api.on('download-progress', (payload, call) => { if (call === running?.id) { detail = payload; paintProgress(); } });

  const undone = (e) => {
    const gone = saved.filter((f) => e.detail.includes(f));
    if (!gone.length) return;
    for (const path of gone) removed.add(path);
    saved = saved.filter((f) => !gone.includes(f));
    paintSaved();
  };
  const restored = (e) => {
    const back = e.detail.filter((f) => removed.has(f));
    if (!back.length) return;
    for (const path of back) removed.delete(path);
    saved = [...back, ...saved];
    paintSaved();
  };
  window.addEventListener('toolshed:undone', undone);
  window.addEventListener('toolshed:restored', restored);
  api.onClose(() => {
    closed = true;
    window.removeEventListener('toolshed:undone', undone);
    window.removeEventListener('toolshed:restored', restored);
  });

  api.primary = download;
  api.escape = cancel;
  paintAction();
  api.call('status').then((info) => {
    if (closed) return;
    defaultFolder = info.folder;
    update = info.update;
    replace(noteHost, h('span', 'Sites change often. If downloads start failing, update yt-dlp: '), h('span.mono.selectable', update), copyButton(update, { label: '', subtle: true }));
    if (!running) paintAction();
  }).catch((e) => fail(e.message));
  requestAnimationFrame(() => link.focus({ preventScroll: true }));
}
