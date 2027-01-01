// Toolshed's own audio player: spectrum bars that move with the sound, a waveform to scrub
// through, and play. The Windows side of AudioPlayer.swift; the measuring is in
// crates/tools-media/src/player.rs, reached through the Convert Audio tool so any page can use it.
//
//   const player = audioPlayer(path, options);
//   parent.append(player.el);
//
// options   compact   waveform and controls only, for small panes
//           controls  false leaves out the play row (the page has its own)
//           marks     lines over the waveform, as fractions of its length (loop cuts)
// player    el                 the element to place
//           audio              the <audio> behind it, for a page that drives it itself
//           play() pause() toggle() seek(seconds)
//           time, duration     seconds (duration is 0 until known)
//           playing
//           loop(start, end)   plays that stretch over and over; stopLoop() ends it
//           setMarks(fractions)
//           setSource(path)    shows another file
//           onChange(fn)       called on play, pause, seek, loop and when the length is known
//           destroy()          stops it; taking `el` off the page also pauses it
// Formats the window can't play (AIFF, WMA, sound inside some videos) are played from a
// lossless copy. Without FFmpeg there is no waveform, and only what the window opens plays.

import { h, replace, button, icon, css, invoke, fileUrl, formatTime } from './kit.js';

const STYLE = `
.audio-player { display: flex; flex-direction: column; gap: 10px; width: 100%; min-width: 0; }
.audio-player canvas { display: block; width: 100%; }
.audio-player-bars { height: 88px; }
.audio-player-wave { height: 64px; cursor: pointer; touch-action: none; border-radius: var(--radius); }
.audio-player.compact .audio-player-wave { height: 40px; }
.audio-player-row { display: flex; align-items: center; gap: 10px; }
.preview .frame.audio { display: block; height: auto; padding: 12px; background-image: none; }
@media (prefers-reduced-motion: reduce) { .audio-player-bars { display: none; } }
`;

const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
let calls = 0;

function ask(action, path) {
  const call = `audio-player-${++calls}-${Date.now()}`;
  const promise = invoke('tool_call', { id: 'convert-audio', action, args: { path }, call });
  promise.cancel = () => invoke('cancel', { id: call });
  return promise;
}

export function audioPlayer(path, options = {}) {
  css(STYLE);
  const compact = !!options.compact;
  const audio = h('audio', { preload: 'auto' });
  const bars = h('canvas.audio-player-bars', { 'aria-hidden': 'true', hidden: compact });
  const wave = h('canvas.audio-player-wave', { tabIndex: 0, role: 'slider', 'aria-label': 'Position' });
  const playButton = button('', { icon: 'ui.play', title: 'Play', onClick: () => api.toggle() });
  const now = h('span.num');
  const total = h('span.num.dim');
  const problem = h('div.caption', { hidden: true });
  const row = h('div.audio-player-row', playButton, now, h('div.grow'), total);
  row.hidden = options.controls === false;
  const el = h(`div.audio-player${compact ? '.compact' : ''}`, { ondblclick: (e) => e.stopPropagation() }, bars, wave, problem, row, audio);

  let profile = null;      // { duration, peaks, levels (bytes), bands, fps }
  let marks = options.marks || [];
  let loop = null;         // [start, end]
  let revealed = 0;        // 0…1 while the waveform grows in
  let shownAt = null;
  let frame = 0;
  let pending = [];
  let turn = 0;
  let asked = null;        // a seek made before the file was ready
  const listeners = new Set();
  const changed = () => { for (const fn of listeners) fn(); };

  const api = {
    el, audio,
    get duration() { return isFinite(audio.duration) && audio.duration > 0 ? audio.duration : profile?.duration ?? 0; },
    get time() { return asked ?? audio.currentTime ?? 0; },
    get playing() { return !audio.paused; },
    play() {
      if (api.duration && audio.currentTime >= api.duration - 0.1) audio.currentTime = 0;
      return audio.play().catch(() => {});
    },
    pause() { audio.pause(); },
    toggle() { loop = null; if (audio.paused) api.play(); else audio.pause(); changed(); },
    seek(seconds) {
      const to = Math.max(0, api.duration ? Math.min(api.duration, seconds) : seconds);
      if (audio.readyState) audio.currentTime = to; else asked = to;
      paint();
      changed();
    },
    loop(start, end) { loop = [start, end]; api.seek(start); audio.play().catch(() => {}); changed(); },
    stopLoop() { loop = null; audio.pause(); changed(); },
    setMarks(next) { marks = next || []; paint(); },
    onChange(fn) { listeners.add(fn); },
    setSource: load,
    destroy() {
      turn++;
      cancelAnimationFrame(frame);
      for (const p of pending.splice(0)) p.cancel();
      loop = null;
      audio.pause();
      audio.removeAttribute('src');
      audio.load();
      observer.disconnect();
      scheme.removeEventListener('change', paint);
      listeners.clear();
    },
  };

  // MARK: Loading

  async function load(next) {
    const mine = ++turn;
    for (const p of pending.splice(0)) p.cancel();
    audio.pause();
    audio.removeAttribute('src');
    profile = null;
    loop = null;
    asked = null;
    revealed = 0;
    shownAt = null;
    problem.hidden = true;
    wave.hidden = false;
    paint();
    if (!next) return;
    const source = ask('audio_source', next);
    const measure = ask('audio_profile', next);
    pending = [source, measure];
    source.then((got) => got.path, () => next).then((file) => { if (mine === turn) audio.src = fileUrl(file); });
    try {
      const got = await measure;
      if (mine !== turn) return;
      const text = atob(got.levels);
      const levels = new Uint8Array(text.length);
      for (let i = 0; i < text.length; i++) levels[i] = text.charCodeAt(i);
      profile = { ...got, levels };
      grow();
      changed();
    } catch { /* no FFmpeg, or a file it can't read: the player still plays what it can */ }
  }

  audio.addEventListener('loadedmetadata', () => {
    if (asked !== null) { audio.currentTime = asked; asked = null; }
    paint();
    changed();
  });
  audio.addEventListener('error', () => {
    if (!audio.getAttribute('src')) return;
    problem.textContent = 'This sound’s format can’t be played here. Open it to listen.';
    problem.hidden = false;
  });
  audio.addEventListener('play', () => { paintPlay(); follow(); changed(); });
  audio.addEventListener('pause', () => { paintPlay(); paint(); changed(); });
  audio.addEventListener('ended', () => { if (loop) { audio.currentTime = loop[0]; audio.play().catch(() => {}); } });
  audio.addEventListener('seeked', () => paint());

  // MARK: Drawing

  function paintPlay() {
    replace(playButton, icon(audio.paused ? 'ui.play' : 'ui.pause', 16));
    playButton.setAttribute('aria-label', audio.paused ? 'Play' : 'Pause');
    playButton.dataset.tip = audio.paused ? 'Play' : 'Pause';
  }

  /** The canvas sized to its box in real pixels, cleared; null while it has no size. */
  function surface(canvas) {
    const width = canvas.clientWidth, height = canvas.clientHeight;
    if (!width || !height) return null;
    const ratio = devicePixelRatio || 1;
    if (canvas.width !== Math.round(width * ratio) || canvas.height !== Math.round(height * ratio)) {
      canvas.width = Math.round(width * ratio);
      canvas.height = Math.round(height * ratio);
    }
    const g = canvas.getContext('2d');
    g.setTransform(ratio, 0, 0, ratio, 0, 0);
    g.clearRect(0, 0, width, height);
    return { g, width, height };
  }

  // The levels at any moment, blended between the two analysed frames around it, so the bars move
  // at the screen's rate rather than the analysis's.
  function bandsAt(time) {
    const count = profile.bands, frames = profile.levels.length / count;
    const position = Math.max(0, Math.min(frames - 1, time * profile.fps));
    const first = Math.floor(position), next = Math.min(frames - 1, first + 1), blend = position - first;
    return (band) => {
      const a = profile.levels[first * count + band] || 0, b = profile.levels[next * count + band] || 0;
      return (a + (b - a) * blend) / 255;
    };
  }

  function bar(g, x, y, width, height, radius) {
    g.beginPath();
    g.roundRect(x, y, width, height, radius);
    g.fill();
  }

  function paint() {
    const time = api.time, duration = api.duration;
    now.textContent = formatTime(Math.floor(time));
    total.textContent = formatTime(Math.round(duration));
    wave.setAttribute('aria-valuemin', 0);
    wave.setAttribute('aria-valuemax', Math.round(duration));
    wave.setAttribute('aria-valuenow', Math.round(time));
    wave.setAttribute('aria-valuetext', formatTime(Math.round(time)));
    const style = getComputedStyle(el);
    const accent = style.getPropertyValue('--accent').trim() || '#0067c0';
    const dim = style.getPropertyValue('--text-3').trim() || '#888';
    const ink = style.getPropertyValue('--text').trim() || '#000';

    const top = !bars.hidden && surface(bars);
    if (top) {
      const { g, width, height } = top;
      const count = profile?.bands ?? 32, step = width / count;
      const level = profile ? bandsAt(time) : () => 0;
      g.fillStyle = accent;
      for (let i = 0; i < count; i++) {
        const v = level(i), tall = Math.max(3, v * height);
        g.globalAlpha = 0.55 + 0.45 * v;
        bar(g, i * step + step * 0.2, height - tall, step * 0.6, tall, Math.min(step * 0.3, tall / 2));
      }
      g.globalAlpha = 1;
    }

    const body = surface(wave);
    if (!body) return;
    const { g, width, height } = body;
    const peaks = profile?.peaks ?? [];
    const columns = Math.max(1, Math.floor(width / 4));
    const loudest = Math.max(0.05, peaks.reduce((m, v) => Math.max(m, v), 0));
    const played = duration > 0 ? Math.min(1, time / duration) : 0;
    const shape = () => {
      for (let i = 0; i < columns; i++) {
        const peak = peaks.length ? peaks[Math.min(peaks.length - 1, Math.floor((i * peaks.length) / columns))] : 0;
        const tall = Math.max(2, (peak / loudest) * height * revealed);
        bar(g, i * 4, (height - tall) / 2, 2.5, tall, 1.25);
      }
    };
    g.fillStyle = dim;
    g.globalAlpha = 0.7;
    shape();
    g.globalAlpha = 1;
    // Clipping, not colouring bar by bar, lets the played part sweep without stepping.
    g.save();
    g.beginPath();
    g.rect(0, 0, width * played, height);
    g.clip();
    g.fillStyle = accent;
    shape();
    g.restore();
    g.fillStyle = ink;
    g.globalAlpha = 0.7;
    for (const mark of marks) if (mark >= 0 && mark <= 1) g.fillRect(Math.min(width - 1.5, width * mark), 0, 1.5, height);
    g.globalAlpha = 1;
    if (duration > 0) g.fillRect(Math.max(0, Math.min(width - 2, width * played - 1)), 0, 2, height);
  }

  function follow() {
    cancelAnimationFrame(frame);
    const tick = () => {
      if (audio.paused || !el.isConnected) return;
      if (loop && audio.currentTime >= loop[1]) audio.currentTime = loop[0];
      paint();
      frame = requestAnimationFrame(tick);
    };
    tick();
  }

  function grow() {
    if (reduced()) { revealed = 1; paint(); return; }
    const mine = turn;
    const step = (at) => {
      if (mine !== turn) return;
      shownAt ??= at;
      const t = Math.min(1, (at - shownAt) / 450);
      revealed = 1 - (1 - t) ** 3;
      paint();
      if (t < 1) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
    // A window behind others gets no frames; the waveform must still end up drawn.
    setTimeout(() => { if (mine === turn && revealed < 1) { revealed = 1; paint(); } }, 600);
  }

  // MARK: Scrubbing

  const seekTo = (e) => {
    const box = wave.getBoundingClientRect();
    api.seek(api.duration * Math.max(0, Math.min(1, (e.clientX - box.left) / box.width)));
  };
  wave.addEventListener('pointerdown', (down) => {
    if (down.button !== 0 || !api.duration) return;
    down.preventDefault();
    wave.focus({ preventScroll: true });
    wave.setPointerCapture(down.pointerId);
    loop = null;
    seekTo(down);
    const done = () => { wave.removeEventListener('pointermove', seekTo); wave.removeEventListener('pointerup', done); wave.removeEventListener('pointercancel', done); };
    wave.addEventListener('pointermove', seekTo);
    wave.addEventListener('pointerup', done);
    wave.addEventListener('pointercancel', done);
  });
  wave.addEventListener('keydown', (e) => {
    if (e.ctrlKey || e.altKey) return;
    const to = { ArrowLeft: api.time - 5, ArrowDown: api.time - 5, ArrowRight: api.time + 5, ArrowUp: api.time + 5, Home: 0, End: api.duration }[e.key];
    if (e.key === ' ') api.toggle();
    else if (to !== undefined) api.seek(to);
    else return;
    e.preventDefault();
    e.stopPropagation();
  });

  const observer = new ResizeObserver(() => paint());
  observer.observe(el);
  const scheme = matchMedia('(prefers-color-scheme: dark)');
  scheme.addEventListener('change', paint);
  paintPlay();
  load(path);
  return api;
}
