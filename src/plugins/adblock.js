((site, css, watchPlayer) => {
  if (location.hostname !== site || window.top !== window) return false;
  const key = Symbol.for('lightning.adblock');
  const old = document[key];
  if (old && css && old.site === site && old.watching === Boolean(watchPlayer)) {
    // Same policy mode: replace only styles. Restarting the player observer
    // on an SPA cosmetic change would forget a previously-clicked Skip.
    if (old.css !== css) {
      old.sheet.replaceSync(css);
      old.css = css;
    }
    if (!document.adoptedStyleSheets.includes(old.sheet)) document.adoptedStyleSheets.push(old.sheet);
    return true;
  }
  if (old) old.controller.abort();
  if (!css) return true;

  const sheet = new CSSStyleSheet();
  sheet.replaceSync(css);
  document.adoptedStyleSheets.push(sheet);
  const controller = new AbortController();
  const {signal} = controller;
  document[key] = {sheet, css, controller, site, watching: Boolean(watchPlayer)};
  signal.addEventListener('abort', () => {
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter(s => s !== sheet);
    delete document[key];
  }, {once: true});
  window.addEventListener('pagehide', () => controller.abort(), {signal});
  if (watchPlayer) watchPlayer(signal);
  return true;
})
