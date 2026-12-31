// Served only by qa/adblock.ps1 on loopback. The harness prepends the exact
// production stylesheet, player observer and lifecycle function.
(async () => {
  const result = document.getElementById('result');
  const main = document.querySelector('main');
  const site = location.hostname;
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  async function settle() {
    await frame();
    await frame();
    await frame();
  }
  function assert(condition, message) {
    if (!condition) throw new Error(message);
  }
  let skips = 0, wrong = 0;
  function setup() {
    main.innerHTML = '<div id="movie_player"><video width="160" height="90"></video>' +
      '<button class="ytp-ad-button-link">Advertiser</button>' +
      '<button class="ytp-play-button">Play</button>' +
      '<button class="ytp-skip-ad-button" hidden>Skip</button></div>' +
      '<button class="ytp-skip-ad-button">Unrelated button</button>';
    const player = document.getElementById('movie_player');
    const skip = player.querySelector('.ytp-skip-ad-button');
    for (const button of main.querySelectorAll('button')) {
      button.onclick = () => button === skip ? skips++ : wrong++;
    }
    return {player, skip};
  }

  try {
    const {player, skip} = setup();
    const link = player.querySelector('.ytp-ad-button-link');
    assert(link.checkVisibility(), 'unexpected filtering on loopback');
    const count = document.adoptedStyleSheets.length;
    const payload = () => ({
      playabilityStatus: {status: 'OK'}, streamingData: {token: 'unchanged'},
      adSlots: [{}], adPlacements: [{}], playerAds: [{}], videoDetails: {title: 'Sample'}
    });
    const original = window.ytInitialPlayerResponse = payload();
    const notify = playerResponse => document.dispatchEvent(new CustomEvent('yt-page-data-fetched', {
      detail: {pageData: {playerResponse}}
    }));
    apply(site, css, watch);
    apply(site, css, watch);
    assert(document.adoptedStyleSheets.length === count + 1, 'duplicate stylesheet');
    assert(!original.adSlots && !original.adPlacements && !original.playerAds &&
      original.streamingData.token === 'unchanged' && original.videoDetails.title === 'Sample', 'initial slots');
    const related = payload();
    notify(related);
    assert(!related.adSlots && related.playabilityStatus.status === 'OK', 'navigation slots');
    const restricted = payload();
    restricted.playabilityStatus.status = 'LOGIN_REQUIRED';
    notify(restricted);
    assert(restricted.adSlots && restricted.playabilityStatus.status === 'LOGIN_REQUIRED', 'restricted video changed');
    const block = document.createElement('div');
    block.innerHTML = '<div class="ad-wrapper"><ins class="adsbygoogle">Ad</ins></div>' +
      '<ytd-rich-item-renderer><ytd-ad-slot-renderer>Promo</ytd-ad-slot-renderer></ytd-rich-item-renderer>' +
      '<ytd-rich-item-renderer>Video</ytd-rich-item-renderer>' +
      '<div class="ad-wrapper"><div class="ad-slot">Ad</div><strong>Article</strong></div>';
    main.append(block);
    const [generic, sponsored, normal, mixed] = block.children;
    assert(!generic.checkVisibility() && !sponsored.checkVisibility() &&
      normal.checkVisibility() && mixed.lastChild.checkVisibility(), 'card collapsing or legitimate content');
    skip.hidden = false;
    await settle();
    assert(!skips && !wrong, 'clicked outside an ad');
    skip.hidden = true;
    player.classList.add('ad-showing');
    await settle();
    assert(!link.checkVisibility() && !skips && !wrong, 'advertiser overlay or hidden skip');
    assert(player.querySelector('video').checkVisibility() &&
      player.querySelector('.ytp-play-button').checkVisibility(), 'hidden media or playback controls');
    skip.setAttribute('aria-disabled', 'true');
    skip.hidden = false;
    await settle();
    assert(!skips && !wrong, 'clicked a disabled control');
    skip.removeAttribute('aria-disabled');
    await settle();
    skip.classList.add('updated');
    await settle();
    assert(skips === 1 && !wrong, 'missed or repeated skip');

    const next = setup();
    document.dispatchEvent(new Event('yt-navigate-finish'));
    next.player.classList.add('ad-showing');
    next.skip.hidden = false;
    await settle();
    assert(skips === 2 && !wrong, 'replacement player');
    const variant = setup();
    variant.skip.remove();
    const control = document.createElement('div');
    control.setAttribute('role', 'button');
    control.className = 'ytp-ad-skip-button-modern';
    control.textContent = 'Пропустить';
    control.onclick = () => skips++;
    variant.player.append(control);
    variant.player.classList.add('ad-interrupting');
    document.dispatchEvent(new Event('yt-player-updated'));
    await settle();
    assert(skips === 3 && !wrong, 'role button on replacement player');
    apply(site, '', null);
    const after = payload();
    notify(after);
    assert(after.adSlots, 'active slot filter after disable');
    const off = setup();
    document.dispatchEvent(new Event('yt-navigate-finish'));
    off.player.classList.add('ad-showing');
    off.skip.hidden = false;
    await settle();
    assert(skips === 3 && !wrong && document.adoptedStyleSheets.length === count &&
      off.player.querySelector('.ytp-ad-button-link').checkVisibility(), 'incomplete cleanup');
    result.textContent = 'Player simulation passed';
  } catch (error) {
    result.textContent = 'Player simulation failed: ' + error.message;
  }
})();
