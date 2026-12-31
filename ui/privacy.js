'use strict';

// The shell only consumes native state. No title, favicon, or string from
// page scripts can set the protocol or origin displayed by this panel.
const privacyUi = (() => {
  const trigger = $('#protectionButton'), panel = $('#protectionPanel');
  const deny = $('#denyPermissions'), history = $('#saveSearchHistory');
  let filter, privateMode = false;
  function siteFilter(url) {
    const item = $('#siteFilter');
    item.hidden = !filter || privateMode || !url;
    if (item.hidden) {
      if (trigger.dataset.filter) delete trigger.dataset.filter;
      return;
    }
    const host = url.hostname.replace(/\.+$/, '');
    const exempt = filter.settings.exceptions.some(site => host === site || host.endsWith('.' + site));
    const state = filter.error || filter.errors ? 'error' : !filter.settings.enabled ? 'off' : exempt ? 'exempt' : 'on';
    if (trigger.dataset.filter !== state) trigger.dataset.filter = state;
    const label = filter.error ? 'Ошибка загрузки правил' :
      !filter.settings.enabled ? 'Выключен' : exempt ? 'Сайт в исключениях' :
        filter.errors ? 'Есть ошибки фильтра' : 'Включён для сайта';
    const status = $('#siteFilterStatus');
    if (status.textContent !== label) status.textContent = label;
  }
  $('#siteFilter').onclick = () => {
    closePanels();
    openSection('plugins');
  };
  function site() {
    const tab = active();
    let url;
    try { if (tab?.url) url = new URL(tab.url); } catch { /* unknown protocol */ }
    siteFilter(url);
    const http = url?.protocol === 'http:';
    const https = url?.protocol === 'https:';
    const local = !tab?.url;
    const shape = local ? 'shield' : https ? 'lock' : 'warning';
    if (trigger.dataset.shape !== shape) {
      trigger.dataset.shape = shape;
      trigger.replaceChildren(icon(shape));
      $('#protectionPanel .keycap').replaceChildren(icon(shape));
      trigger.ariaLabel = local ? 'Защита страницы' : https ? 'Сведения о соединении HTTPS' :
        http ? 'Незашифрованное соединение HTTP' : 'Сведения о странице';
    }
    trigger.title = trigger.ariaLabel + (trigger.dataset.filter ? ' · AdBlock · ' + $('#siteFilterStatus').textContent : '');
    if (!panel.open) return;
    $('#siteHost').textContent = url?.host || (local ? 'Lightning' : 'Неизвестный адрес');
    $('#siteTitle').textContent = local ? 'Внутренняя страница' :
      https ? 'Соединение по HTTPS' : http ? 'Соединение по HTTP' : 'Проверьте адрес';
    $('#siteDetail').textContent = local ? 'Это часть интерфейса браузера. Настройки действуют для текущего профиля.' :
      https ? 'HTTPS шифрует соединение, но не гарантирует честность сайта. Проверьте домен перед вводом личных данных.' :
      http ? 'Данные передаются без шифрования. Не вводите пароли и платёжные данные.' : 'Не удалось определить тип соединения.';
  }
  trigger.onclick = () => {
    openPanel(panel);
    site();
    if (filter && !privateMode) send('adblock_status');
    trigger.setAttribute('aria-expanded', 'true');
    layout();
  };
  panel.addEventListener('close', () => trigger.setAttribute('aria-expanded', 'false'));
  $('#protectionSettings').onclick = () => {
    closePanels();
    openSection('security');
  };
  $('#agentAccess').onclick = () => $('#aiSettings').click();
  $('#updateAccess').onclick = () => openSection('updates');

  for (const [field, action] of [[deny, 'deny_permissions'], [history, 'save_history']]) {
    field.onchange = () => send('core', {action, value:String(field.checked)});
  }

  function receive(info) {
    if (info.type === 'adblock') {
      filter = info;
      site();
    } else if (info.type === 'ai_tabs') {
      $('#agentAccessInfo').textContent = info.enabled
        ? 'Разрешён в отдельных окнах · Изменить режим' : 'Отключён · Выбрать режим';
    } else if (info.type === 'updates') {
      $('#updateInfo').textContent = !info.enabled ? 'Обновления недоступны' :
        info.error ? 'Ошибка обновления' : info.ready ? 'Обновление готово' :
          info.automatic ? 'Автоматическая проверка' : 'Ручная проверка';
    } else if (info.type === 'core') {
      const incognito = info.incognito;
      privateMode = incognito;
      site();
      $('#profileLabel').textContent = incognito ? 'Инкогнито' :
        'Профиль  /  ' + (info.profile === 'Default' ? 'Основной' : info.profile);
      $('#agentAccess').hidden = incognito;
      deny.disabled = history.disabled = incognito;
      deny.checked = info.denyPermissions;
      history.checked = info.saveHistory;
      $('#permissionSummary').textContent = info.denyPermissions
        ? 'Браузер отклоняет новые запросы разрешений.' : 'Новые запросы разрешений обрабатывает WebView2.';
      $('#storageInfo').textContent = incognito
        ? 'Вкладки и запросы не сохраняются в обычном профиле. Скачанные файлы останутся на устройстве. Сайты и провайдер всё ещё видят вашу активность.'
        : 'В обычном окне Lightning сохраняет адреса открытых вкладок для восстановления сеанса. Они могут содержать поисковые запросы. Файлы сеанса и истории не зашифрованы браузером.';
    }
  }
  return {site, receive};
})();
