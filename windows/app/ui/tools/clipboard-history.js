// Clipboard history. The page for ClipboardHistoryTool (SystemTools.swift).
import { h, replace, button, icon, setting, toggleSwitch, invoke, openUrl, toast, css } from '../kit.js';
import { section, oops, ask } from './_system.js';

css(`
.clipboard-history-item { align-items: flex-start; gap: 12px; min-height: 52px; padding: 10px 12px 10px 16px; }
.clipboard-history-text { display: -webkit-box; -webkit-line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden; white-space: pre-wrap; overflow-wrap: anywhere; }
.clipboard-history-item > .what { min-width: 0; }
.clipboard-history-item .clipboard-history-pin { color: var(--warn); margin-top: 2px; }
`);

const relative = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto', style: 'short' });
function ago(time) {
  const seconds = (time - Date.now()) / 1000;
  const [unit, size] = Math.abs(seconds) < 60 ? ['second', 1] : Math.abs(seconds) < 3600 ? ['minute', 60] : Math.abs(seconds) < 86400 ? ['hour', 3600] : ['day', 86400];
  return relative.format(Math.round(seconds / size), unit);
}

export default async function clipboardHistory(root, api) {
  const host = section();
  root.append(host);
  const search = h('input.input', { type: 'search', placeholder: 'Search clipboard history', 'aria-label': 'Search clipboard history', style: { width: '100%' } });
  const list = h('div');
  const pause = toggleSwitch(false, (paused) => act('pause', { paused }));
  const clear = button('Clear', { icon: 'ui.trash', onClick: clearAll });
  let data = null, wanted = 0;

  const query = () => ({ search: search.value, limit: 150 });

  async function load() {
    const mine = ++wanted;
    try {
      const next = await api.call('list', query());
      if (mine === wanted) { data = next; paint(); }
    } catch (e) { oops(e); }
  }

  // Every change returns the new list, and the tray menu shows the same items.
  async function act(action, args = {}) {
    const mine = ++wanted;
    try {
      const next = await api.call(action, { ...query(), ...args });
      invoke('refresh_tray');
      if (mine === wanted) { data = next; paint(); }
    } catch (e) { oops(e); load(); }
  }

  async function clearAll() {
    if (!await ask('Clear clipboard history?', 'Every item that isn’t pinned is removed from Toolshed. This can’t be undone.', 'Clear')) return;
    act('clear');
  }

  function row(item) {
    const copy = button('', {
      icon: 'ui.copy', subtle: true, title: 'Copy', onClick: async () => { await act('copy', { id: item.id }); toast('Copied.', { kind: 'success', duration: 1500 }); },
    });
    return h('div.setting.clipboard-history-item', { 'data-id': item.id },
      item.pinned && h('span.clipboard-history-pin', { title: 'Pinned' }, icon('ui.pin', 16)),
      h('div.what', h('div.clipboard-history-text', item.text.slice(0, 600)),
        h('div.caption', ago(item.time), item.truncated ? ` · ${item.length.toLocaleString()} bytes` : '')),
      h('div.row', { style: { gap: '2px' } }, copy,
        button('', { icon: item.pinned ? 'ui.unpin' : 'ui.pin', subtle: true, title: item.pinned ? 'Unpin' : 'Pin', onClick: () => act('pin', { id: item.id }) }),
        button('', { icon: 'ui.close', subtle: true, title: 'Delete', onClick: () => act('delete', { id: item.id }) })));
  }

  function paint() {
    pause.set(data.paused);
    clear.disabled = !data.items.some((i) => !i.pinned) && !search.value;
    if (!data.items.length) {
      replace(list, h('div.note', search.value ? 'Nothing matches.' : data.paused ? 'Recording is paused.' : 'Nothing yet. Copy some text anywhere.'));
      return;
    }
    replace(list, h('div.sys-list', data.items.map(row)),
      data.matching > data.items.length && h('div.note', `Showing ${data.items.length} of ${data.matching}. Search to find older ones.`));
  }

  let typing = null;
  search.addEventListener('input', () => { clearTimeout(typing); typing = setTimeout(load, 120); });
  api.escape = () => { if (search.value) { search.value = ''; load(); } };
  replace(host,
    h('div.rows',
      h('div.setting', h('div.what', search), h('div.control', clear)),
      setting({ title: 'Pause recording', caption: 'Toolshed records text you copy while it’s running, kept only on this PC. Copies that password managers mark as private are skipped.', icon: 'ui.pause' }, pause.el),
      setting({ title: 'Windows clipboard history (Win+V)', caption: 'Windows keeps its own list of 25 items, including pictures. Restarting the PC clears the ones you haven’t pinned.', icon: 'ui.clipboard' },
        button('Open in Settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:clipboard') }))),
    h('div', { style: { marginTop: '12px' } }, list));
  await load();
  search.focus();
  api.on('changed', load);
  api.call('watch').catch(() => {});
}
