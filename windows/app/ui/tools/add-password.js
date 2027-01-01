// Add password: the standard page, plus a live check that both passwords are the same.
import filesTool from '../files-tool.js';
import { h } from '../kit.js';

export default function addPassword(root, api, ui) {
  const mismatch = h('div.caption.bad', { role: 'alert', hidden: true }, 'Passwords don’t match.');
  let page = null;
  const matches = () => {
    const { password, confirm } = page.options.values;
    return !!password && password === confirm;
  };
  function check() {
    const { password, confirm } = page.options.values;
    mismatch.hidden = !confirm || confirm === password;
    // The standard page redraws its own button, so it is looked up each time.
    const action = page.slot.nextElementSibling.querySelector('button.accent');
    if (action) action.disabled = !page.state.files.length || !matches();
  }

  page = filesTool(root, api, ui, { onOptions: () => check() });
  page.slot.append(mismatch);
  const run = api.primary;
  api.primary = () => { if (matches()) run(); }; // Ctrl+Enter follows the button
  const redrawn = new MutationObserver(check);
  redrawn.observe(page.slot.nextElementSibling, { childList: true });
  api.onClose(() => redrawn.disconnect());
  check();
}
