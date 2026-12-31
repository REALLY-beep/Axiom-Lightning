'use strict';

// Keep personal data out of markup and never request remote favicons. The
// native profile is the source of truth, including for other open windows.
const coreUi = (() => {
  const actions = {
    translate: ['Перевести страницу', 'Google Переводчик · с подтверждением', 'M3 5h12M9 2v3m4 0Q11 14 3 17m2-9q1 4 6 7m1 7 5-13 5 13m-8-4h6'],
    read: ['Читать вслух', 'Озвучить текст страницы', 'M3 9h4l5-5v16l-5-5H3zM16 8q4 4 0 8m3-11q7 7 0 14'],
    dark: ['Тёмный режим сайтов', 'Затемнять светлые страницы', iconPaths.moon],
    pip: ['Картинка в картинке', 'Вынести видео в отдельное окно', 'M21 8V4H3v16h5m3-9h11v10H11zM6 7l3 3'],
    dns: ['1.1.1.1', 'DNS Cloudflare · нужен перезапуск', iconPaths.globe],
    gemini: ['Спросить Gemini', 'Открыть Gemini в браузере', 'M12 2q1 9 10 10-9 1-10 10Q11 13 2 12 11 11 12 2Z'],
    lens: ['Google Объектив', 'Открыть поиск по изображению', 'M4 9V5h5m6 0h5v4m0 6v4h-5M9 19H4v-4M15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0'],
    capture: ['Снимок всей страницы', 'Сохранить страницу как PNG', 'M3 7h5l1.5-3h5L16 7h5v13H3zM16 13a4 4 0 1 1-8 0 4 4 0 1 1 8 0'],
  };
  const command = (action, value) => send('core', {action, value});
  const profileTitle = name => name === 'Default' ? 'Основной' : name;
  const allowed = ['bookmarks','downloads','profiles','history','tools'];
  const tools = new Map();
  const pendingTools = new Set();
  let model = null;
  function open(name) {
    if (!model || !allowed.includes(name)) return;
    if (model.incognito && !['downloads','profiles'].includes(name)) return;
    closePanels();
    const panel = $('#' + name + 'Panel');
    if (name === 'bookmarks') renderBookmarks(true);
    if (name === 'history') renderHistory();
    openPanel(panel);
    layout();
    if (name === 'profiles') command('core_status');
  }
  $('#chooseProfile').onclick = () => invoke('profile_chooser', '');
  function invoke(action, value) {
    closePanels();
    command(action, value);
  }
  function navigate(input) {
    closePanels();
    send('navigate', {input});
  }
  function button(id, text, click) {
    const b = element('button');
    b.id = id;
    b.title = b.ariaLabel = text;
    if (text) b.append(element('bdi', text));
    b.onclick = click;
    return b;
  }
  function rowList(id, rows, empty) {
    const message = element('p', empty);
    message.className = 'panelEmpty';
    $(id).replaceChildren(...(rows.length ? rows : [message]));
  }
  function badge(title, seed) {
    const badge = element('span', Array.from(title.trim().toUpperCase())[0] || '•');
    badge.ariaHidden = 'true';
    badge.className = 'siteBadge';
    let hash = 0;
    for (const char of seed) hash = (hash * 31 + char.codePointAt(0)) % 360;
    badge.style.setProperty('--badge-hue', String(hash));
    return badge;
  }

  function renderBookmarks(listOnly = false) {
    const showList = listOnly || $('#bookmarksPanel').open;
    const {bookmarks, bar, incognito} = model;
    const pins = [], rows = [];
    for (const [i, {title, url}] of bookmarks.entries()) {
      let host;
      try { host = new URL(url).hostname.replace(/^www\./, ''); } catch { continue; }
      const label = title || host;
      const tooltip = label + '\n' + url;
      if (!listOnly && bar && !incognito) {
        const pin = button('bookmark-' + i, label, () => navigate(url));
        pin.title = tooltip;
        pin.prepend(badge(host, host));
        pins.push(pin);
      }
      if (!showList) continue;
      const row = element('div');
      row.className = 'savedRow';
      const link = button('saved-' + i, label, () => navigate(url));
      link.title = tooltip;
      const info = element('span');
      info.append(link.firstChild, element('small', host));
      link.append(badge(host, host), info);
      const remove = button('removeBookmark-' + i, '', () => command('bookmark_remove',url));
      remove.title = remove.ariaLabel = 'Удалить закладку «' + label + '»';
      remove.append(icon('x'));
      row.append(link, remove);
      rows.push(row);
    }
    if (showList) rowList('#savedSites', rows, 'Нажмите звёздочку в адресной строке, чтобы добавить сайт.');
    if (listOnly) return;
    $('#bookmarksBar').hidden = incognito || !bar;
    aiTabs.place(incognito, bar);
    $('#bookmarkBarToggle').checked = bar;
    $('#pinnedSites').replaceChildren(...pins);

  }
  function renderProfiles() {
    const {profile, profiles, incognito} = model;
    const label = profileTitle(profile);
    $('#profileButton').title = $('#profileButton').ariaLabel =
      incognito ? 'Инкогнито' : 'Профиль · ' + label;
    $('#profileBadge').replaceChildren(incognito ? icon('private') : badge(label, profile));
    $('#profileRows').replaceChildren(...profiles.map((name, i) => {
      const current = !incognito && profile === name;
      const b = button('profile-' + i, profileTitle(name), () => {
        if (current) return closePanels();
        invoke('profile_open', name);
      });
      b.setAttribute('aria-pressed', current);
      b.prepend(badge(profileTitle(name), name));
      if (current) b.append(icon('check'));
      return b;
    }));
  }
  function renderHistory() {
    const rows = model.history.map((text, i) => {
      const b = button('history-' + i, text, () => navigate(text));
      b.prepend(icon('history'));
      return b;
    });
    rowList('#historyRows', rows, 'Здесь появятся ваши поисковые запросы.');
    $('#clearHistory').disabled = !rows.length;
  }
  function renderDownloads() {
    const rows = model.downloads.map(({name, status}) => {
      const row = element('div');
      row.className = 'fileRow';
      const info = element('span');
      info.append(element('bdi', name), element('small', status));
      row.append(icon('download'), info);
      row.title = name;
      return row;
    });
    rowList('#downloadRows', rows, 'Загрузок пока нет');
  }

  for (const [id, [label, description, path]] of Object.entries(actions)) {
    iconPaths[id] = path;
    const setting = element('label'), checkbox = element('input');
    const copy = element('span');
    copy.append(element('bdi', label), element('small', description));
    checkbox.type = 'checkbox';
    checkbox.id = 'toolToggle-' + id;
    checkbox.ariaLabel = label;
    checkbox.onchange = () => requestToolToggle(id);
    setting.append(pluginIcon(id), copy, checkbox);
    $('#toolOptions').append(setting);

    // The menu is a second view of the same persisted setting, not another
    // permission or action. Disabled tools remain discoverable and can be
    // enabled here without opening a remote service or executing the tool.
    // DNS takes effect on restart and remains a settings-only option.
    if (id === 'dns') {
      tools.set(id, {checkbox});
      continue;
    }
    const row = element('div');
    row.className = 'toolMenuRow';
    row.title = description;
    const b = button('tool-' + id, label, () => {
      if (model && !model.incognito && model.tools.includes(id) &&
          !pendingTools.has(id) && !b.disabled) invoke('tool', id);
    });
    b.className = 'toolMenuAction';
    b.prepend(pluginIcon(id));
    row.append(b);
    const switchLabel = element('label'), menuToggle = element('input');
    switchLabel.className = 'toolMenuSwitch';
    menuToggle.type = 'checkbox';
    menuToggle.id = 'toolMenuToggle-' + id;
    menuToggle.ariaLabel = 'Включить инструмент «' + label + '»';
    menuToggle.onchange = () => requestToolToggle(id);
    switchLabel.append(menuToggle);
    row.append(switchLabel);
    $('#toolRows').append(row);
    tools.set(id, {checkbox, menuToggle, switchLabel, b, row, label});
  }
  function requestToolToggle(id) {
    if (!model || model.incognito || !tools.has(id) || pendingTools.has(id)) return;
    pendingTools.add(id);
    renderTools();
    syncPage();
    command('tool_toggle', id);
  }
  function renderTools() {
    for (const [id, {checkbox, menuToggle, switchLabel, row, label}] of tools) {
      const enabled = model.tools.includes(id) && !model.incognito;
      const waiting = pendingTools.has(id);
      checkbox.checked = enabled;
      checkbox.disabled = model.incognito || waiting;
      if (menuToggle) {
        menuToggle.checked = enabled;
        menuToggle.disabled = checkbox.disabled;
        row.dataset.enabled = String(enabled);
        switchLabel.title = waiting ? 'Сохраняем настройку…' :
          (enabled ? 'Отключить «' : 'Включить «') + label + '»';
      }
    }
    $('#toolsButton').hidden = model.incognito;
  }
  function syncPage() {
    if (!model) return;
    const url = active()?.url;
    const actions = !model.incognito && !!url;
    $('#pageActions').hidden = $('#installFromMenu').hidden = !actions;
    const saved = actions && model.bookmarks.some(b => b.url === url);
    const star = $('#bookmarkToggle');
    star.title = (saved ? 'Удалить закладку' : 'Добавить закладку') + ' (Ctrl+D)';
    star.ariaLabel = saved ? 'Удалить закладку' : 'Добавить закладку';
    star.setAttribute('aria-pressed', saved);
    for (const [id, {b}] of tools) if (b) {
      b.disabled = model.incognito || pendingTools.has(id) || !model.tools.includes(id) ||
        (!url && !['gemini','lens'].includes(id));
      b.title = !model.tools.includes(id) ? 'Сначала включите инструмент переключателем' :
        (!url && !['gemini','lens'].includes(id)) ? 'Откройте сайт' : b.ariaLabel;
    }
  }
  function update(next) {
    const past = model;
    model = next;
    // Core status acknowledges a toggle (also when persistence fails and the
    // previous value is re-sent). Keep native status the source of truth.
    const waiting = pendingTools.size > 0;
    pendingTools.clear();
    const changed = key => !past || JSON.stringify(past[key]) !== JSON.stringify(next[key]);
    if (changed('incognito')) {
      const privateMode = model.incognito;
      root.toggleAttribute('data-private', privateMode);
      $('#plugins .shortcuts').hidden = privateMode;
      for (const id of ['chooseProfile','incognitoButton','privateFromProfile','newProfile','bookmarksButton',
        'historyButton','libraryDivider','officialTools']) $('#' + id).hidden = privateMode;
      for (const id of ['privateInfo','privateMark','downloadWarning']) $('#' + id).hidden = !privateMode;
      $('#downloadsButton').hidden = $('#profileButton').hidden = false;
    }
    if (changed('bookmarks') || changed('bar') || changed('incognito')) renderBookmarks();
    if (changed('profiles') || changed('profile') || changed('incognito')) renderProfiles();
    if ($('#historyPanel').open && changed('history')) renderHistory();
    if (changed('downloads')) renderDownloads();
    if (waiting || changed('tools') || changed('incognito')) renderTools();
    syncPage();
    layout();
  }

  for (const [id, panel] of Object.entries({downloadsButton:'downloads',profileButton:'profiles',
    bookmarksButton:'bookmarks',allBookmarks:'bookmarks',historyButton:'history',toolsButton:'tools'})) {
    $('#' + id).onclick = () => open(panel);
    const dialog = $('#' + panel + 'Panel');
    dialog.addEventListener('close', () => $('#' + id).setAttribute('aria-expanded','false'));
    $('#' + id).addEventListener('click', () => $('#' + id).setAttribute('aria-expanded',String(dialog.open)));
  }
  $('#downloadsButton').title = 'Загрузки (Ctrl+J)';
  $('#installSite').onclick = $('#installFromMenu').onclick = () => invoke('install_site');
  $('#bookmarkToggle').onclick = () => command('bookmark_toggle');
  $('#bookmarkBarToggle').onchange = event => command('bookmark_bar', String(event.target.checked));
  $('#openDownloads').onclick = () => invoke('downloads');
  $('#clearHistory').onclick = () => command('history_clear');
  $('#incognitoButton').onclick = $('#privateFromProfile').onclick = () => invoke('incognito');
  $('#privateMark').prepend(icon('private'));
  $('#profileName').oninput = event => { $('#createProfile').disabled = !event.target.value.trim(); };
  $('#newProfile').onsubmit = event => {
    event.preventDefault();
    const name = $('#profileName').value.trim();
    if (!name) return;
    invoke('profile_create', name);
    $('#profileName').value = '';
    $('#createProfile').disabled = true;
  };
  $('#manageTools').onclick = () => {
    closePanels();
    openSection('plugins');
  };
  $('#pinnedSites').onwheel = event => {
    if (Math.abs(event.deltaY) > Math.abs(event.deltaX)) $('#pinnedSites').scrollLeft += event.deltaY;
  };
  document.addEventListener('keydown', event => {
    if (event.isComposing || covered() || !event.ctrlKey || event.altKey || !model) return;
    const key = (event.shiftKey ? 'shift-' : '') + event.code;
    const action = {
      KeyD: () => { if (!$('#pageActions').hidden) command('bookmark_toggle'); },
      KeyJ: () => open('downloads'),
      KeyH: () => open('history'),
      'shift-KeyN': () => { if (!model.incognito) command('incognito'); },
    }[key];
    if (!action) return;
    event.preventDefault();
    action();
  });
  return {update, open, syncPage};
})();

// Agent tab IDs are local to one worker. Keep this view and its commands
// completely separate from the browser's tab strip and bookmark actions.
const aiTabs = (() => {
  const trigger = $('#aiButton'), panel = $('#aiPanel'), list = $('#aiSessions');
  let enabled = false, permitted = false, timer, wantSettings = false;
  let sessions = [];

  function schedule() {
    clearTimeout(timer);
    if (permitted && !document.hidden && (enabled || panel.open)) {
      timer = setTimeout(refresh, panel.open ? 2000 : 5000);
    }
  }
  function refresh() {
    if (permitted && !document.hidden) send('ai_status');
    schedule();
  }
  function place(incognito, bar) {
    permitted = !incognito;
    trigger.hidden = incognito;
    if (incognito) {
      if (panel.open) panel.close();
      enabled = wantSettings = false;
      sessions = [];
      list.replaceChildren();
      trigger.classList.remove('hasTabs');
      trigger.title = 'Вкладки ИИ';
      $('#aiCount').textContent = '0';
    } else {
      const container = bar ? $('#bookmarksBar') : $('header');
      if (trigger.parentElement !== container) {
        if (bar) container.prepend(trigger);
        else $('#toolsButton').before(trigger);
      }
    }
    schedule();
  }
  function position() {
    const box = trigger.getBoundingClientRect();
    const left = Math.min(box.left, innerWidth - panel.offsetWidth - 8);
    panel.style.left = Math.max(8, Math.round(left)) + 'px';
    panel.style.setProperty('--panel-top', Math.round(box.bottom + 5) + 'px');
  }
  function tabRow(session, tab, index) {
    const row = element('div'), show = element('button'), close = element('button');
    const title = tab.title || tab.host || 'Новая вкладка';
    const detail = element('span');
    detail.append(element('bdi', title), element('small', tab.host));
    const key = index + '-' + tab.id;
    row.className = 'aiRow';
    show.id = 'aiShow-' + key;
    show.setAttribute('aria-current', String(tab.id === session.active));
    show.ariaLabel = 'Показать вкладку ИИ «' + title + '»';
    show.title = title + '\n' + tab.host + '\nПоказать в окне ИИ';
    show.append(icon('globe'), detail);
    close.id = 'aiClose-' + key;
    close.title = close.ariaLabel = 'Закрыть вкладку ИИ «' + title + '»';
    close.append(icon('x'));
    show.disabled = close.disabled = !!session.busy;
    function dispatch(action) {
      if (!permitted || !panel.open || !sessions.includes(session) || session.busy) return;
      if (action === 'show') panel.close();
      send('ai_tab', {session:session.name, token:session.token, tab:tab.id, action});
    }
    show.onclick = () => dispatch('show');
    close.onclick = () => dispatch('close');
    row.append(show, close);
    return row;
  }
  function group(session, index) {
    const section = element('section'), heading = element('div');
    const title = element('bdi', session.name), stop = element('button','Остановить');
    section.id = 'aiGroup-' + index;
    section.ariaLabel = 'Сеанс ' + session.name;
    heading.className = 'aiSessionTitle';
    title.title = session.name;
    stop.id = 'aiStop-' + index;
    stop.ariaLabel = stop.title = 'Остановить сеанс ' + session.name;
    stop.onclick = () => {
      if (!permitted || !panel.open || !sessions.includes(session)) return;
      send('agent_stop', {session:session.name});
    };
    heading.append(title, stop);
    section.append(heading, ...session.tabs.map(tab => tabRow(session, tab, index)));
    if (session.awaitingOrigin) {
      const pending = element('p', 'Агент ждёт разрешения открыть ' + session.awaitingOrigin +
        '. Ответьте в отдельном диалоге Windows.');
      pending.className = 'aiPending';
      pending.setAttribute('role', 'status');
      section.append(pending);
    } else if (session.busy) section.append(element('p', 'Агент занят. Обновляем список…'));
    else if (!session.tabs.length) section.append(element('p', 'Нет открытых вкладок'));
    return section;
  }
  function render(previous = sessions) {
    // A restarted session can reuse a tab ID. Never transfer keyboard focus
    // to an unrelated close/stop button after a background refresh.
    const focused = document.activeElement;
    const index = [...list.children].indexOf(focused?.closest('section'));
    const session = previous[index];
    const nextIndex = session ? sessions.findIndex(s =>
      s.name === session.name && s.token === session.token) : -1;
    const focusId = nextIndex < 0 ? '' : focused.id.replace('-' + index, '-' + nextIndex);
    const scroll = list.scrollTop;
    if (!sessions.length) {
      list.replaceChildren(element('p', enabled ?
        'Нет открытых сеансов Lightning. Подключите MCP/CLI к этому профилю в настройках ИИ, затем вызовите open и подтвердите сайт. Другие браузеры и capabilities не создают здесь вкладок.' :
        'Доступ агентам выключен. Разрешить его можно в настройках ИИ.'));
    } else {
      list.replaceChildren(...sessions.map(group));
    }
    list.scrollTop = scroll;
    if (index >= 0) (document.getElementById(focusId) || $('#closeAI')).focus({preventScroll:true});
    layout();
  }
  function receive(message) {
    if (!permitted) return;
    const next = message.enabled ? message.sessions.map(s => {
      if (!s.busy) return s;
      const last = sessions.find(item => item.name === s.name &&
        (!s.token || item.token === s.token));
      return last ? {...last, ...s, tabs:last.tabs, awaitingOrigin:s.awaitingOrigin, busy:true} : s;
    }) : [];
    if (enabled === message.enabled && JSON.stringify(sessions) === JSON.stringify(next)) return;
    const previous = sessions;
    enabled = message.enabled;
    sessions = next;
    const count = sessions.reduce((total, s) => total + s.tabs.length, 0);
    $('#aiCount').textContent = String(count);
    trigger.classList.toggle('hasTabs', count > 0);
    trigger.title = 'Вкладки ИИ · ' + count;
    if (panel.open) render(previous);
    else list.replaceChildren();
    schedule();
  }
  trigger.onclick = () => {
    if (!permitted) return;
    closePanels();
    openPanel(panel);
    trigger.setAttribute('aria-expanded', 'true');
    render();
    refresh();
  };
  panel.addEventListener('close', () => {
    if (panel.open) return;
    trigger.setAttribute('aria-expanded', 'false');
    list.replaceChildren();
    schedule();
  });
  function focusSettings() {
    if (!wantSettings || active()?.preferences !== 'plugins' || $('#agentPanel').hidden) return;
    wantSettings = false;
    $('#agentPanel').scrollIntoView({block:'start'});
    $('#agentEnabled').focus({preventScroll:true});
  }
  $('#aiSettings').onclick = () => {
    if (!permitted) return;
    panel.close();
    wantSettings = true;
    openSection('plugins');
    focusSettings();
  };
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && (panel.open || enabled)) refresh();
    else schedule();
  });
  return {place, receive, position, focusSettings};
})();
