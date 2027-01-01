// BPM Finder (DJTools.swift): tempo, key and Camelot code for each track, a list to copy, and
// tagged copies. The work is in crates/tools-media/src/dj.rs and analysis.rs.
import { h, button, css, copyButton, baseName, formatTime, toast, plural } from '../kit.js';
import audioBatch from './_audio-batch.js';

css(`
.bpm-finder-row { display: flex; align-items: center; gap: 16px; padding: 14px 16px; }
.bpm-finder-dot { width: 14px; height: 14px; border-radius: 50%; background: var(--accent); flex: none; margin: 0 5px; animation: bpm-finder-beat var(--beat) cubic-bezier(0, .6, .4, 1) infinite; }
@keyframes bpm-finder-beat { from { opacity: 1; transform: scale(1.45); } to { opacity: .35; transform: scale(1); } }
@media (prefers-reduced-motion: reduce) { .bpm-finder-dot { animation: none; } }
.bpm-finder-camelot { font-size: 20px; font-weight: 600; padding: 4px 10px; border-radius: var(--radius); }
.bpm-finder-tempo { min-width: 84px; text-align: right; }
.bpm-finder-tempo b { display: block; font-size: 28px; font-weight: 600; line-height: 1.1; }
`);

const tempoText = (bpm) => (bpm === Math.round(bpm) ? String(bpm) : bpm.toFixed(1));
const bare = (path) => baseName(path).replace(/\.[^.]+$/, '');

export default function bpmFinder(root, api, ui) {
  let tagging = false;
  let message = '';

  let page = null;
  page = audioBatch(root, api, ui, {
    working: 'Listening…',
    run: (path, onProgress) => { message = ''; return api.call('analyze', { path }, { onProgress }); },
    card(path, track) {
      // Neighbouring numbers on the wheel mix well, and get neighbouring colours.
      const hue = (parseInt(track.camelot, 10) - 1) * 30;
      return h('section.card.audio-batch-card.bpm-finder-row',
        h('div.bpm-finder-dot', { style: { '--beat': `${60 / track.bpm}s` }, 'aria-hidden': 'true' }),
        h('div.col.grow', { style: { gap: '2px', minWidth: 0 } }, h('div.strong.clip', { title: path }, bare(path)),
          h('div.dim.selectable', `${track.key} · ${formatTime(Math.round(track.duration))}`)),
        h('div.bpm-finder-camelot.num.selectable', { title: 'Camelot key: neighbouring numbers mix well', style: { background: `hsl(${hue} 55% 50% / 0.28)` } }, track.camelot),
        h('div.bpm-finder-tempo.num.selectable', h('b', tempoText(track.bpm)), h('span.caption', 'BPM')));
    },
    actions: (rows) => rows.length ? [
      copyButton(() => page.results().map(([path, t]) => `${baseName(path)}\t${tempoText(t.bpm)}\t${t.key}\t${t.camelot}`).join('\n'), { label: 'Copy list' }),
      button('Save tagged copies', { icon: 'ui.save', disabled: tagging, onClick: tag }),
    ] : null,
    below: () => (page?.results().length ? h('div.col', { style: { gap: '2px' } },
      h('div.caption', 'Copies carry the BPM and key tags. MP3, FLAC and AIFF keep them; M4A and WAV don’t.'),
      message && h('div.caption', { role: 'status' }, message)) : null),
  });

  async function tag() {
    tagging = true;
    page.repaint();
    const made = [];
    let skipped = 0;
    for (const [path, track] of page.results()) {
      try {
        const { path: out } = await api.call('tag', { path, bpm: tempoText(track.bpm), camelot: track.camelot });
        if (out) made.push(out); else skipped++;
      } catch { skipped++; }
    }
    if (made.length) api.recordSave(made);
    message = `Saved ${plural(made.length, 'tagged copy', 'tagged copies')} beside the originals.${skipped ? ` ${skipped} couldn’t hold the tags.` : ''}`;
    // In a workspace the tagged copy becomes the next version, and the workspace says so.
    if (api.workspace) message = made.length ? '' : 'This format can’t hold BPM and key tags.';
    if (message) toast(message, { kind: made.length ? 'success' : 'warning' });
    tagging = false;
    page.repaint();
  }
}
