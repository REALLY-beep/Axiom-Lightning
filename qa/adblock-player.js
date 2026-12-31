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
      '<div class="ytp-ad-overlay-container"><button class="ytp-ad-button-link">Advertiser</button>' +
      '<div class="ytp-ad-player-overlay-layout__ad-info-container"><button class="ytp-skip-ad-button" hidden>Skip</button></div></div>' +
      '<div class="ytp-ad-image-overlay">Unrelated ad image</div>' +
      '<button class="ytp-play-button">Play</button><button aria-label="Skip Ad">Unrelated accessibility control</button>' +
      '<div class="ytp-ad-player-overlay-instream-info"><div class="ytp-error" role="alert">Availability notice</div></div></div>' +
      '<button class="ytp-skip-ad-button">Unrelated button</button>';
    const player = document.getElementById('movie_player');
    const skip = player.querySelector('.ytp-skip-ad-button');
    for (const button of main.querySelectorAll('button')) {
      button.onclick = () => button === skip ? skips++ : wrong++;
    }
    return {player, skip};
  }

  function cover(button) {
    const {left, top, width, height} = button.getBoundingClientRect();
    const layer = document.createElement('div');
    Object.assign(layer.style, {
      position: 'fixed', left: left + 'px', top: top + 'px',
      width: width + 'px', height: height + 'px',
      zIndex: '2147483647', backgroundColor: '#fff'
    });
    button.closest('#movie_player').append(layer);
    assert(!button.contains(document.elementFromPoint(left + width / 2, top + height / 2)), 'fixture did not cover Skip');
    return layer;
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
    assert(!link.checkVisibility() && !player.querySelector('.ytp-ad-image-overlay').checkVisibility() &&
      !skips && !wrong, 'advertiser overlay or hidden skip');
    assert(player.querySelector('video').checkVisibility() &&
      player.querySelector('.ytp-play-button').checkVisibility() &&
      player.querySelector('.ytp-error').checkVisibility(), 'hidden media, playback controls or availability notice');
    assert(skip.parentElement.checkVisibility() &&
      skip.closest('.ytp-ad-overlay-container').checkVisibility(), 'cosmetics hid Skip ancestors');
    skip.setAttribute('aria-disabled', 'true');
    skip.hidden = false;
    await settle();
    assert(!skips && !wrong, 'clicked a disabled control');
    skip.removeAttribute('aria-disabled');
    await settle();
    skip.classList.add('updated');
    await settle();
    assert(skips === 1 && !wrong, 'missed or repeated skip');
    apply(site, css + '\n.lightning-fixture-added-rule{display:none!important}', watch);
    await settle();
    assert(skips === 1 && !wrong && document.adoptedStyleSheets.length === count + 1, 'cosmetic change restarted player or duplicated sheet');
    apply(site, css, watch);
    await settle();
    assert(skips === 1 && !wrong, 'cosmetic rollback repeated skip');

    const occlusion = cover(skip);
    await settle();
    occlusion.remove();
    await settle();
    assert(skips === 1 && !wrong, 'clicked twice after transient occlusion');

    // The same element is reused in a consecutive ad without clearing ad-showing.
    const wrapper = skip.parentElement;
    wrapper.hidden = true;
    await settle();
    assert(skips === 1 && !wrong, 'clicked in a hidden ancestor');
    wrapper.hidden = false;
    await settle();
    assert(skips === 2 && !wrong, 'did not re-arm after hidden ancestor');

    wrapper.setAttribute('aria-disabled', 'true');
    await settle();
    assert(skips === 2 && !wrong, 'clicked in a disabled ancestor');
    wrapper.removeAttribute('aria-disabled');
    await settle();
    assert(skips === 3 && !wrong, 'did not re-arm after disabled ancestor');

    // No site navigation or playback event; the old player disappears before
    // the replacement is inserted and the fallback has to discover the new one.
    player.remove();
    await settle();
    const next = setup();
    next.player.classList.add('ad-showing');
    next.skip.hidden = false;
    const obstruction = cover(next.skip);
    await settle();
    assert(skips === 3 && !wrong, 'clicked covered Skip');
    obstruction.remove();
    await settle();
    assert(skips === 4 && !wrong, 'replacement player or removal-only mutation');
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
    assert(skips === 5 && !wrong, 'role button on replacement player');
    const labelled = setup();
    labelled.skip.remove();
    const slot = document.createElement('div');
    slot.className = 'ytp-ad-skip-button-slot';
    slot.innerHTML = '<button aria-label="Skip ads">Skip</button>';
    labelled.player.append(slot);
    slot.firstElementChild.onclick = () => skips++;
    labelled.player.classList.add('ad-showing');
    await settle();
    assert(skips === 6 && !wrong, 'official skip slot with case variant');

    // A SPA can keep its previous player connected but hidden while adding
    // a visible replacement with the same ID. Do not bind the stale player.
    labelled.player.hidden = true;
    const duplicate = document.createElement('div');
    duplicate.id = 'movie_player';
    duplicate.className = 'ad-showing';
    duplicate.innerHTML = '<video width="160" height="90"></video><button class="ytp-skip-ad-button">Skip</button>';
    duplicate.querySelector('button').onclick = () => skips++;
    main.append(duplicate);
    await settle();
    assert(skips === 7 && !wrong, 'visible duplicate ID player did not replace hidden player');

    apply(site, '', null);
    const after = payload();
    notify(after);
    assert(after.adSlots, 'active slot filter after disable');
    const off = setup();
    document.dispatchEvent(new Event('yt-navigate-finish'));
    off.player.classList.add('ad-showing');
    off.skip.hidden = false;
    await settle();
    assert(skips === 7 && !wrong && document.adoptedStyleSheets.length === count &&
      off.player.querySelector('.ytp-ad-button-link').checkVisibility(), 'incomplete cleanup');
    result.textContent = 'Player simulation passed';
  } catch (error) {
    result.textContent = 'Player simulation failed: ' + error.message;
  }
})();
