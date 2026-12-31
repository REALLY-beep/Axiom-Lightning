(signal => {
  // Filter only ad slot lists from a playable watch page before the player
  // consumes them. Never replace site APIs, intercept fetch/JSON, or touch
  // access decisions, playback URLs, media controls or the video clock.
  function filterSlots(response) {
    if (response?.playabilityStatus?.status !== 'OK') return false;
    for (const key of ['adPlacements', 'adSlots', 'playerAds']) {
      const entry = Object.getOwnPropertyDescriptor(response, key);
      if (entry?.configurable && Array.isArray(entry.value)) Reflect.deleteProperty(response, key);
    }
    return true;
  }
  const initial = () => filterSlots(window.ytInitialPlayerResponse);
  if (!initial() && document.readyState === 'loading') {
    const parser = new MutationObserver(() => { if (initial()) parser.disconnect(); });
    parser.observe(document, {childList: true, subtree: true});
    document.addEventListener('DOMContentLoaded', () => {
      parser.disconnect();
      initial();
    }, {once: true, signal});
    signal.addEventListener('abort', () => parser.disconnect(), {once: true});
  }
  document.addEventListener('yt-page-data-fetched', event => {
    filterSlots(event.detail?.pageData?.playerResponse);
  }, {capture: true, signal});

  // Fallback only for ads already rendered with an accessible skip button.
  const selector = [
    'button.ytp-skip-ad-button', 'button.ytp-ad-skip-button-modern', 'button.ytp-ad-skip-button',
    '.ytp-skip-ad-button[role="button"]', '.ytp-ad-skip-button-modern[role="button"]',
    '.ytp-ad-skip-button[role="button"]', '.ytp-ad-skip-button-slot button[aria-label="Пропустить рекламу"]',
    '.ytp-ad-skip-button-slot button[aria-label="Пропустить"]', '.ytp-ad-skip-button-slot button[aria-label="Skip Ads" i]',
    '.ytp-ad-skip-button-slot button[aria-label="Skip Ad" i]'
  ].join(',');
  let player, frame, clicked, seenPath;
  const advertising = () => player?.isConnected &&
    (player.classList.contains('ad-showing') || player.classList.contains('ad-interrupting'));

  function available(button) {
    if (button.form || button.closest('a,[inert],[hidden],[aria-hidden="true"],[aria-disabled="true"]') ||
        button.matches(':disabled,[disabled]')) return false;
    // checkVisibility includes CSS changes on ancestors, not just the button.
    if (button.checkVisibility) {
      return button.checkVisibility({checkOpacity: true, checkVisibilityCSS: true});
    }
    for (let node = button; node; node = node.parentElement) {
      const style = getComputedStyle(node);
      if (style.display === 'none' || style.visibility !== 'visible' || Number(style.opacity) === 0) return false;
      if (node === player) break;
    }
    return true;
  }
  function check() {
    frame = 0;
    if (signal.aborted || !advertising() || !clicked) return;
    for (const button of player.querySelectorAll(selector)) {
      if (!available(button)) {
        // A site may reuse this same control for successive ads while
        // ad-showing remains set. Re-arm only when it becomes unavailable.
        clicked.delete(button);
        continue;
      }
      const {left, top, width, height} = button.getBoundingClientRect();
      if (!width || !height || !button.contains(document.elementFromPoint(left + width / 2, top + height / 2))) continue;
      if (clicked.has(button)) return;
      clicked.add(button);
      button.click();
      break;
    }
  }
  function schedule() {
    if (!signal.aborted && !frame && advertising()) frame = requestAnimationFrame(check);
  }
  function relevant(target) {
    return target === player || target.matches(selector) ||
      target.closest(selector) || target.querySelector(selector);
  }
  const controls = new MutationObserver(records => {
    if (records.some(({type, target, addedNodes, removedNodes}) => {
      if (type === 'childList') {
        // Insertion/removal of a cover or an ad control can uncover Skip.
        // Ignore high-frequency progress/time labels that change only text.
        return [...addedNodes, ...removedNodes].some(node => node.nodeType === Node.ELEMENT_NODE);
      }
      return relevant(target);
    })) schedule();
  });
  function update() {
    if (!advertising()) {
      controls.disconnect();
      clicked = null;
      if (frame) cancelAnimationFrame(frame);
      frame = 0;
      return;
    }
    if (!clicked) {
      clicked = new WeakSet();
      // Inspect descendants only while the current player advertises.
      controls.observe(player, {
        childList: true, subtree: true, attributes: true,
        attributeFilter: ['class', 'style', 'hidden', 'disabled', 'aria-disabled', 'aria-hidden', 'inert', 'role', 'aria-label']
      });
    }
    schedule();
  }
  const state = new MutationObserver(update);

  // Discover a late player before playback starts. While one is connected,
  // watch only direct child changes on its ancestor chain, not the entire
  // document subtree. Observe the subtree temporarily on known player routes.
  function shouldDiscover() {
    return document.readyState === 'loading' || location.pathname === seenPath ||
      location.pathname === '/watch' || location.pathname.startsWith('/live/') ||
      location.pathname.startsWith('/shorts/');
  }
  const discovery = new MutationObserver(() => {
    if (player?.isConnected || document.getElementById('movie_player') || !shouldDiscover()) bind();
  });
  function watchDiscovery() {
    discovery.disconnect();
    if (player?.isConnected) {
      seenPath = location.pathname;
      for (let node = player.parentNode; node; node = node.parentNode) {
        discovery.observe(node, {childList: true});
      }
    } else if (shouldDiscover()) {
      discovery.observe(document, {childList: true, subtree: true});
    }
  }
  // A countdown may end without any attribute change. Re-check on media
  // progress only during an ad, and bind a replaced player on first playback.
  document.addEventListener('timeupdate', event => {
    if (event.target.localName !== 'video') return;
    const owner = event.target.closest('#movie_player');
    if (!player?.isConnected || (owner && owner !== player)) bind();
    if (advertising() && player.contains(event.target)) schedule();
  }, {capture: true, signal});
  function playerVisible(candidate) {
    return candidate?.isConnected && candidate.getClientRects().length > 0 &&
      (!candidate.checkVisibility || candidate.checkVisibility({checkOpacity: true, checkVisibilityCSS: true}));
  }
  function findPlayer() {
    const first = document.getElementById('movie_player');
    if (!first) return null;
    // Transient SPA markup can contain duplicate IDs. Keep the existing
    // visible player rather than switching between two visible controls.
    if (player !== first && player?.id === 'movie_player' && playerVisible(player)) return player;
    if (playerVisible(first)) return first;
    for (const candidate of document.querySelectorAll('#movie_player')) {
      if (candidate !== first && playerVisible(candidate)) return candidate;
    }
    return first;
  }
  function bind() {
    if (signal.aborted) return;
    const next = findPlayer();
    if (next !== player) {
      state.disconnect();
      controls.disconnect();
      player = next;
      clicked = null;
      if (frame) cancelAnimationFrame(frame);
      frame = 0;
      if (player) state.observe(player, {attributes: true, attributeFilter: ['class']});
    }
    watchDiscovery();
    update();
  }
  for (const event of ['DOMContentLoaded', 'yt-navigate-finish', 'yt-player-updated', 'playing', 'visibilitychange']) {
    document.addEventListener(event, bind, {capture: true, signal});
  }
  // Visibility can change on a parent transition with no mutation on
  // the button itself. Only recheck when this player's ad is active.
  for (const event of ['transitionend', 'animationend']) {
    document.addEventListener(event, e => {
      if (advertising() && player.contains(e.target)) schedule();
    }, {signal});
  }
  signal.addEventListener('abort', () => {
    state.disconnect();
    controls.disconnect();
    discovery.disconnect();
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
    clicked = null;
  }, {once: true});
  bind();
})
