// Recipes: several file tools run in a row. The list, each recipe's page and the editor; the runs
// and the folder watcher live in the app (app/src/recipes.rs), so they carry on whatever is on
// screen. See "Surfaces" in app.js for what this module exports.
import { h, icon, replace, button, invoke, listen, settings, setSetting, toast, menu, dialog, onDrop, pickFiles, pickFolder, openPath, reveal, form, infoBar, missingBar, progressBar, savedResult, toggleSwitch, announce, baseName, plural } from './kit.js';

const GLYPH = 'ui.list';

export const nav = [{ label: 'Recipes', glyph: GLYPH, route: { kind: 'recipes' } }];
export const owns = (route) => ['recipes', 'recipe', 'recipe-edit'].includes(route.kind);
/** The navigation row that stays selected on this module's inner pages. */
export const section = (route) => (owns(route) ? 'recipes' : null);
export const title = (route) => (route.kind === 'recipes' ? 'Recipes' : find(route.id)?.name || (route.kind === 'recipe-edit' ? 'New recipe' : 'Recipes'));

// MARK: What the app knows

const data = { recipes: [], running: {}, reports: {}, loaded: false };
let steps = [];
let stepByKind = new Map();
let shell = null;

const find = (id) => data.recipes.find((r) => r.id === id);
const stepInfo = (kind) => stepByKind.get(kind) || { kind, title: kind, symbol: 'ui.warning', fields: [], keywords: [], requires: [] };

// Parts of the page that show a recipe's state. Each says whether it is still on screen.
const watchers = new Set();
function watch(el, paint) {
  watchers.add({ el, paint });
  paint();
  return el;
}
function notify(id) {
  for (const watcher of watchers) {
    // A page being built isn't in the document yet, so only what has been there and left is dropped.
    if (watcher.el.isConnected) watcher.seen = true;
    else if (watcher.seen) { watchers.delete(watcher); continue; }
    watcher.paint(id);
  }
}

async function load() {
  const state = await invoke('recipes_state');
  Object.assign(data, state, { loaded: true });
  notify();
  shell?.paintNav();
}

/** Repaints a page of this module, or the home page, after the saved recipes changed. */
function repaint() {
  const route = shell?.route;
  if (!route) return;
  // The editor holds a draft of its own.
  if (route.kind === 'home' || route.kind === 'recipes' || route.kind === 'recipe') shell.refresh();
}

listen('recipes', async ({ payload }) => {
  if (payload.type === 'progress') {
    data.running[payload.id] = { fraction: payload.fraction, step: payload.step };
    delete data.reports[payload.id];
    notify(payload.id);
  } else if (payload.type === 'done') {
    delete data.running[payload.id];
    data.reports[payload.id] = payload.report;
    notify(payload.id);
    const recipe = find(payload.id);
    const { saved, failures, cancelled } = payload.report;
    if (recipe) announce(cancelled ? `${recipe.name} cancelled.` : `${recipe.name} finished. ${plural(saved.length, 'file')} saved${failures.length ? `, ${plural(failures.length, 'problem')}` : ''}.`);
  } else if (payload.type === 'changed') {
    await load();
  }
});

// Ctrl+Z moved results to the Recycle Bin, or Put back brought them back.
const undone = new Map(); // path → the report it was taken out of
window.addEventListener('toolshed:undone', (e) => {
  for (const [id, report] of Object.entries(data.reports)) {
    const gone = report.saved.filter((p) => e.detail.includes(p));
    if (!gone.length) continue;
    for (const path of gone) undone.set(path, id);
    data.reports[id] = { ...report, saved: report.saved.filter((p) => !gone.includes(p)) };
    notify(id);
  }
});
window.addEventListener('toolshed:restored', (e) => {
  for (const path of e.detail) {
    const id = undone.get(path);
    if (!id || !data.reports[id]) continue;
    undone.delete(path);
    data.reports[id] = { ...data.reports[id], saved: [...data.reports[id].saved, path] };
    notify(id);
  }
});

Promise.all([
  invoke('recipe_steps').then((list) => { steps = list; stepByKind = new Map(list.map((s) => [s.kind, s])); }),
  load(),
]).then(repaint).catch((e) => console.error(e));

// MARK: Shared pieces

const edit = (id) => shell.navigate({ kind: 'recipe-edit', id, fresh: true }, { motion: 'forward' });
const open = (id, files) => shell.navigate({ kind: 'recipe', id }, { files, motion: 'forward' });

const pinnedIds = () => (Array.isArray(settings.pinnedRecipes) ? settings.pinnedRecipes : []);
const isPinned = (id) => pinnedIds().includes(id);
function togglePin(id) {
  setSetting('pinnedRecipes', isPinned(id) ? pinnedIds().filter((p) => p !== id) : [...pinnedIds(), id]);
  announce(isPinned(id) ? 'Pinned to Quick start.' : 'Removed from Quick start.');
  shell?.paintNav();
  repaint();
}

async function remove(recipe) {
  const yes = await dialog({ title: `Delete “${recipe.name}”?`, body: 'Files it has already made are kept.', buttons: [{ label: 'Delete recipe', value: true, accent: true }, { label: 'Cancel', value: false }] });
  if (!yes) return;
  try { await invoke('recipe_delete', { id: recipe.id }); } catch (e) { toast(String(e), { kind: 'error' }); return; }
  if (isPinned(recipe.id)) setSetting('pinnedRecipes', pinnedIds().filter((p) => p !== recipe.id));
  data.recipes = data.recipes.filter((r) => r.id !== recipe.id);
  if (shell.route.id === recipe.id) shell.navigate({ kind: 'recipes' }, { push: false });
  else repaint();
}

async function chooseAndRun(recipe) {
  if (recipe.check.problem) return;
  const files = await pickFiles({ multiple: true, accepts: recipe.check.accepts, title: `Run ${recipe.name}` });
  if (files.length) run(recipe.id, files);
}

const run = (id, files) => invoke('recipe_run', { id, files }).catch((e) => toast(String(e), { kind: 'error' }));

function actions(recipe, at) {
  menu(at, [
    { label: 'Open', icon: 'ui.open', onClick: () => open(recipe.id) },
    { label: 'Run…', icon: 'ui.play', disabled: !!recipe.check.problem || !!data.running[recipe.id], onClick: () => { open(recipe.id); chooseAndRun(recipe); } },
    { label: 'Edit', icon: 'ui.edit', onClick: () => edit(recipe.id) },
    { label: isPinned(recipe.id) ? 'Unpin from Quick start' : 'Pin to Quick start', icon: isPinned(recipe.id) ? 'ui.unpin' : 'ui.pin', onClick: () => togglePin(recipe.id) },
    '-',
    { label: 'Delete…', icon: 'ui.delete', onClick: () => remove(recipe) },
  ]);
}

/** A recipe's tools as their icons, in the order they run. */
function stepIcons(recipe) {
  const shown = 7;
  return h('div.recipe-icons', { role: 'img', 'aria-label': `Steps: ${recipe.steps.map((s) => stepInfo(s.kind).title).join(', then ')}` },
    recipe.steps.slice(0, shown).map((step, i) => {
      const info = stepInfo(step.kind);
      return [i > 0 && h('span.to', icon('ui.chevron-right', 8)), h('span.one', { title: info.title }, icon(info.symbol, 16))];
    }),
    recipe.steps.length > shown && h('span.caption', `+${recipe.steps.length - shown}`));
}

/** One recipe as a card: open it, drop files on it, or use its menu. */
function recipeCard(recipe, { compact = false, menuButton = false } = {}) {
  const state = h('span.recipe-state');
  const more = button('', {
    icon: 'ui.more', subtle: true, title: `More actions for ${recipe.name}`,
    onClick: (e) => { e.stopPropagation(); actions(recipe, e.currentTarget); },
  });
  more.addEventListener('keydown', (e) => e.stopPropagation());
  const card = h(`div.setting.go.recipe-card${compact ? '.compact' : ''}`, {
    role: 'button', tabIndex: 0, 'aria-label': `${recipe.name}, recipe`,
    onclick: () => open(recipe.id),
    oncontextmenu: (e) => { e.preventDefault(); actions(recipe, { x: e.clientX, y: e.clientY }); },
  }, icon(GLYPH, 20),
  h('div.what', h('div.clip', recipe.name), !compact && stepIcons(recipe), !compact && recipe.note && h('div.caption.clip', recipe.note)),
  state, menuButton && more, h('span.chev', icon('ui.chevron-right', 12)));
  onDrop(card, (files) => open(recipe.id, files));
  return watch(card, () => replace(state,
    data.running[recipe.id] ? h('div.spinner', { role: 'progressbar', 'aria-label': 'Running' })
      : recipe.watch ? h('span.dim', { title: 'Watching a folder', role: 'img', 'aria-label': 'Watching a folder' }, icon('ui.eye', 16)) : null));
}

function newCard() {
  return h('div.setting.go.recipe-card.recipe-new', { role: 'button', tabIndex: 0, onclick: () => edit('new') }, icon('ui.add', 20), h('div.what', 'New recipe'));
}

// MARK: Home

export function home(s) {
  shell = s;
  if (!data.loaded) return null;
  return [
    h('div.group-head', h('span.grow', 'Recipes'), button('Show all', { subtle: true, small: true, onClick: () => shell.navigate({ kind: 'recipes' }) })),
    // Two recipes and the way to make another.
    h('div.recipe-shelf', data.recipes.slice(0, 2).map((r) => recipeCard(r)), newCard()),
  ];
}

function pinnedCards(s) {
  shell = s;
  return pinnedIds().map(find).filter(Boolean).map((r) => recipeCard(r, { compact: true }));
}
export { pinnedCards as pinned };

export function pinnedNav(s) {
  shell = s;
  return pinnedIds().map(find).filter(Boolean).map((r) => ({
    label: r.name,
    glyph: GLYPH,
    route: { kind: 'recipe', id: r.id },
    onContextMenu: (e) => {
      e.preventDefault();
      menu({ x: e.clientX, y: e.clientY }, [{ label: 'Unpin', icon: 'ui.unpin', onClick: () => togglePin(r.id) }]);
    },
  }));
}

// MARK: The pages

export function page(route, s, files) {
  shell = s;
  if (route.kind === 'recipe-edit' && data.loaded) return editorPage(route);
  if (route.kind === 'recipe' && find(route.id)) return recipePage(find(route.id), files);
  return listPage();
}

function listPage() {
  const body = !data.loaded ? h('div.note', 'Loading…')
    : data.recipes.length ? h('div.rows', data.recipes.map((r) => recipeCard(r, { menuButton: true })))
      : h('section.drop', h('div.big', icon(GLYPH, 36)), h('div.strong', 'No recipes yet'), h('div.caption', 'Make one to run several tools in a row.'));
  return shell.takeDrops(shell.pageShell('Recipes', 'A recipe runs several tools in a row, such as resize, compress, then zip.',
    h('div.row', { style: { marginBottom: '12px' } }, button('New recipe', { icon: 'ui.add', accent: true, onClick: () => edit('new') })),
    body));
}

const link = (go) => ({ role: 'link', tabIndex: 0, onclick: go, onkeydown: (e) => { if (e.key === 'Enter' && !e.ctrlKey) go(); } });

function crumbs(...parts) {
  return h('h1.crumbs', h('a', link(() => shell.navigate({ kind: 'recipes' }, { motion: 'backward' })), 'Recipes'),
    parts.map((part) => [icon('ui.chevron-right', 16), part]));
}

/** Keys for the page that is showing; the shell's own handler knows nothing of surface pages. */
function keys(handler) {
  const listener = (e) => {
    if (document.querySelector('.scrim') || document.querySelector('.menu') || e.defaultPrevented) return;
    handler(e);
  };
  window.addEventListener('keydown', listener);
  return () => window.removeEventListener('keydown', listener);
}

function recipePage(recipe, files) {
  const pinButton = h('div');
  const paintPin = () => replace(pinButton, button(isPinned(recipe.id) ? 'Unpin' : 'Pin', {
    icon: isPinned(recipe.id) ? 'ui.unpin' : 'ui.pin', subtle: true,
    title: isPinned(recipe.id) ? 'Remove from Quick start' : 'Add to Quick start on the home page',
    onClick: () => { togglePin(recipe.id); pinButton.querySelector('button')?.focus(); },
  }));
  paintPin();
  const missing = h('div.col');
  const runArea = h('div.col');
  const results = h('div.col');
  const noun = recipe.check.noun;

  const idle = () => {
    const problem = recipe.check.problem;
    return [
      problem && infoBar('error', 'This recipe can’t run.', problem, button('Edit', { onClick: () => edit(recipe.id) })),
      h('section.drop', h('div.big', icon('arrow.down.doc', 36)),
        h('div.strong', { style: { fontSize: '16px' } }, `Drop ${noun} here`),
        h('div.caption', 'Your originals stay as they are. Results are saved next to them.'),
        button('Choose files…', { accent: true, disabled: !!problem, title: 'Ctrl+Enter', onClick: () => chooseAndRun(recipe) })),
    ];
  };

  // The running card is built once and then updated, so Cancel keeps its focus.
  let running = null;
  let shownReport;
  const paintRun = (id) => {
    if (id && id !== recipe.id) return;
    const now = data.running[recipe.id];
    if (now) {
      if (!running) {
        const bar = progressBar();
        const step = h('div.caption');
        running = { bar, step };
        replace(runArea, h('section.card.col', h('div.strong', `Running ${recipe.name}…`), step, bar.el,
          h('div.row', button('Cancel', { title: 'Esc', onClick: () => invoke('recipe_cancel', { id: recipe.id }) }))));
        replace(results);
        shownReport = undefined;
      }
      running.bar.set(now.fraction > 0 ? now.fraction : null);
      running.step.textContent = now.step ? `${now.step} · ${Math.round(now.fraction * 100)}%` : 'Starting…';
    } else {
      if (running || !runArea.childElementCount) replace(runArea, idle());
      running = null;
      const report = data.reports[recipe.id];
      if (report !== shownReport) {
        shownReport = report;
        replace(results, report ? outcome(report) : null);
      }
    }
  };

  const el = h('div.page', { style: { minHeight: '100%' } },
    h('div.page-head', crumbs(h('span', recipe.name)), pinButton,
      button('Edit', { icon: 'ui.edit', subtle: true, title: 'Edit the steps', onClick: () => edit(recipe.id) }),
      button('Delete', { icon: 'ui.delete', subtle: true, title: 'Delete this recipe', onClick: () => remove(recipe) })),
    h('div.page-sub', recipe.note || 'Each step works on what the one before it made.'),
    h('div.col', { style: { gap: '12px' } },
      h('ol.recipe-chain.card', { 'aria-label': 'Steps' }, recipe.steps.map((step, i) => {
        const info = stepInfo(step.kind);
        return h('li', i > 0 && h('span.to', icon('ui.chevron-right', 10)), icon(info.symbol, 16), h('span', info.title));
      })),
      recipe.watch && infoBar('info', 'Watching a folder.', `New files in ${recipe.watch} run through these steps while Toolshed is open. Results go in its Processed folder.`,
        button('Open folder', { icon: 'ui.folder-open', onClick: () => openPath(recipe.watch) })),
      missing, runArea, results));

  checkMissing(recipe, missing);
  watch(runArea, paintRun);
  onDrop(el, (dropped) => {
    if (recipe.check.problem) { toast(recipe.check.problem, { kind: 'warning' }); return; }
    if (data.running[recipe.id]) { toast('This recipe is already running.'); return; }
    run(recipe.id, dropped);
  }, (over) => el.querySelector('.drop')?.classList.toggle('drop-target', over));
  if (files?.length && !recipe.check.problem) run(recipe.id, files);

  const close = keys((e) => {
    if (e.ctrlKey && e.key === 'Enter') { e.preventDefault(); if (!data.running[recipe.id]) chooseAndRun(recipe); }
    else if (e.key === 'Escape' && data.running[recipe.id]) { e.preventDefault(); invoke('recipe_cancel', { id: recipe.id }); }
  });
  return { el, close };
}

/** The programs a recipe's steps still need, with the button that gets each. */
async function checkMissing(recipe, host) {
  const tools = [...new Set(recipe.steps.map((s) => stepByKind.get(s.kind)).filter((s) => s?.requires.length).map((s) => s.tool))];
  const found = new Map();
  for (const id of tools) {
    try { for (const need of (await invoke('tool_ui', { id })).missing) found.set(need.id, need); } catch { /* the step will say what it needs when it runs */ }
  }
  replace(host, missingBar([...found.values()], () => checkMissing(recipe, host)));
}

function outcome(report) {
  const { saved, failures, cancelled } = report;
  const shown = 12;
  return [
    saved.length > 0 && infoBar('success', saved.length === 1 ? 'Saved 1 file.' : `Saved ${saved.length} files.`, saved.length === 1 ? baseName(saved[0]) : '',
      button('Show in File Explorer', { onClick: () => reveal(saved[0]) })),
    saved.length > 0 && h('section.card', saved.slice(0, shown).map((path) => savedResult(path)),
      saved.length > shown && h('div.caption', `and ${saved.length - shown} more`),
      h('div.caption', 'Drag a result to File Explorer or another app.')),
    cancelled && infoBar('info', 'Cancelled.', saved.length ? 'What had already finished was saved.' : 'Nothing was saved.'),
    failures.slice(0, 20).map((line) => infoBar('error', '', line)),
    failures.length > 20 && h('div.caption', `and ${failures.length - 20} more problems`),
  ];
}

// MARK: The editor

// Unsaved work, so going away and coming Back finds it again.
const drafts = new Map();

const blank = () => ({ id: '', name: '', note: '', steps: [], watch: null });
const newStep = (kind) => ({
  id: `s${Date.now().toString(36)}${Math.random().toString(36).slice(2, 7)}`,
  kind,
  options: Object.fromEntries(stepInfo(kind).fields.filter((f) => f.type !== 'note').map((f) => [f.id, f.default])),
});

function editorPage(route) {
  const key = route.id;
  if (route.fresh) { drafts.delete(key); delete route.fresh; }
  if (!drafts.has(key)) {
    const saved = find(key);
    drafts.set(key, saved ? structuredClone({ ...blank(), ...saved, note: saved.note || '', check: undefined }) : blank());
  }
  const draft = drafts.get(key);
  const isNew = !find(key);
  let check = { problem: 'Add a step.', fits: steps.map((s) => s.kind), suggested: [] };
  let sequence = 0;

  const save = button('Save', { accent: true, title: 'Ctrl+Enter' });
  const problem = h('div');
  const paintSave = () => {
    save.disabled = !draft.name.trim() || !!check.problem;
    replace(problem, draft.steps.length && check.problem ? infoBar('error', '', check.problem) : null);
  };
  const recheck = async () => {
    const mine = ++sequence;
    const result = await invoke('recipe_check', { recipe: { ...draft, note: draft.note || null } });
    if (mine !== sequence) return;
    check = result;
    paintSave();
    paintLibrary();
  };

  // The steps, in order.
  const list = h('ol.recipe-steps', { 'aria-label': 'Steps, in the order they run' });
  const empty = h('div.recipe-empty', 'Click a tool to add it, or drag it here.');

  const changed = () => { paintSteps(); recheck(); };
  const insert = (kind, at = draft.steps.length) => {
    draft.steps.splice(at, 0, newStep(kind));
    announce(`${stepInfo(kind).title} added as step ${at + 1} of ${draft.steps.length}.`);
    changed();
  };
  const move = (from, to, focus) => {
    if (to < 0 || to >= draft.steps.length || to === from) return;
    const [step] = draft.steps.splice(from, 1);
    draft.steps.splice(to, 0, step);
    announce(`${stepInfo(step.kind).title} moved to step ${to + 1} of ${draft.steps.length}.`);
    changed();
    const row = list.children[to];
    const wanted = row?.querySelector(`[data-act="${focus}"]`);
    (wanted && !wanted.disabled ? wanted : row?.querySelector('[data-act="grip"]'))?.focus();
  };
  const removeStep = (index) => {
    const [step] = draft.steps.splice(index, 1);
    announce(`${stepInfo(step.kind).title} removed.`);
    changed();
    (list.children[Math.min(index, draft.steps.length - 1)]?.querySelector('[data-act="remove"]') || search).focus();
  };

  function stepRow(step, index) {
    const info = stepInfo(step.kind);
    const act = (name, glyph, label, disabled, onClick) => {
      const el = button('', { icon: glyph, subtle: true, title: label, disabled, onClick });
      el.dataset.act = name;
      return el;
    };
    const grip = act('grip', 'ui.list', `Reorder ${info.title}: drag, or press Alt+Up or Alt+Down`, false, null);
    grip.classList.add('grip');
    const row = h('li.card', {
      onkeydown: (e) => {
        if (!e.altKey || (e.key !== 'ArrowUp' && e.key !== 'ArrowDown')) return;
        e.preventDefault();
        move(index, index + (e.key === 'ArrowUp' ? -1 : 1), e.target.dataset?.act || 'grip');
      },
    }, h('div.row.recipe-step-head', grip, h('span.dim.num', `${index + 1}`), icon(info.symbol, 16), h('span.strong.grow.clip', info.title),
      act('up', 'ui.up', `Move ${info.title} up`, index === 0, () => move(index, index - 1, 'up')),
      act('down', 'ui.down', `Move ${info.title} down`, index === draft.steps.length - 1, () => move(index, index + 1, 'down')),
      act('remove', 'ui.close', `Remove ${info.title}`, false, () => removeStep(index))));
    if (info.fields.length) {
      const options = form(info.fields, (values) => { step.options = { ...values }; recheck(); }, step.options);
      row.append(options.el);
    }
    dragging(grip, () => info.title, (to) => move(index, to > index ? to - 1 : to, 'grip'));
    return row;
  }
  function paintSteps() {
    replace(list, draft.steps.map(stepRow));
    empty.hidden = !!draft.steps.length;
  }

  // Dragging a step, or a tool from the list, with the pointer. (File drops take over the page's own
  // drag events, so this uses pointer events.)
  const stepsColumn = h('div.recipe-main');
  function dropIndex(y) {
    const rows = [...list.children];
    const at = rows.findIndex((row) => { const r = row.getBoundingClientRect(); return y < r.top + r.height / 2; });
    return at < 0 ? rows.length : at;
  }
  function dragging(handle, label, dropped) {
    handle.addEventListener('pointerdown', (down) => {
      if (down.button !== 0) return;
      let ghost = null;
      const marker = h('li.recipe-marker', { 'aria-hidden': 'true' });
      const over = (e) => {
        const r = stepsColumn.getBoundingClientRect();
        return e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
      };
      const moved = (e) => {
        if (!ghost) {
          if (Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) < 6) return;
          ghost = document.body.appendChild(h('div.recipe-ghost.acrylic', label()));
          handle.setPointerCapture?.(down.pointerId);
        }
        ghost.style.left = `${e.clientX + 12}px`;
        ghost.style.top = `${e.clientY + 8}px`;
        marker.remove();
        if (over(e)) { list.insertBefore(marker, list.children[dropIndex(e.clientY)] || null); empty.classList.add('drop-target'); } else empty.classList.remove('drop-target');
        const page = document.getElementById('page');
        const bounds = page.getBoundingClientRect();
        if (e.clientY > bounds.bottom - 40) page.scrollTop += 14;
        else if (e.clientY < bounds.top + 40) page.scrollTop -= 14;
      };
      const end = (e) => {
        removeEventListener('pointermove', moved);
        removeEventListener('pointerup', end);
        removeEventListener('pointercancel', end);
        empty.classList.remove('drop-target');
        marker.remove();
        if (!ghost) return;
        ghost.remove();
        // The click that ends a drag must not also add the tool.
        const swallow = (click) => { click.stopPropagation(); click.preventDefault(); };
        addEventListener('click', swallow, { capture: true, once: true });
        setTimeout(() => removeEventListener('click', swallow, true));
        if (e.type === 'pointerup' && over(e)) dropped(dropIndex(e.clientY));
      };
      addEventListener('pointermove', moved);
      addEventListener('pointerup', end);
      addEventListener('pointercancel', end);
    });
  }

  // The tools to add.
  const search = h('input.input', { type: 'text', placeholder: 'Search tools', spellcheck: false, 'aria-label': 'Search tools to add', oninput: () => paintLibrary() });
  const library = h('div.recipe-library');
  const tile = (info) => {
    const fits = check.fits.includes(info.kind);
    const el = h(`button.recipe-tool${fits ? '' : '.unfit'}`, {
      type: 'button', 'data-kind': info.kind, title: fits ? info.summary : `${info.summary} Can’t follow the last step; drag it earlier.`,
      'aria-label': fits ? `Add ${info.title}` : `${info.title}, can’t follow the last step`, 'aria-disabled': fits ? null : 'true',
      onclick: () => { if (check.fits.includes(info.kind)) insert(info.kind); },
    }, icon(info.symbol, 16), h('span', info.title));
    dragging(el, () => info.title, (at) => insert(info.kind, at));
    return el;
  };
  function paintLibrary() {
    const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
    const found = steps.filter((s) => { const text = [s.title, s.summary, ...s.keywords].join(' ').toLowerCase(); return words.every((w) => text.includes(w)); });
    // Repainting the tiles must not throw the keyboard back to the top of the page.
    const focused = library.contains(document.activeElement) ? document.activeElement.dataset.kind : null;
    const scroll = library.scrollTop;
    const suggested = !words.length && check.suggested.length;
    replace(library,
      suggested ? [h('div.caption.strong', 'Suggested'), check.suggested.map((kind) => tile(stepInfo(kind))), h('div.caption.strong', 'All tools')] : null,
      found.length ? found.map(tile) : h('div.caption', `No recipe step matches “${search.value}”.`));
    library.scrollTop = scroll;
    if (focused) library.querySelector(`[data-kind="${focused}"]`)?.focus();
  }

  const name = h('input.input', { type: 'text', value: draft.name, placeholder: 'Recipe name', spellcheck: false, 'aria-label': 'Name', style: { width: '100%' }, oninput: (e) => { draft.name = e.target.value; paintSave(); } });
  const note = h('textarea.input', { value: draft.note, rows: 2, placeholder: 'Description (optional)', 'aria-label': 'Description', style: { width: '100%' }, oninput: (e) => { draft.note = e.target.value; } });

  const folderRow = h('div');
  const watching = toggleSwitch(!!draft.watch, async (on) => {
    draft.watch = on ? await pickFolder('Watch this folder') : null;
    if (on && !draft.watch) watching.set(false);
    paintFolder();
  });
  watching.input.setAttribute('aria-label', 'Watch a folder');
  function paintFolder() {
    replace(folderRow, draft.watch ? h('div.setting', icon('ui.folder', 20), h('div.what', h('div.clip', { title: draft.watch }, draft.watch)),
      button('Change…', { onClick: async () => { const folder = await pickFolder('Watch this folder'); if (folder) { draft.watch = folder; paintFolder(); } } })) : null);
  }

  const leave = () => { drafts.delete(key); shell.back(); };
  let saving = false;
  const commit = async () => {
    if (save.disabled || saving) return;
    saving = true;
    try {
      const saved = await invoke('recipe_save', { recipe: { ...draft, note: draft.note || null } });
      const at = data.recipes.findIndex((r) => r.id === saved.id);
      if (at < 0) data.recipes.push(saved); else data.recipes[at] = saved;
      drafts.delete(key);
      if (isNew) shell.navigate({ kind: 'recipe', id: saved.id }, { push: false, motion: 'backward' });
      else shell.back();
    } catch (e) { toast(String(e), { kind: 'error' }); }
    saving = false;
  };
  save.addEventListener('click', commit);

  stepsColumn.append(
    h('div.rows', h('div.setting.tall', name, note)),
    h('div.group-head', 'Steps'), empty, list,
    h('div.group-head', 'Watching'),
    h('div.rows', h('div.setting', icon('ui.eye', 20), h('div.what', h('div', 'Watch a folder'), h('div.caption', 'While Toolshed is open, files added to the folder run through the steps. Results go in a Processed folder inside it.')), h('div.control', watching.el)), folderRow),
    h('div.col', { style: { marginTop: '16px' } }, problem, h('div.row', save, button('Cancel', { onClick: leave }))));

  const el = h('div.page',
    h('div.page-head', crumbs(isNew ? h('span', 'New recipe') : [h('span', find(key).name), icon('ui.chevron-right', 16), h('span', 'Edit')])),
    h('div.page-sub', 'Add tools in the order they should run.'),
    h('div.recipe-edit', stepsColumn, h('aside.recipe-side', { 'aria-label': 'Tools to add' }, search, library)));

  paintSteps();
  paintFolder();
  paintLibrary();
  paintSave();
  recheck();
  if (isNew && !draft.name) setTimeout(() => name.focus());
  const close = keys((e) => { if (e.ctrlKey && e.key === 'Enter') { e.preventDefault(); commit(); } });
  return { el, close };
}
