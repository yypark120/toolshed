// Updates: the row in Setup and the notice when a newer version is out. The work is in
// app/src/update.rs; the update itself is the installer from the GitHub release.
import { h, button, invoke, listen, toast, dialog, confirmDialog, progressBar, settings, setSetting, toggleSwitch, icon } from './kit.js';

async function install(update) {
  const call = `update-${Date.now()}`;
  const bar = progressBar();
  const off = await listen('call', (e) => { if (e.payload.call === call) bar.set(e.payload.fraction); });
  // The installer closes Toolshed when the download ends, so this dialog has nothing to confirm.
  dialog({ title: `Updating to Toolshed ${update.version}`, body: h('div.col', { style: { gap: '12px' } }, h('div', 'Toolshed closes and opens again when the download is done.'), bar.el), buttons: [{ label: 'Hide', value: false }] });
  try { await invoke('install_update', { call }); } catch (e) { toast(String(e), { kind: 'error', duration: 9000 }); } finally { off(); }
}

/** Asks before updating. `update` is what `check_update` returned. */
export async function offer(update) {
  if (!update.canInstall) {
    toast(`Toolshed ${update.version} is out. This copy wasn't installed with the installer, so get the new one from the download page.`, { duration: 9000, action: { label: 'Download page', onClick: () => invoke('open_url', { url: 'https://github.com/yypark120/toolshed/releases' }) } });
    return;
  }
  const notes = (update.notes || '').trim();
  const body = h('div.col', { style: { gap: '8px' } }, h('div', `You have ${update.current}.`), notes && h('div.caption.selectable', { style: { whiteSpace: 'pre-wrap', maxHeight: '220px', overflowY: 'auto' } }, notes));
  if (await confirmDialog({ title: `Toolshed ${update.version} is available`, body, confirm: 'Update and restart', cancel: 'Later' })) install(update);
}

/** The two rows for Setup: check now, and whether to check by itself. */
export function setupRows(version) {
  const status = h('span.dim', { role: 'status' });
  const check = button('Check for updates', {
    onClick: async () => {
      check.disabled = true;
      status.textContent = 'Checking…';
      try {
        const update = await invoke('check_update');
        status.textContent = update ? `Version ${update.version} is available.` : 'Toolshed is up to date.';
        if (update) offer(update);
      } catch (e) {
        status.textContent = '';
        toast(String(e), { kind: 'error', duration: 8000 });
      } finally { check.disabled = false; }
    },
  });
  return [
    h('div.setting', icon('ui.refresh', 20), h('div.what', h('div', 'Updates'), h('div.caption', `You have version ${version}.`)), h('div.control', status, check)),
    h('div.setting', icon('ui.info', 20), h('div.what', h('div', 'Check for updates automatically'), h('div.caption', 'Once a day, Toolshed asks GitHub for the newest version number. Nothing about you or your files is sent.')),
      h('div.control', toggleSwitch(settings.autoUpdateCheck !== false, (on) => setSetting('autoUpdateCheck', on)).el)),
  ];
}

/** The automatic check found something: say so once, without interrupting. */
export function watch() {
  listen('update', (e) => toast(`Toolshed ${e.payload.version} is available.`, { duration: 12000, action: { label: 'Update…', onClick: () => offer(e.payload) } }));
}
