// Focused shell-state regression test. Run: node qa/page-tools-ui.js
// No browser, network, dependencies or user profile required.
'use strict';
const fs = require('node:fs'), vm = require('node:vm'), assert = require('node:assert/strict');
const path = require('node:path');
class Node {
  constructor(tag = '', value = '') {
    this.tagName = tag; this.children = []; this.textContent = value;
    this.dataset = {}; this.attrs = {}; this.style = {setProperty() {}};
    this.hidden = false; this.disabled = false; this.checked = false; this.open = false;
    this.classList = {add() {}, remove() {}, toggle() {}};
  }
  append(...nodes) { this.children.push(...nodes); }
  prepend(...nodes) { this.children.unshift(...nodes); }
  replaceChildren(...nodes) { this.children = nodes; }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  toggleAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener() {}
  get firstChild() { return this.children[0]; }
}
const nodes = new Map(), hits = [];
const get = s => {
  if (!nodes.has(s)) nodes.set(s, new Node(s));
  return nodes.get(s);
};
let url = null, closes = 0, opens = 0;
const context = {
  $: get, iconPaths: {moon: 'x', globe: 'x'},
  element: (tag, value) => new Node(tag, value), icon: () => new Node('icon'),
  pluginIcon: () => new Node('icon'), send: (type, data) => hits.push([type, data?.action, data?.value]),
  root: new Node('root'), aiTabs: {place() {}}, active: () => ({url}),
  closePanels() { closes++; }, openPanel() { opens++; },
  layout() {}, covered() { return false; }, openSection() {},
  document: {addEventListener() {}}, URL,
};
const source = fs.readFileSync(path.join(__dirname, '../ui/core.js'), 'utf8').split('// Agent tab IDs')[0];
const core = vm.runInNewContext(source + '\ncoreUi', context);
const all = n => [n, ...n.children.flatMap(all)];
const byId = id => [...nodes.values()].flatMap(all).find(n => n.id === id);
const base = {incognito: false, tools: [], bookmarks: [], bar: false, profile: 'Default',
  profiles: [], history: [], downloads: []};
core.update(base);
assert.equal(get('#toolsButton').hidden, false);
assert.equal(get('#toolRows').children.length, 7);
assert(!byId('toolMenuToggle-dns')); assert(byId('toolToggle-dns'));
assert(byId('tool-gemini').disabled);
byId('tool-gemini').onclick();
assert.equal(hits.length, 0);
get('#toolsButton').onclick();
assert.equal(opens, 1);
const gem = byId('toolMenuToggle-gemini'), gemSettings = byId('toolToggle-gemini');
gem.checked = true; gem.onchange();
assert.deepEqual(hits.pop(), ['core', 'tool_toggle', 'gemini']);
assert.equal(closes, 1); assert(gem.disabled && gemSettings.disabled);
gem.onchange(); assert.equal(hits.length, 0);
core.update({...base, tools: ['gemini']});
assert(gem.checked && gemSettings.checked); assert(!gem.disabled && !byId('tool-gemini').disabled);
byId('tool-gemini').onclick();
assert.deepEqual(hits.pop(), ['core', 'tool', 'gemini']); assert.equal(closes, 2);
gemSettings.checked = false; gemSettings.onchange();
assert.deepEqual(hits.pop(), ['core', 'tool_toggle', 'gemini']);
core.update({...base, tools: ['gemini']}); // native save failure: unchanged state
assert(gem.checked && gemSettings.checked && !gem.disabled);
gem.onchange(); assert.deepEqual(hits.pop(), ['core', 'tool_toggle', 'gemini']);
core.update(base);
assert(!gem.checked && byId('tool-gemini').disabled); assert(!get('#toolsButton').hidden);
const dark = byId('toolMenuToggle-dark');
dark.onchange(); assert.deepEqual(hits.pop(), ['core', 'tool_toggle', 'dark']);
core.update({...base, tools: ['dark']});
assert(dark.checked && byId('tool-dark').disabled);
url = 'https://fixture.example'; core.syncPage(); assert(!byId('tool-dark').disabled);
core.update({...base, incognito: true, tools: ['dark']});
assert(get('#toolsButton').hidden); assert(dark.disabled && byId('tool-dark').disabled);
dark.onchange(); assert.equal(hits.length, 0);
console.log('PASS: seven rows; all-off toolbar; disabled action guard; menu/settings sync; pending and failed save; no implicit external action; dark availability; DNS settings only; incognito.');
