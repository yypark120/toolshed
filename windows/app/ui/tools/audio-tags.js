// Tag Editor (DJTools.swift): the standard page, with the fields filled from the file and a card
// showing the track as a player would, updating as you type.
import filesTool from '../files-tool.js';
import { h, replace, icon, css, fileUrl, baseName, extension, plural } from '../kit.js';

css(`
.audio-tags-card { display: flex; align-items: center; gap: 16px; padding: 16px; }
.audio-tags-art { width: 112px; height: 112px; flex: none; border-radius: 12px; display: grid; place-items: center; background: var(--control-pressed); overflow: hidden; }
.audio-tags-art img { width: 100%; height: 100%; object-fit: cover; }
.audio-tags-view .setting input.input { width: 260px; }
.audio-tags-several .rows > .setting:first-child { display: none; }
`);

const FIELDS = ['title', 'artist', 'album', 'genre', 'year', 'bpm', 'key', 'comment'];
const KEEPS_BPM = new Set(['mp3', 'flac', 'aif', 'aiff', 'ogg', 'opus']);

export default function tagEditor(root, api, ui) {
  let page = null;
  let loaded = null; // the file the fields were filled from, so reselecting keeps what was typed
  let several = false;
  const card = h('section.card.audio-tags-card');
  const warning = h('div.caption', { hidden: true }, 'M4A and WAV files can’t hold BPM and key tags.');
  const note = h('div.caption', { hidden: true }, 'Filled fields apply to every file. Empty ones keep what each file has.');

  root.classList.add('audio-tags-view');
  page = filesTool(root, api, ui, { ownPreview: true, onOptions: paintCard, onFiles: (files) => queueMicrotask(() => load(files)) });
  page.slot.append(card, h('div.col', { style: { gap: '4px' } }, note, warning));
  root.prepend(page.slot); // the card stays in view while the fields below it are typed in
  // Last time's tags belong to last time's file.
  for (const id of FIELDS) page.options.set(id, '');
  page.options.set('artwork', '');
  paintCard();

  async function load(files) {
    several = files.length > 1;
    root.classList.toggle('audio-tags-several', several);
    note.hidden = !several;
    warning.hidden = !files.some((f) => !KEEPS_BPM.has(extension(f)));
    const first = files.length === 1 ? files[0] : null;
    if (first && first === loaded) return paintCard();
    if (!first && loaded === null) return paintCard();
    loaded = first;
    let tags = {};
    if (first) {
      try { tags = await api.call('read', { path: first }); } catch { /* the fields stay empty */ }
      if (loaded !== first) return;
    }
    for (const id of FIELDS) page.options.set(id, tags[id] ?? '');
    paintCard();
  }

  function paintCard() {
    if (!page) return;
    const files = page.state.files, v = page.options.values;
    card.hidden = !files.length;
    if (!files.length) return;
    const art = v.artwork;
    const details = [v.album, v.genre, v.year, v.bpm && `${v.bpm} BPM`, v.key].filter(Boolean).join(' · ');
    const title = several ? plural(files.length, 'track') : v.title || baseName(files[0]).replace(/\.[^.]+$/, '');
    replace(card,
      h('div.audio-tags-art', art ? h('img', { src: fileUrl(art), alt: 'Cover art', draggable: false }) : h('span.dim', icon('ui.audio', 40))),
      h('div.col.grow', { style: { gap: '2px', minWidth: 0 } }, h('div.subtitle', title), h('div.dim', v.artist || 'Unknown artist'), details && h('div.caption', details)));
  }

  // Choosing or clearing cover art doesn't report through onOptions.
  const watch = new MutationObserver(() => paintCard());
  watch.observe(page.options.el, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ['title'] });
  api.onClose(() => watch.disconnect());
}
