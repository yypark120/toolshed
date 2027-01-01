// Track Quality Check (DJTools.swift): loudness, clipping and how high the sound really goes,
// with the spectrum drawn. The work is in crates/tools-media/src/dj.rs and analysis.rs.
import { h, icon, css, baseName } from '../kit.js';
import audioBatch from './_audio-batch.js';

css(`
.audio-quality-graph { display: block; width: 100%; height: 70px; }
.audio-quality-row { display: grid; grid-template-columns: 16px 76px 1fr; gap: 8px; align-items: start; }
.audio-quality-row > svg { margin-top: 2px; }
.audio-quality-good { color: var(--good, #0f7b0f); }
.audio-quality-caution { color: var(--warn); }
.audio-quality-poor { color: var(--bad); }
.audio-quality-row svg, .audio-quality-head svg { fill: currentColor; }
@media (prefers-color-scheme: dark) { .audio-quality-good { color: var(--good, #6ccb5f); } }
`);

const GLYPH = { good: 'ui.check-circle', caution: 'ui.warning', poor: 'ui.error' };
const NS = 'http://www.w3.org/2000/svg';

function graph(data) {
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('class', 'audio-quality-graph');
  svg.setAttribute('viewBox', '0 0 1000 70');
  svg.setAttribute('preserveAspectRatio', 'none');
  svg.setAttribute('aria-hidden', 'true');
  const values = data.spectrum;
  if (values.length < 2) return svg;
  const top = Math.max(...values);
  const points = values.map((v, i) => `${(1000 * i) / (values.length - 1)},${70 * Math.min(1, Math.max(0, (top - v) / 90))}`);
  const line = document.createElementNS(NS, 'polyline');
  line.setAttribute('points', points.join(' '));
  line.setAttribute('class', `audio-quality-${data.rows[0].check.verdict}`);
  const stroke = (el, width) => { el.setAttribute('fill', 'none'); el.setAttribute('stroke', 'currentColor'); el.setAttribute('stroke-width', width); el.setAttribute('vector-effect', 'non-scaling-stroke'); };
  stroke(line, 1.5);
  const cut = document.createElementNS(NS, 'line');
  const x = (1000 * data.cutoff) / 22050;
  for (const [k, v] of [['x1', x], ['x2', x], ['y1', 0], ['y2', 70]]) cut.setAttribute(k, v);
  stroke(cut, 1);
  cut.setAttribute('stroke-dasharray', '4 3');
  cut.style.color = 'var(--text-3)';
  svg.append(line, cut);
  return svg;
}

export default function audioQuality(root, api, ui) {
  audioBatch(root, api, ui, {
    working: 'Measuring…',
    run: (path, onProgress) => api.call('check', { path }, { onProgress }),
    card: (path, data) => h('section.card.col.audio-batch-card', { style: { gap: '10px' } },
      h('div.row.audio-quality-head', { style: { gap: '12px' } }, h(`span.audio-quality-${data.overall}`, icon(GLYPH[data.overall], 24)),
        h('div.col', { style: { gap: 0, minWidth: 0 } }, h('div.subtitle', data.title), h('div.dim.clip', { title: path }, `${baseName(path)} · ${data.kilobits} kbps`))),
      graph(data),
      h('div.row.caption', h('span.grow', '0 Hz'), h('span', '22 kHz')),
      data.rows.map((row) => h('div.audio-quality-row',
        h(`span.audio-quality-${row.check.verdict}`, { role: 'img', 'aria-label': row.check.verdict }, icon(GLYPH[row.check.verdict], 16)),
        h('span.strong', row.label), h('span.selectable', row.check.text)))),
  });
}
