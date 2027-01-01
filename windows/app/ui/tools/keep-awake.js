// Keep awake: the PC and screen stay on for a while. The page for KeepAwakeTool (MacTools.swift).
import { h, replace, button, setting, toggleSwitch, invoke, openUrl } from '../kit.js';
import { section, oops } from './_system.js';

const clock = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });

export default async function keepAwake(root, api) {
  const host = section();
  root.append(host);
  let state = await api.call('status');
  let shown = '';

  async function run(action, args) {
    try {
      state = await api.call(action, args);
      invoke('refresh_tray');
      paint();
    } catch (e) { oops(e); }
  }

  const screen = toggleSwitch(api.get('display', true), (on) => {
    api.set('display', on);
    // A lock already running takes the new choice for the time it has left.
    if (state.on) run('start', { seconds: state.remaining || 0, display: on });
  });

  screen.input.dataset.key = 'screen';

  function paint() {
    const focused = document.activeElement?.dataset?.key;
    const until = state.on && (state.until ? `Until ${clock.format(state.until)} (${Math.max(1, Math.round(state.remaining / 60))} min left)` : 'Until you stop it or quit Toolshed');
    const choose = state.durations.map(({ label, seconds }) => {
      const el = button(label, { onClick: () => run('start', { seconds: seconds || 0, display: screen.input.checked }) });
      el.dataset.key = label;
      return el;
    });
    replace(host, h('div.rows',
      setting({ title: state.on ? 'Your PC is staying awake' : 'Normal sleep settings', caption: until || 'Windows sleeps as usual.', icon: state.on ? 'ui.flash' : 'ui.moon' },
        state.on && button('Stop', { accent: true, icon: 'ui.stop', onClick: () => run('stop') })),
      setting({ title: 'Keep awake for', caption: 'Lasts while Toolshed is running. Closing the lid still sleeps a laptop.', icon: 'ui.timer' }, choose),
      setting({ title: 'Keep the screen on too', caption: 'Off lets the screen turn off while the PC stays awake.', icon: 'ui.monitor' }, screen.el),
      setting({ title: 'Power and sleep settings', caption: 'The sleep times Windows uses the rest of the time.', icon: 'ui.power' },
        button('Open in Settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:powersleep') }))));
    if (focused) host.querySelector(`[data-key="${focused}"]`)?.focus();
    shown = JSON.stringify([state.on, state.until, state.remaining && Math.round(state.remaining / 60)]);
  }

  paint();
  // The tray menu can start or stop it too, and the time left counts down.
  const timer = setInterval(async () => {
    const next = await api.call('status').catch(() => null);
    if (!next) return;
    state = next;
    if (JSON.stringify([state.on, state.until, state.remaining && Math.round(state.remaining / 60)]) !== shown) paint();
  }, 3000);
  return () => clearInterval(timer);
}
