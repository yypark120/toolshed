// Clean keyboard: keys stop working for a while. The page for CleanKeyboardTool (SystemTools.swift).
import { h, replace, button, icon, setting, toggleSwitch, css } from '../kit.js';
import { section, oops, ask } from './_system.js';

css(`
.clean-keyboard-state { display: flex; align-items: center; gap: 20px; }
.clean-keyboard-state.locked > svg { color: var(--warn); }
`);

export default async function cleanKeyboard(root, api) {
  const host = section();
  root.append(host);
  const first = await api.call('status');
  let seconds = api.get('seconds', first.default_seconds);
  let locked = false, remaining = 0, run = null;
  const pointer = toggleSwitch(api.get('lockPointer', false), (on) => api.set('lockPointer', on));
  const countdown = h('div.dim.num', { role: 'timer' });

  const lengths = h('div.segmented', { role: 'radiogroup', 'aria-label': 'Lock for' }, first.durations.map((s) => h(`button${s === seconds ? '.on' : ''}`, {
    type: 'button', role: 'radio', onclick: (e) => {
      lengths.querySelector('.on')?.classList.remove('on');
      e.currentTarget.classList.add('on');
      seconds = s;
      api.set('seconds', s);
    },
  }, `${s} s`)));

  const untilText = () => `Unlocks automatically in ${remaining} s${pointer.input.checked ? '' : ', or click Unlock'}`;

  api.on('tick', (t) => { if (locked) { remaining = t.remaining; countdown.textContent = untilText(); } });

  async function lock() {
    if (locked) return;
    const mouseToo = pointer.input.checked;
    if (mouseToo && !await ask('Lock the keyboard and mouse?', `Neither will respond for ${seconds} seconds, and only the timer unlocks them. Ctrl+Alt+Del still works.`, 'Lock')) return;
    locked = true; remaining = seconds;
    paint();
    run = api.call('lock', { seconds, pointer: mouseToo });
    try { await run; } catch (e) { oops(e); }
    locked = false; run = null;
    paint();
  }

  async function unlock() {
    await api.call('unlock').catch(oops);
  }

  function paint() {
    countdown.textContent = locked ? untilText() : 'It unlocks on its own when the timer ends.';
    const state = h(`div.setting.clean-keyboard-state${locked ? '.locked' : ''}`, icon(locked ? 'ui.lock' : 'ui.keyboard', 40),
      h('div.what', h('div.subtitle', locked ? 'Keyboard locked: wipe away' : 'Lock the keyboard while you clean'), countdown),
      h('div.control', locked
        ? !pointer.input.checked && button('Unlock', { accent: true, large: true, onClick: unlock })
        : button('Lock keyboard', { accent: true, large: true, title: 'Ctrl+Enter', onClick: lock })));
    replace(host, h('div.rows', state,
      !locked && setting({ title: 'Lock for', icon: 'ui.timer' }, lengths),
      !locked && setting({ title: 'Also lock the touchpad and mouse', caption: 'Only the timer can unlock then.', icon: 'ui.mouse' }, pointer.el)),
      h('div.note.caption', 'Windows doesn’t let any app block Ctrl+Alt+Del. The power button also keeps working.'));
  }

  // The system hook stops keys for every other program; this stops them in Toolshed's own window,
  // where a wiped keyboard would otherwise press buttons and run shortcuts.
  const swallow = (e) => { if (locked) { e.preventDefault(); e.stopImmediatePropagation(); } };
  const types = ['keydown', 'keypress', 'keyup'];
  for (const type of types) addEventListener(type, swallow, true);

  api.primary = lock;
  paint();
  // Leaving the page must never leave the keys dead.
  return () => {
    for (const type of types) removeEventListener(type, swallow, true);
    if (locked) api.call('unlock').catch(() => {});
  };
}
