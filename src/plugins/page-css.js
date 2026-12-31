((rules) => {
  if (window.top !== window) return false;
  const key = Symbol.for('lightning.page-css');
  const old = document[key];
  if (old) old.controller.abort();

  if (!Array.isArray(rules) || !rules.length) return true;
  if (location.protocol !== 'https:' && location.protocol !== 'http:') return true;

  const host = location.hostname.toLowerCase().replace(/\.+$/, '');
  const domainMatches = d => host === d || host.endsWith('.' + d);
  const pathMatches = (prefix, path) => {
    if (prefix === '/') return true;
    if (prefix.endsWith('/')) return path.startsWith(prefix);
    return path === prefix || (path.startsWith(prefix) && path.charAt(prefix.length) === '/');
  };
  if (!rules.some(r => r.d.some(domainMatches))) return true;

  const compute = () => {
    const path = location.pathname || '/';
    let css = '';
    for (const r of rules) {
      if (!r.d.some(domainMatches)) continue;
      if (r.p.length && !r.p.some(p => pathMatches(p, path))) continue;
      if (css) css += '\n';
      css += r.c;
    }
    return css;
  };

  const sheet = new CSSStyleSheet();
  const controller = new AbortController();
  const {signal} = controller;
  const state = {sheet, css: '', controller};
  document[key] = state;
  const remove = () => {
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter(s => s !== sheet);
  };
  signal.addEventListener('abort', () => {
    remove();
    if (document[key] === state) delete document[key];
  }, {once: true});

  const sync = () => {
    if (signal.aborted) return;
    const next = compute();
    if (next === state.css) {
      if (next && !document.adoptedStyleSheets.includes(sheet)) document.adoptedStyleSheets.push(sheet);
      return;
    }
    if (!next) {
      remove();
      state.css = '';
      return;
    }
    try {
      sheet.replaceSync(next);
    } catch (_) {
      remove();
      state.css = '';
      return;
    }
    state.css = next;
    if (!document.adoptedStyleSheets.includes(sheet)) document.adoptedStyleSheets.push(sheet);
  };

  for (const name of ['yt-navigate-finish', 'popstate', 'hashchange', 'pageshow']) {
    window.addEventListener(name, sync, {signal});
  }
  // Modern Chromium emits this for pushState/replaceState as well as traversals.
  // WebView2 SourceChanged independently covers runtimes without Navigation API.
  if (window.navigation) window.navigation.addEventListener('currententrychange', sync, {signal});
  window.addEventListener('pagehide', () => controller.abort(), {signal});
  sync();
  return true;
})
