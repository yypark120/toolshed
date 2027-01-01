// Pieces shared by the Windows category's pages.
import { h, css, spinner, toast, button, confirmDialog } from '../kit.js';

css(`
.sys-stats { display: grid; grid-template-columns: repeat(auto-fit, minmax(160px, 1fr)); gap: 4px; }
.sys-stat { text-align: center; padding: 20px 16px; }
.sys-stat .sys-value { font: 600 28px/36px var(--font-display); font-variant-numeric: tabular-nums; }
.sys-meter { height: 4px; border-radius: 2px; background: var(--control-stroke-bottom); overflow: hidden; }
.sys-meter > i { display: block; height: 100%; border-radius: 2px; background: var(--accent); transition: width var(--slow) var(--point); }
.sys-list { display: flex; flex-direction: column; gap: 4px; }
.sys-row { min-height: 52px; padding: 8px 12px 8px 16px; }
.sys-row > .what > * { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.sys-row > .what { min-width: 0; }
button.sys-pick { width: 100%; font: inherit; color: var(--text); text-align: left; }
`);

/** A block of groups and cards, so the headings keep Settings' own spacing. */
export const section = (...children) => h('div', ...children);

export const working = (text) => h('div.row.dim', { role: 'status' }, spinner(), text);

/** Shows what went wrong, unless the person cancelled it. */
export const oops = (e) => { if (!e?.cancelled) toast(e?.message || String(e), { kind: 'error' }); };

/** A large number with its label underneath. `set(null)` shows a dash. */
export function stat(label) {
  const value = h('div.sys-value', '–');
  return { el: h('div.card.sys-stat', value, h('div.dim', label)), set(text) { value.textContent = text ?? '–'; } };
}

/** A filled bar, 0…1. */
export function meter(fraction, { color, width, label } = {}) {
  const fill = h('i', { style: { width: `${Math.max(0, Math.min(1, fraction || 0)) * 100}%`, background: color || '' } });
  return h('div.sys-meter', { role: 'meter', 'aria-label': label, 'aria-valuenow': Math.round((fraction || 0) * 100), style: { width: width || '' } }, fill);
}

export const refreshButton = (onClick) => button('Refresh', { icon: 'ui.refresh', onClick });

/** Asks before something changes on the PC. Resolves true when the person agrees. */
export const ask = (title, body, confirm) => confirmDialog({ title, body, confirm });
