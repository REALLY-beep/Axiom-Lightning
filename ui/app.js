'use strict';

const $ = selector => document.querySelector(selector);
const root = document.documentElement;
const iconPaths = {
  shield: 'M12 2 3.5 5.5v5.2c0 5.5 4 9.3 8.5 11.3 4.5-2 8.5-5.8 8.5-11.3V5.5Z M8 12l2.8 2.8L16 9',
  tabs: 'M7 8h14v13H7zM3 15V4h13m-8 8h12',
  timer: 'M20 14a8 8 0 1 1-16 0 8 8 0 1 1 16 0ZM9 2h6m-3 4V2m6 6 2-2m-8 4v4l3 1',
  note: 'M5 3h14v12l-5 6H5zM14 21v-6h5M8 8h8m-8 4h5',
  chart: 'M4 20V10h4v10zm7 0V4h4v16zm7 0v-7h3v7z',
  bookmark: 'M5 3h14v18l-7-5-7 5z',
  focus: 'M3 9V4h5m8 0h5v5m0 6v5h-5m-8 0H3v-5m13-3a4 4 0 1 1-8 0 4 4 0 1 1 8 0Z',
  book: 'M3 5q4-2 9 1 5-3 9-1v15q-4-2-9 1-5-3-9-1zM12 6v15',
  lock: 'M5 10h14v11H5zM8 10V7a4 4 0 0 1 8 0v3m-4 4v3',
  warning: 'M12 3 1.8 21h20.4ZM12 9v5m0 3v.4',
  pulse: 'M2 12h5l3-9 4 18 3-9h5',
  filter: 'M8 2h8l6 6v8l-6 6H8l-6-6V8zM6 12h12',
  chevron: 'M9 6l6 6-6 6',
  download: 'M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5',
  back: 'M20 12H4m7-7-7 7 7 7', forward: 'M4 12h16m-7-7 7 7-7 7',
  reload: 'M20 11a8 8 0 1 0-2 6M20 4v7h-7',
  bolt: 'M14 2 4 14h7l-1 8 10-12h-7z',
  globe: 'M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M2 12h20M12 2c-6 4-6 16 0 20 6-4 6-16 0-20Z',
  search: 'M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0Zm-2 5 6 6',
  plus: 'M4 12h16M12 4v16', x: 'M5 5l14 14M19 5 5 19',
  star: 'M12 2.7l2.95 6 6.65.96-4.8 4.7 1.13 6.6L12 17.85l-5.93 3.1 1.13-6.6-4.8-4.7 6.65-.96z',
  installSite: 'M12 3H3v14h18v-5M8 21h8M12 17v4M18 2v9m-4-4 4 4 4-4',
  folder: 'M2.5 6a2 2 0 0 1 2-2H10l2.5 3h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2z',
  history: 'M3 10a9 9 0 1 1 .9 6M3 4v6h6m3-3v5l3 2',
  trash: 'M4 6h16M9 6V3h6v3M6 6l1 15h10l1-15m-8 4v7m4-7v7',
  private: 'M2 11h20M5 11l2.7-8L12 5l4.3-2 2.7 8M10 17a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0M14 17a3.5 3.5 0 1 1 7 0 3.5 3.5 0 1 1-7 0M10 17q2-2 4 0',
  tools: 'M3 3h7v7H3zM3 14h7v7H3zM14 14h7v7h-7zM17.5 2v9M13 6.5h9',
  spark: 'M10 3C9 10 8 11 2 12c6 1 7 2 8 9 1-7 2-8 8-9-6-1-7-2-8-9ZM19 1v6m-3-3h6m-2 12v4m-2-2h4',
  check: 'M4 12l5 5L20 6',
  square: 'M4 4h16v16H4z', minus: 'M4 12h16', restore: 'M4 8h12v12H4zM8 8V4h12v12h-4',
  window: 'M2 4h20v16H2zM2 9h20',
  more: 'M4 11h1v2H4zM11.5 11h1v2h-1zM19 11h1v2h-1z',
  settings: 'M10 2h4l.7 2.8 2 .9 2.6-1.1 2 3.5-2.1 2 .2 2-.2 1.9 2.1 2-2 3.5-2.6-1.1-2 .9L14 22h-4l-.7-2.7-2-.9-2.6 1.1-2-3.5 2.1-2-.2-1.9.2-2-2.1-2 2-3.5 2.6 1.1 2-.9ZM15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0Z',
  plugin: 'M6 4v6a6 6 0 0 0 12 0V4M4 8h16M9 2v6m6-6v6m-3 8v6',
  moon: 'M21 14A9 9 0 0 1 10 3a9.2 9.2 0 1 0 11 11Z',
  loading: 'M12 3a9 9 0 1 1-9 9',
};

function element(tag, value = '') {
  const node = document.createElement(tag);
  node.textContent = value;
  return node;
}

function icon(name) {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  const path = document.createElementNS(ns, 'path');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  svg.classList.add('icon', name);
  path.setAttribute('d', iconPaths[name]);
  svg.append(path);
  return svg;
}

// Names from plugin manifests have already been checked against a closed
// palette. No plugin can supply markup, styles, file paths, or URLs.
function pluginIcon(kind = 'plugin') {
  const tile = element('span');
  tile.className = 'pluginIcon';
  tile.dataset.art = kind;
  tile.setAttribute('aria-hidden', 'true');
  tile.append(icon(kind));
  return tile;
}
// Build hidden panels' icon trees once, on first use. Keep delegated
// commands and focus order intact, even when a dialog is opened by hotkey.
const decorated = new WeakSet();
function decorate(scope) {
  if (decorated.has(scope)) return;
  decorated.add(scope);
  const skip = scope === document ? ':not(#settings *,dialog *)' : '';
  for (const mark of scope.querySelectorAll('[data-artwork]' + skip)) {
    mark.replaceWith(pluginIcon(mark.dataset.artwork));
  }
  for (const button of scope.querySelectorAll('[data-icon]' + skip)) {
    button.prepend(icon(button.dataset.icon));
    if (!button.title && button.ariaLabel) button.title = button.ariaLabel;
  }
}
function openPanel(panel) {
  decorate(panel);
  panel.showModal();
}
decorate(document);

const menu = $('#menu'), settings = $('#settings'), confirmDialog = $('#confirm');
const page = $('#page'), address = $('#address'), query = $('#query');
const engines = $('#engines');
const engineNames = {duckduckgo: 'DuckDuckGo', google: 'Google', yandex: 'Яндекс', bing: 'Bing'};
let engineAnchor = null;
let state = { tabs: [], plugins: [], layout: 'tech', theme: 'dark' };
let pending = null;
let lastRect = '', noticeTimer;
const send = (cmd, args = {}) => window.ipc.postMessage(JSON.stringify({cmd, ...args}));
const plugin = (action, args) => send('plugin', {request: {action, ...args}});
const active = () => state.tabs.find(t => t.id === state.active);
const panels = [...document.querySelectorAll('dialog')];
const covered = () => panels.some(dialog => dialog.open);
const displayAddress = () => active()?.preferences ? 'about:preferences' : active()?.url || '';
const tabTitle = tab => tab.title || tab.url || 'Новая вкладка';

function layout() {
  if ($('#aiPanel').open) aiTabs.position();
  const rect = page.getBoundingClientRect();
  const x = Math.round(rect.left), y = Math.round(rect.top);
  const panel = panels.find(dialog => dialog.open);
  const box = panel?.getBoundingClientRect();
  const bounds = {
    x, y, width: Math.round(rect.right) - x, height: Math.round(rect.bottom) - y,
    popup: box && active()?.url ? {
      left: Math.floor(box.left) - x, top: Math.floor(box.top) - y,
      right: Math.ceil(box.right) - x, bottom: Math.ceil(box.bottom) - y,
    } : null,
  };
  // The native shell places a selected view in the existing rectangle.
  const key = JSON.stringify([bounds.popup ? state.active : null, devicePixelRatio, bounds]);
  if (key !== lastRect) {
    lastRect = key;
    send('layout', bounds);
  }
}

function dismissNotice() {
  clearTimeout(noticeTimer);
  $('#message').hidden = $('#feedback').hidden = true;
}
function notice(text) {
  dismissNotice();
  const target = active()?.preferences ? $('#feedback') : $('#message');
  target.textContent = text;
  target.title = text;
  target.hidden = false;
  noticeTimer = setTimeout(dismissNotice, 5500);
}
$('#message').onclick = dismissNotice;

function closePanels() {
  pending = null;
  if (!covered()) return;
  for (const panel of panels) if (panel.open) panel.close();
  layout();
}
function focusAddress() {
  closePanels();
  dismissNotice();
  address.focus();
  address.select();
}
function openSection(name) {
  menu.close();
  dismissNotice();
  send('preferences', {section:name});
}
function renderSection(name) {
  decorate(settings);
  for (const button of settings.querySelectorAll('[data-section]')) {
    const selected = button.dataset.section === name;
    button.setAttribute('aria-pressed', selected);
    const id = button.dataset.section === 'search' ? 'searchOptionsPanel' : button.dataset.section;
    $('#' + id).hidden = !selected;
    if (selected) $('#sectionTitle').textContent = button.textContent;
  }
  $('.scroll').scrollTop = 0;
  if (name === 'plugins') {
    send('agent_status');
    if (!$('#adblockPanel').hidden) send('adblock_status');
  }
}
$('#menuButton').onclick = () => {
  openPanel(menu);
  $('#menuButton').setAttribute('aria-expanded', 'true');
  layout();
};
for (const dialog of panels) {
  dialog.addEventListener('close', () => {
    if (dialog === confirmDialog && !dialog.open) pending = null;
    if (dialog === menu && !menu.open) $('#menuButton').setAttribute('aria-expanded', 'false');
    layout();
  });
  dialog.addEventListener('click', event => {
    if (event.target !== dialog) return;
    const r = dialog.getBoundingClientRect();
    if (event.clientX < r.left || event.clientX > r.right ||
        event.clientY < r.top || event.clientY > r.bottom) dialog.close();
  });
}
document.addEventListener('click', event => {
  const b = event.target.closest('button');
  if (!b) return;
  if (b.hasAttribute('data-close')) b.closest('dialog').close();
  if (b.dataset.section) openSection(b.dataset.section);
  if (b.dataset.target) {
    const target = $('#' + b.dataset.target);
    if (target.hidden) return;
    target.scrollIntoView({block:'start'});
    target.querySelector('h3')?.setAttribute('tabindex','-1');
    target.querySelector('h3')?.focus({preventScroll:true});
  }
  if (b.dataset.cmd) {
    if (menu.open) closePanels();
    send(b.dataset.cmd);
  }
  if (b.dataset.theme || b.dataset.layout) {
    send('appearance', {theme: b.dataset.theme || state.theme, layout: b.dataset.layout || state.layout});
  }
  if (b.dataset.engine) {
    send('search_engine', {engine: b.dataset.engine});
    engines.close();
  }
  if (b.dataset.style) send('search_style', {style: b.dataset.style});
});

function logo(engine) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  const use = document.createElementNS(svg.namespaceURI, 'use');
  use.setAttribute('href', '#logo-' + engine);
  svg.setAttribute('aria-hidden', 'true');
  svg.classList.add('logo');
  svg.append(use);
  return svg;
}
for (const list of document.querySelectorAll('.engine-list')) {
  for (const [engine, name] of Object.entries(engineNames)) {
    const b = element('button', name);
    b.dataset.engine = engine;
    b.ariaLabel = name;
    b.prepend(logo(engine));
    list.append(b);
  }
}
function renderSearch({engine, style}) {
  root.dataset.searchStyle = style;
  const name = engineNames[engine];
  for (const b of document.querySelectorAll('.engine')) {
    b.replaceChildren(logo(engine));
    b.ariaLabel = 'Поисковая система — ' + name;
    b.title = name + ' · Сменить поисковую систему';
  }
  for (const b of document.querySelectorAll('[data-engine]')) {
    b.setAttribute('aria-pressed', b.dataset.engine === engine);
  }
  for (const b of document.querySelectorAll('[data-style]')) {
    b.setAttribute('aria-pressed', b.dataset.style === style);
  }
  const provider = engine === 'yandex' ? 'Яндексе' : name;
  address.placeholder = 'Поиск или адрес сайта';
  query.placeholder = 'Поиск в ' + provider + ' или адрес сайта';
}
function placeEngines() {
  if (!engines.open) return;
  const r = engineAnchor.getBoundingClientRect();
  const top = r.bottom + 7 + engines.offsetHeight <= innerHeight ? r.bottom + 7 : r.top - 7 - engines.offsetHeight;
  engines.style.top = Math.max(6, top) + 'px';
  engines.style.left = Math.max(6, Math.min(r.left, innerWidth - engines.offsetWidth - 6)) + 'px';
}
function chooseEngine(button) {
  dismissNotice();
  engineAnchor = button;
  button.setAttribute('aria-expanded', 'true');
  openPanel(engines);
  placeEngines();
  engines.querySelector('[aria-pressed=true]').focus();
  layout();
}
for (const b of document.querySelectorAll('.engine')) {
  // Keep the edit focused until the picker opens, including in a native WebView.
  b.onmousedown = event => { if (event.button === 0) event.preventDefault(); };
  b.onclick = () => chooseEngine(b);
}
engines.onclose = () => {
  if (engines.open) return;
  const input = engineAnchor.form.querySelector('input');
  engineAnchor.setAttribute('aria-expanded', 'false');
  engineAnchor = null;
  if (document.hasFocus() && !covered() && input.getClientRects().length) {
    input.focus({preventScroll:true});
    if (input === address && address.value === displayAddress()) address.select();
  }
};
engines.onkeydown = event => {
  if (!['ArrowDown', 'ArrowUp'].includes(event.key)) return;
  event.preventDefault();
  const options = [...engines.querySelectorAll('button')];
  const next = options.indexOf(document.activeElement) + (event.key === 'ArrowDown' ? 1 : -1);
  options[(next + options.length) % options.length].focus();
};
$('#searchOptions').onclick = () => {
  engines.close();
  openSection('search');
};
window.addEventListener('resize', placeEngines);
document.addEventListener('mousedown', event => {
  if (event.button !== 0 || !event.target.closest('[data-drag]') ||
      event.target.closest('button, form, .tab, #extensions')) return;
  event.preventDefault();
  send(event.detail === 2 ? 'maximize' : 'drag');
});

for (const input of [query, address]) {
  input.addEventListener('keydown', event => {
    if (event.altKey && event.key === 'ArrowDown') {
      event.preventDefault();
      chooseEngine(input.form.querySelector('.engine'));
    }
  });
  input.form.onsubmit = event => {
    event.preventDefault();
    const value = input.value.trim();
    if (!value) return;
    if (new TextEncoder().encode(JSON.stringify(value)).length > 60000) {
      notice('Адрес или запрос слишком длинный');
      return;
    }
    dismissNotice();
    input.blur();
    send('navigate', {input: value});
  };
}
address.onfocus = dismissNotice;
address.oninput = dismissNotice;
address.onblur = event => {
  if (event.relatedTarget === $('#addressEngine') || engineAnchor === $('#addressEngine')) return;
  // A new tab has no site address to restore. Keep its unsubmitted text on
  // transient focus loss. Switching tabs and navigating still reset the field.
  if (displayAddress()) address.value = displayAddress();
  address.scrollLeft = 0;
};
$('#addressEngine').onblur = event => {
  if (!engines.open && event.relatedTarget !== address && displayAddress()) address.value = displayAddress();
};
address.onkeydown = event => {
  if (event.key === 'Escape') {
    address.value = displayAddress();
    address.select();
  }
};
document.addEventListener('keydown', event => {
  if (event.isComposing || event.shiftKey || covered()) return;
  let command;
  if (event.ctrlKey && !event.altKey) {
    command = {KeyL: 'focus', KeyT: 'new_tab', KeyW: 'close_tab', KeyN: 'new_window'}[event.code];
  } else if (event.altKey && !event.ctrlKey) {
    command = {ArrowLeft: 'back', ArrowRight: 'forward'}[event.code];
  } else if (event.key === 'F5') {
    command = 'reload';
  }
  if (!command) return;
  event.preventDefault();
  if (command === 'focus') focusAddress();
  else send(command, command === 'close_tab' ? {id: state.active} : {});
});

// Keep tab controls alive when a loading flag, title or badge changes.
const tabNodes = new Map();
function makeTab(id) {
  const tab = element('div'), select = element('button'), close = element('button');
  tab.className = 'tab';
  select.append(element('span'), element('bdi'));
  select.onclick = () => send('activate', {id});
  close.append(icon('x'));
  close.title = 'Закрыть вкладку (Ctrl+W)';
  close.onclick = () => send('close_tab', {id});
  tab.onmousedown = event => {
    if (event.button === 1) event.preventDefault();
  };
  tab.onauxclick = event => {
    if (event.button === 1) send('close_tab', {id});
  };
  tab.append(select, close);
  return tab;
}

// Accept only in-memory PNG data supplied by WebView2, never a site URL.
const siteIcons = new Map();
function receiveFavicon({id, data}) {
  const tab = state.tabs.find(t => t.id === id);
  if (!tab || !tab.url || tab.preferences) return;
  if (typeof data === 'string' && data.startsWith('data:image/png;base64,')) siteIcons.set(id, data);
  else siteIcons.delete(id);
  renderTab(tab);
}
function renderTab(tab) {
  const node = tabNodes.get(tab.id);
  const [select, close] = node.children;
  const title = tabTitle(tab);
  const current = state.active === tab.id;
  if (select.ariaCurrent !== String(current)) {
    select.ariaCurrent = String(current);
    node.classList.toggle('selected', current);
  }
  if (select.title !== title) {
    select.title = title;
    select.lastChild.textContent = title;
    close.ariaLabel = 'Закрыть вкладку «' + title + '»';
  }
  const favicon = !tab.preferences && tab.url && siteIcons.get(tab.id);
  if (favicon && !tab.loading) {
    if (select.firstChild.getAttribute('src') === favicon) return;
    const img = element('img');
    img.alt = '';
    img.dataset.shape = 'site';
    img.onerror = () => {
      if (siteIcons.get(tab.id) !== favicon || select.firstChild !== img) return;
      siteIcons.delete(tab.id);
      img.replaceWith(icon('globe'));
    };
    img.src = favicon;
    select.firstChild.replaceWith(img);
    return;
  }
  const name = tab.preferences ? 'settings' : tab.loading ? 'loading' : tab.sleeping ? 'moon' : tab.url ? 'globe' : 'logo';
  if (select.firstChild.dataset.shape !== name) {
    const mark = name === 'logo' ? element('img') : icon(name);
    if (name === 'logo') {
      mark.alt = '';
      mark.src = './lightning.svg';
    }
    mark.dataset.shape = name;
    select.firstChild.replaceWith(mark);
  }
}

function addTabNode(id, animate) {
  const node = makeTab(id);
  if (animate) node.classList.add('inserted');
  tabNodes.set(id, node);
  $('#tabs').append(node);
}
let revealFrame;
function revealTab() {
  cancelAnimationFrame(revealFrame);
  revealFrame = requestAnimationFrame(() => {
    tabNodes.get(state.active)?.scrollIntoView({inline:'nearest', block:'nearest'});
  });
}
function renderTabs(switched) {
  const initial = tabNodes.size === 0;
  const ids = new Set(state.tabs.map(t => t.id));
  for (const [id, node] of tabNodes) {
    if (!ids.has(id)) {
      siteIcons.delete(id);
      tabNodes.delete(id);
      node.remove();
    }
  }
  for (const tab of state.tabs) {
    if (!tabNodes.has(tab.id)) addTabNode(tab.id, !initial);
    renderTab(tab);
  }
  if (switched) revealTab();
}
$('#tabs').onwheel = event => {
  if (state.layout === 'tech' && Math.abs(event.deltaY) > Math.abs(event.deltaX)) {
    $('#tabs').scrollLeft += event.deltaY;
  }
};

const permissions = {
  'ui.toolbar': 'Добавлять кнопки на панель браузера',
  'ui.toast': 'Показывать уведомления в браузере',
  'ui.badge': 'Отображать метку на кнопке',
  'tabs.count': 'Получать число вкладок в текущем окне',
  'page.css': 'Изменять оформление страниц на выбранных сайтах',
};
function permissionLabel(key) {
  const name = typeof key === 'string' ? key : String(key);
  return Object.hasOwn(permissions, name) ? permissions[name] : name;
}
function identity(p) {
  return JSON.stringify([p.id, p.name, p.version, p.permissions, p.enabled, p.loaded, p.error]);
}
function stillValid() {
  return state.plugins.some(p => p.id === pending.id && identity(p) === pending.snapshot);
}
function ask(p, action) {
  pending = {id: p.id, snapshot: identity(p), action};
  const enabling = action === 'enable';
  $('#prompt').textContent = (enabling ? 'Включить' : 'Удалить') + ' «' + p.name + '»?';
  $('#details').textContent = p.id + ' · v' + p.version;
  const lines = enabling ? p.permissions.map(permissionLabel) : [];
  $('#permissions').replaceChildren(...lines.map(line => element('li', line)));
  $('#details').append(element('span', enabling ?
    lines.length ? 'Плагин запрашивает следующие права' : 'Дополнительные права не требуются.' :
    'Плагин будет удалён из профиля. Для повторной установки понадобится его файл JSON.'));
  $('#accept').textContent = enabling ? 'Разрешить и включить' : 'Подтвердить удаление';
  openPanel(confirmDialog);
}
$('#accept').onclick = () => {
  if (!pending || !stillValid()) return confirmDialog.close();
  const {id, action} = pending;
  const grants = state.plugins.find(p => p.id === id).permissions;
  pending = null;
  confirmDialog.close();
  plugin(action, action === 'enable' ? {id, grants} : {id});
};
$('#install').onclick = () => $('#file').click();
$('#file').onchange = async event => {
  const file = event.target.files[0];
  event.target.value = '';
  if (!file) return;
  // API 0.1 manifests are limited to 16 KiB and API 0.2 to 64 KiB; the host
  // re-checks the exact byte limit against api_version.
  if (file.size > 65536) return notice('Файл больше 64 КиБ');
  try {
    const manifest = await file.text();
    JSON.parse(manifest);
    plugin('install', {manifest});
  } catch {
    notice('Не удалось прочитать JSON. Проверьте содержимое файла.');
  }
};

function pluginRow(p) {
  const row = element('article');
  const label = p.loaded ? 'Активен' : p.enabled ? 'Выгружен до перезапуска' : 'Отключён';
  const status = element('span', label);
  status.className = p.loaded ? 'active' : '';
  const heading = element('h3', p.name);
  heading.prepend(pluginIcon(p.buttons[0]?.icon));
  row.append(heading, status, element('small', p.id + ' · v' + p.version));
  if (p.error) row.append(element('p', p.error));
  const actions = element('div');
  actions.className = 'actions';
  function add(action, title, check = false) {
    const b = element('button', title);
    b.onclick = () => check ? ask(p, action) : plugin(action, {id:p.id});
    actions.append(b);
  }
  if (!p.loaded) add('enable', 'Включить', true);
  if (p.enabled) add('disable', 'Отключить');
  if (p.loaded) add('unload', 'Выгрузить');
  add('remove', 'Удалить', true);
  row.append(actions);
  return row;
}

const netMonitor = $('#netMonitor'), netDown = $('#netDown'), netUp = $('#netUp');
const networkToggle = $('#networkToggle');
const rateUnits = ['Б/с', 'КБ/с', 'МБ/с', 'ГБ/с', 'ТБ/с', 'ПБ/с', 'ЭБ/с'];
const rateNumber = new Intl.NumberFormat('ru-RU', {maximumFractionDigits: 1, useGrouping: false});
function formatRate(bytes) {
  if (!Number.isFinite(bytes) || bytes < 0) return '—';
  if (bytes > 0 && bytes < 1) return '<1 Б/с';
  // Promote rounded values at the unit boundary so the readout never jumps to four digits.
  let unit = 0;
  while (bytes >= 999.5 && unit < rateUnits.length - 1) {
    bytes /= 1000;
    unit++;
  }
  return rateNumber.format(bytes >= 100 ? Math.round(bytes) : bytes) + ' ' + rateUnits[unit];
}
function renderRates({down, up}) {
  const received = formatRate(down), sent = formatRate(up);
  if (netDown.textContent === received && netUp.textContent === sent) return;
  netDown.textContent = received;
  netUp.textContent = sent;
  netMonitor.ariaLabel = 'Скорость сети ↓ ' + received + ' ↑ ' + sent;
}
function renderNetworkMonitor(previous) {
  const enabled = state.networkMonitor;
  networkToggle.checked = enabled === true;
  if (enabled === previous) return;
  $('#preinstalled').hidden = typeof enabled !== 'boolean';
  netMonitor.hidden = enabled !== true;
  renderRates({down: null, up: null});
}
networkToggle.onchange = () => send('network_monitor', {enabled: networkToggle.checked});

const adToggle = $('#adblockToggle'), adSites = $('#adblockExceptions'), adSave = $('#adblockSave');
let adSaved = '', adPending = null;
const adDnr = $('#adblockDnr');
let adDnrState = null, adDnrSaving = false;
adDnr.onchange = () => {
  const enabled = adDnr.checked;
  if (!adDnrState?.visible || adDnrState.disabled || adDnrSaving) {
    adDnr.checked = adDnrState?.requested === true;
    return;
  }
  // Keep the confirmed setting until the host publishes the saved status.
  adDnr.checked = adDnrState.requested;
  adDnrSaving = true;
  adDnr.disabled = true;
  $('#adblockDnrStatus').textContent = 'Сохранение выбора…';
  send('adblock_dnr', {enabled});
};
adToggle.onchange = () => send('adblock_toggle', {enabled:adToggle.checked});
$('#adblockRefresh').onclick = () => send('adblock_status');
adSites.oninput = () => { adSave.disabled = adSaved === adSites.value; };
adSave.onclick = () => {
  const exceptions = adSites.value.split('\n').map(line => line.trim()).filter(Boolean);
  if (exceptions.length > 128 || exceptions.some(site => site.length > 253)) {
    $('#adblockError').hidden = false;
    $('#adblockError').textContent = 'До 128 доменов по 253 символа.';
    return;
  }
  adPending = adSites.value;
  send('adblock_exceptions', {exceptions});
};
function adblockDnrInfo(enabled, backend, dnr) {
  if (!dnr || dnr.allowed !== true) return {visible:false, requested:false, disabled:true, degraded:false, label:'', message:''};
  const requested = dnr.requested === true;
  const active = enabled === true && backend === 'dnr-experimental' && dnr.active === true && dnr.supported === true;
  const native = enabled === true && (backend === 'legacy' || typeof backend === 'string' && backend.startsWith('adblock-rust '));
  const unavailable = dnr.supported === false;
  const restart = dnr.restart_required === true;
  const disabled = unavailable && !requested && !active;
  let label;
  if (active) label = restart && !requested ? 'DNR: активен до перезапуска' : 'DNR: активен (экспериментальный)';
  else if (unavailable) label = (native ? 'DNR: недоступен · работает обычный движок' : 'DNR: недоступен') + (restart ? ' · нужен перезапуск' : '');
  else if (restart) label = requested ? 'DNR: запрошен · нужен перезапуск' : 'DNR: отключён · нужен перезапуск для обычных сессий';
  else if (requested) label = enabled ? 'DNR: запрошен · активация не подтверждена' : 'DNR: запрошен · AdBlock выключен';
  else label = 'DNR: выключен';
  return {visible:true, requested, disabled, degraded:unavailable || (dnr.active === true && !active && enabled), label,
    message:typeof dnr.message === 'string' ? dnr.message : ''};
}
function renderAdblockDnr(enabled, backend, dnr) {
  const info = adblockDnrInfo(enabled, backend, dnr);
  adDnrState = info;
  adDnrSaving = false;
  $('#adblockDnrPanel').hidden = !info.visible;
  adDnr.checked = info.requested;
  adDnr.disabled = info.disabled;
  const status = $('#adblockDnrStatus');
  status.textContent = info.label;
  status.dataset.degraded = String(info.degraded);
  const message = $('#adblockDnrMessage');
  message.textContent = info.message;
  message.hidden = !info.message;
}
function adblockEngineInfo(enabled, backend, lists, dnr) {
  if (!enabled) return {label:'Движок: не загружен', degraded:false, rows:[]};
  if (backend === 'legacy') return {label:'Базовый движок · расширенные списки недоступны', degraded:true, rows:[]};
  if (backend === 'off') return {label:'Движок: не запущен', degraded:true, rows:[]};
  if (backend === 'dnr-experimental' && !(dnr?.allowed === true && dnr.active === true && dnr.supported === true))
    return {label:'Движок: статус DNR не подтверждён', degraded:true, rows:[]};
  const rows = (Array.isArray(lists) ? lists : []).filter(list => list &&
    typeof list.title === 'string' && typeof list.upstream_version === 'string').map(list =>
    `${list.title} · версия ${list.upstream_version}`);
  return {label:backend === 'dnr-experimental' ? 'Движок: DNR (экспериментальный)' :
    typeof backend === 'string' && backend ? 'Движок: ' + backend : 'Движок: нет данных',
    degraded:backend !== 'dnr-experimental' && !rows.length, rows};
}
function renderAdblock({settings,version,blocked,excepted,byRule,error,errors,backend,lists,dnr}) {
  $('#adblockPanel').hidden = false;
  adToggle.checked = settings.enabled;
  const replace = adSites.value === adSaved || (!error && adSites.value === adPending);
  adSaved = settings.exceptions.join('\n');
  adPending = null;
  if (replace) adSites.value = adSaved;
  adSave.disabled = adSites.value === adSaved;
  $('#adblockStats').textContent = 'Сетевые блокировки Lightning: ' + blocked;
  $('#adblockSkipped').textContent = 'Пропущено по исключениям (Lightning): ' + excepted;
  $('#adblockState').textContent = settings.enabled ? (version ? 'Включён · базовые правила ' + version : 'Включён') : 'Выключен';
  const engine = adblockEngineInfo(settings.enabled, backend, lists, dnr);
  renderAdblockDnr(settings.enabled, backend, dnr);
  const engineStatus = $('#adblockBackend');
  engineStatus.textContent = engine.label;
  engineStatus.dataset.degraded = String(engine.degraded);
  const activeLists = $('#adblockLists');
  activeLists.replaceChildren(...engine.rows.map(label => element('li', label)));
  activeLists.hidden = !engine.rows.length;
  $('#adblockError').hidden = !error && !errors;
  $('#adblockError').textContent = error || (errors ? 'Ошибки фильтра за этот запуск: ' + errors : '');
  const rows = Object.entries(byRule).sort((a,b) => b[1] - a[1]);
  $('#adblockRules').replaceChildren(...rows.map(([rule, count]) => element('div', rule + ' · ' + count)));
  if (!rows.length) $('#adblockRules').textContent = 'Пока нет блокировок';
}

const agentEnabled = $('#agentEnabled');
const modeOptions = [...document.querySelectorAll('#agentModes [data-mode]')];
let agentPolicy = null, selectedMode = null;
function agentChanged() {
  return agentPolicy && (agentPolicy.enabled !== agentEnabled.checked ||
    (agentPolicy.mode || null) !== selectedMode);
}
function updateAgentButtons() {
  const dirty = agentChanged();
  for (const b of modeOptions) b.setAttribute('aria-pressed', b.dataset.mode === selectedMode);
  $('#agentReset').hidden = !dirty;
  $('#agentSave').disabled = !dirty || (agentEnabled.checked && !selectedMode);
  const status = agentPolicy.enabled ? 'Доступ включён' : 'Доступ отключён';
  $('#agentStatus').textContent = dirty ? status + ' · Изменения не сохранены' : status;
}
function restoreAgentPolicy() {
  agentEnabled.checked = agentPolicy.enabled;
  selectedMode = agentPolicy.mode || null;
  $('#legacyPolicy').hidden = !!selectedMode || !agentPolicy.origins?.length;
  updateAgentButtons();
}
for (const b of modeOptions) b.onclick = () => {
  selectedMode = b.dataset.mode;
  agentEnabled.checked = true;
  updateAgentButtons();
};
agentEnabled.onchange = () => {
  if (agentEnabled.checked && !selectedMode) selectedMode = 'read';
  updateAgentButtons();
};
$('#agentReset').onclick = () => {
  restoreAgentPolicy();
  agentEnabled.focus();
};
$('#agentForm').onsubmit = event => {
  event.preventDefault();
  if ($('#agentSave').disabled) return;
  const enabled = agentEnabled.checked;
  const policy = selectedMode ? {enabled, mode:selectedMode} : {...agentPolicy, enabled:false};
  send('agent_config', {policy});
};
function renderAgentSessions(sessions) {
  const list = $('#agentSessions');
  const expanded = new Set([...list.querySelectorAll('details[open]')].map(node => node.dataset.session));
  const focused = list.contains(document.activeElement);
  list.replaceChildren();
  if (!sessions.length) list.append(element('p', 'Сеансов пока нет'));
  for (const {name, running, log} of sessions) {
    const row = element('div'), details = element('details');
    row.className = 'install';
    details.dataset.session = name;
    details.open = expanded.has(name);
    const summary = element('summary', name + (running ? ' · Активен' : ' · Остановлен'));
    summary.append(element('span', ' · Журнал'));
    details.append(summary);
    if (running) {
      const stop = element('button', 'Остановить');
      stop.className = 'agentStop';
      stop.ariaLabel = 'Остановить сеанс ' + name;
      stop.onclick = () => send('agent_stop', {session: name});
      row.append(stop);
    }
    row.prepend(details);
    const lines = element('pre', log.length ? log.join('\n') : 'Журнал пуст');
    lines.tabIndex = 0;
    details.append(lines);
    list.append(row);
  }
  if (focused) (list.querySelector('summary') || $('#agentRefresh')).focus({preventScroll:true});
}
function renderAgent({policy, sessions, exe, profile, hasPilot}) {
  const preserve = agentChanged() && policy.enabled === agentPolicy.enabled && policy.mode === agentPolicy.mode;
  agentPolicy = policy;
  $('#agentPanel').hidden = false;
  $('#agentPlugin').hidden = !hasPilot;
  $('#agentExe').textContent = exe || 'Не удалось определить путь к программе';
  $('#agentProfile').textContent = profile || 'Не удалось определить профиль';
  $('#agentMcpConfig').textContent = exe && profile ? JSON.stringify({
    mcpServers: {lightning: {command:exe, args:['agent','--session','work','mcp'],
      env:{LIGHTNING_PROFILE:profile}}}
  }, null, 2) : 'Конфигурация недоступна.';
  if (!preserve) restoreAgentPolicy();
  else updateAgentButtons();
  renderAgentSessions(sessions);
  aiTabs.focusSettings();
}

function renderPlugins(previous) {
  if (JSON.stringify(previous.map(identity)) !== JSON.stringify(state.plugins.map(identity))) {
    const list = $('#list');
    const focused = list.contains(document.activeElement);
    list.replaceChildren(...state.plugins.map(pluginRow));
    if (focused) $('#install').focus();
    if (pending && !stillValid()) {
      pending = null;
      confirmDialog.close();
      notice('Список плагинов изменился. Проверьте выбранный плагин ещё раз.');
    }
  }
  if (!state.plugins.length) $('#list').textContent = 'Локальные плагины не установлены';
  const bar = $('#extensions');
  const buttons = state.plugins.filter(p => p.loaded).flatMap(p => p.buttons.map(b => ({...b, id:p.id})));
  buttons.forEach(({id, label, badge, command, icon:art}, index) => {
    const b = bar.children[index] || element('button');
    if (!b.parentNode) bar.append(b);
    b.title = b.ariaLabel = label;
    b.onclick = () => plugin('invoke', {id, command});
    const mark = element('small', badge);
    mark.hidden = !badge;
    b.replaceChildren(pluginIcon(art), element('span', label), mark);
  });
  while (bar.childElementCount > buttons.length) bar.lastChild.remove();
}

function renderWindow(maximized) {
  state.maximized = maximized;
  const maximize = $('[data-cmd=maximize]');
  maximize.title = maximize.ariaLabel = state.maximized ? 'Восстановить' : 'Развернуть';
  maximize.replaceChildren(icon(state.maximized ? 'restore' : 'square'));
}
function renderReload(tab) {
  const reload = $('#reload');
  reload.dataset.cmd = tab.loading ? 'stop' : 'reload';
  reload.ariaLabel = tab.loading ? 'Остановить' : 'Обновить';
  reload.title = tab.loading ? 'Остановить' : 'Обновить (F5)';
  reload.replaceChildren(icon(tab.loading ? 'x' : 'reload'));
  for (const b of document.querySelectorAll('header [data-cmd]')) b.disabled = !tab.url && !tab.loading;
}

function updateTab(tab) {
  const index = state.tabs.findIndex(t => t.id === tab.id);
  if (index < 0) return;
  const previous = state.tabs[index];
  state.tabs[index] = tab;
  renderTab(tab);
  if (tab.id !== state.active) return;
  if (previous.loading !== tab.loading || !!previous.url !== !!tab.url) renderReload(tab);
  if (previous.url !== tab.url) {
    if (document.activeElement !== address) {
      address.value = displayAddress();
      query.value = '';
    }
    coreUi.syncPage();
    privacyUi.site();
  }
}

function switchTab(tab) {
  const index = state.tabs.findIndex(t => t.id === tab.id);
  if (index < 0) return;
  const previous = active();
  state.tabs[index] = tab;
  state.active = tab.id;
  if (previous && previous.id !== tab.id) renderTab(previous);
  renderTab(tab);
  showActive(previous, tab);
  revealTab();
}

function createdTab({tab, plugins}) {
  const previous = active();
  state.tabs.push(tab);
  state.active = tab.id;
  addTabNode(tab.id, true);
  if (previous) renderTab(previous);
  renderTab(tab);
  const old = state.plugins;
  state.plugins = plugins;
  if (old.length || plugins.length) renderPlugins(old);
  showActive(previous, tab, true);
  revealTab();
}

function update(next) {
  const old = state, previous = active();
  state = next;
  const tab = active();
  if (!tab) return;
  const switched = old.active !== state.active || old.layout !== state.layout;
  if (old.layout !== state.layout) root.dataset.layout = state.layout;
  if (old.theme !== state.theme) root.dataset.theme = state.theme;
  renderNetworkMonitor(old.networkMonitor);
  if (old.search?.engine !== state.search.engine || old.search?.style !== state.search.style) {
    renderSearch(state.search);
  }
  if (!previous || old.layout !== state.layout || old.theme !== state.theme) {
    for (const b of $('#appearance').querySelectorAll('button')) {
      b.setAttribute('aria-pressed', b.dataset.theme === state.theme || b.dataset.layout === state.layout);
    }
  }
  if (old.maximized !== state.maximized) renderWindow(next.maximized);
  renderTabs(switched);
  renderPlugins(old.plugins);
  showActive(previous, tab);
}
function showActive(previous, tab, fresh = false) {
  const changed = previous?.id !== tab.id;
  if (changed || previous?.loading !== tab.loading || !!previous?.url !== !!tab.url) renderReload(tab);
  if (changed && covered()) closePanels();
  if (changed || previous?.url !== tab.url && document.activeElement !== address) {
    address.value = displayAddress();
    query.value = '';
  }
  const start = $('#start');
  if (previous && changed) start.classList.add('interactive');
  start.hidden = !!tab.url || !!tab.preferences;
  settings.hidden = !tab.preferences;
  if (tab.preferences && previous?.preferences !== tab.preferences) renderSection(tab.preferences);
  privacyUi.site();
  coreUi.syncPage();
  // ResizeObserver handles geometry changes. Do not force a second layout
  // or focus the start field before selecting the address bar.
  if (!previous || covered()) layout();
  if (fresh) focusAddress();
  else if (!tab.url && changed && !covered()) {
    const field = tab.preferences ? settings.querySelector('[aria-pressed=true][data-section]') : query;
    field.focus({preventScroll:true});
  }
  aiTabs.focusSettings();
}

// Pre-1.0 builds are Beta until the current major reaches 1. Tags such as
// "1.0.0-beta.1" or "1.0.0-rc.1" stay Beta as well.
function isBetaVersion(value) {
  const version = String(value ?? '').trim().replace(/^v/i, '');
  if (/beta/i.test(version)) return true;
  if (/-(?:alpha|rc|pre|preview|dev|nightly)/i.test(version)) return true;
  const major = /^(\d+)(?:\.|$)/.exec(version);
  return major ? major[1] === '0' : true;
}
function applyBetaLabels(version) {
  const beta = isBetaVersion(version);
  for (const mark of document.querySelectorAll('[data-beta]')) mark.hidden = !beta;
  document.title = beta ? 'Axiom Lightning — Beta' : 'Axiom Lightning';
}

const UPDATE_CHANNELS = ['beta', 'stable'];
let updateInfo = null, serverChannel = '', pendingChannel = null, channelTimer = 0;
function renderUpdateChannels() {
  const info = updateInfo || {};
  const channel = pendingChannel || serverChannel || (isBetaVersion(info.current) ? 'beta' : 'stable');
  const locked = !info.enabled || Boolean(info.busy) || Boolean(pendingChannel);
  for (const button of document.querySelectorAll('#updateChannels [data-channel]')) {
    if (!UPDATE_CHANNELS.includes(button.dataset.channel)) continue;
    button.setAttribute('aria-pressed', String(button.dataset.channel === channel));
    button.disabled = locked;
  }
  const current = $('#channelCurrent');
  const applying = pendingChannel && pendingChannel !== serverChannel;
  const label = 'Текущий канал: ' + (channel === 'beta' ? 'Beta' : 'Stable') + (applying ? ' · применение…' : '');
  if (current.textContent !== label) current.textContent = label;
}
for (const button of document.querySelectorAll('#updateChannels [data-channel]')) {
  button.onclick = () => {
    const channel = button.dataset.channel;
    if (button.disabled || !UPDATE_CHANNELS.includes(channel) || channel === (pendingChannel || serverChannel)) return;
    pendingChannel = channel;
    renderUpdateChannels();
    send('set_update_channel', {channel});
    // Older hosts ignore the command silently; let the selector recover.
    clearTimeout(channelTimer);
    channelTimer = setTimeout(() => {
      pendingChannel = null;
      renderUpdateChannels();
    }, 4000);
  };
}
$('#autoUpdates').onchange = event => send('auto_updates', {enabled:event.target.checked});
function renderUpdates(info) {
  const {enabled, automatic, version, ready, busy, error, last} = info;
  const betaBuild = isBetaVersion(info.current);
  applyBetaLabels(info.current);
  updateInfo = info;
  clearTimeout(channelTimer);
  pendingChannel = null;
  serverChannel = UPDATE_CHANNELS.includes(info.channel) ? info.channel
    : betaBuild ? 'beta' : 'stable';

  const retryDownload = !busy && !ready && version && error === 'download';
  const install = enabled && ready && !busy;
  $('#currentVersion').textContent = info.current || '—';
  $('#autoUpdates').checked = Boolean(automatic);
  $('#autoUpdates').disabled = !enabled;
  $('#updatePreferences').hidden = $('#updatePolicy').hidden = !enabled;

  const result = $('#updateResult');
  result.dataset.state = !enabled ? 'disabled' : error ? 'error' : busy ? 'busy' :
    ready ? 'ready' : version ? 'available' : 'idle';
  result.setAttribute('aria-busy', String(Boolean(enabled && busy)));
  $('#updateProgress').hidden = !(enabled && busy);

  const status = $('#updateStatus');
  const prefix = betaBuild ? 'Бета-сборка · ' : '';
  const offerLabel = enabled && version ? 'Версия ' + version + (isBetaVersion(version) ? ' Beta' : '') + ' · ' : '';
  const detail = prefix + (offerLabel ? offerLabel + info.status : info.status);
  if (status.textContent !== detail) status.textContent = detail;
  const lastCheck = $('#lastCheck');
  lastCheck.hidden = !last;
  if (last) lastCheck.textContent = 'Последняя проверка — ' + new Date(last * 1000).toLocaleString('ru-RU');

  const check = $('#checkUpdates'), retry = $('#downloadUpdate'), installButton = $('#installUpdate');
  $('#updateActions').hidden = !enabled;
  $('#updateInstallHint').hidden = !install;
  check.hidden = !enabled || ready || Boolean(retryDownload);
  check.disabled = !enabled || busy || ready;
  check.textContent = error ? 'Повторить проверку' : 'Проверить сейчас';
  check.title = error ? 'Проверить обновления ещё раз' : 'Проверить обновления сейчас';
  retry.hidden = !enabled || !retryDownload;
  installButton.hidden = !install;
  installButton.textContent = error === 'install' ? 'Повторить установку…' : 'Установить и перезапустить…';

  renderUpdateChannels();

  const link = $('#updateLink'), trigger = $('#menuButton');
  let offer = '';
  if (enabled) {
    if (error) offer = 'Ошибка обновления';
    else if (ready) offer = 'Обновление готово';
    else if (version) offer = busy ? 'Подготовка обновления…' : 'Обновление доступно';
  }
  link.hidden = !offer;
  $('#updateLinkLabel').textContent = offer;
  trigger.classList.toggle('available', Boolean(offer));
  trigger.ariaLabel = trigger.title = offer ? 'Меню · ' + offer : 'Меню';
}

window.lightning = {
  receive(message) {
    if (message.type === 'state') update(message);
    else if (message.type === 'tab') updateTab(message.tab);
    else if (message.type === 'created') createdTab(message);
    else if (message.type === 'selected') switchTab(message.tab);
    else if (message.type === 'favicon') receiveFavicon(message);
    else if (message.type === 'window') renderWindow(message.maximized);
    else if (message.type === 'core') coreUi.update(message);
    else if (message.type === 'ai_tabs') aiTabs.receive(message);
    else if (message.type === 'core_panel') coreUi.open(message.panel);
    else if (message.type === 'agent') renderAgent(message);
    else if (message.type === 'adblock') renderAdblock(message);
    else if (message.type === 'network' && state.networkMonitor === true) renderRates(message);
    else if (message.type === 'updates') renderUpdates(message);
    else if (message.type === 'notice') notice(message.text);
    else if (message.type === 'dismiss_popup') closePanels();
    else if (message.type === 'focus_address') focusAddress();
    if (['core', 'ai_tabs', 'updates', 'adblock'].includes(message.type)) privacyUi.receive(message);
  },
};
const observer = new ResizeObserver(() => {
  placeEngines();
  layout();
});
for (const target of [page, ...panels]) observer.observe(target);
window.addEventListener('resize', layout);
// Wait for all deferred shell modules before requesting the initial state.
window.addEventListener('DOMContentLoaded', () => send('ready'), {once:true});
