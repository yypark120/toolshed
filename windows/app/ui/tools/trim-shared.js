// Trim Video and Trim Audio: the standard page with a player above it. The Windows page for
// TrimTool in FFmpegTools.swift; the work is in crates/tools-media/src/video.rs (info, preview,
// discard, and the usual run).
import filesTool from '../files-tool.js';
import { audioPlayer } from '../audio-player.js';
import { h, replace, button, icon, css, fileUrl, extension, formatTime, progressBar, infoBar } from '../kit.js';

css(`
.trim-card { display: flex; flex-direction: column; gap: 12px; animation: trim-in var(--slow) var(--ease); }
@keyframes trim-in { from { opacity: 0; transform: translateY(8px); } }
.trim-screen { display: grid; place-items: center; height: 300px; background: #000; border-radius: var(--radius); overflow: hidden; }
/* A fixed grid track, so a tall video fits the box instead of growing past it and being cut off. */
.trim-screen, .trim-view .preview .frame { grid-template: minmax(0, 1fr) / minmax(0, 1fr); }
.trim-screen video { width: 100%; height: 100%; object-fit: contain; }
.trim-busy { display: flex; flex-direction: column; gap: 8px; }
.trim-track { position: relative; height: 32px; margin: 4px 12px; background: var(--control-pressed); border: 1px solid var(--control-stroke); border-radius: var(--radius); touch-action: none; }
.trim-range { position: absolute; top: 0; bottom: 0; background: color-mix(in srgb, var(--accent) 30%, transparent); border-block: 2px solid var(--accent); transition: left var(--normal) var(--point), width var(--normal) var(--point); }
.trim-track.remove { background: color-mix(in srgb, var(--accent) 30%, transparent); }
.trim-track.remove .trim-range { background: var(--bad-bg); border-color: var(--bad); }
.trim-playhead { position: absolute; top: -5px; bottom: -5px; width: 2px; margin-left: -1px; border-radius: 1px; background: var(--text); pointer-events: none; }
.trim-handle { position: absolute; top: -3px; bottom: -3px; width: 12px; display: grid; place-items: center; background: var(--accent); border-radius: var(--radius); cursor: ew-resize; touch-action: none; transition: left var(--normal) var(--point); }
.trim-handle::after { content: ""; width: 2px; height: 14px; border-radius: 1px; background: var(--on-accent); }
.trim-handle.start { margin-left: -12px; }
.trim-track.dragging .trim-range, .trim-track.dragging .trim-handle { transition: none; }
.trim-time { min-width: 110px; }
`);

// What the window's own player can open; anything else is played from a preview copy.
const VIDEO_FILES = new Set(['mp4', 'm4v', 'mov', 'webm']);
const VIDEO_CODECS = new Set(['h264', 'vp8', 'vp9', 'av1']);
const AUDIO_CODECS = new Set(['aac', 'mp3', 'opus', 'vorbis', 'flac']);

/** "1:05", "65.5", "1:02:03" → seconds, as the tool reads them (timecode::parse). */
function parseTime(text) {
  const t = String(text ?? '').trim();
  if (!t) return null;
  let total = 0;
  for (const part of t.split(':')) {
    const value = part.trim() === '' ? NaN : Number(part);
    if (!isFinite(value) || value < 0) return null;
    total = total * 60 + value;
  }
  return total <= 1e7 ? total : null;
}
// The nudge keeps 2.3 s from reading "0:02.2" through floating-point rounding.
const stamp = (seconds) => formatTime(seconds + 1e-6);

export default function trimPage(root, api, ui, isVideo) {
  let page = null;
  let clip = null; // the loaded file: { path, duration, fps, media, proxy, job, els }
  let frame = 0;

  root.classList.add('trim-view');
  page = filesTool(root, api, ui, { ownPreview: true, onFiles: (files, shown) => load(shown), onOptions });
  const host = page.slot;
  root.prepend(host); // the player sits above the file, as on the Mac
  host.hidden = true;

  // The standard page remembers keep or remove, and fast; start and end belong to the file.
  function onOptions() {
    paintRange();
  }

  // A box left empty or unreadable goes back to the whole clip.
  page.options.el.addEventListener('focusout', (e) => {
    const id = { Start: 'start', End: 'end' }[(e.target.getAttribute?.('aria-label') ?? '').split(/[ (]/)[0]];
    if (!id || !clip?.duration || parseTime(e.target.value) !== null) return;
    setOption(id, id === 'start' ? '0:00' : formatTime(clip.duration));
  });

  function setOption(id, value) {
    page.options.set(id, value);
    paintRange();
  }

  /** The selection in seconds, as the run will read it. */
  function selection() {
    const length = clip?.duration ?? 0;
    const start = Math.min(parseTime(page.options.values.start) ?? 0, length);
    const end = Math.min(parseTime(page.options.values.end) ?? length, length);
    return { start, end };
  }

  // MARK: Loading a file

  function unload() {
    cancelAnimationFrame(frame);
    const old = clip;
    clip = null;
    if (!old) return;
    old.job?.cancel();
    old.player?.destroy();
    if (old.media) { old.media.pause(); old.media.removeAttribute('src'); old.media.load(); }
    if (old.proxy) api.call('discard', { path: old.proxy }).catch(() => {});
  }

  async function load(path) {
    if (!page || path === clip?.path) return;
    unload();
    host.hidden = !path;
    replace(host);
    if (!path) return;
    // A new file gets a fresh selection: the whole clip.
    page.options.set('start', '0:00');
    page.options.set('end', '');
    const current = (clip = { path, duration: 0, fps: null, media: null, proxy: null, job: null, els: {} });
    let info;
    try {
      info = await api.call('info', { path });
    } catch (e) {
      if (clip === current && !e.cancelled) replace(host, infoBar('warning', null, e.message));
      return;
    }
    if (clip !== current) return;
    current.duration = info.duration;
    current.fps = info.fps;
    current.picture = isVideo && info.has_video;
    if (!page.options.values.end) page.options.set('end', formatTime(info.duration));
    build(current);

    const ext = extension(path);
    const sound = info.audio_codec;
    // Sound has Toolshed's own player (waveform and bars), which makes its own copy when it must.
    if (!current.picture) return listen(current);
    const direct = VIDEO_FILES.has(ext) && VIDEO_CODECS.has(info.video_codec) && (!info.has_audio || AUDIO_CODECS.has(sound));
    if (direct) attach(current, path); else preparePreview(current);
  }

  // A small copy the player can open, for ProRes, HEVC, Matroska, AIFF, WMA and the like.
  async function preparePreview(current) {
    if (current.proxy || current.job) return;
    const bar = progressBar();
    replace(current.els.status, h('div.trim-busy', h('div.caption', 'Preparing a preview copy…'), bar.el));
    try {
      current.job = api.call('preview', { path: current.path }, { onProgress: (f) => bar.set(f) });
      const { path } = await current.job;
      if (clip !== current) { api.call('discard', { path }).catch(() => {}); return; }
      current.proxy = path;
      replace(current.els.status);
      attach(current, path);
    } catch (e) {
      if (clip === current && !e.cancelled) noPlayer(current);
    }
  }

  function listen(current) {
    const player = (current.player = audioPlayer(current.path, { controls: false }));
    const media = (current.media = player.audio);
    current.els.screen.before(player.el);
    const alive = () => clip === current;
    media.addEventListener('play', () => { if (alive()) { paintPlay(); follow(); } });
    media.addEventListener('pause', () => { if (alive()) { paintPlay(); paintTime(); } });
    media.addEventListener('timeupdate', () => { if (alive()) paintTime(); });
    media.addEventListener('seeked', () => { if (alive()) paintTime(); });
    paintRange();
  }

  function noPlayer(current) {
    replace(current.els.status, infoBar('warning', null, 'This file can’t be played here. Type the start and end times, or drag the handles.'));
  }

  function attach(current, source) {
    const media = h('video', { preload: 'auto', playsInline: true });
    current.media = media;
    const alive = () => clip === current && current.media === media;
    const giveUp = () => {
      if (!alive()) return;
      current.media = null;
      media.remove();
      current.els.screen.hidden = true;
      if (source === current.path) preparePreview(current); else noPlayer(current);
    };
    media.addEventListener('error', giveUp);
    media.addEventListener('loadedmetadata', () => { if (!media.videoWidth) giveUp(); });
    media.addEventListener('play', () => { if (alive()) { paintPlay(); follow(); } });
    media.addEventListener('pause', () => { if (alive()) { paintPlay(); paintTime(); } });
    media.addEventListener('timeupdate', () => { if (alive()) paintTime(); });
    media.addEventListener('seeked', () => { if (alive()) paintTime(); });
    media.addEventListener('click', toggle);
    current.els.screen.hidden = false;
    replace(current.els.screen, media);
    media.src = fileUrl(source);
  }

  // MARK: The player

  function build(current) {
    const els = current.els;
    els.screen = h('div.trim-screen', { hidden: !current.picture });
    els.status = h('div');
    els.range = h('div.trim-range');
    els.playhead = h('div.trim-playhead');
    els.start = handle('start', 'Start of the selection');
    els.end = handle('end', 'End of the selection');
    els.track = h('div.trim-track', els.range, els.playhead, els.start, els.end);
    els.track.addEventListener('pointerdown', (down) => {
      if (down.button !== 0 || down.target.closest('.trim-handle')) return;
      drag(down, els.track, (t) => seek(t));
    });
    const frames = current.picture && current.fps;
    els.play = button('', { icon: 'ui.play', title: 'Play (Space)', onClick: toggle });
    els.mute = button('', { icon: 'ui.speaker', subtle: true, title: 'Mute', onClick: () => {
      if (!current.media) return;
      current.media.muted = !current.media.muted;
      replace(els.mute, icon(current.media.muted ? 'ui.speaker-off' : 'ui.speaker', 16));
    } });
    els.time = h('span.num.trim-time');
    els.card = h('section.card.trim-card', els.screen, els.status,
      h('div.row', els.play,
        button('', { icon: 'ui.left', subtle: true, title: frames ? 'Previous frame (Left arrow)' : 'Back 1 second (Left arrow)', onClick: () => step(-1) }),
        button('', { icon: 'ui.right', subtle: true, title: frames ? 'Next frame (Right arrow)' : 'Forward 1 second (Right arrow)', onClick: () => step(1) }),
        els.time, h('div.grow'), els.mute),
      els.track,
      h('div.row.wrap', button('Set start here', { title: 'I', onClick: () => mark('start') }), button('Set end here', { title: 'O', onClick: () => mark('end') }),
        h('div.grow'), h('span.dim.num', `Length ${formatTime(current.duration)}`)));
    replace(host, els.card);
    paintTime();
    paintRange();
  }

  function handle(which, label) {
    const el = h(`div.trim-handle.${which}`, { tabIndex: 0, role: 'slider', 'aria-label': label });
    el.addEventListener('pointerdown', (down) => {
      if (down.button !== 0) return;
      down.stopPropagation();
      el.focus({ preventScroll: true });
      drag(down, el, (t) => move(which, t));
    });
    el.addEventListener('keydown', (e) => {
      const now = selection()[which];
      const by = e.shiftKey ? 1 : 0.1;
      const to = { ArrowLeft: now - by, ArrowDown: now - by, ArrowRight: now + by, ArrowUp: now + by, Home: 0, End: clip?.duration }[e.key];
      if (to === undefined || e.altKey || e.ctrlKey) return;
      e.preventDefault();
      move(which, to);
    });
    return el;
  }

  function drag(down, element, apply) {
    down.preventDefault();
    element.setPointerCapture(down.pointerId);
    const track = clip.els.track;
    const current = clip;
    const at = (e) => {
      const box = track.getBoundingClientRect();
      return Math.min(1, Math.max(0, (e.clientX - box.left) / box.width)) * current.duration;
    };
    track.classList.add('dragging');
    if (element === track) apply(at(down));
    const moved = (e) => { if (clip === current) apply(at(e)); };
    const done = () => {
      element.removeEventListener('pointermove', moved);
      element.removeEventListener('pointerup', done);
      element.removeEventListener('pointercancel', done);
      track.classList.remove('dragging');
    };
    element.addEventListener('pointermove', moved);
    element.addEventListener('pointerup', done);
    element.addEventListener('pointercancel', done);
  }

  /** Moves one end of the selection, keeping it on its own side of the other, and shows that frame. */
  function move(which, to) {
    if (!clip) return;
    const { start, end } = selection();
    const least = Math.min(0.1, clip.duration);
    const value = which === 'start' ? Math.min(Math.max(0, to), Math.max(0, end - least)) : Math.max(Math.min(clip.duration, to), Math.min(clip.duration, start + least));
    const rounded = value >= clip.duration - 0.05 ? clip.duration : Math.round(value * 10) / 10;
    setOption(which, rounded === clip.duration ? formatTime(clip.duration) : stamp(rounded));
    seek(value);
  }

  function mark(which) {
    if (clip?.media) setOption(which, stamp(clip.media.currentTime));
  }

  function seek(to) {
    if (clip?.media) clip.media.currentTime = Math.min(clip.duration, Math.max(0, to));
    paintTime(to);
  }

  function step(direction) {
    if (!clip?.media) return;
    clip.media.pause();
    const size = clip.picture && clip.fps ? 1 / clip.fps : 1;
    seek(clip.media.currentTime + direction * size);
  }

  function toggle() {
    const media = clip?.media;
    if (!media) return;
    if (media.paused) media.play().catch(() => {}); else media.pause();
  }

  // MARK: Painting

  const share = (t) => `${clip.duration > 0 ? Math.min(100, Math.max(0, (t / clip.duration) * 100)) : 0}%`;

  function paintPlay() {
    const paused = clip?.media?.paused ?? true;
    const el = clip.els.play;
    replace(el, icon(paused ? 'ui.play' : 'ui.pause', 16));
    el.setAttribute('aria-label', paused ? 'Play' : 'Pause');
  }

  function paintTime(at) {
    if (!clip?.els.time) return;
    const now = at ?? clip.media?.currentTime ?? 0;
    clip.els.time.textContent = `${stamp(Math.min(now, clip.duration))} / ${formatTime(clip.duration)}`;
    clip.els.playhead.style.left = share(now);
  }

  function follow() {
    cancelAnimationFrame(frame);
    const tick = () => {
      if (!clip?.media || clip.media.paused) return;
      paintTime();
      frame = requestAnimationFrame(tick);
    };
    tick();
  }

  function paintRange() {
    if (!clip?.els.track) return;
    const { start, end } = selection();
    const { track, range } = clip.els;
    track.classList.toggle('remove', page.options.values.mode === 'remove');
    range.style.left = share(start);
    range.style.width = share(Math.max(0, end - start));
    clip.player?.setMarks(clip.duration > 0 ? [start / clip.duration, end / clip.duration] : []);
    for (const [el, t] of [[clip.els.start, start], [clip.els.end, end]]) {
      el.style.left = share(t);
      el.setAttribute('aria-valuemin', 0);
      el.setAttribute('aria-valuemax', clip.duration);
      el.setAttribute('aria-valuenow', t);
      el.setAttribute('aria-valuetext', stamp(t));
    }
  }

  // MARK: Keys

  function keys(e) {
    if (!clip?.media || e.ctrlKey || e.altKey || e.metaKey || e.defaultPrevented) return;
    if (document.querySelector('.scrim, .menu')) return;
    if (e.target.closest?.('input, textarea, select, #nav')) return;
    if (e.key === ' ') {
      if (e.target.closest?.('button, a, [data-path]')) return; // Space presses the focused button or previews a row
      toggle();
    } else if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      step((e.key === 'ArrowLeft' ? -1 : 1) * (e.shiftKey ? 10 : 1));
    } else if (e.key.toLowerCase() === 'i') mark('start');
    else if (e.key.toLowerCase() === 'o') mark('end');
    else return;
    e.preventDefault();
  }
  window.addEventListener('keydown', keys);
  api.ownSpace = true; // the app's Space preview stays out of the way
  api.onClose(() => { window.removeEventListener('keydown', keys); unload(); });
}
