// Wi-Fi password and QR code. The page for WifiPasswordTool (SystemTools.swift).
import { h, replace, button, setting, valueRow, infoBar, openUrl, css } from '../kit.js';
import { section, working, refreshButton } from './_system.js';

css(`
.wifi-password-qr { width: 184px; height: 184px; padding: 10px; background: #fff; border-radius: var(--radius); image-rendering: pixelated; flex: none; }
.wifi-password-result { display: flex; flex-wrap: wrap; gap: 24px; align-items: center; margin-top: 12px; }
.wifi-password-result > .wifi-password-values { flex: 1; min-width: 260px; }
`);

export default function wifiPassword(root, api) {
  const host = section(working('Reading saved networks…'));
  root.append(host);
  const note = h('div', { style: { marginTop: '12px' } });
  const result = h('div');

  async function load() {
    let list;
    try { list = await api.call('list'); } catch (e) { replace(host, infoBar('error', '', e.message, refreshButton(load))); return; }
    replace(note); replace(result);
    const settings = setting({ title: 'Manage Wi-Fi networks', caption: 'Forget a network or change how it connects.', icon: 'ui.settings' },
      button('Open in Settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:network-wifisettings') }));
    if (!list.networks.length) {
      replace(host, infoBar('info', '', list.note, refreshButton(load)), h('div.rows', { style: { marginTop: '12px' } }, settings));
      return;
    }
    const pick = h('select.input', { 'aria-label': 'Network', onchange: () => { replace(note); replace(result); } },
      list.networks.map((n) => h('option', { value: n }, n === list.connected ? `${n} (connected)` : n)));
    const show = button('Show password', { accent: true, title: 'Ctrl+Enter', onClick: () => reveal(pick.value) });
    replace(host,
      h('div.rows',
        setting({ title: 'Network', caption: 'Networks saved on this PC.', icon: 'ui.wifi' }, pick, show),
        settings),
      note, result);
    api.primary = () => reveal(pick.value);
  }

  async function reveal(name) {
    replace(note); replace(result);
    let found;
    try { found = await api.call('reveal', { name }); } catch (e) { replace(note, infoBar('error', '', e.message)); return; }
    replace(result, h('div.card.wifi-password-result',
      h('img.wifi-password-qr', { src: `data:image/png;base64,${found.qr_png}`, alt: `QR code for joining ${found.name}` }),
      h('div.wifi-password-values',
        valueRow('Network', found.ssid),
        found.open ? valueRow('Password', 'None (open network)') : valueRow('Password', found.password, { secret: true }),
        h('div.dim', { style: { marginTop: '8px' } }, 'Guests can scan the code with their phone camera to join.'))));
  }

  load();
}
