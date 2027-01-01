// Remove Background: the standard file page plus the cut-out model, which Windows needs and the
// Mac doesn't (Vision has its own): its size, downloading it ahead of time, and deleting it.
// The work is in crates/tools-images/src/background.rs.
import filesTool from '../files-tool.js';
import { h, replace, button, setting, group, progressBar, confirmDialog, listen, css, toast } from '../kit.js';

css(`
.remove-background-progress { width: 200px; }
`);

export default function removeBackground(root, api, ui) {
  const page = filesTool(root, api, ui);
  const host = h('div');
  page.slot.append(host);

  let model = null;       // what `model_status` said
  let download = null;    // the running `download_model` call
  const bar = progressBar();
  const percent = h('span.num.dim', { style: { minWidth: '40px', textAlign: 'right' } });

  async function refresh() {
    try { model = await api.call('model_status'); } catch (e) { toast(e.message, { kind: 'error' }); return; }
    paint();
  }

  async function get() {
    if (download) return;
    bar.set(null);
    percent.textContent = '';
    download = api.call('download_model', {}, {
      onProgress: (fraction) => { bar.set(fraction); percent.textContent = `${Math.floor(fraction * 100)}%`; },
    });
    paint();
    host.querySelector('button')?.focus();
    try { model = await download; } catch (e) { if (!e.cancelled) toast(e.message, { kind: 'error', duration: 8000 }); }
    download = null;
    await refresh();
    host.querySelector('button')?.focus();
  }

  async function remove() {
    const ok = await confirmDialog({
      title: 'Delete the cut-out model?',
      body: `This frees ${model.size}. The next cutout downloads it again.`,
      confirm: 'Delete',
    });
    if (!ok) return;
    try { model = await api.call('delete_model'); } catch (e) { toast(e.message, { kind: 'error' }); }
    paint();
    host.querySelector('button')?.focus();
  }

  function paint() {
    if (!model) return;
    const about = `${model.name}, ${model.size}, ${model.license} license.`;
    let caption, controls;
    if (download) {
      caption = `Downloading. ${about}`;
      controls = [h('div.remove-background-progress', bar.el), percent, button('Cancel', { title: 'Esc', onClick: () => download?.cancel() })];
    } else if (model.downloaded) {
      caption = `On this PC and works offline. ${about}`;
      controls = [button('Delete', { icon: 'ui.trash', onClick: remove })];
    } else {
      caption = `Needed once: the first cutout downloads it, or get it now. Photos never leave this PC. ${about}`;
      controls = [button('Download', { icon: 'ui.download', onClick: get })];
    }
    replace(host, group('Model', [setting({ title: 'Cut-out model', caption }, ...controls)]));
  }

  // Esc cancels the download if one is running, otherwise the job, as on any file page.
  const cancelJob = api.escape;
  api.escape = () => { if (download) download.cancel(); else cancelJob?.(); };

  // A run downloads the model by itself, so look again when one finishes.
  let off = null, closed = false;
  listen('job', (e) => { if (e.payload.type === 'done') refresh(); }).then((un) => { if (closed) un(); else off = un; });
  api.onClose(() => { closed = true; off?.(); });

  refresh();
}
