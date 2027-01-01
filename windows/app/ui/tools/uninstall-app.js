// Uninstall an app and what it leaves behind. The page for UninstallAppTool (SystemTools.swift).
import { h, replace, button, icon, fileIcon, setting, toggleSwitch, formatBytes, infoBar, openUrl, onDrop, toast, css } from '../kit.js';
import { section, working, oops, ask, refreshButton } from './_system.js';

css(`
.uninstall-app-leftover { gap: 12px; min-height: 48px; padding: 8px 16px; }
.uninstall-app-leftover input { width: 18px; height: 18px; margin: 0; accent-color: var(--accent); flex: none; }
.uninstall-app-leftover .what { min-width: 0; }
.uninstall-app-leftover .what > div { overflow-wrap: anywhere; }
`);

const KINDS = { folder: 'Folder', shortcut: 'Shortcut', registry: 'Settings in the registry (backed up first)' };

export default function uninstallApp(root, api) {
  const host = section(working('Listing installed apps…'));
  root.append(host);
  const search = h('input.input', { type: 'search', placeholder: 'Search installed apps', 'aria-label': 'Search installed apps', style: { width: '100%' } });
  const list = h('div');
  let apps = [], app = null, leftovers = [], installed = true, busy = '', message = null;
  const ticked = new Set();
  const quiet = toggleSwitch(false, () => {});

  async function load(file) {
    let found;
    try { found = await api.call('list', file ? { file } : {}); } catch (e) { replace(host, infoBar('error', '', e.message, refreshButton(() => load()))); return; }
    apps = found.apps;
    const match = found.matched && apps.find((a) => a.id === found.matched);
    if (match) return pick(match);
    if (file) toast('That file doesn’t belong to an app in this list.', { kind: 'warning' });
    showList();
  }

  function showList() {
    app = null;
    message = null;
    const settings = setting({ title: 'Installed apps in Settings', caption: 'Windows’ own list, including repair and move.', icon: 'ui.apps' },
      button('Open in Settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:appsfeatures') }), refreshButton(() => load()));
    replace(host, h('div.rows', h('div.setting', h('div.what', search)), settings), h('div', { style: { marginTop: '12px' } }, list));
    paintList();
    search.focus();
  }

  function paintList() {
    const words = search.value.toLowerCase();
    const shown = apps.filter((a) => !words || `${a.name} ${a.publisher}`.toLowerCase().includes(words));
    replace(list, h('div.sys-list', shown.slice(0, 300).map((a) => h('button.setting.go.sys-row.sys-pick', { type: 'button', onclick: () => pick(a) }, fileIcon(a.icon, 'ui.app', { folders: false }),
      h('div.what', h('div', a.name), h('div.caption', [a.publisher, a.version, a.store && 'Microsoft Store'].filter(Boolean).join(' · '))),
      a.size ? h('span.num.dim', formatBytes(a.size)) : null, h('span.chev', icon('ui.chevron-right', 12))))),
      !shown.length && h('div.note', 'No app matches.'));
  }

  async function pick(chosen) {
    app = chosen;
    leftovers = []; installed = true; message = null; busy = 'Looking for its files…';
    quiet.set(false);
    paintApp();
    await find();
  }

  async function find() {
    const wanted = app.id;
    try {
      const found = await api.call('leftovers', { id: wanted });
      if (app?.id !== wanted) return;
      leftovers = found.leftovers;
      installed = found.installed;
      ticked.clear();
      for (const l of leftovers) if (l.selected) ticked.add(l.path);
    } catch (e) { oops(e); }
    busy = '';
    paintApp();
  }

  async function uninstall() {
    const how = app.store ? 'The app and the data it keeps for your account are removed. This can’t be undone.'
      : `${quiet.input.checked ? 'Its uninstaller runs without asking questions.' : 'Its own uninstaller opens; follow what it says.'} This can’t be undone.`;
    if (!await ask(`Uninstall ${app.name}?`, `${how} Quit the app first.`, 'Uninstall')) return;
    busy = 'Uninstalling…'; message = null;
    paintApp();
    try {
      const result = await api.call('uninstall', { id: app.id, quiet: quiet.input.checked });
      // Files left this way aren't a save: Ctrl+Z mustn't reach past it to an older one.
      api.recordSave([], true);
      message = result.removed ? infoBar('success', '', `${result.name} is uninstalled.`)
        : infoBar('warning', '', 'It’s still listed as installed. The uninstaller may still be open, or it was cancelled.', button('Check again', { icon: 'ui.refresh', onClick: find }));
    } catch (e) { message = e.cancelled ? null : infoBar('error', '', e.message); }
    await find();
  }

  async function removeLeftovers() {
    const paths = leftovers.filter((l) => ticked.has(l.path)).map((l) => l.path);
    if (!paths.length) return;
    if (!await ask(`Remove ${paths.length === 1 ? 'this leftover' : `these ${paths.length} leftovers`}?`,
      'Files and folders go to the Recycle Bin. Registry settings are saved to a backup file, then deleted.', 'Move to Recycle Bin')) return;
    busy = 'Removing…';
    paintApp();
    try {
      const result = await api.call('remove_leftovers', { id: app.id, paths });
      api.recordSave([], true);
      message = infoBar(result.failed.length ? 'warning' : 'success', '', result.message);
    } catch (e) { message = infoBar('error', '', e.message); }
    await find();
  }

  function leftoverRow(item) {
    const box = h('input', { type: 'checkbox', checked: ticked.has(item.path), disabled: installed, onchange: (e) => { e.target.checked ? ticked.add(item.path) : ticked.delete(item.path); paintApp(item.path); } });
    box.dataset.key = item.path;
    return h('label.setting.uninstall-app-leftover', box,
      h('div.what', h('div', item.path), h('div.caption', KINDS[item.kind] || item.kind)),
      item.size ? h('span.num.dim', formatBytes(item.size)) : null);
  }

  function paintApp(focus) {
    const head = setting({ title: app.name, caption: [app.publisher, app.version, app.size ? formatBytes(app.size) : null, app.location].filter(Boolean).join(' · '), icon: 'ui.app' },
      button('Choose another', { disabled: !!busy, onClick: () => load() }),
      installed && button('Uninstall', { accent: true, icon: 'ui.trash', disabled: !!busy, onClick: uninstall }));
    const silent = installed && app.can_quiet && !app.store
      && setting({ title: 'Uninstall without questions', caption: 'Uses the quiet option the app’s uninstaller offers.', icon: 'ui.flash' }, quiet.el);
    replace(host,
      message && h('div', { style: { marginBottom: '12px' } }, message),
      h('div.rows', head, silent),
      busy && h('div', { style: { marginTop: '12px' } }, working(busy)),
      h('div.group-head', installed ? 'Files that may be left behind' : 'Left behind'),
      leftovers.length ? h('div.sys-list', leftovers.map(leftoverRow)) : !busy && h('div.note', 'No leftover files found.'),
      installed && leftovers.length > 0 && h('div.note.caption', 'Uninstall the app first. Then choose which of these to remove.'),
      !installed && leftovers.length > 0 && h('div.row', { style: { marginTop: '12px' } }, h('div.grow'),
        button('Move to Recycle Bin', { accent: true, icon: 'ui.trash', disabled: !!busy || !ticked.size, onClick: removeLeftovers })));
    if (focus) host.querySelector(`[data-key="${CSS.escape(focus)}"]`)?.focus();
  }

  search.addEventListener('input', paintList);
  api.escape = () => { if (app && !busy) showList(); else if (search.value) { search.value = ''; paintList(); } };
  const undrop = onDrop(root.closest('.page') || root, ([path]) => { if (!busy) load(path); });
  load(api.files[0]);
  return undrop;
}
