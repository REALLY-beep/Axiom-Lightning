'use strict';
// Isolated rendering/dispatch regression for the shell's AdBlock DNR IPC.
// Run: node qa/adblock-dnr-ui.js. No browser, profile, network or extension.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const root = path.join(__dirname, '..');
const source = fs.readFileSync(path.join(root, 'ui/app.js'), 'utf8');
const start = source.indexOf('const adToggle =');
const end = source.indexOf('const agentEnabled =', start);
assert(start >= 0 && end > start, 'Expected AdBlock settings source block');
const nodes = new Map();
const $ = id => {
  if (!nodes.has(id)) nodes.set(id, {
    hidden: true, disabled: false, checked: false, value: '', textContent: '', dataset: {}, rows: [],
    replaceChildren(...rows) { this.rows = rows; }
  });
  return nodes.get(id);
};
const sent = [];
const sandbox = { $, element: (tag, text) => ({tag, text}), send: (...args) => sent.push(JSON.parse(JSON.stringify(args))) };
vm.createContext(sandbox);
vm.runInContext(source.slice(start, end), sandbox);
const lists = [{title:'EasyList', upstream_version:'2027-01-01'}, {title:'EasyPrivacy', upstream_version:'2027-01-02'}];
const base = {allowed:true, supported:null, requested:false, active:false, restart_required:false, message:null};
const render = (dnr, backend = 'adblock-rust 0.14.0', enabled = true) => sandbox.renderAdblock({
  settings:{enabled, exceptions:[]}, version:enabled?'1.2.1':null, blocked:7, excepted:2,
  byRule:{'EasyList / EasyPrivacy':7}, error:null, errors:0, backend, lists:enabled?lists:null, dnr
});
const state = () => $('#adblockDnrStatus').textContent;
const backend = () => $('#adblockBackend').textContent;
const toggle = $('#adblockDnr');
const click = enabled => { toggle.checked = enabled; toggle.onchange(); };

render(base);
assert.equal($('#adblockDnrPanel').hidden, false);
assert.equal(toggle.checked, false);
assert.equal(toggle.disabled, false);
assert.equal(state(), 'DNR: выключен');
assert.match(backend(), /adblock-rust/);
click(true);
assert.deepEqual(sent.at(-1), ['adblock_dnr',{enabled:true}]);
assert.equal(toggle.checked, false, 'No optimistic persisted/active state');
assert.equal(toggle.disabled, true);
assert.match(state(), /Сохранение/);
render({...base, requested:true, restart_required:true});
assert.equal(toggle.checked, true);
assert.equal(toggle.disabled, false);
assert.match(state(), /нужен перезапуск/);
assert.match(backend(), /adblock-rust/, 'DNR requested does not replace actual backend');
render({...base, requested:true, supported:true, active:true}, 'dnr-experimental');
assert.equal(state(), 'DNR: активен (экспериментальный)');
assert.equal(backend(), 'Движок: DNR (экспериментальный)');
assert.equal($('#adblockStats').textContent, 'Сетевые блокировки Lightning: 7');
assert.deepEqual(Array.from($('#adblockLists').rows, row=>row.text), ['EasyList · версия 2027-01-01','EasyPrivacy · версия 2027-01-02']);
render({...base, requested:false, supported:true, active:true, restart_required:true}, 'dnr-experimental');
assert.match(state(), /активен до перезапуска/);

render({...base, requested:true, supported:false, message:'Среда WebView2 не поддерживает DNR'});
assert.equal(toggle.checked, true);
assert.equal(toggle.disabled, false, 'Explicit cancellation remains available when proof fails');
assert.match(state(), /недоступен · работает обычный движок/);
assert.match(backend(), /adblock-rust/);
assert.equal($('#adblockDnrMessage').hidden, false);
assert.match($('#adblockDnrMessage').textContent, /не поддерживает/);
click(false);
assert.deepEqual(sent.at(-1), ['adblock_dnr',{enabled:false}]);
assert.equal(toggle.checked,true,'Wait for confirmed cancellation');
render({...base, supported:false, restart_required:true});
assert.equal(toggle.checked,false);
assert.equal(toggle.disabled,true);
assert.match(state(), /нужен перезапуск/);
const count = sent.length;
click(true);
assert.equal(sent.length,count,'Proven-unsupported runtime cannot enable DNR');
render({...base, supported:false},'off');
assert(!state().includes('работает обычный движок'),'No fallback claim with no actual engine');
render({...base, requested:true, supported:false, active:true},'dnr-experimental');
assert.match(backend(), /не подтверждён/);
assert(!state().includes('активен'), 'Contradictory status cannot claim native activation');
render({...base, requested:true, supported:true, active:true}, 'dnr-experimental', false);
assert.equal(backend(),'Движок: не загружен');
assert(!state().includes('активен'));
assert.equal($('#adblockLists').hidden,true);
render({...base, allowed:false},'off',false);
assert.equal($('#adblockDnrPanel').hidden,true);
assert.equal(toggle.disabled,true);
click(true);
assert.equal(sent.length,count,'Private profile cannot dispatch DNR action');
render(null,'adblock-rust 0.14.0');
assert.equal($('#adblockDnrPanel').hidden,true,'Absent contract is backward-compatible');
assert.equal(state(),'');
assert.equal($('#adblockDnrMessage').hidden,true);
const html = fs.readFileSync(path.join(root,'ui/index.html'),'utf8');
for (const id of ['adblockDnr','adblockDnrPanel','adblockDnrHint','adblockDnrStatus','adblockDnrMessage'])
  assert.equal((html.match(new RegExp(`id="${id}"`, 'g')) || []).length,1,`Unique ${id}`);
assert.match(html,/id="adblockDnr" type="checkbox" disabled aria-describedby="adblockDnrHint adblockDnrStatus"/);
assert.match(html,/id="adblockDnrStatus" role="status"/);
assert.match(html,/временной отдельной сессии/);
assert.match(html,/входы и данные обычного профиля недоступны и не переносятся/);
assert.match(html,/Обычный профиль не изменяется/);
assert.match(html,/вернуться к обычным сессиям после его выключения/);
assert.match(html,/закройте все окна этого профиля и перезапустите браузер/);
assert.match(html,/Не гарантирует блокировку видеорекламы/);
assert.match(html,/не включает блокировки DNR/);
console.log('PASS DNR normal default-off, request/ack, restart on/off, verified active, unavailable/cancel, inconsistent status, private/old host, native-only counters, accessibility');
