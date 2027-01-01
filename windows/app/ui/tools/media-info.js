// Media Info: as on the Mac, choosing a file shows it and reads it straight away.
import filesTool from '../files-tool.js';
import { h, replace, panel, mediaPreview, extension, css } from '../kit.js';

// There is nothing to press: the details are read as soon as a file is chosen.
// The button's row and the empty result areas would leave a gap above the details.
css(`
.media-info-view .row:has(> .btn.accent.large), .media-info-view > div:empty { display: none; }
.media-info-view .preview .frame { grid-template: minmax(0, 1fr) / minmax(0, 1fr); }
`);

// Formats the window can play. Others get the details without a player.
const SOUND = new Set(['mp3', 'm4a', 'wav', 'flac', 'aac', 'ogg', 'opus', 'oga', 'aiff', 'aif', 'wma', 'caf', 'm4b']);
const PLAYABLE = new Set([...SOUND, 'mp4', 'm4v', 'mov', 'webm', 'mkv', 'ogv']);

export default function mediaInfo(root, api, ui) {
  let page = null;
  let showing = null;
  root.classList.add('media-info-view');
  page = filesTool(root, api, ui, {
    onFiles(files, shown) {
      if (!page || shown === showing) return;
      showing = shown;
      const ext = shown ? extension(shown) : '';
      // The kit sizes a player only inside .preview; without it a video spills out of the card.
      const player = () => h('div.preview', mediaPreview(shown, SOUND.has(ext) ? {} : { height: 280 }));
      replace(page.slot, PLAYABLE.has(ext) ? panel('Preview', player()) : null);
      // The page is still painting the new file; read it once that is done.
      if (shown) queueMicrotask(() => page.run());
    },
  });
}
