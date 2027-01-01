// Unit Converter: a measure, a number and two units, with the number in every other unit below.
// The Windows page for UnitConverterTool.swift; the units and the formatting are in
// crates/tools-dev/src/units.rs.
import { h, replace, button, panel, setting, valueRow, copyButton, invoke, css } from '../kit.js';

css(`
.unit-converter-value { width: 200px; }
.unit-converter-unit { min-width: 200px; }
.unit-converter-result { font: 600 28px/36px var(--font-display); font-variant-numeric: tabular-nums; min-width: 0; overflow-wrap: anywhere; }
`);

export default async function unitConverter(root, api) {
  const categories = await api.call('units');
  const saved = (key, fallback) => api.get(key, fallback);
  let category = categories.find((c) => c.id === saved('category', 'length')) || categories[0];
  const known = (id) => category.units.some((u) => u.id === id);
  let from = known(saved('from')) ? saved('from') : category.from;
  let to = known(saved('to')) ? saved('to') : category.to;

  const measure = h('select.input.unit-converter-unit', { 'aria-label': 'Measure' }, categories.map((c) => h('option', { value: c.id, selected: c === category }, c.name)));
  const value = h('input.input.num.unit-converter-value', { type: 'text', inputMode: 'decimal', spellcheck: false, value: saved('value', '1'), 'aria-label': 'Value' });
  const fromPicker = h('select.input.unit-converter-unit', { 'aria-label': 'From' });
  const toPicker = h('select.input.unit-converter-unit', { 'aria-label': 'To' });
  const result = h('div.unit-converter-result.selectable', { role: 'status' });
  const others = h('div');
  let number = '';
  const copy = copyButton(() => number);

  const fill = () => {
    for (const [picker, chosen] of [[fromPicker, from], [toPicker, to]]) {
      replace(picker, category.units.map((u) => h('option', { value: u.id, selected: u.id === chosen }, u.name)));
    }
  };

  // Only the newest answer is shown.
  let seq = 0;
  async function convert() {
    const mine = ++seq;
    const out = await invoke('tool_text', { id: api.tool.id, input: value.value, opts: { category: category.id, from, to } });
    if (mine !== seq) return;
    const typed = !out.error && out.rows.length > 0;
    // "1,234.5 fl oz": the number has no spaces, and Copy takes only the number.
    number = typed ? out.output.split(' ')[0] : '';
    result.textContent = out.output;
    result.classList.toggle('dim', !typed);
    result.style.fontSize = typed ? '' : '14px';
    copy.disabled = !typed;
    replace(others, typed && panel(`${value.value.trim()} ${from} is`, out.rows.map((r) => valueRow(r.label, r.value))));
  }

  function change() {
    api.set('category', category.id);
    api.set('from', from);
    api.set('to', to);
    convert();
  }

  measure.addEventListener('change', () => {
    category = categories.find((c) => c.id === measure.value);
    from = category.from;
    to = category.to;
    fill();
    change();
  });
  fromPicker.addEventListener('change', () => { from = fromPicker.value; change(); });
  toPicker.addEventListener('change', () => { to = toPicker.value; change(); });
  value.addEventListener('input', () => { api.set('value', value.value); convert(); });

  // The answer becomes the number to convert back.
  function swap() {
    if (number) { value.value = number; api.set('value', number); }
    [from, to] = [to, from];
    fill();
    change();
  }

  root.append(
    h('div.rows',
      setting('Measure', measure),
      setting('Value', value),
      setting('From', fromPicker),
      setting('To', button('Swap', { icon: 'ui.swap', onClick: swap }), toPicker)),
    h('section.card', h('div.row', h('div.grow', result), copy)),
    others);
  fill();
  api.primary = () => copy.click();
  await convert();
  value.select();
}
