(enabled => {
  const key = Symbol.for('lightning.dark.sheet');
  const old = document.adoptedStyleSheets.find(sheet => sheet[key] === true);
  if (old) document.adoptedStyleSheets = document.adoptedStyleSheets.filter(sheet => sheet !== old);
  if (!enabled || !document.body) return;
  // Prefer the page's own dark palette. Only invert light pages.
  for (const node of [document.body, document.documentElement]) {
    const color = getComputedStyle(node).backgroundColor.match(/[\d.]+/g)?.map(Number);
    if (!color || color.length < 3 || color[3] === 0) continue;
    if (color[0]*0.213 + color[1]*0.715 + color[2]*0.072 < 125) return;
    break;
  }
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(
    '@media screen {' +
    'html {background-color:#fff!important;filter:invert(92%) hue-rotate(180deg)!important}' +
    'img,video,canvas,iframe,object,embed,svg image {filter:invert(100%) hue-rotate(180deg)!important}' +
    '}'
  );
  sheet[key] = true;
  document.adoptedStyleSheets.push(sheet);
})
