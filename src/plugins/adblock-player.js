(signal => {
  // Only use the skip control the player actually offers. Never touch
  // streams, player data, the media clock, volume, or playback state.
  const selector = [
    'button.ytp-skip-ad-button', 'button.ytp-ad-skip-button-modern', 'button.ytp-ad-skip-button',
    '.ytp-skip-ad-button[role="button"]', '.ytp-ad-skip-button-modern[role="button"]',
    '.ytp-ad-skip-button[role="button"]', '.ytp-ad-skip-button-slot button[aria-label="Пропустить рекламу"]',
    '.ytp-ad-skip-button-slot button[aria-label="Skip Ads"]', '.ytp-ad-skip-button-slot button[aria-label="Skip Ad"]'
  ].join(',');
  let player, frame, clicked;
  const advertising = () => player?.classList.contains('ad-showing') || player?.classList.contains('ad-interrupting');

  function check() {
    frame = 0;
    if (!player?.isConnected || !advertising()) return;
    for (const button of player.querySelectorAll(selector)) {
      if (clicked.has(button) || button.form || button.closest('a,[inert],[hidden],[aria-hidden="true"],[aria-disabled="true"]')
          || button.matches(':disabled,[disabled]') || !button.checkVisibility({checkOpacity: true, checkVisibilityCSS: true})) continue;
      const {left, top, width, height} = button.getBoundingClientRect();
      if (!width || !height || !button.contains(document.elementFromPoint(left + width / 2, top + height / 2))) continue;
      clicked.add(button);
      button.click();
      break;
    }
  }
  function schedule() {
    if (!frame && advertising()) frame = requestAnimationFrame(check);
  }
  const controls = new MutationObserver(records => {
    for (const record of records) {
      if (record.type === 'attributes' && record.target.matches(selector) &&
          record.target.matches('[disabled],[aria-disabled="true"],[hidden]')) clicked?.delete(record.target);
    }
    if (records.some(({type, attributeName, target, addedNodes}) => {
      if (type === 'childList') return Array.from(addedNodes).some(node => node.nodeType === 1);
      return attributeName !== 'style' || target.matches(selector) || target.querySelector(selector);
    })) schedule();
  });
  function update() {
    controls.disconnect();
    if (!advertising()) {
      clicked = null;
      return;
    }
    clicked ??= new WeakSet();
    // Only inspect descendants during an ad. Ignore timeline/progress updates
    // that change text or style outside the advertising controls.
    controls.observe(player, {
      childList: true, subtree: true, attributes: true,
      attributeFilter: ['class', 'style', 'hidden', 'disabled', 'aria-disabled', 'aria-hidden', 'inert']
    });
    schedule();
  }
  const state = new MutationObserver(update);
  function bind() {
    const next = document.getElementById('movie_player');
    if (next !== player) {
      state.disconnect();
      player = next;
      clicked = null;
      if (player) state.observe(player, {attributes: true, attributeFilter: ['class']});
    }
    update();
  }
  for (const event of ['yt-navigate-finish', 'yt-player-updated', 'playing', 'visibilitychange']) {
    document.addEventListener(event, bind, {capture: true, signal});
  }
  // Visibility can change on a parent transition with no mutation on
  // the button itself. Only recheck when this player's ad is active.
  for (const event of ['transitionend','animationend']) {
    document.addEventListener(event, e => {
      if (advertising() && player.contains(e.target)) schedule();
    }, {signal});
  }
  signal.addEventListener('abort', () => {
    state.disconnect();
    controls.disconnect();
    if (frame) cancelAnimationFrame(frame);
  }, {once: true});
  bind();
})
