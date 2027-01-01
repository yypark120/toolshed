// Workspaces: one PDF, video or audio file, several edits, one Save. The Windows pages for
// WorkspaceView.swift; the session (versions, undo, Save) is app/src/workspace.rs.
//
// A tool inside a workspace gets `api.workspace`:
//   file                    the version being edited, which is also `api.files[0]`
//   run(job, files, opts)   run_files for the working copy (the standard page uses it)
//   preview()               the working copy, shown the way a standard page shows its file
// and its `api.place(path)`, which custom pages already call with what they saved, hands the file
// to the session: one of the workspace's own kind is the next version, anything else is saved
// beside the original or in the default save folder.
import { h, icon, replace, button, invoke, listen, onDrop, pickFiles, confirmDialog, toast, announce, infoBar, missingBar, mediaPreview, makeApi, reveal, baseName } from './kit.js';

const KINDS = {
  pdf: {
    title: 'PDF', glyph: 'doc.richtext', summary: 'Reorder, sign, fill, redact and more', drop: 'Drop a PDF here',
    extensions: ['pdf'],
    tools: ['organize-pdf', 'delete-pages', 'extract-pages', 'split-pdf', 'merge-pdfs', 'sign-pdf', 'fill-forms', 'redact-pdf', 'crop-pdf', 'page-numbers', 'watermark-pdf', 'ocr-pdf', 'compress-pdf', 'add-password', 'remove-password', 'pdf-to-images', 'extract-text', 'pdf-to-csv', 'compare-pdfs'],
  },
  video: {
    title: 'Video', glyph: 'film', summary: 'Trim, crop, speed up, subtitle and more', drop: 'Drop a video here',
    extensions: ['mp4', 'mov', 'm4v', 'mkv', 'webm', 'avi', 'wmv', 'flv', 'mpg', 'mpeg', 'ts', 'mts', 'm2ts', '3gp', 'ogv'],
    tools: ['trim-video', 'split-media', 'merge-videos', 'crop-rotate-video', 'resize-video', 'change-speed', 'reverse-video', 'stabilize-video', 'mute-video', 'replace-audio', 'clean-audio', 'even-loudness', 'add-subtitles', 'transcribe', 'compress-video', 'convert-video', 'extract-audio', 'convert-audio', 'extract-frames', 'video-to-gif', 'bpm-finder', 'audio-quality', 'media-info'],
  },
  audio: {
    title: 'Audio', glyph: 'waveform', summary: 'Trim, clean up, level and join', drop: 'Drop an audio file here',
    extensions: ['mp3', 'm4a', 'wav', 'flac', 'aac', 'ogg', 'opus', 'aiff', 'aif', 'wma', 'caf', 'm4b', 'oga'],
    tools: ['trim-audio', 'split-media', 'loop-chopper', 'merge-audio', 'clean-audio', 'even-loudness', 'tempo-pitch', 'bpm-finder', 'audio-quality', 'audio-tags', 'transcribe', 'convert-audio', 'media-info'],
  },
};

/** A tool's name in the strip, where the workspace already says what kind of file it is. */
const SHORT = {
  'organize-pdf': 'Organize', 'delete-pages': 'Delete', 'extract-pages': 'Extract', 'split-pdf': 'Split', 'merge-pdfs': 'Merge', 'sign-pdf': 'Sign', 'fill-forms': 'Forms', 'redact-pdf': 'Redact', 'crop-pdf': 'Crop', 'page-numbers': 'Numbers', 'watermark-pdf': 'Watermark', 'ocr-pdf': 'OCR', 'compress-pdf': 'Compress', 'add-password': 'Password', 'remove-password': 'Unlock', 'pdf-to-images': 'Images', 'extract-text': 'Text', 'pdf-to-csv': 'Tables', 'compare-pdfs': 'Compare',
  'trim-video': 'Trim', 'split-media': 'Split', 'merge-videos': 'Merge', 'crop-rotate-video': 'Crop', 'resize-video': 'Resize', 'change-speed': 'Speed', 'reverse-video': 'Reverse', 'stabilize-video': 'Stabilize', 'mute-video': 'Mute', 'replace-audio': 'Soundtrack', 'clean-audio': 'Clean up', 'even-loudness': 'Loudness', 'add-subtitles': 'Subtitles', transcribe: 'Transcribe', 'compress-video': 'Compress', 'convert-video': 'Convert', 'extract-audio': 'Audio', 'extract-frames': 'Frames', 'video-to-gif': 'GIF', 'bpm-finder': 'BPM', 'audio-quality': 'Quality', 'media-info': 'Info',
  'trim-audio': 'Trim', 'loop-chopper': 'Loops', 'merge-audio': 'Merge', 'tempo-pitch': 'Tempo', 'audio-tags': 'Tags', 'convert-audio': 'Convert',
};
const shortName = (kind, tool) => (kind === 'video' && tool.id === 'convert-audio' ? 'To audio' : SHORT[tool.id] || tool.name);

/** Tools whose own page takes a second file. */
const SEVERAL = new Set(['compare-pdfs', 'merge-audio']);

const PRIVACY = 'Edits happen on a copy. Your original stays as it is.';

// What is remembered while the app runs, per workspace.
const picked = {}; // the tool chosen in the strip
const notes = {}; // what to say under the strip: { saved } or { applied }

export const nav = [{ label: 'Workspaces', glyph: 'rectangle.3.group', route: { kind: 'workspaces' } }];
export const owns = (route) => route.kind === 'workspaces' || route.kind === 'workspace';
export const title = (route) => (route.kind === 'workspace' && KINDS[route.id] ? `${KINDS[route.id].title} workspace` : 'Workspaces');

export function page(route, shell, files) {
  if (route.kind === 'workspace' && KINDS[route.id]) return workspacePage(route.id, shell, files);
  return overview(shell);
}

// MARK: The cards, on the home page and on the Workspaces page

const available = (shell, kind) => KINDS[kind].tools.map((id) => shell.byId.get(id)).filter((t) => t?.built);

function card(shell, kind, listed) {
  const info = KINDS[kind];
  const caption = h('div.caption.ws-card-caption', info.summary);
  const go = () => shell.navigate({ kind: 'workspace', id: kind }, { motion: 'forward' });
  const el = h(`div.setting.go.ws-card${listed ? '.listed' : ''}`, {
    role: 'button', tabIndex: 0, 'aria-label': `${info.title} workspace`, onclick: go,
  },
  h('div.ws-card-head', icon(info.glyph, 24), h('div.what', h('div.strong', info.title), caption), !listed && h('span.chev', icon('ui.chevron-right', 12))),
  listed && h('ul.ws-list', available(shell, kind).map((tool) => h('li', icon(tool.symbol, 16), tool.name))));
  // The file it has open, if any, in place of the summary.
  invoke('workspace_state', { kind }).then((session) => {
    if (!session) return;
    caption.textContent = `${session.name}${session.unsaved ? ' (edited)' : ''}`;
    caption.title = session.original;
  }).catch(() => {});
  // A file dropped on a card opens in that workspace.
  onDrop(el, async (paths) => { if (await openFile(kind, paths)) go(); });
  return el;
}

const cards = (shell, listed) => h(`div.ws-cards${listed ? '.listed' : ''}`, Object.keys(KINDS).map((kind) => card(shell, kind, listed)));

export function home(shell) {
  return [
    h('div.group-head', h('span.grow', 'Workspaces'), button('Show all', { subtle: true, small: true, title: 'Open the Workspaces page', onClick: () => shell.navigate({ kind: 'workspaces' }, { motion: 'forward' }) })),
    cards(shell, false),
  ];
}

function overview(shell) {
  return shell.pageShell('Workspaces', `Open one file and make several edits before saving it. ${PRIVACY}`, cards(shell, true));
}

// MARK: Opening

/** Opens the first file of the right kind, asking first if that would throw away unsaved edits. */
async function openFile(kind, paths) {
  const info = KINDS[kind];
  const path = paths.find((p) => info.extensions.includes(p.split('.').pop().toLowerCase())) ?? paths[0];
  if (!path) return false;
  try {
    let result = await invoke('workspace_open', { kind, path, discard: false });
    if (result.confirm) {
      if (!await confirmDiscard(result.confirm)) return false;
      result = await invoke('workspace_open', { kind, path, discard: true });
    }
    delete notes[kind];
    return true;
  } catch (e) {
    toast(String(e), { kind: 'warning' });
    return false;
  }
}

const confirmDiscard = (name) => confirmDialog({ title: `Discard your edits to “${name}”?`, body: 'They haven’t been saved. The original file is unchanged.', confirm: 'Discard' });

// Quitting with unsaved edits: the app holds off and asks the page to put the question.
let asking = false;
listen('workspace-quit', async (e) => {
  if (asking) return;
  asking = true;
  const quit = await confirmDialog({ title: 'Quit and discard unsaved edits?', body: `Not saved: ${e.payload.join(', ')}. The original files are unchanged.`, confirm: 'Quit' });
  asking = false;
  if (quit) invoke('workspace_quit');
});

// MARK: One workspace

const inTextField = (el) => el && (el.tagName === 'TEXTAREA' || el.isContentEditable || (el.tagName === 'INPUT' && !['checkbox', 'radio', 'range', 'button', 'color'].includes(el.type)));

function workspacePage(kind, shell, files) {
  const info = KINDS[kind];
  const tools = available(shell, kind);
  let session = null;
  let tool = tools.find((t) => t.id === picked[kind]) ?? tools[0];
  let api = null; // the services of the tool on show
  let mounted = ''; // which tool and version it was made for
  let turn = 0;
  let busy = false; // a file tool is running
  let alive = true;

  const crumb = h('span.clip');
  const sub = h('div.page-sub');
  const actions = h('div.ws-actions');
  const undo = button('Undo', { icon: 'ui.undo', title: 'Undo the last edit (Ctrl+Z)', onClick: () => step(false) });
  const redo = button('Redo', { icon: 'ui.rotate-right', title: 'Redo the edit (Ctrl+Y)', onClick: () => step(true) });
  const closer = button('Close file', { icon: 'ui.close', title: 'Close this file', onClick: () => closeFile() });
  const saver = button('Save', { icon: 'ui.save', title: 'Save the edited file next to the original (Ctrl+S)', onClick: () => save() });
  const strip = h('div.ws-strip', { role: 'tablist', 'aria-label': `${info.title} tools` });
  const status = h('div');
  const host = h('div.ws-host', { role: 'tabpanel', id: 'ws-panel' });
  const el = h('div.page.ws',
    h('div.page-head', h('h1.crumbs', h('a', { role: 'link', tabIndex: 0, onclick: () => overviewPage(), onkeydown: (e) => { if (e.key === 'Enter') overviewPage(); } }, 'Workspaces'), icon('ui.chevron-right', 16), crumb), actions),
    sub, strip, status, host);
  const overviewPage = () => shell.navigate({ kind: 'workspaces' }, { motion: 'backward' });

  // MARK: The strip

  const tabs = tools.map((item) => h('button.ws-tab', {
    type: 'button', role: 'tab', 'data-tool': item.id, 'aria-controls': 'ws-panel', 'aria-label': item.name, title: `${item.name}: ${item.summary}`,
    onclick: () => choose(item),
  }, icon(item.symbol, 20), h('span', shortName(kind, item))));
  replace(strip, tabs);

  function paintStrip() {
    for (const tab of tabs) {
      const on = tab.dataset.tool === tool?.id;
      tab.classList.toggle('on', on);
      tab.setAttribute('aria-selected', String(on));
      tab.tabIndex = on ? 0 : -1; // one Tab stop; arrows move inside
    }
  }

  // Arrows move along the strip and between its rows; Enter or Space picks.
  strip.addEventListener('keydown', (e) => {
    const at = tabs.indexOf(e.target);
    if (at < 0 || e.ctrlKey || e.altKey) return;
    let to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[e.key];
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      const down = e.key === 'ArrowDown';
      const { offsetTop: top, offsetLeft: left } = tabs[at];
      const rows = tabs.filter((t) => (down ? t.offsetTop > top : t.offsetTop < top));
      const row = (down ? rows[0] : rows[rows.length - 1])?.offsetTop;
      const nearest = rows.filter((t) => t.offsetTop === row).sort((a, b) => Math.abs(a.offsetLeft - left) - Math.abs(b.offsetLeft - left))[0];
      to = nearest ? tabs.indexOf(nearest) : at;
    }
    if (to === undefined) return;
    e.preventDefault();
    tabs[(to + tabs.length) % tabs.length].focus();
  });

  function choose(item) {
    if (tool === item) return;
    tool = item;
    picked[kind] = item.id;
    paintStrip();
    mount();
  }

  // MARK: Painting

  function paint() {
    const name = session?.name;
    crumb.textContent = name ?? `${info.title} workspace`;
    crumb.title = session?.original ?? '';
    sub.textContent = session ? `${info.title} workspace${session.unsaved ? ' — Edited' : ''}` : info.summary;
    document.title = `${name ?? `${info.title} workspace`}${session?.unsaved ? ' (edited)' : ''} – Toolshed`;
    replace(actions, session ? [undo, redo, closer, saver] : null);
    undo.disabled = busy || !session?.canUndo;
    redo.disabled = busy || !session?.canRedo;
    closer.disabled = busy;
    saver.disabled = busy || !session?.unsaved;
    paintStrip();
    paintStatus();
  }

  function paintStatus() {
    const note = notes[kind];
    replace(status,
      note?.saved && infoBar('success', '', `Saved ${baseName(note.saved)}.`, button('Show in File Explorer', { onClick: () => reveal(note.saved) })),
      note?.applied && h('div.caption.ws-note', 'Applied to the working copy. Save keeps it; Ctrl+Z takes it back.'),
      note?.error && infoBar('error', '', note.error));
  }

  function say(note) {
    notes[kind] = note;
    paintStatus();
    if (note?.saved) announce(`Saved ${baseName(note.saved)}.`);
    else if (note?.applied) announce('Applied to the working copy.');
  }

  // MARK: The tool

  function release() {
    turn++;
    api?.close();
    api = null;
    mounted = '';
  }

  /** Puts the chosen tool on the page, started on the version being edited. */
  function mount() {
    if (!session) { release(); empty(); return; }
    const key = `${tool.id}|${session.serial}|${session.file}|${session.edits}`;
    if (key === mounted) return;
    release();
    mounted = key;
    load(tool, session, turn);
  }

  async function load(item, at, mine) {
    const root = h('div.col', { style: { gap: '12px' } });
    const toolHost = h('div.page.ws-tool', h('div.group-head', item.name), h('div.caption.ws-summary', item.summary));
    replace(host, toolHost);
    host.setAttribute('aria-label', item.name);
    let described;
    try { described = await invoke('tool_ui', { id: item.id }); } catch (e) { toolHost.append(infoBar('error', '', String(e))); return; }
    if (mine !== turn) return;
    const { ui, missing } = described;
    const made = (api = makeApi(item, [at.file]));
    attach(made, item, at);
    toolHost.append(h('div', missingBar(missing, () => { mounted = ''; mount(); })), root);
    try {
      if (ui.kind === 'custom' || ui.view === true || shell.ownView.has(item.id)) {
        const module = await import(`./tools/${ui.kind === 'custom' ? ui.view : item.id}.js`);
        if (mine !== turn) return;
        const cleanup = await module.default(root, made, ui);
        if (typeof cleanup === 'function') made.onClose(cleanup);
      } else {
        (await import(ui.kind === 'files' ? './files-tool.js' : './text-tool.js')).default(root, made, ui);
      }
    } catch (e) {
      console.error(e);
      replace(root, infoBar('error', 'This tool couldn’t be shown.', e?.message || String(e)));
    }
    if (mine !== turn) { made.close(); return; }
    // A file dropped on a tool opens in the workspace. A tool that takes several takes it itself.
    if (ui.mode !== 'combine' && !SEVERAL.has(item.id)) made.onClose(onDrop(toolHost, open));
  }

  /** The workspace's side of a tool's services. */
  function attach(made, item, at) {
    const taken = new Set();
    /** Hands a saved file to the session. Resolves to where it is afterwards. */
    const take = async (path) => {
      const result = await invoke('workspace_take', { kind, serial: at.serial, path });
      taken.add(result.path);
      if (result.applied) {
        // After the page that saved it has finished with its result.
        setTimeout(() => applied(), 0);
      } else if (result.saved) say({ saved: result.saved });
      return result.path;
    };
    made.place = take;
    made.recordSave = (paths, replaced = false) => {
      if (replaced) return invoke('record_save', { paths: [].concat(paths), replaced });
      for (const path of [].concat(paths)) if (!taken.has(path)) take(path).catch((e) => say({ error: String(e) }));
    };
    made.workspace = {
      kind,
      file: at.file,
      name: at.name,
      preview() {
        // Media Info has a player of its own.
        if (item.id === 'media-info') return null;
        return h('div.preview', h('div.row', h('span.strong', at.edits ? 'Working copy' : 'Original'), h('span.clip.dim.grow', at.name)),
          mediaPreview(at.file, kind === 'audio' ? {} : { height: kind === 'pdf' ? 460 : 300 }));
      },
      async run(job, inputs, opts) {
        busy = true;
        say(null);
        paint();
        let result = {};
        try {
          result = await invoke('workspace_run', { kind, serial: at.serial, job, id: item.id, files: inputs, opts });
        } catch (e) {
          say({ error: String(e) });
        }
        busy = false;
        if (!alive) return;
        if (result.applied) return applied();
        if (result.saved) say({ saved: result.saved });
        paint();
      },
    };
  }

  /** The session has a new version: show it, and start the tool on it. */
  async function applied() {
    if (!alive) return;
    const focused = host.contains(document.activeElement);
    session = await invoke('workspace_state', { kind });
    if (!alive) return;
    say({ applied: true });
    paint();
    mount();
    // The control that was pressed is gone with the old version: stay in the workspace.
    if (focused) tabs.find((t) => t.tabIndex === 0)?.focus({ preventScroll: true });
  }

  // MARK: Edits

  async function step(again) {
    if (busy || !session || !(again ? session.canRedo : session.canUndo)) return;
    const next = await invoke('workspace_step', { kind, redo: again });
    if (!alive || !next) return;
    session = next;
    say(null);
    paint();
    mount();
    announce(`${again ? 'Redone' : 'Undone'}. ${next.edits} ${next.edits === 1 ? 'edit' : 'edits'} applied.`);
    if (document.activeElement === document.body) (again ? undo : redo).focus();
  }

  async function save() {
    if (busy || !session?.unsaved) return;
    try {
      const result = await invoke('workspace_save', { kind });
      if (!alive) return;
      session = result.session;
      say({ saved: result.path });
    } catch (e) {
      say({ error: String(e) });
    }
    paint();
  }

  async function closeFile() {
    if (busy) return;
    let result = await invoke('workspace_close', { kind, discard: false });
    if (result.confirm) {
      if (!await confirmDiscard(result.confirm)) return;
      result = await invoke('workspace_close', { kind, discard: true });
    }
    delete notes[kind];
    if (!alive) return;
    session = null;
    paint();
    mount();
    host.querySelector('button')?.focus();
  }

  // MARK: The file

  const choosing = async () => { const paths = await pickFiles({ multiple: false, accepts: info.extensions }); if (paths.length) open(paths); };

  function empty() {
    replace(host, h('section.drop.ws-empty', h('div.big', icon(tool?.symbol ?? info.glyph, 36)), h('div.subtitle', { style: { fontSize: '16px' } }, info.drop),
      tool && h('div', tool.summary), h('div.caption', PRIVACY), button('Choose file…', { accent: true, title: 'Ctrl+O', onClick: choosing })));
  }

  async function open(paths) {
    if (busy) { toast('Cancel the job that’s running first.', { kind: 'warning' }); return; }
    if (!await openFile(kind, paths) || !alive) return;
    session = await invoke('workspace_state', { kind });
    if (!alive) return;
    paint();
    mount();
  }

  // MARK: Keys

  // Ahead of the app's own handler (capture), so Ctrl+Z here is about this file's edits only.
  function keys(e) {
    if (document.querySelector('.scrim, .menu')) return;
    const mod = e.ctrlKey && !e.altKey;
    const key = e.key.toLowerCase();
    const mine = () => { e.preventDefault(); e.stopImmediatePropagation(); };
    if (mod && key === 'o') { mine(); choosing(); }
    else if (mod && key === 's') { mine(); save(); }
    else if (mod && (key === 'z' || key === 'y') && session && !inTextField(e.target)) { mine(); step(key === 'y' || e.shiftKey); }
    else if (mod && e.key === 'Enter' && api?.primary) { mine(); api.primary(); }
  }
  function escape(e) { if (e.key === 'Escape' && !e.defaultPrevented) api?.escape?.(); }
  window.addEventListener('keydown', keys, true);
  window.addEventListener('keydown', escape);
  const offDrop = onDrop(el, open);

  async function start() {
    session = await invoke('workspace_state', { kind });
    if (!alive) return;
    // What is already open shows first, so a question about replacing it is asked over it.
    paint();
    mount();
    if (files.length) open(files);
  }
  paintStrip();
  start();

  return {
    el,
    close() {
      alive = false;
      release();
      offDrop();
      window.removeEventListener('keydown', keys, true);
      window.removeEventListener('keydown', escape);
    },
  };
}
