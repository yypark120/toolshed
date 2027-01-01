// A card with a text box and Open, Paste and Clear, as on the standard text pages. Shared by the
// custom text pages (translate, text to speech, diff checker).
import { h, button, panel, textArea, invoke, pickFiles, toast, extension, css } from '../kit.js';

css('.text-card-slot:empty { display: none; }');

/** A place for something that may come later; takes no space (or gap) while empty. */
export const slot = () => h('div.text-card-slot');

/**
 * `onChange(text)` runs after every edit, paste or load. `read(path)` replaces the plain file read.
 * Returns `{ el, area, value(), set(text), load(path) }`.
 */
export function textCard({ title, accepts = [], placeholder = '', rows = 7, mono = true, onChange, read }) {
  const area = textArea({ placeholder, rows, mono, onInput: () => onChange?.(area.value) });
  area.setAttribute('aria-label', title);
  const set = (text) => { area.value = text; onChange?.(area.value); };
  async function load(path) {
    if (accepts.length && !accepts.includes(extension(path))) {
      toast(`This tool takes ${accepts.map((a) => a.toUpperCase()).join(', ')} files.`, { kind: 'warning' });
      return;
    }
    try { set(read ? await read(path) : await invoke('read_text_file', { path })); } catch (e) { toast(String(e.message || e), { kind: 'error' }); }
  }
  const actions = h('div.row',
    button('Open…', { icon: 'ui.folder-open', title: `Load a text file into ${title.toLowerCase()}`, onClick: async () => { const [path] = await pickFiles({ multiple: false, accepts }); if (path) load(path); } }),
    button('Paste', { icon: 'ui.clipboard', onClick: async () => set(await invoke('read_clipboard')) }),
    button('Clear', { onClick: () => { set(''); area.focus(); } }));
  return { el: panel({ title, actions }, area), area, value: () => area.value, set, load };
}
