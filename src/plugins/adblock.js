((site, css, watchPlayer) => {
  if (location.hostname !== site || window.top !== window) return false;
  const key = Symbol.for('lightning.adblock');
  const old = document[key];
  if (old && old.css === css) {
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
  document[key] = {sheet, css, controller};
  signal.addEventListener('abort', () => {
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter(s => s !== sheet);
    delete document[key];
  }, {once: true});
  window.addEventListener('pagehide', () => controller.abort(), {signal});
  if (watchPlayer) watchPlayer(signal);
  return true;
})
