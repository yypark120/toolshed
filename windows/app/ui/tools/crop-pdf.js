// Crop PDF: the standard page, plus the fixed margin read out in centimetres.
import filesTool from '../files-tool.js';
import { h } from '../kit.js';

export default function cropPdf(root, api, ui) {
  const line = h('div.caption.num');
  let page = null;
  function readOut() {
    const { mode, margin } = page.options.values;
    line.hidden = mode !== 'fixed';
    line.textContent = `Cut ${margin} pt (${((margin / 72) * 2.54).toFixed(1)} cm) from each edge`;
  }
  page = filesTool(root, api, ui, { onOptions: () => readOut() });
  page.slot.append(line);
  readOut();
}
