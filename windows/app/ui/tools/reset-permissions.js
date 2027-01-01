// Reset permissions. The page for ResetPermissionsTool (SystemTools.swift).
import { h, replace, button, setting, infoBar, openUrl, pickFiles, onDrop, toast } from '../kit.js';
import { section, working, oops, ask, refreshButton } from './_system.js';

const when = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
const STATES = { Allow: 'Allowed', Deny: 'Blocked', Prompt: 'Asks each time', Ask: 'Asks each time' };

export default function resetPermissions(root, api) {
  const host = section(working('Reading permissions…'));
  root.append(host);
  let data = null, chosen = '', capability = 'all';

  async function load(file) {
    try { data = await api.call('list', file ? { file } : {}); } catch (e) { replace(host, infoBar('error', '', e.message, refreshButton(() => load()))); return; }
    if (data.matched) { chosen = data.matched; capability = 'all'; }
    paint(file && data.note);
  }

  const app = () => data.apps.find((a) => a.key === chosen) || data.apps[0];

  async function reset() {
    const target = app();
    if (!target) return;
    const what = capability === 'all' ? 'all permissions' : `the ${target.grants.find((g) => g.capability === capability)?.label.toLowerCase()} permission`;
    if (!await ask(`Reset ${what} for ${target.name}?`,
      'Toolshed removes the choices Windows saved for this app, so the app starts fresh the next time it asks. Quit the app first.', 'Reset')) return;
    try {
      const done = await api.call('reset', { app: target.key, packaged: target.packaged, capability });
      toast(done.message, { kind: 'success' });
      capability = 'all';
      load();
    } catch (e) { oops(e); }
  }

  async function choose() {
    const [file] = await pickFiles({ multiple: false, accepts: ['exe', 'lnk'], title: 'Choose a program' });
    if (file) load(file);
  }

  function paint(note) {
    const current = app();
    if (current) chosen = current.key;
    const pickApp = h('select.input', { 'aria-label': 'App', style: { maxWidth: '280px' }, onchange: (e) => { chosen = e.target.value; capability = 'all'; paint(); } },
      data.apps.map((a) => h('option', { value: a.key, selected: a.key === chosen }, a.name)));
    const pickPermission = current && h('select.input', { 'aria-label': 'Permission', onchange: (e) => { capability = e.target.value; } },
      h('option', { value: 'all' }, 'All permissions'), current.grants.map((g) => h('option', { value: g.capability, selected: g.capability === capability }, g.label)));
    const grants = (current?.grants || []).map((g) => {
      const used = g.in_use ? 'In use now' : g.last_used ? `Last used ${when.format(g.last_used)}` : '';
      const settings = data.capabilities.find((c) => c.capability === g.capability);
      return setting({ title: g.label, caption: [STATES[g.state] || g.state, used].filter(Boolean).join(' · ') },
        button('Open in Settings', { icon: 'ui.open', onClick: () => openUrl(settings?.settings || 'ms-settings:privacy') }));
    });
    replace(host,
      note && h('div', { style: { marginBottom: '12px' } }, infoBar('info', '', note)),
      current ? h('div.rows',
        setting({ title: 'App', caption: current.path || (current.packaged ? 'Microsoft Store app' : ''), icon: 'ui.app' }, pickApp, button('Choose…', { onClick: choose })),
        setting({ title: 'Permission', icon: 'ui.shield' }, pickPermission, button('Reset', { accent: true, title: 'Ctrl+Enter', onClick: reset })))
        : infoBar('info', '', 'No app has asked for a permission yet.', refreshButton(() => load())),
      current && [h('div.group-head', h('span.grow', `What ${current.name} has now`), refreshButton(() => load())), h('div.rows', grants)],
      h('div.note.caption', 'Only permissions that Windows records per app are listed. Many desktop programs can use the camera and other devices without asking.'),
      h('div.row', button('Privacy and security settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:privacy') })));
  }

  api.primary = reset;
  const undrop = onDrop(root.closest('.page') || root, ([path]) => load(path));
  const dropped = api.files[0];
  load(dropped);
  return undrop;
}
