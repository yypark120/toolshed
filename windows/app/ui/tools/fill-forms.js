// Fill & flatten forms: live controls over each page, then save a fillable or a flattened copy.
// The Windows page for FillFormsTool (DocTools.swift); the work is in
// crates/tools-ocr/src/tools/fill_forms.rs.
import { h, replace, button, css, panel, fileDrop, infoBar, toast, savedResult } from '../kit.js';
import { place, pageViewer, pdfCard, askBeforeReplacing } from './ocr-pages.js';

// The controls sit on the white page of the document, so their colors are the document's, not the theme's.
css(`
.fill-forms-field { position: absolute; margin: 0; padding: 0; min-width: 0; color-scheme: light; color: #000; background: rgba(0, 95, 184, 0.1); border: 1px solid rgba(0, 95, 184, 0.35); border-radius: 2px; font-family: var(--font); line-height: 1.2; user-select: text; }
.fill-forms-field:hover { background: rgba(0, 95, 184, 0.18); }
.fill-forms-field:focus { background: #fff; outline: 2px solid #005fb8; outline-offset: 0; }
input.fill-forms-field[type="text"], select.fill-forms-field { padding: 0 2px; }
textarea.fill-forms-field { padding: 1px 2px; resize: none; }
input.fill-forms-field[type="checkbox"], input.fill-forms-field[type="radio"] { accent-color: #005fb8; cursor: pointer; }
`);

const FILLABLE = new Set(['text', 'checkbox', 'radio', 'choice']);

export default function fillForms(root, api) {
  const state = { path: null, pages: [], fields: [], changed: new Map(), saving: false, saved: null };
  let viewer = null, ui = null;
  const drop = fileDrop(root, { accepts: ['pdf'], label: 'Drop a PDF here', onFiles: ([path]) => open(path), onDropped: askBeforeReplacing(state) });
  const host = h('div.col', { style: { gap: '12px' } });
  root.append(drop.el, host);

  async function open(path) {
    if (state.saving) return;
    let opened;
    try { opened = await api.call('open', { path }); } catch (e) { toast(e.message, { kind: 'error' }); return; }
    Object.assign(state, { path, pages: opened.pages, fields: opened.fields, changed: new Map(), saved: null });
    build();
  }

  /** One control for one place a field appears. Controls of the same field stay in step. */
  function control(field, widget, twins) {
    const label = field.name || 'Field';
    const set = (value, from) => {
      field.value = value;
      state.changed.set(field.name, value);
      for (const twin of twins) if (twin !== from) twin.show(value);
      state.saved = null;
      replace(ui.result);
    };
    const size = state.pages[widget.page];
    const points = (pt) => `calc(${(pt / size.width) * 100}cqw)`;
    let el, show;
    if (field.type === 'checkbox') {
      el = h('input.fill-forms-field', { type: 'checkbox', checked: field.value === true, onchange: () => set(el.checked, me) });
      show = (v) => { el.checked = v === true; };
    } else if (field.type === 'radio') {
      el = h('input.fill-forms-field', { type: 'radio', name: `fill-forms:${field.name}`, checked: field.value === widget.on, onchange: () => { if (el.checked) set(widget.on, me); } });
      show = (v) => { el.checked = v === widget.on; };
    } else if (field.type === 'choice') {
      const current = [].concat(field.value || []);
      const options = [...field.options];
      for (const v of current) if (v && !options.some((o) => o.value === v)) options.push({ value: v, label: v });
      if (!field.multiple && !current.filter(Boolean).length) options.unshift({ value: '', label: '' });
      el = h('select.fill-forms-field', { multiple: field.multiple, onchange: () => set(field.multiple ? [...el.selectedOptions].map((o) => o.value) : el.value, me) },
        options.map((o) => h('option', { value: o.value, selected: current.includes(o.value) }, o.label)));
      el.style.fontSize = points(Math.min(12, widget.rect.h * 0.62));
      show = (v) => { for (const o of el.options) o.selected = [].concat(v).includes(o.value); };
    } else {
      const tag = field.multiline ? 'textarea.fill-forms-field' : 'input.fill-forms-field';
      el = h(tag, { type: field.multiline ? undefined : 'text', spellcheck: false, oninput: () => set(el.value, me) });
      if (field.max_length) el.maxLength = field.max_length;
      el.value = field.value || '';
      el.style.fontSize = points(field.multiline ? Math.min(11, widget.rect.h * 0.4) : Math.min(12, widget.rect.h * 0.66));
      show = (v) => { el.value = v; };
    }
    el.setAttribute('aria-label', field.type === 'radio' ? `${label}: ${widget.on}` : label);
    place(el, widget.rect, size);
    const me = { el, show, page: widget.page, rect: widget.rect };
    twins.push(me);
    return me;
  }

  function build() {
    viewer?.close();
    viewer = pageViewer(api, { path: state.path, pages: state.pages, args: { hide_fields: true } });
    ui = {
      result: h('div'),
      copy: button(api.workspace ? 'Apply answers' : 'Save copy', { title: 'The copy can still be edited', onClick: () => save(false) }),
      flatten: button(api.workspace ? 'Apply and flatten' : 'Save flattened', { accent: true, large: true, title: 'Bakes the answers into the page so they can’t be edited (Ctrl+Enter)', onClick: () => save(true) }),
    };
    const controls = [];
    for (const field of state.fields) {
      if (field.readonly || !FILLABLE.has(field.type)) continue; // drawn with the page
      const twins = [];
      for (const widget of field.widgets) controls.push(control(field, widget, twins));
    }
    // Added top to bottom, left to right, so Tab follows the page.
    controls.sort((a, b) => a.page - b.page || a.rect.y - b.rect.y || a.rect.x - b.rect.x);
    for (const c of controls) viewer.layers[c.page].append(c.el);

    replace(host,
      !controls.length && infoBar('info', 'This PDF has no fields to fill in.', 'Save flattened still bakes its comments and stamps into the pages.'),
      ui.result,
      pdfCard(state.path, state.pages, !api.workspace && drop.choose,
        h('div.col',
          h('div.row.wrap', h('div.caption.grow', 'Click a field to type. Checkboxes and menus work too.'), ui.copy, ui.flatten),
          viewer.el)));
    drop.el.hidden = true;
  }

  async function save(flatten) {
    if (state.saving || !state.path) return;
    state.saving = true;
    ui.copy.disabled = ui.flatten.disabled = true;
    replace(ui.result);
    try {
      const out = await api.call('save', { path: state.path, values: Object.fromEntries(state.changed), flatten });
      state.saved = await api.place(out.path); // into the default save folder, if one is set
      api.recordSave(state.saved);             // so Ctrl+Z can take it back
      replace(ui.result, panel('Result', savedResult(state.saved, { onMoved: (p) => { state.saved = p; } })));
      ui.result.scrollIntoView({ block: 'nearest' });
    } catch (e) {
      replace(ui.result, infoBar('error', 'The form couldn’t be saved.', e.message));
    }
    state.saving = false;
    ui.copy.disabled = ui.flatten.disabled = false;
  }

  api.primary = () => save(true);
  api.onClose(() => viewer?.close());
  if (api.files.length) drop.take(api.files);
}
