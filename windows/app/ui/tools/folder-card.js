// Not a page: the "which folder" card that Find Duplicates and Organize Downloads share (FolderPicker
// in FileTools.swift).
import { h, icon, button, invoke, onDrop, pickFolder, toast } from '../kit.js';

/**
 * A Settings card naming the chosen folder, with Choose…; a folder dropped anywhere on the page
 * picks it too. Returns `{ el, set(path), lock(on), choose() }`.
 */
export function folderCard(root, { placeholder, onPick }) {
  const name = h('div.clip', placeholder);
  const pick = button('Choose…', { onClick: () => choose() });
  const el = h('div.setting', icon('ui.folder', 20), h('div.what', name), h('div.control', pick));
  let locked = false;

  const set = (path) => { name.textContent = path || placeholder; name.title = path || ''; };
  async function choose() {
    if (locked) return;
    const path = await pickFolder('Choose a folder');
    if (path) { set(path); onPick(path); }
  }
  onDrop(root.closest('.page') || root, async (paths) => {
    if (locked) return;
    const [folder] = await invoke('expand_files', { paths, accepts: ['folder'] });
    if (folder) { set(folder); onPick(folder); } else toast('Drop a folder, not a file.', { kind: 'warning' });
  });
  return { el, set, choose, lock(on) { locked = on; pick.disabled = on; } };
}
