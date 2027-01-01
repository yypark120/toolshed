// Startup apps. The page for LoginItemsTool (LoginItemsTool.swift).
import { h, replace, button, icon, fileIcon, setting, toggleSwitch, reveal, openUrl, infoBar, toast } from '../kit.js';
import { section, working, oops, ask, refreshButton } from './_system.js';

const SOURCES = { task: 'ui.clock', service: 'ui.settings' };

export default function loginItems(root, api) {
  const host = section(working('Reading what starts with Windows…'));
  root.append(host);
  let data = null, busy = '';
  const showOff = toggleSwitch(api.get('showOff', true), (on) => { api.set('showOff', on); paint(); showOff.input.focus(); });

  async function load() {
    try { data = await api.call('list'); } catch (e) { replace(host, infoBar('error', '', e.message, refreshButton(load))); return; }
    paint();
  }

  async function run(action, item, args, done) {
    busy = item.id;
    paint();
    try {
      data = await api.call(action, { id: item.id, ...args });
      toast(done, { kind: 'success' });
    } catch (e) { oops(e); data = await api.call('list').catch(() => data); }
    busy = '';
    paint(item.id);
  }

  function row(item) {
    const admin = item.needs_admin ? ' Windows will ask for administrator approval.' : '';
    const toggle = toggleSwitch(item.enabled, async (on) => {
      const yes = await ask(`Turn ${on ? 'on' : 'off'} ${item.name}?`,
        `${on ? 'It starts with Windows again.' : 'It stops starting with Windows. Nothing is deleted, and it keeps running until you close it or restart.'}${admin}`,
        on ? 'Turn on' : 'Turn off');
      if (!yes) { toggle.set(item.enabled); return; }
      run('set', item, { enabled: on }, `${item.name} is ${on ? 'on' : 'off'}.`);
    });
    toggle.input.disabled = !item.can_toggle || !!busy;
    toggle.input.dataset.key = item.id;
    toggle.input.setAttribute('aria-label', item.name);
    const remove = async () => {
      if (!await ask(`Remove ${item.name} from startup?`,
        `${item.source === 'folder' ? 'Its shortcut goes to the Recycle Bin.' : 'Its startup entry is deleted, and Toolshed keeps a copy of it.'} The program itself stays installed.${admin}`, 'Remove')) return;
      run('remove', item, {}, `Removed ${item.name} from startup.`);
    };
    const caption = [item.publisher, item.detail, item.running && item.enabled ? 'Running' : null, item.needs_admin && 'Needs administrator approval'].filter(Boolean).join(' · ');
    return h('div.setting.sys-row', { style: { opacity: busy === item.id ? 0.5 : 1 } }, fileIcon(item.path, SOURCES[item.source] || 'ui.app', { folders: false }),
      h('div.what', { title: item.command }, h('div', item.name), h('div.caption', caption)),
      h('div.row', { style: { gap: '4px' } },
        item.path && button('', { icon: 'ui.folder-open', subtle: true, title: 'Show in File Explorer', onClick: () => reveal(item.path) }),
        item.can_remove && button('', { icon: 'ui.trash', subtle: true, title: 'Remove from startup', disabled: !!busy, onClick: remove }),
        toggle.el));
  }

  function paint(focus) {
    const groups = data.groups.map((name) => {
      const list = data.items.filter((i) => i.scope === name && (showOff.input.checked || i.enabled));
      return list.length > 0 && [h('div.group-head', name), h('div.sys-list', list.map(row))];
    });
    const shown = data.items.some((i) => showOff.input.checked || i.enabled);
    replace(host,
      h('div.rows',
        setting({ title: 'Show items that are off', icon: 'ui.filter' }, showOff.el),
        setting({ title: 'Startup apps in Settings', caption: 'Windows’ own list, with how much each one slows sign-in.', icon: 'ui.startup' },
          button('Open in Settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:startupapps') }), refreshButton(load))),
      shown ? groups : h('div.note', 'Nothing starts with Windows.'));
    if (focus) host.querySelector(`[data-key="${CSS.escape(focus)}"]`)?.focus();
  }

  load();
}
