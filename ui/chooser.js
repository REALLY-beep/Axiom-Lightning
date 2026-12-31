'use strict';

(() => {
  const $ = id => document.getElementById(id);
  const send = (action, data = {}) => window.ipc.postMessage(JSON.stringify({action, ...data}));
  let pending = false;
  const select = (action, data) => {
    if (pending) return;
    pending = true;
    $('error').hidden = true;
    send(action, {...data, ask: $('ask').checked});
  };
  function showForm(create) {
    $('choose').hidden = create;
    $('create').hidden = !create;
    $('error').hidden = true;
    $('private').disabled = create;
    $(create ? 'name' : 'add').focus();
  }
  $('titlebar').onmousedown = event => {
    if (event.button === 0 && !event.target.closest('button')) send('drag');
  };
  $('close').onclick = () => send('close');
  $('minimize').onclick = () => send('minimize');
  $('add').onclick = () => showForm(true);
  $('cancel').onclick = () => showForm(false);
  $('private').onclick = () => send('private');
  $('name').oninput = () => {
    $('error').hidden = true;
    $('save').disabled = !$('name').value.trim();
  };
  $('create').onsubmit = event => {
    event.preventDefault();
    if (!$('save').disabled) select('create', {name: $('name').value.trim()});
  };
  document.onkeydown = event => {
    if (event.key === 'Escape') {
      if (!$('create').hidden) showForm(false);
      else send('close');
    }
  };

  window.chooser = {
    render({profiles, preferred}) {
      $('ask').checked = preferred === null;
      $('profiles').replaceChildren($('add'));
      for (const [index, {id, name}] of profiles.entries()) {
        const card = document.createElement('button');
        card.className = 'card';
        card.id = 'profile-' + index;
        card.title = name;
        card.setAttribute('aria-label', name);
        const avatar = document.createElement('span');
        avatar.className = 'avatar';
        avatar.setAttribute('aria-hidden', 'true');
        const initial = document.createElement('span');
        initial.textContent = Array.from(name.trim())[0]?.toLocaleUpperCase('ru') || '•';
        avatar.append(initial);
        const title = document.createElement('bdi');
        title.textContent = name;
        card.append(avatar, title);
        if (id === preferred) {
          const note = document.createElement('small');
          note.textContent = 'При запуске';
          card.append(note);
        }
        card.onclick = () => select('open', {id});
        $('add').before(card);
      }
      $('profile-0').focus({preventScroll: true});
    },
    error(message) {
      pending = false;
      $('error').textContent = message;
      $('error').hidden = false;
    },
  };
  send('ready');
})();
