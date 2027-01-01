// What every page is built from: elements, Fluent controls, and the app's services (pickers, drops,
// previews, the clipboard, results). Plain DOM, no framework: the first paint is one script away.
import { ICONS } from './icons.js';
import { audioPlayer } from './audio-player.js';

const T = window.__TAURI__;
export const invoke = T.core.invoke;
export const listen = T.event.listen;
export const boot = window.__BOOT__;
export const settings = boot.settings;

/** A local file as a URL the page can show (images, video, audio, PDF). */
export const fileUrl = (path) => T.core.convertFileSrc(path);

export function setSetting(key, value) {
  if (value === null || value === undefined) delete settings[key];
  else settings[key] = value;
  invoke('set_setting', { key, value: value ?? null });
}

// MARK: Elements

/** h('div.card.row', { onclick, title, … }, child, 'text', [more]) */
export function h(spec, props, ...children) {
  const [tag, ...classes] = spec.split('.');
  const el = document.createElement(tag || 'div');
  if (classes.length) el.className = classes.join(' ');
  if (props && (props instanceof Node || typeof props !== 'object' || Array.isArray(props))) {
    children.unshift(props);
    props = null;
  }
  for (const [key, value] of Object.entries(props || {})) {
    if (value === null || value === undefined || value === false) continue;
    if (key.startsWith('on')) el.addEventListener(key.slice(2), value);
    else if (key === 'class') el.className += ' ' + value;
    else if (key === 'style' && typeof value === 'object') Object.assign(el.style, value);
    else if (key in el && key !== 'list') el[key] = value;
    else el.setAttribute(key, value === true ? '' : value);
  }
  append(el, children);
  return el;
}

export function append(el, children) {
  for (const child of children.flat(Infinity)) {
    if (child === null || child === undefined || child === false) continue;
    el.append(child instanceof Node ? child : String(child));
  }
  return el;
}

export function replace(el, ...children) {
  el.replaceChildren();
  return append(el, children);
}

const SVG = 'http://www.w3.org/2000/svg';
/** A Fluent System Icon by catalog symbol or "ui.*" name. */
export function icon(name, size = 16) {
  const def = ICONS[name] || ICONS['ui.box'];
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', `0 0 ${def.s} ${def.s}`);
  svg.setAttribute('width', size);
  svg.setAttribute('height', size);
  svg.setAttribute('class', 'icon');
  svg.setAttribute('aria-hidden', 'true');
  for (const d of def.d) {
    const path = document.createElementNS(SVG, 'path');
    path.setAttribute('d', d);
    svg.append(path);
  }
  return svg;
}

/** A tool's colored icon tile. */
export function toolTile(tool, big = false) {
  return h(`div.tile.cat-${tool.category}${big ? '.big' : ''}`, icon(tool.symbol, big ? 30 : 16));
}

// MARK: Formatting

export function formatBytes(bytes) {
  if (bytes < 1024) return `${bytes} bytes`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let value = bytes, unit = -1;
  do { value /= 1024; unit++; } while (value >= 1024 && unit < units.length - 1);
  return `${value >= 100 ? value.toFixed(0) : value >= 10 ? value.toFixed(1) : value.toFixed(2)} ${units[unit]}`;
}

export const baseName = (path) => path.replace(/[\\/]+$/, '').split(/[\\/]/).pop();
export const dirName = (path) => path.replace(/[\\/]+$/, '').replace(/[\\/][^\\/]*$/, '');
export const extension = (path) => { const m = /\.([^.\\/]+)$/.exec(path); return m ? m[1].toLowerCase() : ''; };
/** "Documents", "Desktop"…: the folder's own name, as File Explorer shows it. */
export const folderName = (path) => baseName(dirName(path)) || dirName(path);
export const plural = (n, one, many = one + 's') => `${n} ${n === 1 ? one : many}`;

export function formatTime(seconds) {
  if (!isFinite(seconds) || seconds < 0) return '0:00';
  const whole = Math.floor(seconds);
  const pad = (n) => String(n).padStart(2, '0');
  const base = whole >= 3600 ? `${Math.floor(whole / 3600)}:${pad(Math.floor(whole / 60) % 60)}:${pad(whole % 60)}` : `${Math.floor(whole / 60)}:${pad(whole % 60)}`;
  const tenth = Math.floor((seconds - whole) * 10);
  return tenth ? `${base}.${tenth}` : base;
}

// MARK: Controls

// A labelled button is named by its text (which some pages change, "Start" to "Stop"); an
// aria-label would keep saying the first one.
export function button(label, options = {}) {
  const { icon: glyph, accent, subtle, large, small, title, ariaLabel, onClick, disabled } = options;
  const classes = ['btn', accent && 'accent', subtle && 'subtle', large && 'large', small && 'small', !label && 'icon-only'].filter(Boolean).join('.');
  return h(`button.${classes}`, { type: 'button', title, disabled, onclick: onClick, 'aria-label': ariaLabel ?? (label ? undefined : title) }, glyph && icon(glyph, 16), label);
}

/** A card with an optional title row; `actions` sit at the right of the title. */
export function panel(title, ...children) {
  let actions = null;
  if (title && typeof title === 'object' && !(title instanceof Node)) ({ title, actions } = title);
  return h('section.card', title || actions ? h('div.head', h('div.subtitle', title || ''), actions) : null, children);
}

export function progressBar() {
  const fill = h('i');
  const el = h('div.progress.indeterminate', { role: 'progressbar', 'aria-label': 'Progress', 'aria-valuemin': '0', 'aria-valuemax': '100' }, fill);
  return {
    el,
    /** A fraction 0…1, or null while the amount of work isn't known. */
    set(fraction) {
      el.classList.toggle('indeterminate', fraction === null || fraction === undefined);
      fill.style.width = fraction === null || fraction === undefined ? '' : `${Math.round(fraction * 1000) / 10}%`;
      if (fraction === null || fraction === undefined) el.removeAttribute('aria-valuenow');
      else el.setAttribute('aria-valuenow', Math.round(fraction * 100));
    },
  };
}

const INFO_ICONS = { info: 'ui.info', success: 'ui.check-circle', warning: 'ui.warning', error: 'ui.error' };
export function infoBar(kind, title, message, ...actions) {
  return h(`div.infobar.${kind}`, { role: kind === 'error' ? 'alert' : 'status' }, icon(INFO_ICONS[kind] || 'ui.info', 18),
    h('div.msg', title && h('span.strong', title, ' '), h('span.selectable', message)), actions);
}

export async function copyText(text, secret = false) {
  try { await invoke('copy_text', { text, secret }); return true; } catch { return false; }
}

/** `source` is the text, or a function returning it at the moment of the click. */
export function copyButton(source, { label = 'Copy', secret = false, subtle = false } = {}) {
  const el = button(label, { icon: 'ui.copy', subtle, title: label ? undefined : 'Copy' });
  const show = (glyph, text) => replace(el, icon(glyph, 16), label ? text : null);
  el.addEventListener('click', async () => {
    const text = typeof source === 'function' ? source() : source;
    if (!text) return;
    if (await copyText(text, secret)) {
      show('ui.check', 'Copied');
      setTimeout(() => show('ui.copy', label), 1200);
    }
  });
  return el;
}

export function valueRow(label, value, { secret = false } = {}) {
  // A row with no value is a heading over the rows that follow ("Video", "Audio").
  if (value === '' || value === null || value === undefined) return h('div.kv-head', label);
  return h('div.kv', h('div.k', label), h('div.v.selectable', { title: value }, value), copyButton(value, { label: '', secret, subtle: true }));
}

export function textArea({ value = '', placeholder = '', rows = 7, mono = true, onInput, readOnly = false, minHeight = '140px' } = {}) {
  return h(`textarea.input${mono ? '.code' : ''}`, { value, placeholder, rows, readOnly, spellcheck: false, style: { width: '100%', minHeight, maxHeight: '50vh' }, oninput: (e) => onInput?.(e.target.value) });
}

/** A ToggleSwitch with its On / Off word, as in Settings. Returns `{ el, input, set(on) }`. */
export function toggleSwitch(checked, onChange) {
  const word = h('span', checked ? 'On' : 'Off');
  const input = h('input.switch', { type: 'checkbox', role: 'switch', checked: !!checked });
  const paint = () => { word.textContent = input.checked ? 'On' : 'Off'; };
  input.addEventListener('change', () => { paint(); onChange?.(input.checked, input); });
  input.addEventListener('sync', paint);
  return { el: h('span.toggle', word, input), input, set(on) { input.checked = !!on; paint(); } };
}

// MARK: Option forms (from a tool's Field specs)

// Values that belong to one file (a start time, a page range) rather than to the tool.
const PER_FILE = new Set(['start', 'end', 'at', 'pages', 'length']);

/**
 * A tool's option values from last time, as the Mac app keeps them. Returns `{ initial, save(values) }`.
 * Passwords, chosen files and per-file values are never kept, and a stored value that no longer
 * fits its field (an option that was removed, a number out of range) is dropped.
 */
export function rememberedOptions(api, fields) {
  const kept = fields.filter((f) => !['note', 'file', 'folder'].includes(f.type) && !f.secret && !(f.type === 'text' && PER_FILE.has(f.id)));
  const stored = api.get('options', {}) || {};
  const initial = {};
  for (const f of kept) {
    const v = stored[f.id];
    const fits = f.type === 'select' ? f.options.some((o) => o.value === v)
      : f.type === 'slider' || f.type === 'number' ? typeof v === 'number' && v >= f.min && v <= f.max
      : f.type === 'toggle' ? typeof v === 'boolean'
      : typeof v === 'string';
    if (fits) initial[f.id] = v;
  }
  let timer = null, latest = null;
  const write = () => { clearTimeout(timer); timer = null; if (latest) api.set('options', Object.fromEntries(kept.map((f) => [f.id, latest[f.id]]))); latest = null; };
  api.onClose(write);
  // A slider reports every step of a drag: write once it rests.
  return { initial, save(values) { latest = values; clearTimeout(timer); timer = setTimeout(write, 400); } };
}

function controlFor(field, get, set) {
  const value = get();
  switch (field.type) {
    case 'select': {
      if (field.segmented) {
        const el = h('div.segmented', { role: 'radiogroup' });
        for (const option of field.options) {
          el.append(h(`button${option.value === value ? '.on' : ''}`, {
            type: 'button', role: 'radio', onclick: (e) => {
              el.querySelector('.on')?.classList.remove('on');
              e.currentTarget.classList.add('on');
              set(option.value);
            },
          }, option.label));
        }
        return el;
      }
      return h('select.input', { onchange: (e) => set(e.target.value) }, field.options.map((o) => h('option', { value: o.value, selected: o.value === value }, o.label)));
    }
    case 'slider': {
      const shown = h('span.num.dim', { style: { minWidth: '64px', textAlign: 'right' } });
      const paint = (v) => {
        const digits = (String(field.step).split('.')[1] || '').length;
        shown.textContent = `${Number(v).toFixed(digits)}${field.unit ? (field.unit.length > 1 ? ' ' : '') + field.unit : ''}`;
        range.style.setProperty('--fill', `${((v - field.min) / (field.max - field.min)) * 100}%`);
      };
      const range = h('input', { type: 'range', min: field.min, max: field.max, step: field.step, value, oninput: (e) => { paint(+e.target.value); set(+e.target.value); } });
      paint(value);
      return [range, shown];
    }
    case 'number': {
      const input = h('input.input.num', {
        type: 'number', min: field.min, max: field.max, step: field.step, value,
        oninput: (e) => { if (e.target.value !== '' && isFinite(+e.target.value)) set(+e.target.value); },
        onblur: (e) => { const v = Math.min(field.max, Math.max(field.min, isFinite(+e.target.value) && e.target.value !== '' ? +e.target.value : field.default)); e.target.value = v; set(v); },
      });
      return [input, field.unit && h('span.dim', field.unit)];
    }
    case 'toggle':
      return toggleSwitch(!!value, (on) => set(on)).el;
    case 'text':
      if (field.multiline) return h('textarea.input.code', { value, placeholder: field.placeholder, rows: 4, spellcheck: false, oninput: (e) => set(e.target.value) });
      return h('input.input', { type: field.secret ? 'password' : 'text', value, placeholder: field.placeholder, spellcheck: false, style: { width: '260px', maxWidth: '100%' }, oninput: (e) => set(e.target.value) });
    case 'color': {
      const hex = h('input.input.mono', { value, maxLength: 7, style: { width: '96px' }, oninput: (e) => { if (/^#[0-9a-f]{6}$/i.test(e.target.value)) { swatch.value = e.target.value; set(e.target.value); } } });
      const swatch = h('input', { type: 'color', value, oninput: (e) => { hex.value = e.target.value; set(e.target.value); } });
      return [swatch, hex];
    }
    case 'file':
    case 'folder': {
      const name = h('span.clip.dim', { style: { maxWidth: '240px' } });
      const clear = button('', { icon: 'ui.close', subtle: true, title: 'Clear', onClick: () => { set(''); paint(''); } });
      const paint = (path) => { name.textContent = path ? baseName(path) : 'None chosen'; name.title = path; clear.hidden = !path; };
      const choose = button('Choose…', {
        onClick: async () => {
          const picked = field.type === 'folder' ? await pickFolder() : (await pickFiles({ multiple: false, accepts: field.accepts }))[0];
          if (picked) { set(picked); paint(picked); }
        },
      });
      paint(value);
      return [name, clear, choose];
    }
  }
  return null;
}

/**
 * Builds a tool's options. Returns `{ el, values, set(id, value) }`; `onChange(values, id)` runs
 * after every edit. Fields with `showIf` come and go as the field they depend on changes.
 */
export function form(fields, onChange, initial = {}) {
  const values = {};
  for (const field of fields) if (field.type !== 'note') values[field.id] = initial[field.id] ?? field.default ?? '';
  const el = h('div.rows');
  const rows = [];
  const visible = (field) => !field.showIf || field.showIf.anyOf.some((v) => v === values[field.showIf.field]);
  const refresh = () => { for (const { field, row } of rows) row.hidden = !visible(field); };
  const build = (field) => {
    if (field.type === 'note') return h('div.note', field.label);
    const tall = field.type === 'text' && field.multiline;
    const control = controlFor(field, () => values[field.id], (value) => { values[field.id] = value; markPreset(); refresh(); onChange?.(values, field.id); });
    // One-click values ("10 MB", "2×"): the button for the current value is marked.
    const presets = field.presets?.length && h('div.presets', field.presets.map((p) => h(`button.btn.small${values[field.id] === p.value ? '.on' : ''}`, { type: 'button', onclick: (e) => {
      e.preventDefault();
      const focused = document.activeElement === e.currentTarget;
      const at = [...e.currentTarget.parentNode.children].indexOf(e.currentTarget);
      api.set(field.id, p.value);
      onChange?.(values, field.id);
      // The row was rebuilt: keep the keyboard on the button that was pressed.
      if (focused) rows.find((r) => r.field.id === field.id)?.row.querySelectorAll('.presets > button')[at]?.focus();
    } }, p.label)));
    // Dragging the slider or typing a number moves the mark off a preset, or onto one.
    const markPreset = () => { if (presets) [...presets.children].forEach((b, i) => b.classList.toggle('on', values[field.id] === field.presets[i].value)); };
    // The row is not a <label>: a click on its title would then press the row's first control
    // (the first segment, the first preset). The control gets its name directly instead.
    const first = [control].flat().find((node) => node instanceof Element);
    const named = first?.matches('input, select, textarea, [role=radiogroup]') ? first : first?.querySelector('input, select, textarea');
    named?.setAttribute('aria-label', field.label);
    return h(`div.setting${tall ? '.tall' : ''}`, h('div.what', h('div', field.label), field.help && h('div.caption', field.help)), h('div.control', presets, control));
  };
  const api = {
    el, values,
    set(id, value) {
      values[id] = value;
      const entry = rows.find((r) => r.field.id === id);
      if (entry) { const fresh = build(entry.field); entry.row.replaceWith(fresh); entry.row = fresh; }
      refresh();
    },
  };
  for (const field of fields) {
    const row = build(field);
    rows.push({ field, row });
    el.append(row);
  }
  refresh();
  return api;
}

// MARK: Pickers

const filtersFor = (accepts) => {
  const extensions = (accepts || []).filter((a) => a !== 'folder');
  return extensions.length && !extensions.includes('*') ? [{ name: 'Supported files', extensions }] : [];
};

export async function pickFiles({ multiple = true, accepts = [], title } = {}) {
  const picked = await invoke('plugin:dialog|open', { options: { multiple, title, filters: filtersFor(accepts), directory: accepts.length === 1 && accepts[0] === 'folder' } });
  return picked ? (Array.isArray(picked) ? picked : [picked]).map(String) : [];
}

export async function pickFolder(title) {
  const picked = await invoke('plugin:dialog|open', { options: { directory: true, multiple: false, title } });
  return picked ? String(picked) : null;
}

/** Asks where to save; `name` is the suggested file name. */
export async function saveDialog({ name, accepts = [], title } = {}) {
  const picked = await invoke('plugin:dialog|save', { options: { defaultPath: name, title, filters: filtersFor(accepts) } });
  return picked ? String(picked) : null;
}

export const reveal = (path) => invoke('reveal', { path });
export const openPath = (path) => invoke('open_path', { path });
export const openUrl = (url) => invoke('open_url', { url });
export const fileInfo = (paths) => invoke('file_info', { paths });

// MARK: File drops
// Windows hands dropped files to the app, not the page, so the app reports where the pointer is
// and the kit finds which drop zone that is. Zones are checked innermost first.

const zones = new Set();
let hovered = null;
const toCss = (position) => ({ x: position.x / devicePixelRatio, y: position.y / devicePixelRatio });
function zoneAt(position) {
  const { x, y } = toCss(position);
  let best = null;
  for (const zone of zones) {
    if (!zone.el.isConnected) { zones.delete(zone); continue; }
    const r = zone.el.getBoundingClientRect();
    if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom && (!best || best.el.contains(zone.el))) best = zone;
  }
  return best;
}
function hover(zone) {
  if (hovered === zone) return;
  hovered?.onHover?.(false);
  hovered?.el.classList.remove('drop-target');
  hovered = zone;
  if (zone) { zone.onHover ? zone.onHover(true) : zone.el.classList.add('drop-target'); }
}
listen('tauri://drag-enter', (e) => hover(zoneAt(e.payload.position)));
listen('tauri://drag-over', (e) => hover(zoneAt(e.payload.position)));
listen('tauri://drag-leave', () => hover(null));
listen('tauri://drag-drop', (e) => {
  const zone = zoneAt(e.payload.position);
  hover(null);
  if (zone && e.payload.paths?.length) zone.onDrop(e.payload.paths);
});

/** Makes `el` take dropped files. `onHover(bool)` replaces the default highlight. Returns a remover. */
export function onDrop(el, handler, onHover) {
  const zone = { el, onDrop: handler, onHover };
  zones.add(zone);
  return () => zones.delete(zone);
}

/** Lets a result be dragged out of the window like a file in File Explorer. */
export function dragOut(el, getPaths) {
  let start = null;
  el.addEventListener('pointerdown', (e) => { if (e.button === 0) start = { x: e.clientX, y: e.clientY }; });
  window.addEventListener('pointerup', () => { start = null; });
  el.addEventListener('pointermove', (e) => {
    if (!start || Math.hypot(e.clientX - start.x, e.clientY - start.y) < 6) return;
    start = null;
    const paths = [].concat(getPaths());
    if (!paths.length) return;
    const image = IMAGE_TYPES.has(extension(paths[0])) && !['heic', 'heif', 'tif', 'tiff'].includes(extension(paths[0])) ? paths[0] : DRAG_ICON;
    invoke('plugin:drag|start_drag', { item: paths, image, options: { mode: 'copy' }, onEvent: new T.core.Channel() }).catch(() => {});
  });
}
// A small document glyph for the drag image.
const DRAG_ICON = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAYAAABzenr0AAAAAXNSR0IArs4c6QAAAARnQU1BAACxjwv8YQUAAAAJcEhZcwAADsMAAA7DAcdvqGQAAACKSURBVFhH7dMxCoAwDAVQj+ANW0KGjj2tQ08hFoQuKhlcAmJNMzj8D58u7ectnSbkz0kplRjj2Vtm3kIIs94xR0Zba2tv5X7OeXFDWACllOqGsADkdENYAW6IEYALQg++lZkP/TOkRLTr7a58BTxVdvR2VwAAAAAAAAAAAAAAIKIqj0crO3obuXMBBgjNqr+uIbYAAAAASUVORK5CYII=';

// MARK: Previews

const IMAGE_TYPES = new Set(['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'avif', 'ico', 'svg', 'heic', 'heif', 'tif', 'tiff']);
const SHOWN_IMAGES = new Set(['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'avif', 'ico', 'svg']);
const VIDEO_TYPES = new Set(['mp4', 'm4v', 'mov', 'webm', 'mkv', 'ogv']);
const AUDIO_TYPES = new Set(['mp3', 'm4a', 'wav', 'flac', 'aac', 'ogg', 'opus', 'oga', 'aiff', 'aif', 'wma', 'caf', 'm4b']);
// No 'ts': here that is far more often MPEG transport stream video than TypeScript.
const TEXT_TYPES = new Set(['txt', 'md', 'json', 'csv', 'tsv', 'xml', 'html', 'htm', 'srt', 'vtt', 'log', 'yaml', 'yml', 'toml', 'ini', 'css', 'js', 'rs', 'py', 'sql']);

const iconCache = new Map();
const OWN_ICON = new Set(['exe', 'lnk', 'ico', 'url', 'msi', 'scr', 'appref-ms']);

/**
 * The icon File Explorer shows for a file, folder or program. `fallback` (a glyph name) is shown
 * until it arrives, and stays when there is none (or, with `folders: false`, when the path is a
 * folder: a list of apps shouldn't show a folder for one).
 */
export function fileIcon(path, fallback = 'ui.document', { size = 20, folders = true } = {}) {
  const el = h('span.file-icon', { style: { width: `${size}px`, height: `${size}px` } }, icon(fallback, size));
  if (!path) return el;
  // Ordinary files of one type share an icon; programs, shortcuts and folders have their own.
  const ext = extension(path);
  const key = ext && !OWN_ICON.has(ext) && !path.includes(',') ? `.${ext}` : path;
  if (!iconCache.has(key)) iconCache.set(key, invoke('file_icon', { path, folders }).catch(() => null));
  iconCache.get(key).then((url) => { if (url) replace(el, h('img', { src: url, width: size, height: size, alt: '', draggable: false })); });
  return el;
}

/** Shows a file the way Quick Look would: the picture, a player, the PDF, the start of the text. */
export function mediaPreview(path, { height } = {}) {
  const frame = h('div.frame', height ? { style: { height: `${height}px` } } : null);
  const ext = extension(path);
  // A changed file at the same path must not show its old pixels.
  const url = `${fileUrl(path)}?t=${Date.now()}`;
  const plain = (glyph, message) => append(frame, [h('div.col.center.dim', icon(glyph, 40), h('div.clip', { style: { maxWidth: '260px' } }, baseName(path)), message && h('div.caption', message))]);
  if (SHOWN_IMAGES.has(ext)) {
    const img = h('img', { src: url, alt: baseName(path), draggable: false });
    img.addEventListener('error', () => { img.remove(); plain('ui.image', 'No preview for this image'); });
    frame.append(img);
  } else if (VIDEO_TYPES.has(ext)) {
    const video = h('video', { src: url, controls: true, preload: 'metadata' });
    video.addEventListener('error', () => { video.remove(); plain('ui.video', 'This video’s format can’t be played here. Open it to watch.'); });
    frame.append(video);
  } else if (AUDIO_TYPES.has(ext)) {
    // Toolshed's own player. Small panes get the waveform without the bars, at their own height.
    frame.classList.add('audio');
    frame.style.height = '';
    frame.append(audioPlayer(path, { compact: !!height && height < 200 }).el);
  } else if (ext === 'pdf') {
    frame.append(h('embed', { src: `${url}#toolbar=0&navpanes=0&view=FitH`, type: 'application/pdf' }));
  } else if (TEXT_TYPES.has(ext)) {
    const pre = h('pre.code.selectable');
    invoke('read_text_file', { path }).then((text) => { pre.textContent = text.length > 20000 ? text.slice(0, 20000) + '\n…' : text; }).catch(() => { pre.textContent = ''; });
    frame.append(pre);
  } else if (IMAGE_TYPES.has(ext)) {
    // HEIC and TIFF: the window can't draw them, so the image tools make a copy it can.
    const busy = spinner();
    frame.append(busy);
    invoke('preview_image', { path }).then((copy) => {
      busy.replaceWith(h('img', { src: `${fileUrl(copy)}?t=${Date.now()}`, alt: baseName(path), draggable: false }));
    }).catch((e) => { busy.remove(); plain('ui.image', typeof e === 'string' && e ? e : 'No preview for this image'); });
  } else {
    plain('ui.document', null);
  }
  frame.addEventListener('dblclick', () => openPath(path));
  frame.dataset.path = path; // Space previews it
  return frame;
}

function previewPane(label, path, size) {
  return h('div.preview', h('div.row', h('span.strong', label), h('span.clip.dim.grow', { title: path }, baseName(path)), size !== undefined && h('span.num.dim', formatBytes(size))), mediaPreview(path));
}

/** Original beside result. `mode` is "full" or "resultOnly". Either side may be missing. */
export function beforeAfter(input, output, mode = 'full') {
  const el = h('div.before-after');
  const paint = async () => {
    const shown = [mode === 'full' && input && ['Original', input], output && ['Result', output]].filter(Boolean);
    el.hidden = !shown.length;
    el.classList.toggle('single', shown.length < 2);
    const info = await fileInfo(shown.map((s) => s[1])).catch(() => []);
    replace(el, shown.map(([label, path], i) => previewPane(label, path, info[i] && !info[i].isDir ? info[i].size : undefined)));
  };
  paint();
  return el;
}

/**
 * Space on a file: a large preview over the page, as Quick Look is on the Mac. The arrow keys walk
 * through `paths`; Space or Esc closes it.
 */
export function quickLook(paths, path = paths[0]) {
  const app = document.getElementById('app');
  const previous = document.activeElement;
  let at = Math.max(0, paths.indexOf(path));
  const name = h('span.strong.clip.grow');
  const count = h('span.dim.num');
  const stage = h('div.quicklook-stage');
  const close = () => {
    scrim.remove();
    removeEventListener('keydown', key, true);
    if (app && !document.querySelector('.scrim')) app.inert = false;
    if (previous?.isConnected) previous.focus?.();
  };
  const step = (by) => { at = (at + by + paths.length) % paths.length; paint(); };
  const previousButton = button('', { icon: 'ui.left', subtle: true, title: 'Previous file', onClick: () => step(-1) });
  const nextButton = button('', { icon: 'ui.right', subtle: true, title: 'Next file', onClick: () => step(1) });
  previousButton.hidden = nextButton.hidden = paths.length < 2;
  const box = h('div.dialog.quicklook', { role: 'dialog', 'aria-modal': 'true', 'aria-label': 'Preview', tabIndex: -1 },
    h('div.quicklook-head', name, count, previousButton, nextButton,
      button('Open', { icon: 'ui.open', onClick: () => openPath(paths[at]) }),
      button('', { icon: 'ui.close', subtle: true, title: 'Close (Esc)', onClick: close })),
    stage);
  const scrim = h('div.scrim', { onpointerdown: (e) => { if (e.target === scrim) close(); } }, box);
  function paint() {
    name.textContent = baseName(paths[at]);
    name.title = paths[at];
    count.textContent = paths.length > 1 ? `${at + 1} of ${paths.length}` : '';
    replace(stage, mediaPreview(paths[at]));
    announce(baseName(paths[at]));
  }
  function key(e) {
    const by = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[e.key];
    if (e.key === 'Escape' || (e.key === ' ' && e.target.tagName !== 'BUTTON')) close();
    else if (by && paths.length > 1 && !/VIDEO|AUDIO|INPUT/.test(e.target.tagName)) step(by);
    else if (e.key === 'Tab') {
      const stops = [...box.querySelectorAll('button, video, audio')].filter((n) => n.offsetParent);
      stops[(stops.indexOf(document.activeElement) + (e.shiftKey ? -1 : 1) + stops.length) % stops.length]?.focus();
    } else return;
    e.preventDefault();
    e.stopPropagation();
  }
  addEventListener('keydown', key, true);
  document.body.append(scrim);
  if (app) app.inert = true;
  paint();
  box.focus();
}

// MARK: Menus, dialogs, toasts, tooltips

let openMenu = null;
export function closeMenu() { openMenu?.(); }

/** items: `{ label, icon, onClick, disabled }`, or '-' for a separator. `at` is an element or {x, y}. */
export function menu(at, items) {
  closeMenu();
  const previous = document.activeElement;
  const el = h('div.menu.acrylic', { role: 'menu' });
  for (const item of items.filter(Boolean)) {
    if (item === '-') { el.append(h('div.sep')); continue; }
    el.append(h(`div.item${item.disabled ? '.off' : ''}`, { role: 'menuitem', tabIndex: -1, 'aria-disabled': item.disabled ? 'true' : null, onclick: () => { close(true); item.onClick?.(); } }, item.icon && (typeof item.icon === 'string' ? icon(item.icon, 16) : item.icon), h('span.grow', item.label)));
  }
  document.body.append(el);
  const box = at instanceof Element ? at.getBoundingClientRect() : { left: at.x, right: at.x, top: at.y, bottom: at.y };
  const size = el.getBoundingClientRect();
  el.style.left = `${Math.max(8, Math.min(box.left, innerWidth - size.width - 8))}px`;
  el.style.top = `${box.bottom + size.height + 12 > innerHeight ? Math.max(8, box.top - size.height - 4) : box.bottom + 4}px`;
  const away = (e) => { if (!el.contains(e.target)) close(); };
  const entries = [...el.querySelectorAll('.item:not(.off)')];
  // A menu owns the keyboard while it is open, as Windows menus do.
  const key = (e) => {
    const at = entries.indexOf(document.activeElement);
    const to = { ArrowDown: at + 1, ArrowUp: at < 0 ? -1 : at - 1, Home: 0, End: -1 }[e.key];
    if (e.key === 'Escape' || e.key === 'Tab') close(true);
    else if (to !== undefined) entries.at(to % entries.length)?.focus();
    else if (e.key === 'Enter' || e.key === ' ') entries[at]?.click();
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  const blurred = () => close();
  function close(restore) {
    if (restore === true && el.contains(document.activeElement)) previous?.focus?.();
    el.remove();
    removeEventListener('pointerdown', away, true);
    removeEventListener('keydown', key, true);
    removeEventListener('blur', blurred);
    openMenu = null;
  }
  openMenu = close;
  // Opened from the keyboard, the first item is ready; from the mouse, nothing is highlighted.
  if (previous?.matches?.(':focus-visible')) entries[0]?.focus();
  else { el.tabIndex = -1; el.focus(); }
  addEventListener('keydown', key, true);
  setTimeout(() => { if (openMenu !== close) return; addEventListener('pointerdown', away, true); addEventListener('blur', blurred); });
  return close;
}

/** A modal dialog. Resolves with the value of the button pressed (Esc gives the last button's). */
export function dialog({ title, body, buttons = [{ label: 'OK', value: true, accent: true }] }) {
  return new Promise((resolve) => {
    const app = document.getElementById('app');
    const finish = (value) => {
      scrim.remove();
      removeEventListener('keydown', key, true);
      if (app && !document.querySelector('.scrim')) app.inert = false;
      previous?.focus?.();
      resolve(value);
    };
    const previous = document.activeElement;
    const foot = h('div.foot', buttons.map((b) => button(b.label, { accent: b.accent, onClick: () => finish(b.value) })));
    const scrim = h('div.scrim', h('div.dialog', { role: 'dialog', 'aria-modal': 'true', 'aria-label': title },
      h('div.body', title && h('div.subtitle', title), typeof body === 'string' ? h('div.selectable', body) : body), foot));
    const key = (e) => {
      if (e.key === 'Tab') {
        const stops = [...scrim.querySelectorAll('button, input, select, textarea, a[href], [tabindex="0"]')].filter((n) => !n.disabled && n.offsetParent);
        const next = stops[(stops.indexOf(document.activeElement) + (e.shiftKey ? -1 : 1) + stops.length) % stops.length];
        if (next) { e.preventDefault(); next.focus(); }
      }
      if (e.key === 'Escape') { e.stopPropagation(); e.preventDefault(); finish(buttons[buttons.length - 1].value); }
      if (e.key === 'Enter' && !/TEXTAREA|BUTTON/.test(e.target.tagName)) { const main = buttons.find((b) => b.accent); if (main) { e.preventDefault(); finish(main.value); } }
    };
    addEventListener('keydown', key, true);
    document.body.append(scrim);
    if (!title) {
      const heading = scrim.querySelector('.subtitle');
      if (heading) { heading.id = 'dialog-title'; scrim.firstChild.removeAttribute('aria-label'); scrim.firstChild.setAttribute('aria-labelledby', heading.id); }
    }
    if (app) app.inert = true;
    (foot.querySelector('.accent') || foot.querySelector('button'))?.focus();
  });
}

export const confirmDialog = ({ title, body, confirm = 'OK', cancel = 'Cancel' }) =>
  dialog({ title, body, buttons: [{ label: confirm, value: true, accent: true }, { label: cancel, value: false }] });

let announcer = null;
/** Says something to screen readers without showing it: results and the end of long work. */
export function announce(message) {
  if (!announcer) announcer = document.body.appendChild(h('div.sr-only', { role: 'status', 'aria-live': 'polite' }));
  announcer.textContent = '';
  setTimeout(() => { announcer.textContent = message; }, 50);
}

export function toast(message, { kind = 'info', action, duration = 4000 } = {}) {
  const host = document.getElementById('toasts') || document.body.appendChild(h('div', { id: 'toasts' }));
  const el = h('div.toast.acrylic', { role: 'status' }, icon(INFO_ICONS[kind], 18), h('span', message), action && button(action.label, { small: true, onClick: () => { close(); action.onClick(); } }));
  const close = () => { el.classList.add('out'); setTimeout(() => el.remove(), 220); };
  host.append(el);
  setTimeout(close, action ? Math.max(duration, 7000) : duration);
  return close;
}

// Tooltips: the `title` attribute, drawn as a Fluent tooltip after a short rest.
let tipTimer = null, tipEl = null;
function hideTip() { clearTimeout(tipTimer); tipEl?.remove(); tipEl = null; }
document.addEventListener('pointerover', (e) => {
  const target = e.target.closest?.('[title], [data-tip]');
  hideTip();
  if (!target) return;
  if (target.title) { target.dataset.tip = target.title; target.removeAttribute('title'); }
  if (!target.getAttribute('aria-label') && !target.textContent.trim()) target.setAttribute('aria-label', target.dataset.tip);
  tipTimer = setTimeout(() => {
    if (!target.isConnected || !target.dataset.tip) return;
    tipEl = h('div.tip', target.dataset.tip);
    document.body.append(tipEl);
    const box = target.getBoundingClientRect(), size = tipEl.getBoundingClientRect();
    tipEl.style.left = `${Math.max(8, Math.min(box.left + box.width / 2 - size.width / 2, innerWidth - size.width - 8))}px`;
    tipEl.style.top = `${box.top - size.height - 6 < 8 ? box.bottom + 6 : box.top - size.height - 6}px`;
  }, 600);
});
document.addEventListener('pointerdown', hideTip, true);
document.addEventListener('keydown', hideTip, true);
document.addEventListener('scroll', hideTip, true);

// MARK: Accessibility
// What the pages show with a class or a position, said to screen readers and the keyboard too. One
// observer covers every page, including ones that repaint themselves.

const set = (el, name, value) => { if (el.getAttribute(name) !== value) el.setAttribute(name, value); };
function describe() {
  for (const group of document.querySelectorAll('[role=radiogroup]')) {
    const radios = [...group.querySelectorAll('[role=radio]')];
    const chosen = radios.find((r) => r.classList.contains('on')) ?? radios[0];
    for (const radio of radios) {
      set(radio, 'aria-checked', String(radio.classList.contains('on')));
      set(radio, 'tabindex', radio === chosen ? '0' : '-1'); // one Tab stop per group; arrows move inside it
    }
  }
  for (const preset of document.querySelectorAll('.presets > button')) set(preset, 'aria-pressed', String(preset.classList.contains('on')));
  // A switch is named by the card it sits in.
  for (const input of document.querySelectorAll('.setting input.switch:not([aria-label])')) {
    const title = input.closest('.setting').querySelector('.what > div')?.textContent;
    if (title) input.setAttribute('aria-label', title);
  }
  for (const head of document.querySelectorAll('.group-head:not(a), .card > .head .subtitle, .nav-head')) {
    const title = head.querySelector(':scope > span') ?? head;
    if (!title.hasAttribute('role')) { title.setAttribute('role', 'heading'); title.setAttribute('aria-level', '2'); }
  }
}
let describing = false;
new MutationObserver(() => {
  if (describing) return;
  describing = true;
  queueMicrotask(() => { describing = false; describe(); });
}).observe(document.documentElement, { subtree: true, childList: true, attributes: true, attributeFilter: ['class'] });

// Enter flips a switch, as Space does (and as in Windows Settings).
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Enter' || e.ctrlKey || e.altKey || !e.target.matches?.('input.switch')) return;
  e.preventDefault();
  e.target.click();
});

// Arrow keys move the choice in a segmented control.
document.addEventListener('keydown', (e) => {
  const radio = e.target.closest?.('[role=radiogroup] [role=radio]');
  const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
  if (!radio || !by || e.altKey || e.ctrlKey) return;
  e.preventDefault();
  e.stopPropagation();
  const radios = [...radio.closest('[role=radiogroup]').querySelectorAll('[role=radio]:not(:disabled)')];
  const next = radios[(radios.indexOf(radio) + by + radios.length) % radios.length];
  next?.focus();
  next?.click();
}, true);

// MARK: Results and undo

/** The app wires this to navigation: open `toolId` with `files`. */
export const hooks = { openTool: (toolId, files) => {}, toolById: (id) => null };

export async function sendToMenu(anchor, files) {
  const ids = await invoke('send_targets', { files });
  const tools = ids.map(hooks.toolById).filter(Boolean);
  if (!tools.length) { toast('No other tool takes this kind of file.'); return; }
  menu(anchor, tools.map((tool) => ({ label: tool.name, icon: tool.symbol, onClick: () => hooks.openTool(tool.id, files) })));
}

export function sendToButton(getFiles, label = 'Send to') {
  const el = button(label, { icon: 'ui.send', title: 'Open in another tool', onClick: () => sendToMenu(el, [].concat(getFiles())) });
  return el;
}

/**
 * One saved file as a row: drag it out, show it in File Explorer, move it, or send it to another
 * tool. `onMoved(newPath)` runs after Move To…. Custom views use this for what they save.
 */
export function savedResult(path, { onMoved, note } = {}) {
  let current = path;
  const name = h('span.clip', { title: path }, baseName(path));
  const where = h('span.dim.clip', `in ${folderName(path)}`);
  const handle = h('div.handle', { title: 'Drag to File Explorer or another app' }, icon('ui.document', 18), name);
  dragOut(handle, () => current);
  handle.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    menu({ x: e.clientX, y: e.clientY }, [{ label: 'Open', icon: 'ui.open', onClick: () => openPath(current) }, { label: 'Show in File Explorer', icon: 'ui.folder-open', onClick: () => reveal(current) }]);
  });
  handle.addEventListener('dblclick', () => openPath(current));
  const move = button('Move to…', {
    icon: 'ui.folder', onClick: async () => {
      const folder = await pickFolder('Move the result to');
      if (!folder) return;
      try {
        const [moved] = await invoke('move_results', { paths: [current], folder });
        current = moved; name.textContent = baseName(moved); name.title = moved; where.textContent = `in ${folderName(moved)}`;
        row.dataset.path = moved;
        onMoved?.(moved);
      } catch (e) { toast(String(e), { kind: 'error' }); }
    },
  });
  const row = h('div.outcome', { tabIndex: 0, role: 'group', 'aria-label': `${baseName(path)}. Enter or Space previews it.`, 'data-path': path }, handle, where, note && h('span.dim.num', note), h('div.grow'), button('Show in File Explorer', { onClick: () => reveal(current) }), move, sendToButton(() => current));
  return row;
}

/** A "Result" card around `savedResult`, with a preview above it when the file has one. */
export function resultPanel(path, options = {}) {
  return panel('Result', options.preview !== false && mediaPreview(path), savedResult(path, options), h('div.caption', 'Drag the result to File Explorer or another app. Ctrl+Z moves it to the Recycle Bin.'));
}

// MARK: The screen picker

/**
 * Freezes the screen under the pointer and lets the user pick on it. Screen pixels, not scaled.
 * mode: "point" → {x, y}; "color" → {x, y, r, g, b, hex}; "region" → {x, y, width, height, path (a PNG of it)};
 * "measure" → {x, y} for a click or {x, y, width, height} for a drag. Null if cancelled.
 */
export const pickScreen = (mode) => invoke('pick_screen', { mode });

// MARK: Pieces for custom views

const injected = new Set();
/** Adds a view's own CSS, once. Prefix the class names with the view's name; use the app.css variables. */
export function css(text) {
  if (injected.has(text)) return;
  injected.add(text);
  document.head.append(h('style', text));
}

/**
 * One Settings card: what it is on the left, its control on the right.
 * `what` is the title, or `{ title, caption, icon, tall }` (`tall` puts the control underneath).
 */
export function setting(what, ...control) {
  const { title, caption, icon: glyph, tall } = typeof what === 'string' ? { title: what } : what;
  const head = h('div.what', h('div', title), caption && h('div.caption', caption));
  // A tall card stacks its parts, so its icon stays on the title's line.
  return h(`div.setting${tall ? '.tall' : ''}`, tall && glyph ? h('div.row', { style: { gap: '16px' } }, icon(glyph, 20), head) : [glyph && icon(glyph, 20), head], h('div.control', control));
}

/** A group heading over a stack of cards, as on a Settings page. `actions` sit at the right of the heading. */
export function group(title, rows, actions) {
  return [h('div.group-head', h('span.grow', title), actions), h('div.rows', rows)];
}

export const spinner = () => h('div.spinner', { role: 'progressbar', 'aria-label': 'Working' });

/**
 * "Drop a file here" with a Choose button, for a view that works on files. Drops anywhere on the
 * page count. `onFiles(paths)` gets only files of the accepted types (folders are walked).
 * Returns `{ el, choose, take(paths) }`; hide `el` once a file is loaded.
 */
export function fileDrop(root, { accepts = [], multiple = false, label, hint, onFiles, onDropped }) {
  const take = async (paths) => {
    const ok = await invoke('expand_files', { paths, accepts });
    if (!ok.length) {
      if (paths.length) toast(accepts.length ? `This tool takes ${accepts.filter((a) => a !== 'folder').slice(0, 4).map((a) => a.toUpperCase()).join(', ')} files.` : 'Those files can’t be used here.', { kind: 'warning' });
      return;
    }
    onFiles(multiple ? ok : ok.slice(0, 1));
  };
  const choose = async () => { const picked = await pickFiles({ multiple, accepts }); if (picked.length) take(picked); };
  const el = h('section.drop', h('div.big', icon('arrow.down.doc', 36)), h('div.strong', { style: { fontSize: '16px' } }, label || (multiple ? 'Drop files here' : 'Drop a file here')),
    hint && h('div.caption', hint), button(multiple ? 'Choose files…' : accepts.length === 1 && accepts[0] === 'folder' ? 'Choose folder…' : 'Choose file…', { onClick: choose }));
  el.querySelector('button').dataset.choose = ''; // Ctrl+O
  // `onDropped(paths, take)` lets a view ask before a drop replaces what it has open.
  onDrop(root.closest('.page') || root, onDropped ? (paths) => onDropped(paths, take) : take);
  return { el, choose, take };
}

/** Asks for a password (a locked PDF, an archive). Resolves with the text, or null if cancelled. */
export async function askPassword(title, message) {
  const input = h('input.input', { type: 'password', style: { width: '100%' }, 'aria-label': 'Password' });
  setTimeout(() => input.focus(), 50);
  const ok = await dialog({ title, body: h('div.col', message && h('div', message), input), buttons: [{ label: 'OK', value: true, accent: true }, { label: 'Cancel', value: false }] });
  return ok ? input.value : null;
}

// MARK: What a custom view gets

let callCounter = 0;
/**
 * The services handed to `tools/<id>.js`: `export default function (root, api) { … }`.
 * Everything registered through it is released when the page closes.
 */
export function makeApi(tool, files) {
  const cleanups = [];
  const running = new Set();
  const api = {
    tool,
    /** Files handed to this page (from search, Send To, File Explorer, or a drop on the page). */
    files: files || [],
    /** Runs one of the tool's actions. The promise has `.cancel()`; rejections carry `{ message, cancelled }`. */
    call(action, args = {}, { onProgress } = {}) {
      const call = `${tool.id}-${++callCounter}`;
      let off = null;
      if (onProgress) listen('call', (e) => { if (e.payload.call === call) onProgress(e.payload.fraction); }).then((un) => { off = un; });
      running.add(call);
      const promise = invoke('tool_call', { id: tool.id, action, args, call }).finally(() => { running.delete(call); off?.(); });
      promise.cancel = () => invoke('cancel', { id: call });
      promise.id = call;
      return promise;
    },
    /** Listens for the tool's own events (`ctx.emit(name, payload)`). Returns a remover. */
    on(name, handler) {
      let off = null, dead = false;
      listen('tool', (e) => { if (e.payload.tool === tool.id && e.payload.name === name) handler(e.payload.payload, e.payload.call); }).then((un) => { dead ? un() : (off = un); });
      const remove = () => { dead = true; off?.(); };
      cleanups.push(remove);
      return remove;
    },
    /** A remembered setting of this tool. */
    get: (key, fallback) => settings[`tool.${tool.id}.${key}`] ?? fallback,
    set: (key, value) => setSetting(`tool.${tool.id}.${key}`, value),
    /** Opens another tool with these files. */
    sendTo: (toolId, paths) => hooks.openTool(toolId, paths),
    /** Tells Ctrl+Z about files this view saved (`replaced`: the save can't be undone). */
    recordSave: (paths, replaced = false) => invoke('record_save', { paths: [].concat(paths), replaced }),
    /** Moves a result into the user's save folder, if one is set. Returns where it ended up. */
    place: (path) => invoke('place_result', { path }),
    /** Runs when the page closes. */
    onClose: (fn) => cleanups.push(fn),
    /** The main action, for Ctrl+Enter; and the cancel action, for Esc. */
    primary: null,
    escape: null,
    close() {
      for (const call of running) invoke('cancel', { id: call });
      for (const fn of cleanups.splice(0)) { try { fn(); } catch { /* a view's cleanup must not stop the next page */ } }
    },
  };
  return api;
}

// A package Toolshed downloads itself (FFmpeg). The download belongs to the app, not to the page
// that started it, so every control for the same package shows the one download that is running.
const downloads = new Map(); // package id → { call, fraction, watchers }

/** "Download FFmpeg", then a progress bar with Cancel, then `done()`. */
export function downloadControl(pkg, done, { accent = false } = {}) {
  const host = h('div.row.download', { style: { gap: '8px', flex: 'none' } });
  const size = formatBytes(pkg.downloadBytes);
  const idle = () => replace(host, button(`Download ${pkg.name}`, { accent, title: `${size}, from gyan.dev. Kept on this PC.`, onClick: start }));
  const running = (job) => {
    const bar = progressBar();
    bar.el.style.width = '96px';
    const label = h('span.num.dim', { style: { minWidth: '34px', textAlign: 'right' } });
    const watcher = {
      progress: (f) => { bar.set(f); label.textContent = `${Math.round(f * 100)}%`; },
      end: (ok) => { if (!host.isConnected) return; ok ? done?.() : idle(); },
    };
    watcher.progress(job.fraction);
    job.watchers.add(watcher);
    replace(host, bar.el, label, button('Cancel', { onClick: () => invoke('cancel', { id: job.call }) }));
  };
  const start = () => {
    const job = { call: `get-${pkg.id}-${Date.now()}`, fraction: 0, watchers: new Set() };
    downloads.set(pkg.id, job);
    let off = null;
    listen('call', (e) => {
      if (e.payload.call !== job.call) return;
      job.fraction = e.payload.fraction;
      for (const w of job.watchers) w.progress(job.fraction);
    }).then((un) => { off = un; });
    const end = (ok) => { downloads.delete(pkg.id); off?.(); for (const w of job.watchers) w.end(ok); };
    invoke('download_package', { id: pkg.id, call: job.call })
      .then(() => { toast(`${pkg.name} is ready.`, { kind: 'success' }); end(true); })
      .catch((e) => { if (!e?.cancelled) toast(e?.message || String(e), { kind: 'error', duration: 8000 }); end(false); });
    running(job);
  };
  downloads.has(pkg.id) ? running(downloads.get(pkg.id)) : idle();
  return host;
}

/** "This tool needs FFmpeg" with Download (or Install, for what winget carries) and Check Again. `missing` comes from `tool_ui`. */
export function missingBar(missing, recheck) {
  if (!missing?.length) return null;
  const names = missing.map((m) => m.name).join(' and ');
  const ours = missing.filter((m) => m.downloadBytes);
  const theirs = missing.filter((m) => !m.downloadBytes);
  const how = !theirs.length ? `It’s free. Toolshed downloads it once (${formatBytes(ours[0].downloadBytes)}) and keeps it on this PC.`
    : 'It’s free, and winget installs it in a minute or two.';
  return h('div.stack', infoBar('warning', `This tool needs ${names}.`, how,
    ours.map((m) => downloadControl(m, recheck, { accent: true })),
    theirs.map((m) => button(`Install ${m.name}`, { accent: true, onClick: () => invoke('install_package', { id: m.id }).catch((e) => toast(String(e), { kind: 'error' })) })),
    button('Check again', { icon: 'ui.refresh', onClick: recheck })),
    theirs.length ? h('div.caption.selectable', 'Or run it yourself: ', theirs.map((m) => m.command).join('  ·  ')) : null);
}
