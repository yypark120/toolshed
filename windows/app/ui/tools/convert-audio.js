// Convert Audio: the standard page, without a 320 kbps choice for Opus (it stops at 256). As on
// the Mac, the chosen rate comes back when another format is picked.
import filesTool from '../files-tool.js';

export default function convertAudio(root, api, ui) {
  let page = null;
  const fit = (values) => {
    const rates = [...page.options.el.querySelectorAll('.segmented button')];
    const top = rates.find((b) => b.textContent === '320 kbps');
    if (!top) return;
    const opus = values.format === 'opus';
    top.hidden = opus;
    const shown = opus && values.kbps === '320' ? '256 kbps' : `${values.kbps} kbps`;
    for (const b of rates) b.classList.toggle('on', b.textContent === shown);
  };
  page = filesTool(root, api, ui, { onOptions: fit });
}
