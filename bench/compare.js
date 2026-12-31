'use strict';
// node bench/compare.js [report-directory] after bench/measure.ps1 and qa/tab-latency.ps1.
// Copies only hashed test results. Do not collect test profiles or logs.
const fs = require('node:fs'), path = require('node:path'), assert = require('node:assert/strict');
const root = path.resolve(__dirname, '..');
const out = path.resolve(process.argv[2] || path.join(root, 'target', 'comparison'));
const raw = path.join(out, 'raw');
const measures = path.join(root, 'target', 'measure');
const dirs = fs.readdirSync(measures);
const serial = [1,2,3];
const labels = ['new','warm','site','tabs5','tabs10','idle10','restore10'];
const names = ['Новый профиль','Повторный запуск','1 страница','5 страниц','10 страниц','10 в покое','Восстановление 10'];
const cases = ['off0','on1','on2','on3','except0'];
const inputs = new Map();
function read(name, tab=false) {
  const files = tab ? [path.join(root,'qa',name,'result.json')] :
    dirs.map(d=>path.join(measures,d,'Lightning-'+name+'.json')).filter(p=>fs.existsSync(p));
  assert.equal(files.length,1,'Нужен один результат '+name);
  const json=fs.readFileSync(files[0], 'utf8');
  const data=JSON.parse(json);
  assert.equal(data.run,name);
  inputs.set(name,json);
  return data;
}
let environment;
function version(prefix,filter,tabs) {
  const main = serial.map(i=>read(prefix+i));
  const mixed = cases.map(id=>read(filter+id));
  const actions = serial.map(i=>read(tabs+i,true));
  const {hash,size} = main[0];
  for(const m of [...main,...mixed,...actions]) assert.equal(m.hash,hash);
  for(const m of [...main,...mixed]) {
    for(const r of m.results) {
      const env = [m.os,m.cpus,m.webview2,r.geometry,r.quick];
      environment ??= env;
      assert.deepEqual(env,environment);
      assert.equal(r.quick,true);
    }
  }
  for(const m of main) {
    assert.deepEqual(m.results.map(r=>r.scenario),labels);
    assert.deepEqual(m.results.map(r=>r.unique_pages),[0,0,1,5,10,10,1]);
  }
  for(const [i,m] of mixed.entries()) {
    const [r]=m.results, n=p=>r.requests[p]??0;
    assert.equal(r.scenario,'filter-'+cases[i].slice(0,-1));
    assert.equal(r.missed_ads,n('/ads/banner.js')+n('/assets/ads/banner.js'));
    assert.equal(r.false_positives,48-n('/ads/accounts.json')-n('/adserver/status.json')-n('/ads-news/app.js')-n('/assets/app.js'));
  }
  for(const m of actions) assert.equal(m.swap_ms.length,4);
  return {hash,size,actions,main:main.map(m=>m.results),mixed:mixed.map(m=>m.results[0])};
}
const before=version('before21-','oldblock-','tabs-old-');
const after=version('final21-','finalblock-','tabs-final-');
assert.notEqual(before.hash,after.hash);
const versions=[before,after];
const [os,cpus,webview,geometry]=environment;
const report = ['# Lightning 0.2.0 → 0.2.1','',
  'Windows '+os+', '+cpus+' логических процессоров, WebView2 '+webview+', '+geometry+'.',
  ...versions.map((v,i)=>'\n- 0.2.'+i+' · '+v.size+' байт · SHA-256 '+v.hash),
  '', 'Медиана [минимум … максимум] для трёх независимых прогонов каждой сборки. Стрелка ведёт от прежней версии к новой. При неполных данных указано число замеров. Все сырые значения сохранены в raw/.',''];
function distribution(values,k=0,div=1) {
  const a=values.filter(Number.isFinite).map(n=>n/div).sort((x,y)=>x-y);
  if(!a.length) return 'нет данных';
  const mid=(a[Math.floor((a.length-1)/2)]+a[Math.floor(a.length/2)])/2;
  const fmt=n=>n.toFixed(k).replace('.',',');
  return fmt(mid)+' ['+fmt(a[0])+' … '+fmt(a.at(-1))+']'+(a.length===values.length?'':' n='+a.length);
}
function row(...a) { report.push('| '+a.join(' | ')+' |'); }
function line(name,sample,k=0,div=1) { row(name, ...versions.map(v=>distribution(sample(v),k,div))); }
function title(label) {
  report.push('## '+label,'');
  row('Сценарий','0.2.0','0.2.1');row('---','---:','---:');
}
title('Действия через Windows UI Automation, мс');
line('Новая вкладка',v=>v.actions.map(a=>a.open_ms),2);
line('Переключение',v=>v.actions.map(a=>a.swap_ms).map(xs=>{const sorted=xs.slice().sort((a,b)=>a-b); return (sorted[1]+sorted[2])/2}),2);
report.push('','Время от вызова кнопки до доступности поля поиска или обновления адреса. Для переключения взята медиана четырёх переходов между двумя уже загруженными страницами в каждом запуске. Включены задержки интерфейса доступности. Это не замер пикселей.','');
for(const [key,header,k,div] of [
  ['ready_ms','Готовность ядра с видимым окном, мс'],
  ['pages_loaded_ms','От запуска до сигналов от локальных страниц, мс'],
  ['private_ws_bytes','Частный рабочий набор, МиБ',1,1048576],
  ['private_commit_bytes','Частные выделенные байты, МиБ',1,1048576],
  ['cpu_pct','CPU, % всей машины',3],
  ['gpu_engine_ms_per_sec','GPU, мс работы движков в секунду',3]
]) {
  title(header);
  for (let i=0;i<labels.length;i++) {
    if ((i===5&&key.endsWith('_ms')) || (i<2&&key==='pages_loaded_ms')) continue;
    line(names[i],v=>v.main.map(rows=>rows[i][key]),k,div);
  }
  line('Фильтр активен, 72 запроса',v=>v.mixed.slice(1,4).map(r=>r[key]),k,div);
  report.push('');
}
title('AdBlock, контрольная страница');
line('Пропущено рекламных из 24',v=>v.mixed.slice(1,4).map(r=>r.missed_ads));
line('Заблокировано обычных из 48',v=>v.mixed.slice(1,4).map(r=>r.false_positives));
for(const [i,label] of [[0,'Выключен'],[4,'Исключение']]) row(label+' (один контроль)',...versions.map(v=>Object.values(v.mixed[i].requests).reduce((n,x)=>n+x,0)+' из 72 прошли'));
report.push('','Сервер учитывает 12 запросов каждого из шести видов. Вложенная папка /assets/ads/ проверяет пропуски. Запросы данных из /ads/ и /adserver/, похожий путь и слово в параметре URL проверяют ложные блокировки. Обобщать на сторонние страницы и рекламные ролики нельзя.',
  '', '## Как читать результаты','',
  'Запуски выполнялись последовательно в отдельных каталогах с отключённой проверкой обновлений и обычными настройками плагинов. Новый профиль не означает холодный кеш Windows. При восстановлении 10 вкладок запускается только выбранная. В других запусках сервер дожидается всех страниц.',
  '', 'Для замеров ресурсов используется дерево процессов Lightning и WebView2. Скрипт ждёт 2 секунды и снимает счётчики за интервал около 2 секунд. Для 10 вкладок в покое дополнительно ждёт 5 секунд и измеряет около 5 секунд. CPU вычисляется только при стабильном составе процессов. Для GPU суммируются интервалы работы движков по процессам, они могут пересекаться. Это не процент загрузки видеокарты. Пропущенные значения не заменяются нулями.',
  '', 'Память измеряется в конце интервала. Частный рабочий набор отражает резидентные частные страницы. Выделенная память может быть больше. Сумма обычных рабочих наборов дважды учитывает общие страницы и не служит итоговым показателем RAM. Короткие прогоны чувствительны к фоновым задачам. Малые различия при пересекающихся диапазонах не доказывают ускорения.','');
fs.mkdirSync(raw,{recursive:true});
for(const [name,json] of inputs) fs.writeFileSync(path.join(raw,name+'.json'),json);
fs.writeFileSync(path.join(out,'PERFORMANCE.md'),report.join('\n'));
console.log('Verified',inputs.size,'measurements and wrote',out);
