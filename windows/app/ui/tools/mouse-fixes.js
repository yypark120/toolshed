// Mouse fixes: wheel direction and pointer acceleration. The page for MouseFixesTool (SystemTools.swift).
import { h, replace, button, setting, toggleSwitch, infoBar, openUrl } from '../kit.js';
import { section, oops, ask } from './_system.js';

export default async function mouseFixes(root, api) {
  const host = section();
  root.append(host);
  let state = await api.call('status');

  async function change(action, args, toggle) {
    try { state = await api.call(action, args); } catch (e) { oops(e); }
    paint();
    host.querySelector(`[data-key="${toggle}"]`)?.focus();
  }

  function switchFor(key, on, onChange) {
    const toggle = toggleSwitch(on, onChange);
    toggle.input.dataset.key = key;
    return toggle;
  }

  function paint() {
    const reverse = switchFor('reverse', state.reverse, (on) => change('set_reverse', { on }, 'reverse'));
    const flat = switchFor('flat', state.acceleration_off, async (off) => {
      const yes = await ask(off ? 'Turn off mouse acceleration?' : 'Turn mouse acceleration back on?',
        off ? 'This turns off the Windows setting “Enhance pointer precision” for your account, right away.'
          : 'This turns the Windows setting “Enhance pointer precision” back on for your account, right away.',
        off ? 'Turn off' : 'Turn on');
      if (!yes) { flat.set(state.acceleration_off); return; }
      change('set_acceleration_off', { off }, 'flat');
    });
    replace(host,
      state.reverse && !state.reversing && infoBar('warning', '', 'Reverse scrolling is on but isn’t running. Turn it off and on again.'),
      h('div.group-head', 'Scrolling'),
      h('div.rows',
        setting({ title: 'Reverse the mouse wheel', caption: 'The touchpad stays as it is. Works while Toolshed is running, including in the background.', icon: 'ui.mouse' }, reverse.el),
        setting({ title: 'Touchpad scrolling direction', caption: 'Windows has its own switch for the touchpad.', icon: 'ui.cursor' },
          button('Open in Settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:devices-touchpad') }))),
      h('div.group-head', 'Pointer'),
      h('div.rows',
        setting({ title: 'Turn off mouse acceleration', caption: 'The pointer moves the same distance however fast you move the mouse.', icon: 'ui.target' }, flat.el),
        setting({ title: 'Mouse settings', caption: 'Pointer speed, scroll lines and buttons.', icon: 'ui.settings' },
          button('Open in Settings', { icon: 'ui.open', onClick: () => openUrl('ms-settings:mousetouchpad') }))));
  }

  paint();
}
