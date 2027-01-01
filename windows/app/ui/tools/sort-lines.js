// Sort Lines: the standard text page with "Shuffle again", and the options remembered as on the Mac.
import textTool from '../text-tool.js';
import { button } from '../kit.js';

const REMEMBERED = ['order', 'dedupe', 'ignore_case', 'trim', 'drop_empty'];

export default function sortLines(root, api, ui) {
  const shuffle = button('Shuffle again', { icon: 'ui.shuffle', title: 'Ctrl+Enter' });
  shuffle.hidden = true;
  // The shuffle number is for the command line; here the button draws a new order.
  const page = textTool(root, api, { ...ui, options: ui.options.filter((f) => f.id !== 'shuffle') }, {
    onResult() {
      const values = page.options.values;
      shuffle.hidden = values.order !== 'shuffle';
      for (const key of REMEMBERED) if (api.get(key) !== values[key]) api.set(key, values[key]);
    },
  });
  for (const key of REMEMBERED) {
    const saved = api.get(key);
    if (saved !== undefined && saved !== null) page.options.set(key, saved);
  }
  shuffle.addEventListener('click', () => page.regenerate());
  page.outputActions.prepend(shuffle);
  const copy = api.primary;
  api.primary = () => (shuffle.hidden ? copy() : shuffle.click());
  page.refresh();
}
