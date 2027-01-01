// Hidden settings. The page for HiddenSettingsTool (SystemTools.swift).
import { h, replace, button, setting, toggleSwitch, infoBar, openUrl, pickFolder, toast } from '../kit.js';
import { section, working, oops, ask } from './_system.js';

export default async function hiddenSettings(root, api) {
  const host = section(working('Reading settings…'));
  root.append(host);
  let state = await api.call('list');
  let restart = false;

  function paint(focus) {
    const groups = [...new Set(state.settings.map((s) => s.group))];
    const cards = groups.flatMap((name) => [
      h('div.group-head', name),
      h('div.rows', state.settings.filter((s) => s.group === name).map(row)),
    ]);
    const folder = state.screenshot_folder;
    replace(host,
      restart && infoBar('info', '', 'Restart File Explorer to apply the change.', button('Restart File Explorer', { icon: 'ui.refresh', onClick: restartExplorer })),
      h('div.note', state.note),
      cards,
      h('div.group-head', 'Screenshot location'),
      h('div.rows', setting({ title: 'Where screenshots are saved', caption: folder ? `${folder}${state.screenshot_folder_is_default ? ' (default)' : ''}` : 'Default', icon: 'ui.camera' },
        button('Change…', { onClick: changeFolder }),
        button('Reset', { disabled: state.screenshot_folder_is_default, onClick: resetFolder }))),
      h('div.row', { style: { marginTop: '12px' } },
        button('File Explorer and developer settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:developers') }),
        button('Taskbar settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:taskbar') })));
    if (focus) host.querySelector(`[data-key="${focus}"]`)?.focus();
  }

  function row(item) {
    const toggle = toggleSwitch(item.on, async (on) => {
      const extra = item.admin ? ' Windows will ask for administrator approval.' : '';
      const later = item.needs === 'explorer' ? ' It shows after File Explorer restarts.' : item.needs === 'sign-out' ? ' It applies after you sign out.' : '';
      if (!await ask(`Turn ${on ? 'on' : 'off'} “${item.title}”?`, `Toolshed changes one Windows setting.${later}${extra} You can switch it back here.`, on ? 'Turn on' : 'Turn off')) {
        toggle.set(item.on);
        return;
      }
      try {
        state = await api.call('set', { id: item.id, on });
        if (state.needs === 'explorer') restart = true;
        else if (state.needs === 'sign-out') toast('Applies after you sign out.');
      } catch (e) { oops(e); state = await api.call('list').catch(() => state); }
      paint(item.id);
    });
    toggle.input.dataset.key = item.id;
    toggle.input.setAttribute('aria-label', item.title);
    const caption = [item.admin && 'Needs administrator approval', item.needs === 'explorer' && 'Restarts File Explorer', item.needs === 'sign-out' && 'After you sign out'].filter(Boolean).join(' · ');
    return setting({ title: item.title, caption }, toggle.el);
  }

  async function restartExplorer() {
    if (!await ask('Restart File Explorer?', 'Open File Explorer windows close, and the taskbar disappears for a moment.', 'Restart')) return;
    try { await api.call('restart_explorer'); restart = false; paint(); } catch (e) { oops(e); }
  }

  async function changeFolder() {
    const folder = await pickFolder('Save screenshots in');
    if (!folder) return;
    if (!await ask('Save screenshots here?', `New screenshots will go to ${folder}. Existing ones stay where they are.`, 'Change')) return;
    try { state = await api.call('set_screenshot_folder', { folder }); paint(); } catch (e) { oops(e); }
  }

  async function resetFolder() {
    if (!await ask('Use the default screenshot folder?', 'New screenshots go back to the Windows default. Existing ones stay where they are.', 'Reset')) return;
    try { state = await api.call('reset_screenshot_folder'); paint(); } catch (e) { oops(e); }
  }

  paint();
}
