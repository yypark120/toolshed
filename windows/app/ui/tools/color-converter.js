// Color Converter: the standard text page with the Mac's color picker (including opacity) on top.
import textTool from '../text-tool.js';
import { h, setting, css } from '../kit.js';

css(`
.color-converter-alpha { width: 160px; flex: none !important; }
`);

const byte = (n) => Math.round(n).toString(16).padStart(2, '0').toUpperCase();

export default function colorConverter(root, api, ui) {
  const picker = h('input', { type: 'color', value: '#0a84ff', 'aria-label': 'Pick a color' });
  const alpha = h('input.color-converter-alpha', { type: 'range', min: 0, max: 100, step: 1, value: 100, 'aria-label': 'Opacity' });
  const shown = h('span.num.dim', { style: { minWidth: '40px', textAlign: 'right' } });
  const paintAlpha = () => { shown.textContent = `${alpha.value}%`; alpha.style.setProperty('--fill', `${alpha.value}%`); };
  paintAlpha();

  const page = textTool(root, api, ui, {
    // The picker follows whatever was typed, once it reads as a color.
    onResult(result) {
      const hex = result.rows.find((r) => r.label === 'HEX')?.value;
      if (api.get('input') !== page.input()) api.set('input', page.input());
      if (!hex) return;
      // While the picker or slider is the source, leave it where the user has it.
      if (document.activeElement === picker || document.activeElement === alpha) return;
      picker.value = hex.slice(0, 7).toLowerCase();
      alpha.value = hex.length > 7 ? Math.round((parseInt(hex.slice(7, 9), 16) / 255) * 100) : 100;
      paintAlpha();
    },
  });
  const pick = () => {
    paintAlpha();
    page.setInput(picker.value.toUpperCase() + (+alpha.value < 100 ? byte((alpha.value * 255) / 100) : ''));
  };
  picker.addEventListener('input', pick);
  alpha.addEventListener('input', pick);

  const input = root.querySelector('textarea');
  input.rows = 1;
  // The kit sizes text boxes inline, for paragraphs.
  Object.assign(input.style, { minHeight: '0', height: '38px', resize: 'none' });
  // A color is one line: Enter doesn't add another.
  input.addEventListener('keydown', (e) => { if (e.key === 'Enter' && !e.ctrlKey) e.preventDefault(); });
  root.prepend(setting({ title: 'Pick a color', caption: 'Or type one below in any format.', icon: 'paintpalette' }, picker, h('span.dim', 'Opacity'), alpha, shown));
  const saved = api.get('input');
  if (saved && !api.files.length) page.setInput(saved);
}
