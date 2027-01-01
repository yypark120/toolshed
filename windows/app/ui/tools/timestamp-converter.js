// Timestamp Converter: the standard text page with the Mac's "Now" button.
import textTool from '../text-tool.js';
import { button } from '../kit.js';

export default function timestampConverter(root, api, ui) {
  const page = textTool(root, api, ui);
  page.inputActions.prepend(button('Now', { icon: 'ui.clock', title: 'Use the current time', onClick: () => page.setInput(String(Math.floor(Date.now() / 1000))) }));
}
