// Input text on top, live output below. The page behind every `Ui::Text` tool (TextIOView.swift).
import { h, replace, button, panel, form, rememberedOptions, invoke, onDrop, copyButton, valueRow, textArea, toast, extension, pickFiles } from './kit.js';

/**
 * A tool's own view (tools/<id>.js) can build on this page: it returns
 * `{ setInput(text), input(), refresh(), regenerate(), options, inputActions, outputActions, last() }`.
 * `inputActions` and `outputActions` are the button rows of the two cards; add buttons to them.
 * `hooks.onResult(result)` runs after every new output.
 */
export default function textTool(root, api, ui, hooks = {}) {
  let input = ui.sample || '';
  let nonce = 0;
  let pending = false, running = false;
  let last = { output: '', error: false, rows: [], html: null };

  // A generator's output changes on a button press, so it is announced; live text would be on every key.
  const output = h('div.output.code.selectable', { tabIndex: 0, role: 'region', 'aria-label': ui.outputLabel, 'aria-live': ui.generator ? 'polite' : null });
  const rowsHost = h('div');
  const copy = copyButton(() => (last.error ? '' : last.output));
  const area = ui.generator ? null : textArea({ value: input, placeholder: ui.placeholder, onInput: (value) => { input = value; refresh(); } });
  area?.setAttribute('aria-label', ui.inputLabel);
  const remembered = rememberedOptions(api, ui.options);
  const options = ui.options.length ? form(ui.options, (values) => { remembered.save(values); refresh(); }, remembered.initial) : null;

  // Every keystroke asks for a new result; only the newest answer is shown, and a slow tool is
  // never asked twice at once.
  async function refresh() {
    if (running) { pending = true; return; }
    running = true;
    do {
      pending = false;
      try {
        last = await invoke('tool_text', { id: api.tool.id, input, opts: { ...(options?.values || {}), _nonce: nonce } });
      } catch (e) {
        last = { output: String(e), error: true, rows: [], html: null };
      }
    } while (pending);
    running = false;
    paint();
    hooks.onResult?.(last);
  }

  function paint() {
    const showBox = !!(last.html || last.output || !last.rows.length);
    output.hidden = !showBox;
    output.classList.toggle('bad', !!last.error);
    if (last.html && !last.error) output.innerHTML = last.html; // the tool escapes what came from the user
    else output.textContent = last.output || '\u00a0';
    copy.disabled = !last.output || last.error;
    copy.hidden = !showBox;
    replace(rowsHost, last.rows.map((r) => valueRow(r.label, r.value, { secret: r.secret })));
  }

  async function loadFile(path) {
    if (ui.accepts.length && !ui.accepts.includes(extension(path))) { toast(`This tool takes ${ui.accepts.map((a) => a.toUpperCase()).join(', ')} files.`, { kind: 'warning' }); return; }
    try {
      input = await invoke('read_text_file', { path });
      area.value = input;
      refresh();
    } catch (e) { toast(String(e), { kind: 'error' }); }
  }

  const open = async () => { const [path] = await pickFiles({ multiple: false, accepts: ui.accepts }); if (path) loadFile(path); };
  const inputActions = h('div.row');
  const outputActions = h('div.row');
  if (area) {
    inputActions.append(
      button('Open…', { icon: 'ui.folder-open', title: 'Load a text file', onClick: open }),
      button('Paste', { icon: 'ui.clipboard', onClick: async () => { input = await invoke('read_clipboard'); area.value = input; refresh(); } }),
      button('Clear', { onClick: () => { input = ''; area.value = ''; area.focus(); refresh(); } }));
    root.append(panel({ title: ui.inputLabel, actions: inputActions }, area));
    onDrop(root.closest('.page') || root, (paths) => loadFile(paths[0]));
  }
  if (area) api.choose = open; // Ctrl+O
  if (options) root.append(options.el);
  const generate = ui.generator ? button('Generate', { icon: 'ui.refresh', accent: true, title: 'Ctrl+Enter', onClick: () => { nonce++; refresh(); } }) : null;
  if (generate) outputActions.append(generate);
  outputActions.append(copy);
  root.append(panel({ title: ui.outputLabel, actions: outputActions }, output, rowsHost));

  api.primary = ui.generator ? () => { nonce++; refresh(); } : () => copy.click();
  if (api.files.length && area) loadFile(api.files[0]);
  else refresh();
  area?.focus();
  const regenerate = () => { nonce++; return refresh(); };
  return { setInput(text) { input = text; if (area) area.value = text; return refresh(); }, input: () => input, refresh, regenerate, options, inputActions, outputActions, last: () => last };
}
