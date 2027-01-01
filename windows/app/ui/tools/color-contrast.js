// Color Contrast Checker: a text color and a background, a sample of the pair, and the WCAG ratio
// with its pass marks. The Windows page for ColorContrastTool (MoreTools.swift); the ratio is
// worked out in crates/tools-dev/src/contrast.rs.
import { h, icon, replace, button, setting, invoke, css } from '../kit.js';

css(`
.color-contrast-sample { border-radius: var(--radius); border: 1px solid var(--card-stroke); padding: 24px; text-align: center; }
.color-contrast-sample .large { font: 700 28px/36px var(--font-display); margin-bottom: 8px; }
.color-contrast-ratio { font: 600 40px/52px var(--font-display); font-variant-numeric: tabular-nums; }
.color-contrast-mark { display: inline-flex; align-items: center; gap: 8px; }
.color-contrast-mark.pass { color: var(--ok); }
.color-contrast-mark.fail { color: var(--bad); }
`);

// As on the Mac, the page opens on dark gray on white each time.
const START = { text: '#333333', background: '#ffffff' };

export default function colorContrast(root, api) {
  const colors = { ...START };
  const sample = h('div.color-contrast-sample', h('div.large', 'Large text looks like this'), h('div', 'Body text looks like this, at the size most people read.'));
  const ratio = h('div.color-contrast-ratio.selectable', { role: 'status', 'aria-label': 'Contrast ratio' });
  const levels = h('div.rows');

  function field(key, title) {
    const swatch = h('input', { type: 'color', value: colors[key], 'aria-label': `${title} color` });
    const hex = h('input.input.mono', { type: 'text', value: colors[key], spellcheck: false, 'aria-label': `${title} color code`, style: { width: '200px' } });
    swatch.addEventListener('input', () => { colors[key] = hex.value = swatch.value; check(); });
    // Any format the Color Converter reads: hex, rgb(), hsl(), a CSS name…
    hex.addEventListener('input', () => { colors[key] = hex.value; check(); });
    return {
      row: setting(title, swatch, hex),
      set(color) { colors[key] = color; hex.value = color; },
      paint(value) { swatch.value = value; },
    };
  }
  const text = field('text', 'Text');
  const background = field('background', 'Background');

  // The color as #rrggbb, or null while it can't be read.
  const readable = async (color) => {
    const out = await invoke('tool_text', { id: 'color-converter', input: color, opts: {} });
    return out.rows.find((r) => r.label === 'HEX')?.value.slice(0, 7).toLowerCase() ?? null;
  };

  let seq = 0;
  async function check() {
    const mine = ++seq;
    const [front, back] = [colors.text, colors.background];
    const [out, frontHex, backHex] = await Promise.all([
      invoke('tool_text', { id: api.tool.id, input: front, opts: { background: back } }),
      front.trim() ? readable(front) : START.text,
      back.trim() ? readable(back) : START.background,
    ]);
    if (mine !== seq) return;
    sample.hidden = !!out.error;
    ratio.classList.toggle('dim', !!out.error);
    ratio.style.font = out.error ? '14px/20px var(--font)' : '';
    ratio.textContent = out.output;
    if (frontHex) { sample.style.color = frontHex; text.paint(frontHex); }
    if (backHex) { sample.style.background = backHex; background.paint(backHex); }
    replace(levels, out.rows.map((row) => {
      const passes = row.value === 'Passes';
      return setting(row.label, h(`span.color-contrast-mark.${passes ? 'pass' : 'fail'}`, icon(passes ? 'ui.check-circle' : 'ui.error', 16), row.value));
    }));
  }

  function swap() {
    const [front, back] = [colors.text, colors.background];
    text.set(back);
    background.set(front);
    check();
  }

  root.append(
    h('div.rows', text.row, background.row),
    h('div.row', h('div.grow'), button('Swap colors', { icon: 'ui.swap', title: 'Ctrl+Enter', onClick: swap })),
    sample,
    h('section.card', h('div.caption', 'Contrast ratio'), ratio),
    levels);
  api.primary = swap;
  check();
}
