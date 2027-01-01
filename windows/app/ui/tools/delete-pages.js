// Delete pages and Extract pages: the standard page, plus how many pages the PDF has.
import filesTool from '../files-tool.js';
import { h, plural } from '../kit.js';

export default function pageRange(root, api, ui) {
  const line = h('div.caption');
  let asked = 0;
  const page = filesTool(root, api, ui, {
    async onFiles(files) {
      const mine = ++asked;
      line.textContent = '';
      if (!files.length) return;
      try {
        const { count } = await api.call('count', { path: files[0] });
        if (mine === asked) line.textContent = `This PDF has ${plural(count, 'page')}.`;
      } catch { /* a locked or damaged file says why when it is run */ }
    },
  });
  page.slot.append(line);
}
