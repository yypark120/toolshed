// The window, laid out like Windows Settings: a title bar with Back, a navigation pane with the
// search box, and pages made of a breadcrumb title over setting cards.
import { h, icon, replace, button, boot, settings, setSetting, invoke, listen, menu, toast, dialog, onDrop, baseName, plural, hooks, makeApi, missingBar, copyButton, quickLook, downloadControl, formatBytes, closeMenu, pickFolder, toggleSwitch, infoBar } from './kit.js';
import * as updates from './update.js';
import * as workspaces from './workspaces.js';
import * as recipes from './recipes.js';

const tools = boot.tools;
const byId = new Map(tools.map((t) => [t.id, t]));
const categories = boot.categories;
const categoryById = new Map(categories.map((c) => [c.id, c]));
/** Tools that have their own page module even though their Rust description is a Files page. */
// Standard file tools whose page adds something of its own (a player, a live preview): tools/<id>.js.
const OWN_VIEW = new Set(['trim-video', 'trim-audio', 'blur-faces', 'beautify-screenshot', 'remove-background']);
/** Each category's icon color in the navigation pane: [on dark, on light]. */
const TINTS = { video: ['#ff7a93', '#d61f55'], audio: ['#ffa94d', '#c95a00'], images: ['#cf8cff', '#7a47eb'], docs: ['#ff8a7d', '#c92a33'], text: ['#5fe0a8', '#0a8a73'], files: ['#6cc0ff', '#0a66d8'], windows: ['#7fc4ff', '#0b63c4'], developer: ['#9d99ff', '#4a3fc0'] };

const nav = document.getElementById('nav');
const pageHost = document.getElementById('page');
const backButton = document.getElementById('back');
const forwardButton = document.getElementById('forward');
const paneToggle = document.getElementById('pane-toggle');

// MARK: State

let route = { kind: 'home' };
const past = [], future = []; // where Back and Forward go
let clickedRow = null; // 'pinned' or 'recent': a tool listed in both stays highlighted where you chose it
let pageApi = null; // the open tool page's services, for Ctrl+Enter, Esc and cleanup
let pageToken = 0;

// MARK: Surfaces (Workspaces, Recipes)
//
// A surface is a part of the app with pages of its own, kept in its own module so it can be
// worked on apart from this file. A module exports any of:
//
//   nav                        [{ label, glyph, route }]: rows in the navigation pane, under All tools
//   owns(route)                whether a route is its page (by `route.kind`)
//   page(route, shell, files)  the page for a route it owns: an element, or { el, close } when
//                              leaving the page has something to stop or save
//   title(route)               the window title for a route it owns
//   home(shell)                elements for the home page, shown above Quick start
//   pinned(shell)              cards for the Pinned column of Quick start
//   pinnedNav(shell)           items for the Pinned section of the navigation pane: [{ label, glyph, route, onContextMenu }]
//
// `shell` is what a surface may use of this file; add to it here when a surface needs more.
const SURFACES = [workspaces, recipes];
const surfaceFor = (next) => SURFACES.find((s) => s.owns?.(next));
let surfaceClose = null;
const shell = {
  tools, byId, categories, categoryById,
  get route() { return route; },
  navigate: (next, options) => navigate(next, options),
  back: () => back(),
  openTool: (id, files, motion) => openTool(id, files, motion),
  /** Repaints the page that is showing (after a surface's own data changed) without a transition. */
  refresh: () => navigate(route, { push: false, motion: '' }),
  paintNav: () => paintNav(),
  pageShell: (...args) => pageShell(...args),
  toolCard: (...args) => toolCard(...args),
  toolGlyph: (...args) => toolGlyph(...args),
  takeDrops: (page) => takeDrops(page),
  ownView: OWN_VIEW,
};
const search = { query: '', files: [], results: [], highlighted: 0, seq: 0, open: false };

const ids = (key) => (Array.isArray(settings[key]) ? settings[key] : []);
const recentTools = () => ids('recents').map((id) => byId.get(id)).filter(Boolean);
const pinnedTools = () => ids('pinned').map((id) => byId.get(id)).filter(Boolean);
const isPinned = (tool) => ids('pinned').includes(tool.id);

function togglePin(tool) {
  setSetting('pinned', isPinned(tool) ? ids('pinned').filter((id) => id !== tool.id) : [...ids('pinned'), tool.id]);
  invoke('refresh_tray');
  paintNav();
  // Repainting replaces the button or card that had the keyboard: put it back.
  if (route.kind === 'home') {
    const focused = pageHost.contains(document.activeElement);
    navigate(route, { push: false, motion: '' });
    if (focused) pageHost.querySelector(`[data-tool="${tool.id}"]`)?.focus();
  } else if (route.kind === 'tool') {
    const focused = pinHost?.contains(document.activeElement);
    paintPin();
    if (focused) pinHost.querySelector('button')?.focus();
  }
}

function pinMenu(e, tool) {
  e.preventDefault();
  menu({ x: e.clientX, y: e.clientY }, [
    { label: 'Open', icon: 'ui.open', onClick: () => openTool(tool.id) },
    { label: isPinned(tool) ? 'Unpin from Quick start' : 'Pin to Quick start', icon: isPinned(tool) ? 'ui.unpin' : 'ui.pin', onClick: () => togglePin(tool) },
  ]);
}

// MARK: Navigation

const sameRoute = (a, b) => a.kind === b.kind && a.id === b.id;

/** `motion`: "up" (a navigation pane item), "forward" (a card), "backward" (Back), or "" for none. */
function navigate(next, { files, push = true, motion = 'up' } = {}) {
  closeMenu();
  if (push && !sameRoute(route, next)) {
    closePane();
    // Arriving where you just were is going back, so Forward returns to where you are now.
    if (past.length && sameRoute(past.at(-1), next)) { past.pop(); future.push(route); }
    else { past.push(route); future.length = 0; }
    if (past.length > 50) past.shift();
  }
  pageApi?.close();
  pageApi = null;
  try { surfaceClose?.(); } catch { /* a surface's cleanup must not stop the next page */ }
  surfaceClose = null;
  route = next;
  pageToken++;
  if (settings.heldRecent && !(next.kind === 'tool' && next.id === settings.heldRecent)) settleRecent();
  paintNav();
  backButton.disabled = !past.length;
  forwardButton.disabled = !future.length;
  pageHost.scrollTop = 0;
  const surface = surfaceFor(next);
  let page;
  if (surface) {
    const made = surface.page(next, shell, files || []);
    page = made?.el || made || homePage();
    surfaceClose = made?.close || null;
  } else if (next.kind === 'home') page = homePage();
  else if (next.kind === 'category') page = categoryPage(next.id);
  else if (next.kind === 'setup') page = setupPage();
  else if (next.kind === 'files') page = filesPage();
  else page = toolPage(next.id, files || []);
  if (motion) page.classList.add(motion);
  replace(pageHost, page);
  const tool = next.kind === 'tool' ? byId.get(next.id) : null;
  const title = tool ? tool.name : surface?.title?.(next);
  document.title = title ? `${title} – Toolshed` : 'Toolshed';
}

function back() { travel(past, future, 'backward'); }
function forward() { travel(future, past, 'forward'); }

function travel(from, to, motion) {
  const place = from.pop();
  if (!place) return;
  closePane();
  to.push(route);
  // The list of tools for dropped files comes back with its files.
  const list = place.kind === 'files';
  if (list || route.kind === 'files') resetSearch();
  if (list) search.files = [...place.files];
  navigate(place, { push: false, motion });
  if (list) runSearch();
}

// Recent keeps its order while you use a tool you picked from it, and moves it up when you leave.
function moveToTop(id) {
  setSetting('recents', [id, ...ids('recents').filter((r) => r !== id)].slice(0, 6));
  invoke('refresh_tray');
}

function settleRecent() {
  const id = settings.heldRecent;
  if (!id) return;
  setSetting('heldRecent', null);
  if (ids('recents').includes(id)) moveToTop(id);
}

/** Forgets one recently used tool, or all of them. */
function removeRecent(tool) {
  setSetting('recents', tool ? ids('recents').filter((id) => id !== tool.id) : []);
  if (settings.heldRecent && !ids('recents').includes(settings.heldRecent)) setSetting('heldRecent', null);
  invoke('refresh_tray');
  if (route.kind === 'home') navigate(route, { push: false, motion: '' });
  else paintNav();
}

function openTool(id, files, motion = 'forward', keepingPlace = false) {
  // `toolshed://tool/workspace.pdf` and files handed to it, as on the Mac.
  if (/^workspace\.(pdf|video|audio)$/.test(id)) { navigate({ kind: 'workspace', id: id.slice(10) }, { files, motion }); return; }
  const tool = byId.get(id);
  if (!tool) { toast('That tool isn’t in this version of Toolshed.', { kind: 'warning' }); return; }
  if (settings.heldRecent !== id) settleRecent();
  if (keepingPlace && ids('recents').includes(id)) setSetting('heldRecent', id);
  else {
    if (settings.heldRecent) setSetting('heldRecent', null);
    moveToTop(id);
  }
  navigate({ kind: 'tool', id }, { files, motion });
}
hooks.openTool = openTool;
hooks.toolById = (id) => byId.get(id);

// MARK: Navigation pane

let pillTop = null;
const queryInput = h('input.input', { id: 'query', type: 'text', placeholder: 'Find a tool', spellcheck: false, autocomplete: 'off', role: 'combobox', 'aria-expanded': 'false', 'aria-controls': 'suggest', 'aria-label': 'Find a tool' });
const suggest = h('div.suggest.acrylic', { id: 'suggest', role: 'listbox', 'aria-label': 'Matching tools', hidden: true });
// The pointer clears without taking focus from the box; the keyboard arrives as a click.
const clearButton = h('button.x', { type: 'button', title: 'Clear', 'aria-label': 'Clear', hidden: true, onpointerdown: (e) => { e.preventDefault(); clearSearch(); }, onclick: (e) => { if (!e.detail) clearSearch(); } }, icon('ui.close', 12));
const searchBox = h('div.nav-search', queryInput, h('span.glass', icon('ui.search', 14)), clearButton, suggest);
const navScroll = h('div.scroll');
const navFoot = h('div.nav-foot');
nav.append(searchBox, navScroll, navFoot);

function navItem(label, glyph, target, tint, row, onContextMenu, suppressSection = false) {
  const on = row ? row === toolRow() && route.id === target.id
    : sameRoute(route, target) || (target.kind === 'home' && route.kind === 'files') || (target.kind === 'workspaces' && route.kind === 'workspace')
    || (!suppressSection && SURFACES.some((s) => s.section?.(route) === target.kind)); // a surface's inner pages keep its row selected
  const style = tint ? { '--tint': `light-dark(${tint[1]}, ${tint[0]})` } : null;
  const go = () => {
    closePane(); // also when the row is the page already showing
    if (target.kind !== 'tool') { navigate(target); return; }
    clickedRow = row;
    openTool(target.id, undefined, 'up', row === 'recent');
  };
  const item = h(`a.nav-item${on ? '.on' : ''}`, { role: 'link', tabIndex: 0, 'aria-current': on ? 'page' : null, 'data-key': `${row || ''}:${target.kind}:${target.id || ''}`, onclick: go,
    oncontextmenu: onContextMenu ?? (row ? (e) => rowMenu(e, byId.get(target.id), row) : null), onkeydown: (e) => { if (e.key === 'Enter') e.currentTarget.click(); } },
    h('span.glyph', { style }, icon(glyph, 20)), h('span', label));
  if (style) item.firstChild.style.setProperty('--tint', style['--tint']);
  return item;
}

/** Which list the open tool's highlight belongs to: the one you picked it from, else Recent. */
function toolRow() {
  if (route.kind !== 'tool') return null;
  const pinned = ids('pinned').includes(route.id);
  if (clickedRow === 'pinned' && pinned) return 'pinned';
  return ids('recents').includes(route.id) ? 'recent' : pinned ? 'pinned' : null;
}

function rowMenu(e, tool, row) {
  e.preventDefault();
  const pin = { label: isPinned(tool) ? 'Unpin' : 'Pin', icon: isPinned(tool) ? 'ui.unpin' : 'ui.pin', onClick: () => togglePin(tool) };
  menu({ x: e.clientX, y: e.clientY }, row === 'pinned' ? [pin]
    : [pin, { label: 'Remove from Recent', icon: 'ui.close', onClick: () => removeRecent(tool) }, '-', { label: 'Clear Recent', icon: 'ui.trash', onClick: () => removeRecent() }]);
}

function paintNav() {
  const recents = recentTools();
  const pinned = pinnedTools();
  const pinnedSurfaces = SURFACES.flatMap((surface) => surface.pinnedNav?.(shell) || []);
  const pinnedOpen = pinnedSurfaces.some((item) => sameRoute(route, item.route));
  const scrollTop = navScroll.scrollTop;
  // Repainting replaces the row that had the keyboard: remember which one it was.
  const focused = nav.contains(document.activeElement) ? document.activeElement.dataset?.key : null;
  replace(navScroll,
    navItem('All tools', 'ui.home', { kind: 'home' }),
    SURFACES.flatMap((surface) => surface.nav || []).map((row) => navItem(row.label, row.glyph, row.route, null, null, null, pinnedOpen)),
    categories.map((c) => navItem(c.title, c.symbol, { kind: 'category', id: c.id }, TINTS[c.id])),
    (pinned.length || pinnedSurfaces.length) ? h('div.nav-head', 'Pinned') : null,
    pinned.map((t) => navItem(t.name, t.symbol, { kind: 'tool', id: t.id }, null, 'pinned')),
    pinnedSurfaces.map((item) => navItem(item.label, item.glyph, item.route, null, null, item.onContextMenu)),
    recents.length ? h('div.nav-head', 'Recent') : null,
    recents.map((t) => navItem(t.name, t.symbol, { kind: 'tool', id: t.id }, null, 'recent')));
  replace(navFoot, navItem('Setup', 'ui.settings', { kind: 'setup' }));
  navScroll.scrollTop = scrollTop;
  if (focused) nav.querySelector(`[data-key="${focused}"]`)?.focus({ preventScroll: true });
  // The selection pill slides from where it was to the selected item.
  const selected = navScroll.querySelector('.nav-item.on');
  // Setup lives in the footer, outside the scrolling list: it draws its own pill.
  const foot = navFoot.querySelector('.nav-item.on');
  if (foot) { const own = h('div.pill'); own.style.top = '10px'; own.style.left = '0'; foot.append(own); }
  if (!selected) { pillTop = null; return; }
  const target = selected.offsetTop + 10;
  const pill = h('div.pill');
  pill.style.top = `${pillTop ?? target}px`;
  navScroll.append(pill);
  if (pillTop !== null && pillTop !== target) {
    pill.getBoundingClientRect(); // start the transition from the old place
    pill.classList.add('stretch');
    pill.style.top = `${target}px`;
  }
  pillTop = target;
}

// MARK: The pane in a narrow window
//
// Below app.css's breakpoint the pane is hidden until asked for, then lies over the page until a
// choice, Esc, its button or a click elsewhere closes it.

const narrow = matchMedia('(max-width: 799px)');
const paneOpen = () => document.body.classList.contains('pane-open');
let paneReturn = null; // what had the keyboard before the pane opened

function openPane() {
  if (!narrow.matches || paneOpen()) return;
  paneReturn = document.activeElement;
  document.body.classList.add('pane-open');
  paneToggle.setAttribute('aria-expanded', 'true');
  pageHost.inert = true;
}

function closePane() {
  if (!paneOpen()) return;
  const held = nav.contains(document.activeElement) || document.activeElement === document.body;
  document.body.classList.remove('pane-open');
  paneToggle.setAttribute('aria-expanded', 'false');
  pageHost.inert = false;
  if (held) (paneReturn?.isConnected && paneReturn !== document.body && !nav.contains(paneReturn) ? paneReturn : paneToggle).focus({ preventScroll: true });
}

paneToggle.addEventListener('click', () => {
  if (paneOpen()) { closePane(); return; }
  openPane();
  paneReturn = paneToggle;
  (nav.querySelector('.nav-item.on') || queryInput).focus();
});
window.addEventListener('pointerdown', (e) => {
  if (paneOpen() && !e.target.closest?.('#nav, #pane-toggle, .menu, .scrim, #toasts')) closePane();
}, true);
narrow.addEventListener('change', () => { if (!narrow.matches) closePane(); });

// MARK: Search (the box in the navigation pane)

const searchActive = () => search.query.trim().length >= 2 || search.files.length > 0;

function toolGlyph(tool, size = 20) {
  return icon(tool.symbol, size);
}

function paintSuggest() {
  const show = search.open && search.query.trim().length >= 2 && route.kind !== 'files';
  suggest.hidden = !show;
  queryInput.setAttribute('aria-expanded', String(show));
  clearButton.hidden = !search.query;
  searchBox.querySelector('.glass').hidden = !!search.query;
  // Focus stays in the box, so this is how a screen reader follows the highlighted suggestion.
  if (show && search.results.length) queryInput.setAttribute('aria-activedescendant', `suggest-${search.highlighted}`);
  else queryInput.removeAttribute('aria-activedescendant');
  if (!show) return;
  if (!search.results.length) {
    replace(suggest, h('div.empty', 'No matching tool'), h('div.empty.caption', 'Press Enter to save this search for later'));
    return;
  }
  replace(suggest, search.results.map((tool, index) => h(`div.opt${index === search.highlighted ? '.on' : ''}`, {
    id: `suggest-${index}`, role: 'option', 'aria-selected': String(index === search.highlighted),
    onpointerdown: (e) => { e.preventDefault(); openFromSearch(index); },
    onpointermove: () => { if (search.highlighted !== index) { search.highlighted = index; paintSuggest(); } },
  }, toolGlyph(tool), h('div.col.grow', { style: { gap: '0' } }, h('div.clip', tool.name), h('div.caption.clip', tool.built ? tool.summary : 'Not on Windows yet')), h('span.caption', categoryById.get(tool.category).title))));
}

async function runSearch() {
  if (!searchActive()) { search.results = []; paintSuggest(); paintFileResults(); return; }
  const seq = ++search.seq;
  const found = await invoke('search', { query: search.query, files: search.files, limit: search.files.length ? 12 : 6 });
  if (seq !== search.seq) return;
  search.results = found.map((r) => byId.get(r.id)).filter(Boolean);
  search.highlighted = Math.min(search.highlighted, Math.max(0, search.results.length - 1));
  paintSuggest();
  paintFileResults();
}

function logSearch(picked, rank) {
  invoke('log_search', { entry: { date: new Date().toISOString(), query: search.query, files: search.files.map((f) => baseName(f).split('.').pop()), picked: picked?.id ?? null, rank, shown: search.results.map((t) => t.id) } });
}

function openFromSearch(index) {
  const tool = search.results[index];
  if (!tool) {
    // Nothing matched: keep the phrase, so the catalog can learn it.
    if (search.query.trim()) { logSearch(null, -1); toast('Saved this search to the log.'); }
    return;
  }
  if (index > 0) logSearch(tool, index);
  const files = search.files;
  resetSearch();
  closePane();
  openTool(tool.id, files);
}

function resetSearch() {
  Object.assign(search, { query: '', files: [], results: [], highlighted: 0, open: false });
  queryInput.value = '';
  paintSuggest();
}

function clearSearch() {
  const hadFiles = search.files.length > 0;
  resetSearch();
  search.open = true;
  queryInput.focus();
  if (hadFiles && route.kind === 'files') navigate({ kind: 'home' }, { push: false, motion: '' });
}

function focusSearch() {
  openPane(); // the box is in the pane
  queryInput.focus();
  queryInput.select();
}

queryInput.addEventListener('input', () => { search.query = queryInput.value; search.highlighted = 0; search.open = true; runSearch(); });
queryInput.addEventListener('focus', () => { search.open = true; paintSuggest(); });
queryInput.addEventListener('blur', () => { search.open = false; paintSuggest(); });
queryInput.addEventListener('keydown', (e) => {
  const count = search.results.length;
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    if (!searchActive() || !count) {
      // Nothing typed: the arrow walks into the page's cards.
      if (e.key === 'ArrowDown') pageHost.querySelector('.go')?.focus();
      return;
    }
    search.highlighted = (search.highlighted + (e.key === 'ArrowDown' ? 1 : -1) + count) % count;
    paintSuggest();
    paintFileResults();
  } else if (e.key === 'Enter') {
    if (searchActive()) openFromSearch(search.highlighted);
  } else if (e.key === 'Escape') {
    if (search.query || search.files.length) { e.stopPropagation(); clearSearch(); }
  }
});

// MARK: Cards

/** An `<a>` that goes somewhere inside the app: focusable, and Enter follows it. */
const link = (go) => ({ role: 'link', tabIndex: 0, onclick: go, onkeydown: (e) => { if (e.key === 'Enter' && !e.ctrlKey) go(); } });

/** A tool as a Settings navigation card: icon, name, what it does, chevron. */
function toolCard(tool, { compact = false, highlighted = false, recent = false } = {}) {
  const soon = tool.built ? '' : '.soon';
  return h(`div.setting.go${compact ? '.compact' : ''}${soon}${highlighted ? '.kb' : ''}`, {
    role: 'button', tabIndex: 0, title: compact ? tool.summary : null, 'data-tool': tool.id,
    onclick: () => openTool(tool.id, route.kind === 'files' ? takeFiles() : undefined, 'forward', recent), oncontextmenu: (e) => pinMenu(e, tool),
  }, toolGlyph(tool, 20),
  h('div.what', h('div.clip', tool.name), !compact && h('div.caption', tool.built ? tool.summary : `${tool.summary} (Not on Windows yet.)`)),
  h('span.chev', icon('ui.chevron-right', 12)));
}

function takeFiles() {
  const files = search.files;
  resetSearch();
  return files;
}

// Arrow keys walk through a page's cards, and Enter opens one.
pageHost.addEventListener('keydown', (e) => {
  const card = e.target.closest?.('.go');
  if (!card || e.target !== card) return;
  if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); card.click(); return; }
  const delta = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
  if (!delta) return;
  e.preventDefault();
  const cards = [...pageHost.querySelectorAll('.go')];
  const next = cards[cards.indexOf(card) + delta];
  if (next) { next.focus(); next.scrollIntoView({ block: 'nearest' }); } else if (delta < 0 && !narrow.matches) focusSearch();
});

function pageShell(crumbs, sub, ...children) {
  return h('div.page', h('div.page-head', h('h1.crumbs', crumbs)), sub && h('div.page-sub', sub), children);
}

/** Dropping files on a page that isn't a tool shows the tools that take them. */
function takeDrops(page) {
  const hint = h('div.drop-hint', { hidden: true }, h('div.acrylic', icon('arrow.down.doc', 18), 'Drop to see tools for these files'));
  page.append(hint);
  page.style.minHeight = '100%';
  onDrop(page, (paths) => { search.files = paths; search.query = ''; queryInput.value = ''; search.highlighted = 0; navigate({ kind: 'files' }, { push: route.kind !== 'files', motion: route.kind === 'files' ? '' : 'up' }); runSearch(); }, (over) => { hint.hidden = !over; });
  return page;
}

// MARK: Home

function groupColumn(title, list, more = []) {
  return h('div.col', { style: { gap: '4px' } }, h('div.caption.strong', { style: { minHeight: '16px', margin: '0 0 2px 1px' } }, title), list.map((tool) => toolCard(tool, { recent: title === 'Recent' })), more);
}

function quickStart() {
  const essentials = boot.essentials.map((id) => byId.get(id)).filter(Boolean);
  const recents = recentTools().slice(0, 4);
  const pinned = pinnedTools();
  // Things a surface pinned (recipes) sit in the Pinned column after the tools.
  const more = SURFACES.flatMap((surface) => surface.pinned?.(shell) || []);
  let groups;
  if (pinned.length || more.length) {
    // Your pins replace the built-in Essentials once you have any.
    groups = recents.length ? [groupColumn('Recent', recents), groupColumn('Pinned', pinned, more)]
      : [groupColumn('Pinned', pinned, more), groupColumn('Essentials', essentials.filter((e) => !pinned.includes(e)).slice(0, 4))];
  } else if (!recents.length) {
    const half = Math.ceil(essentials.length / 2);
    groups = [groupColumn('Essentials', essentials.slice(0, half)), groupColumn('\u00a0', essentials.slice(half))];
  } else {
    groups = [groupColumn('Recent', recents), groupColumn('Essentials', essentials.filter((e) => !recents.includes(e)).slice(0, 4))];
  }
  return [h('div.group-head', h('span.grow', 'Quick start'), !pinned.length && !more.length && h('span.caption', 'Right-click any tool to pin it here.')), h('div.columns', groups)];
}

function allTools() {
  const order = settings.allToolsOrder === 'name' ? 'name' : 'category';
  const filter = categoryById.has(settings.allToolsFilter) ? settings.allToolsFilter : '';
  const shown = tools.filter((t) => !filter || t.category === filter);
  const lists = h('div');
  const count = h('span.dim.num', String(shown.length));
  const paint = () => {
    const order = settings.allToolsOrder === 'name' ? 'name' : 'category';
    const filter = categoryById.has(settings.allToolsFilter) ? settings.allToolsFilter : '';
    const shown = tools.filter((t) => !filter || t.category === filter);
    count.textContent = String(shown.length);
    if (order === 'name') {
      replace(lists, h('div.tool-grid', [...shown].sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true })).map((t) => toolCard(t, { compact: true }))));
    } else {
      replace(lists, categories.filter((c) => !filter || c.id === filter).map((c) => [
        h('a.group-head', { ...link(() => navigate({ kind: 'category', id: c.id }, { motion: 'forward' })), style: { width: 'fit-content', color: 'var(--text-2)' }, title: `Open the ${c.title} page` }, c.title, icon('ui.chevron-right', 10)),
        h('div.tool-grid', tools.filter((t) => t.category === c.id).map((t) => toolCard(t, { compact: true }))),
      ]));
    }
  };
  const select = (label, key, value, options) => h('label.row', h('span.dim', label), h('select.input', { 'aria-label': label, onchange: (e) => { setSetting(key, e.target.value); paint(); } }, options.map(([v, text]) => h('option', { value: v, selected: v === value }, text))));
  paint();
  return [
    h('div.group-head', { style: { marginTop: '34px', flexWrap: 'wrap' } }, h('span', 'All tools'), count, h('span.grow'),
      select('Filter by:', 'allToolsFilter', filter, [['', 'All categories'], ...categories.map((c) => [c.id, c.title])]),
      select('Sort by:', 'allToolsOrder', order, [['category', 'Category'], ['name', 'Name']])),
    lists,
  ];
}

function homePage() {
  return takeDrops(pageShell('All tools', 'Say what you need in the search box, or drop a file here to see what can be done with it.', surfaceSections(), quickStart(), allTools()));
}

/** What surfaces put on the home page (Workspaces, Recipes): side by side where there is room. */
function surfaceSections() {
  const parts = SURFACES.map((surface) => surface.home?.(shell)).filter((part) => part && !(Array.isArray(part) && !part.length));
  return parts.length > 1 ? h('div.home-surfaces', parts.map((part) => h('div', part))) : parts;
}

// MARK: Tools for dropped files

let fileResults = null;
function paintFileResults() {
  if (!fileResults?.isConnected) return;
  if (!search.results.length) {
    replace(fileResults, infoBar('info', 'No matching tool.', search.query.trim() ? 'Press Enter to save this search for later.' : 'Nothing in Toolshed takes this kind of file yet.'));
    return;
  }
  replace(fileResults, search.results.map((tool, index) => toolCard(tool, { highlighted: !!search.query.trim() && index === search.highlighted })));
}

function filesPage() {
  const n = search.files.length;
  const remove = (file) => {
    search.files = search.files.filter((f) => f !== file);
    if (!search.files.length) { clearSearch(); return; }
    navigate({ kind: 'files' }, { push: false, motion: '' });
    runSearch();
  };
  fileResults = h('div.rows');
  const page = pageShell(`Tools for ${n === 1 ? 'this file' : 'these files'}`, 'Pick a tool to open it with the files loaded. Type in the search box to narrow the list.',
    h('div.row.wrap', { style: { marginBottom: '14px' } }, search.files.map((file) => h('span.file-chip', { title: file }, icon('ui.document', 16), h('span.clip', baseName(file)), h('button.x', { type: 'button', title: 'Remove', 'aria-label': `Remove ${baseName(file)}`, onclick: () => remove(file) }, icon('ui.close', 10)))),
      button('Clear', { subtle: true, onClick: clearSearch })),
    fileResults);
  route.files = [...search.files]; // so Back and Forward can show this list again
  paintFileResults();
  return takeDrops(page);
}

// MARK: Category

function categoryPage(id) {
  const category = categoryById.get(id);
  if (!category) return homePage();
  const list = tools.filter((t) => t.category === id);
  return takeDrops(pageShell(category.title, plural(list.length, 'tool'), h('div.rows', list.map((tool) => toolCard(tool)))));
}

// MARK: Tool pages

let pinHost = null;
function paintPin() {
  const tool = byId.get(route.id);
  if (!pinHost || !tool) return;
  const pinned = isPinned(tool);
  replace(pinHost, button(pinned ? 'Unpin' : 'Pin', { icon: pinned ? 'ui.unpin' : 'ui.pin', subtle: true, title: pinned ? 'Remove from Quick start and the navigation pane' : 'Keep in Quick start and the navigation pane', onClick: () => togglePin(tool) }));
}

function toolPage(id, files) {
  const tool = byId.get(id);
  const token = pageToken;
  const category = categoryById.get(tool.category);
  const body = h('div.col', { style: { gap: '12px' } });
  pinHost = h('div');
  const page = h('div.page', h('div.page-head',
    h('h1.crumbs', h('a', link(() => navigate({ kind: 'category', id: category.id }, { motion: 'backward' })), category.title), icon('ui.chevron-right', 16), h('span', tool.name)), pinHost),
  h('div.page-sub', tool.summary), body);
  page.style.minHeight = '100%';
  paintPin();
  if (!tool.built) {
    replace(body, infoBar('info', 'Not on Windows yet.', 'This tool is in the catalog and search already finds it, but it has no Windows version yet.'));
    return page;
  }
  const load = async () => {
    let described;
    try { described = await invoke('tool_ui', { id }); } catch (e) { replace(body, infoBar('error', '', String(e))); return; }
    if (token !== pageToken) return; // the user has already moved on
    pageApi?.close();
    const api = (pageApi = makeApi(tool, files));
    const { ui, missing } = described;
    const root = h('div.col', { style: { gap: '12px' } });
    replace(body, missingBar(missing, load), root);
    try {
      // A custom page, or a standard one with its own module on top (`own_view()` in its ui).
      if (ui.kind === 'custom' || ui.view === true || OWN_VIEW.has(id)) {
        const module = await import(`./tools/${ui.kind === 'custom' ? ui.view : id}.js`);
        if (token !== pageToken) return;
        const cleanup = await module.default(root, api, ui);
        if (typeof cleanup === 'function') api.onClose(cleanup);
      } else if (ui.kind === 'files') {
        (await import('./files-tool.js')).default(root, api, ui);
      } else {
        (await import('./text-tool.js')).default(root, api, ui);
      }
    } catch (e) {
      console.error(e);
      replace(root, infoBar('error', 'This page couldn’t be shown.', e?.message || String(e)));
    }
  };
  load();
  return page;
}

// MARK: Accent color
//
// Windows' own accent by default, or a color chosen in Setup. app.css draws with the shades
// Windows hands out (dark1 and dark2 on light, light2 and light3 on dark), so a chosen color is
// turned into the same set, each light or dark enough for the text that goes on or beside it.

const ACCENTS = [['Blue', '#0078d4'], ['Purple', '#8764b8'], ['Pink', '#e3008c'], ['Red', '#e81123'], ['Orange', '#f7630c'], ['Yellow', '#ffb900'], ['Green', '#10893e'], ['Gray', '#69797e']];
const chosenAccent = () => (/^#[0-9a-f]{6}$/i.test(settings.accentColor) ? settings.accentColor.toLowerCase() : '');

/** Relative luminance, as WCAG's contrast ratio uses it. */
function luminance(hex) {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
const onWhite = (hex) => 1.05 / (luminance(hex) + 0.05);

function accentShades(hex) {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const max = Math.max(r, g, b), min = Math.min(r, g, b), spread = max - min, light = (max + min) / 2;
  const hue = !spread ? 0 : (max === r ? (g - b) / spread + 6 : max === g ? (b - r) / spread + 2 : (r - g) / spread + 4) % 6;
  const saturation = !spread ? 0 : spread / (1 - Math.abs(2 * light - 1));
  const at = (l) => {
    const c = (1 - Math.abs(2 * l - 1)) * saturation;
    const x = c * (1 - Math.abs((hue % 2) - 1));
    const rgb = [[c, x, 0], [x, c, 0], [0, c, x], [0, x, c], [x, 0, c], [c, 0, x]][Math.floor(hue)];
    return '#' + rgb.map((v) => Math.round((v + l - c / 2) * 255).toString(16).padStart(2, '0')).join('');
  };
  /** The color itself, or the nearest lightness in `step`'s direction that passes. */
  const until = (step, passes) => { let l = light, color = hex; while (!passes(color) && l > 0 && l < 1) { l = Math.min(1, Math.max(0, l + step)); color = at(l); } return color; };
  // A pale color (yellow) keeps its own look on light, with black text, as long as it shows on white.
  const pale = luminance(hex) > 0.4;
  return {
    accent: hex,
    dark1: pale ? until(-0.01, (c) => onWhite(c) >= 1.7) : until(-0.01, (c) => onWhite(c) >= 4.6),
    dark2: until(-0.01, (c) => onWhite(c) >= 7),
    dark3: until(-0.01, (c) => onWhite(c) >= 11),
    light1: until(0.01, (c) => luminance(c) >= 0.3),
    light2: until(0.01, (c) => luminance(c) >= 0.42),
    light3: until(0.01, (c) => luminance(c) >= 0.6),
    onLight: pale ? '#000' : '#fff',
    onDark: '#000',
  };
}

function applyAccent(color = chosenAccent()) {
  const shades = color ? accentShades(color) : boot.accent;
  const style = document.documentElement.style;
  for (const name of ['light1', 'light2', 'light3', 'dark1', 'dark2', 'dark3']) style.setProperty(`--accent-${name}`, shades[name]);
  style.setProperty('--accent-base', shades.accent);
  // With Windows' color, app.css's own text colors apply.
  for (const [property, value] of [['--accent-on-light', shades.onLight], ['--accent-on-dark', shades.onDark]]) {
    if (value) style.setProperty(property, value);
    else style.removeProperty(property);
  }
}

function accentCard() {
  const name = h('span.dim');
  const custom = h('input.swatch-custom', { type: 'color', title: 'Custom color', 'aria-label': 'Custom color' });
  const choose = (color) => { setSetting('accentColor', color || null); applyAccent(); paint(); };
  const swatch = (label, color) => h('button.swatch', { type: 'button', role: 'radio', title: label, 'aria-label': label, 'data-color': color, onclick: () => choose(color) });
  const group = h('div.swatches', { role: 'radiogroup', 'aria-label': 'Accent color' }, swatch('Windows accent color', ''), ACCENTS.map(([label, color]) => swatch(label, color)));
  group.firstChild.style.background = boot.accent.accent;
  group.firstChild.append(icon('ui.window', 14));
  for (const button of [...group.children].slice(1)) button.style.background = button.dataset.color;
  function paint() {
    const now = chosenAccent();
    for (const button of group.children) button.classList.toggle('on', button.dataset.color === now);
    const preset = ACCENTS.find(([, color]) => color === now);
    name.textContent = preset ? preset[0] : now ? now.toUpperCase() : 'Windows';
    custom.value = now || boot.accent.accent;
    custom.classList.toggle('on', !!now && !preset);
  }
  custom.addEventListener('input', () => applyAccent(custom.value));
  custom.addEventListener('change', () => choose(custom.value));
  paint();
  return settingCard('paintpalette', 'Accent color', 'Follow Windows, pick a color, or make your own.', name, group, custom);
}

// MARK: Command line and AI agents

function automationRows() {
  const rows = h('div.rows');
  const commandNote = h('div.caption', 'Checking…');
  const command = toggleSwitch(false, (on, el) => invoke('set_command_line', { on })
    // Remembered, so that installing a newer build doesn't bring back a command that was turned off.
    .then(() => { setSetting('commandOff', on ? null : true); paint(); })
    .catch((e) => { command.set(!on); toast(String(e), { kind: 'error', duration: 8000 }); paint(); }));
  const agents = toggleSwitch(settings.mcpOff !== true, (on) => { setSetting('mcpOff', on ? null : true); paint(); });
  command.input.disabled = true;
  const connect = h('div.rows');
  const card = (title, caption, control) => h('div.setting', icon('chevron.left.forwardslash.chevron.right', 20), h('div.what', h('div', title), caption), h('div.control', control));
  rows.append(
    card('The toolshed command', commandNote, command.el),
    card('AI agents (MCP)', h('div.caption', 'Agents you connect can run the file tools and open tools here. Cloud agents send file names and results to their provider.'), agents.el),
    connect);
  let status = null;
  function line(title, text, label) {
    const copy = copyButton(text, { label });
    copy.setAttribute('aria-label', `${label} for ${title.replace('Connect ', '')}`);
    return settingCard('ui.copy', title, null, copy);
  }
  async function paint() {
    status = await invoke('automation_status');
    command.set(status.on);
    command.input.disabled = !status.on && (!status.exists || !!status.other);
    commandNote.textContent = status.other ? `${status.other} is another program’s toolshed, so your PATH is left alone.`
      : !status.exists ? 'toolshed.exe isn’t beside this copy of Toolshed.'
      : status.on ? 'On your PATH. Open a new terminal and try “toolshed --help”.'
      : 'Run the file tools from a terminal or a script.';
    replace(connect, settings.mcpOff !== true && status.exists && [
      line('Connect Claude Code', status.claude, 'Copy command'),
      line('Connect Codex', status.codex, 'Copy command'),
      line('Connect other apps', status.config, 'Copy config'),
    ]);
  }
  paint();
  return rows;
}

// MARK: Setup

function settingCard(glyph, title, caption, ...control) {
  return h('div.setting', glyph && icon(glyph, 20), h('div.what', h('div', title), caption && h('div.caption', caption)), h('div.control', control));
}

function setupPage() {
  const token = pageToken;
  const folderLabel = h('span.dim.clip', { style: { maxWidth: '240px' } });
  const paintFolder = () => { folderLabel.textContent = settings.saveFolder ? settings.saveFolder : 'Next to the originals'; folderLabel.title = settings.saveFolder || ''; };
  paintFolder();
  const fail = (el, on) => (e) => { el.checked = !on; el.dispatchEvent(new Event('sync')); toast(String(e), { kind: 'error' }); };

  const autostart = toggleSwitch(false, (on, el) => invoke('set_autostart', { on }).catch(fail(el, on)));
  const explorer = toggleSwitch(false, (on, el) => invoke('set_explorer_menu', { on }).catch(fail(el, on)));
  invoke('integration_status').then((status) => { autostart.set(status.autostart); explorer.set(status.explorerMenu); });

  const packagesHost = h('div.rows', h('div.note', 'Checking…'));
  const paintPackages = async () => {
    const list = await invoke('packages');
    if (token !== pageToken) return;
    replace(packagesHost, list.map((p) => settingCard('ui.box', p.name,
      [p.usedBy,
        !p.installed && p.downloadBytes && h('div', { style: { marginTop: '2px' } }, `A ${formatBytes(p.downloadBytes)} download from gyan.dev, under the GPL version 3.`),
        !p.installed && !p.downloadBytes && p.winget && h('div.mono.selectable', { style: { marginTop: '2px' } }, p.command)],
      p.installed ? h('span.row', { style: { color: 'var(--ok)' }, title: p.path }, icon('ui.check-circle', 16), p.included ? 'Included with Toolshed' : 'Installed')
        // Toolshed fetches FFmpeg itself.
        : p.downloadBytes ? downloadControl(p, paintPackages)
        // winget doesn't carry it (Ghostscript): the tools work without, so only point to it.
        : !p.winget ? button('Download page', { icon: 'ui.open', onClick: () => invoke('open_url', { url: p.page }) })
        : button('Install', { ariaLabel: `Install ${p.name}`, onClick: () => invoke('install_package', { id: p.id }).catch((e) => toast(String(e), { kind: 'error' })) }))));
  };
  paintPackages();

  return pageShell('Setup', null,
    h('div.group-head', 'Appearance'),
    h('div.rows', accentCard()),
    h('div.group-head', 'Startup'),
    h('div.rows',
      settingCard('ui.startup', 'Launch Toolshed at sign-in', 'Starts in the notification area, so opening it is instant.', autostart.el),
      settingCard('ui.window', 'Keep Toolshed running when the window is closed', 'Clipboard history and Mouse fixes only work while Toolshed is running. Quit from the notification-area icon.', toggleSwitch(settings.closeToTray !== false, (on) => setSetting('closeToTray', on)).el)),
    h('div.group-head', 'Results'),
    h('div.rows',
      settingCard('ui.folder', 'Default location', 'Where tools save what they make.', folderLabel,
        button('Next to originals', { onClick: () => { setSetting('saveFolder', null); paintFolder(); } }),
        button('Choose…', { onClick: async () => { const folder = await pickFolder('Save results in'); if (folder) { setSetting('saveFolder', folder); paintFolder(); } } })),
      settingCard('ui.info', 'Notify me when a long job finishes', 'Only when Toolshed is in the background. The taskbar button shows progress while a job runs.', toggleSwitch(settings.notifyWhenDone !== false, (on) => setSetting('notifyWhenDone', on)).el)),
    h('div.group-head', 'Windows'),
    h('div.rows',
      settingCard('ui.folder-open', 'Show “Open in Toolshed” in File Explorer', 'On the right-click menu of files and folders (under “Show more options”) and in Send to.', explorer.el),
      settingCard('ui.search', 'Find a tool from anywhere', 'Ctrl+Shift+Space opens Toolshed with the search ready.', toggleSwitch(settings.hotkey === true, (on, el) => invoke('set_hotkey', { on }).then(() => { settings.hotkey = on; }).catch(fail(el, on))).el)),
    h('div.group-head', 'Command line and AI agents'),
    automationRows(),
    h('div.group-head', h('span.grow', 'Free packages'), button('Check again', { icon: 'ui.refresh', onClick: paintPackages })),
    packagesHost,
    h('div.note.caption', 'Some tools use these free programs. Toolshed downloads FFmpeg itself. Install runs winget in its own window, so you can see what it does.'),
    h('div.group-head', 'Missed searches'),
    h('div.rows', settingCard('ui.document', 'Search log', 'Searches that found nothing, or where you chose a result below the first, are logged on this PC, so the phrase list can be improved.', button('Show search log', { onClick: () => invoke('reveal_search_log') }))),
    h('div.group-head', 'About'),
    h('div.rows', h('div.setting', h('img', { src: 'icon.png', width: 32, height: 32, alt: '' }), h('div.what', h('div', 'Toolshed'), h('div.caption', `Version ${boot.version} for Windows · Developed by John (Yohan) Park · 2026`)),
      h('div.control', button('Licenses', { title: 'The open-source software Toolshed is built with', onClick: () => invoke('open_notices').catch((e) => toast(String(e), { kind: 'error' })) }))),
      updates.setupRows(boot.version)));
}

// MARK: Welcome

async function welcome() {
  if (settings.welcomed) return;
  const packages = await invoke('packages');
  const ffmpeg = packages.find((p) => p.id === 'ffmpeg');
  // Each line is short enough to stay on one line at the dialog's width; `text-wrap: balance`
  // (.welcome in app.css) keeps a longer one, at a larger text size, from leaving a word alone.
  const row = (glyph, title, caption, control) => h('div.setting', icon(glyph, 20), h('div.what', h('div', title), h('div.caption', caption)), control && h('div.control', control));
  const body = h('div.col.welcome', { style: { gap: '16px' } },
    h('div.row', { style: { gap: '16px' } }, h('img', { src: 'icon.png', width: 48, height: 48, alt: '' }), h('div.col', { style: { gap: '2px' } }, h('div.subtitle', 'Welcome to Toolshed'),
      h('div.dim', `${tools.filter((t) => t.built).length} everyday tools for files and media, all on this PC.`))),
    h('div.rows',
      row('ui.search', 'Say what you need', 'Type “make this video smaller” in the search box.'),
      row('arrow.down.doc', 'Drop files', 'Drop them on the window to see the tools that fit.'),
      row('list.number', 'Chain tools into recipes', 'Run several in a row, such as resize, then zip.'),
      row('ui.pin', 'Pin your favorites', 'Right-click a tool to keep it in the navigation pane.'),
      ffmpeg && !ffmpeg.installed && row('ui.video', 'Video and audio tools need FFmpeg', `A free ${formatBytes(ffmpeg.downloadBytes)} download, also in Setup.`, downloadControl(ffmpeg, null))));
  await dialog({ body, buttons: [{ label: 'Continue', value: true, accent: true }] });
  setSetting('welcomed', true);
  if (!narrow.matches) focusSearch();
}

// MARK: Requests from outside (links, files, the tray, a second launch)

function handleLaunch(request) {
  if (!request) return;
  const { kind, arg, files } = request;
  if (kind === 'tool') openTool(arg, files, 'up');
  else if (kind === 'category') navigate(categoryById.has(arg) ? { kind: 'category', id: arg } : { kind: 'home' });
  else if (kind === 'setup') navigate({ kind: 'setup' });
  else if (kind === 'files') { resetSearch(); search.files = files; navigate({ kind: 'files' }); runSearch(); }
  else if (kind === 'search') { resetSearch(); search.query = arg; queryInput.value = arg; focusSearch(); search.open = true; runSearch(); }
  else if (kind === 'find') focusSearch();
}

// MARK: Keyboard

const inTextField = (el) => el && (el.tagName === 'TEXTAREA' || el.isContentEditable || (el.tagName === 'INPUT' && !['checkbox', 'radio', 'range', 'button', 'color'].includes(el.type)));

async function undoLastSave() {
  const result = await invoke('undo_last_save');
  if (!result) { toast('Nothing to undo.'); return; }
  const { trashed, kept } = result;
  window.dispatchEvent(new CustomEvent('toolshed:undone', { detail: trashed }));
  if (!trashed.length) { toast(kept === 1 ? 'That file has changed since it was saved, so it was left alone.' : 'Those files have changed since they were saved, so they were left alone.', { kind: 'warning' }); return; }
  const what = trashed.length === 1 ? baseName(trashed[0]) : `${trashed.length} files`;
  toast(`Moved ${what} to the Recycle Bin.${kept ? ` ${plural(kept, 'changed file')} left alone.` : ''}`, {
    action: { label: 'Put back', onClick: async () => { const back = await invoke('restore', { paths: trashed }); window.dispatchEvent(new CustomEvent('toolshed:restored', { detail: back })); } },
  });
}

window.addEventListener('keydown', (e) => {
  const mod = e.ctrlKey && !e.altKey;
  if (document.querySelector('.scrim')) return; // a dialog owns the keyboard
  if (mod && (e.key.toLowerCase() === 'k' || e.key.toLowerCase() === 'e' || e.key.toLowerCase() === 'f')) { e.preventDefault(); focusSearch(); }
  else if (mod && /^[1-9]$/.test(e.key)) {
    e.preventDefault();
    const n = +e.key;
    if (n === 1) navigate({ kind: 'home' });
    else if (categories[n - 2]) navigate({ kind: 'category', id: categories[n - 2].id });
  } else if ((mod && e.key === '[') || (e.altKey && e.key === 'ArrowLeft') || e.key === 'BrowserBack') { e.preventDefault(); back(); }
  else if ((mod && e.key === ']') || (e.altKey && e.key === 'ArrowRight') || e.key === 'BrowserForward') { e.preventDefault(); forward(); }
  else if (mod && !e.shiftKey && e.key.toLowerCase() === 'o') { e.preventDefault(); chooseFiles(); }
  else if (!mod && !e.altKey && !e.defaultPrevented && (e.key === ' ' || (e.key === 'Enter' && e.target.matches?.('[data-path]'))) && previewShown(e.target)) e.preventDefault();
  else if (mod && e.key === ',') { e.preventDefault(); navigate({ kind: 'setup' }); }
  else if (mod && !e.shiftKey && e.key.toLowerCase() === 'z' && !e.defaultPrevented && !inTextField(e.target)) { e.preventDefault(); undoLastSave(); }
  else if (mod && e.key === 'Enter') { if (pageApi?.primary && !e.defaultPrevented) { e.preventDefault(); pageApi.primary(); } }
  else if (e.key === 'Escape' && !e.defaultPrevented) { if (paneOpen()) { e.preventDefault(); closePane(); } else if (pageApi?.escape) pageApi.escape(); }
  else if (mod && ['r', 'p', 'g', 'u', 'j'].includes(e.key.toLowerCase())) e.preventDefault(); // browser shortcuts that make no sense here
  else if (e.key === 'F5' || e.key === 'F3' || e.key === 'F7') e.preventDefault();
});
// The mouse's back and forward buttons.
window.addEventListener('mousedown', (e) => { if (e.button === 3 || e.button === 4) e.preventDefault(); });
window.addEventListener('mouseup', (e) => {
  if (e.button !== 3 && e.button !== 4) return;
  e.preventDefault();
  if (document.querySelector('.scrim')) return;
  e.button === 3 ? back() : forward();
});

// A sideways two-finger swipe on a touchpad goes back and forward, unless what is under the
// pointer scrolls that way itself. One swipe goes one page: the next waits for the wheel to rest.
let swipe = 0, swiped = false, swipeRest = 0;
const scrollsSideways = (from, by) => {
  for (let el = from; el instanceof Element; el = el.parentElement) {
    if (el.matches('input[type=range]')) return true;
    const room = el.scrollWidth - el.clientWidth;
    if (room > 1 && /auto|scroll/.test(getComputedStyle(el).overflowX) && (by < 0 ? el.scrollLeft > 0 : el.scrollLeft < room - 1)) return true;
  }
  return false;
};
window.addEventListener('wheel', (e) => {
  if (e.defaultPrevented || e.ctrlKey || e.shiftKey || document.querySelector('.scrim')) return;
  clearTimeout(swipeRest);
  swipeRest = setTimeout(() => { swipe = 0; swiped = false; }, 200);
  if (swiped) return;
  if (e.deltaMode !== 0 || Math.abs(e.deltaX) <= Math.abs(e.deltaY) * 1.5 || scrollsSideways(e.target, e.deltaX)) { swipe = 0; return; }
  swipe += e.deltaX;
  if (Math.abs(swipe) < 240) return;
  swiped = true;
  swipe < 0 ? back() : forward();
}, { passive: true });

/** Ctrl+O: what the tool page's own "Choose…" button does. */
function chooseFiles() {
  if (route.kind !== 'tool') return;
  if (pageApi?.choose) { pageApi.choose(); return; }
  const shown = (el) => !el.disabled && el.offsetParent;
  const named = [...pageHost.querySelectorAll('button')].find((b) => shown(b) && /^(Choose|Add|Open|Hash a file)\b[^]*…$/.test(b.textContent.trim()));
  ([...pageHost.querySelectorAll('[data-choose]')].find(shown) || named)?.click();
}

/** Space (and Enter on a result's row): a large preview of the focused file, or of the one the page is showing. */
function previewShown(target) {
  const row = target.closest?.('[data-path]');
  const free = target === document.body || target === pageHost || target === row;
  // A trim page's Space plays the clip (`api.ownSpace`), unless a file row has the keyboard.
  // A row with the keyboard previews anywhere (a recipe's results); without one, only on a tool.
  if (!free || (target !== row && (route.kind !== 'tool' || pageApi?.ownSpace))) return false;
  const rows = [...pageHost.querySelectorAll('[data-path]')].filter((el) => el.offsetParent);
  const path = row?.dataset.path ?? pageApi?.shown?.() ?? (rows.find((el) => el.classList.contains('outcome')) ?? rows[0])?.dataset.path;
  if (!path) return false;
  const paths = [...new Set(rows.filter((el) => !row || el.parentNode === row.parentNode).map((el) => el.dataset.path))];
  quickLook(paths.includes(path) ? paths : [path], path);
  return true;
}
// The page is an app, not a document: no browser menu, no dropping files into the webview itself.
window.addEventListener('contextmenu', (e) => { if (!inTextField(e.target) && !getSelection()?.toString()) e.preventDefault(); });
window.addEventListener('dragover', (e) => e.preventDefault());
window.addEventListener('drop', (e) => e.preventDefault());

// MARK: The title bar

const maxButton = document.getElementById('win-max');
document.getElementById('win-min').onclick = () => invoke('win_minimize');
maxButton.onclick = () => invoke('win_toggle_maximize');
document.getElementById('win-close').onclick = () => invoke('win_close');
listen('win', (e) => {
  if ('maximized' in e.payload) { maxButton.innerHTML = e.payload.maximized ? '&#xE923;' : '&#xE922;'; maxButton.setAttribute('aria-label', e.payload.maximized ? 'Restore' : 'Maximize'); }
  if ('focused' in e.payload) document.body.classList.toggle('inactive', !e.payload.focused);
});

// MARK: Start

applyAccent();
settleRecent(); // a Recent tool that was still open when Toolshed last closed
backButton.onclick = back;
forwardButton.onclick = forward;
navigate({ kind: 'home' }, { push: false });
queryInput.focus({ preventScroll: true });
requestAnimationFrame(() => requestAnimationFrame(async () => {
  invoke('startup_mark', { stage: 'painted' });
  listen('launch', (e) => handleLaunch(e.payload));
  for (const request of await invoke('take_launch_requests')) handleLaunch(request);
  welcome();
  updates.watch();
}));
