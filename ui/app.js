'use strict';

const $ = selector => document.querySelector(selector);
const root = document.documentElement;
const iconPaths = {
  download: 'M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5',
  back: 'M20 12H4m7-7-7 7 7 7', forward: 'M4 12h16m-7-7 7 7-7 7',
  reload: 'M20 11a8 8 0 1 0-2 6M20 4v7h-7',
  bolt: 'M14 2 4 14h7l-1 8 10-12h-7z',
  globe: 'M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M2 12h20M12 2c-6 4-6 16 0 20 6-4 6-16 0-20Z',
  search: 'M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0Zm-2 5 6 6',
  plus: 'M4 12h16M12 4v16', x: 'M5 5l14 14M19 5 5 19',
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

for (const button of document.querySelectorAll('[data-icon]')) {
  button.prepend(icon(button.dataset.icon));
  if (!button.title && button.ariaLabel) button.title = button.ariaLabel;
}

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
const covered = () => menu.open || confirmDialog.open || engines.open;
const displayAddress = () => active()?.preferences ? 'about:preferences' : active()?.url || '';
const tabTitle = tab => tab.title || tab.url || 'Новая вкладка';

function layout() {
  const rect = page.getBoundingClientRect();
  const x = Math.round(rect.left), y = Math.round(rect.top);
  const panel = [menu, engines, confirmDialog].find(dialog => dialog.open);
  const box = panel?.getBoundingClientRect();
  const bounds = {
    x, y, width: Math.round(rect.right) - x, height: Math.round(rect.bottom) - y,
    popup: box && active()?.url ? {
      left: Math.floor(box.left) - x, top: Math.floor(box.top) - y,
      right: Math.ceil(box.right) - x, bottom: Math.ceil(box.bottom) - y,
    } : null,
  };
  const key = JSON.stringify([state.active, devicePixelRatio, bounds]);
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
  engines.close();
  confirmDialog.close();
  menu.close();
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
  for (const button of settings.querySelectorAll('[data-section]')) {
    const selected = button.dataset.section === name;
    button.setAttribute('aria-pressed', selected);
    const id = button.dataset.section === 'search' ? 'searchOptionsPanel' : button.dataset.section;
    $('#' + id).hidden = !selected;
    if (selected) $('#sectionTitle').textContent = button.textContent;
  }
  $('.scroll').scrollTop = 0;
}
$('#menuButton').onclick = () => {
  menu.showModal();
  $('#menuButton').setAttribute('aria-expanded', 'true');
  layout();
};
for (const dialog of [menu, confirmDialog, engines]) {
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
  engines.showModal();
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

function renderTabs(switched) {
  const ids = new Set(state.tabs.map(t => t.id));
  for (const [id, node] of tabNodes) {
    if (!ids.has(id)) {
      tabNodes.delete(id);
      node.remove();
    }
  }
  const strip = $('#tabs');
  for (const tab of state.tabs) {
    if (!tabNodes.has(tab.id)) {
      const node = makeTab(tab.id);
      tabNodes.set(tab.id, node);
      strip.append(node);
    }
    const node = tabNodes.get(tab.id);
    const [select, close] = node.children;
    const title = tabTitle(tab);
    const current = state.active === tab.id;
    select.setAttribute('aria-current', current);
    select.title = title;
    select.lastChild.textContent = title;
    close.ariaLabel = 'Закрыть вкладку «' + title + '»';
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
  if (switched) tabNodes.get(state.active)?.scrollIntoView({inline:'nearest', block:'nearest'});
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
};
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
  const lines = enabling ? p.permissions.map(key => permissions[key] || key) : [];
  $('#permissions').replaceChildren(...lines.map(line => element('li', line)));
  $('#details').append(element('span', enabling ?
    lines.length ? 'Плагин запрашивает следующие права' : 'Дополнительные права не требуются.' :
    'Плагин будет удалён из профиля. Для повторной установки понадобится его файл JSON.'));
  $('#accept').textContent = enabling ? 'Разрешить и включить' : 'Подтвердить удаление';
  confirmDialog.showModal();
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
  if (file.size > 16384) return notice('Файл больше 16 КиБ');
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
  row.append(element('h3', p.name), status, element('small', p.id + ' · v' + p.version));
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
  buttons.forEach(({id, label, badge, command}, index) => {
    const b = bar.children[index] || element('button');
    if (!b.parentNode) bar.append(b);
    b.title = b.ariaLabel = label;
    b.onclick = () => plugin('invoke', {id, command});
    const mark = element('small', badge);
    mark.hidden = !badge;
    b.replaceChildren(icon('plugin'), element('span', label), mark);
  });
  while (bar.childElementCount > buttons.length) bar.lastChild.remove();
}

function update(next) {
  const old = state, previous = active();
  state = next;
  const tab = active();
  if (!tab) return;
  const switched = old.active !== state.active || old.layout !== state.layout;
  root.dataset.layout = state.layout;
  root.dataset.theme = state.theme;
  renderNetworkMonitor(old.networkMonitor);
  if (old.search?.engine !== state.search.engine || old.search?.style !== state.search.style) {
    renderSearch(state.search);
  }
  for (const b of $('#appearance').querySelectorAll('button')) {
    b.setAttribute('aria-pressed', b.dataset.theme === state.theme || b.dataset.layout === state.layout);
  }
  const maximize = $('[data-cmd=maximize]');
  maximize.title = maximize.ariaLabel = state.maximized ? 'Восстановить' : 'Развернуть';
  maximize.replaceChildren(icon(state.maximized ? 'restore' : 'square'));
  const reload = $('#reload');
  reload.dataset.cmd = tab.loading ? 'stop' : 'reload';
  reload.ariaLabel = tab.loading ? 'Остановить' : 'Обновить';
  reload.title = tab.loading ? 'Остановить' : 'Обновить (F5)';
  reload.replaceChildren(icon(tab.loading ? 'x' : 'reload'));
  for (const b of document.querySelectorAll('header [data-cmd]')) b.disabled = !tab.url && !tab.loading;
  if (old.active !== state.active && covered()) closePanels();
  if (old.active !== state.active || previous?.url !== tab.url && document.activeElement !== address) {
    address.value = displayAddress();
    query.value = '';
  }
  $('#start').hidden = !!tab.url || !!tab.preferences;
  settings.hidden = !tab.preferences;
  if (tab.preferences && previous?.preferences !== tab.preferences) renderSection(tab.preferences);
  renderTabs(switched);
  renderPlugins(old.plugins);
  layout();
  if (!tab.url && old.active !== state.active && !covered()) {
    const field = tab.preferences ? settings.querySelector('[aria-pressed=true][data-section]') : query;
    field.focus({preventScroll:true});
  }
}

$('#autoUpdates').onchange = event => send('auto_updates', {enabled:event.target.checked});
function renderUpdates(info) {
  $('#currentVersion').textContent = info.current;
  $('#autoUpdates').checked = info.automatic;
  $('#autoUpdates').disabled = !info.enabled;
  $('#updateStatus').textContent = (info.version ? 'Lightning ' + info.version + ' · ' : '') + info.status;
  $('#lastCheck').textContent = info.last ? 'Последняя проверка — ' + new Date(info.last * 1000).toLocaleString('ru-RU') : '';
  $('#checkUpdates').disabled = !info.enabled || info.busy || info.ready;
  $('#downloadUpdate').hidden = !info.enabled || !info.version || info.busy || info.ready;
  $('#installUpdate').hidden = !info.ready;
  $('#updateLink').hidden = !info.enabled || !info.version;
  $('#menuButton').classList.toggle('available', !$('#updateLink').hidden);
}

window.lightning = {
  receive(message) {
    if (message.type === 'state') update(message);
    else if (message.type === 'network' && state.networkMonitor === true) renderRates(message);
    else if (message.type === 'updates') renderUpdates(message);
    else if (message.type === 'notice') notice(message.text);
    else if (message.type === 'dismiss_popup') closePanels();
    else if (message.type === 'focus_address') focusAddress();
  },
};
const observer = new ResizeObserver(() => {
  placeEngines();
  layout();
});
for (const target of [page, menu, engines, confirmDialog]) observer.observe(target);
window.addEventListener('resize', layout);
send('ready');
