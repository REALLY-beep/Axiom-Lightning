/* Deterministic local reviewed ABP -> MV3 DNR proof. MIT compiler; translated
 * list data remains CC BY-SA 3.0. No remote requests or code execution. */
'use strict';
const fs=require('node:fs'),p=require('node:path'),crypto=require('node:crypto'),assert=require('node:assert/strict');
const sha=b=>crypto.createHash('sha256').update(b).digest('hex');
const specs=[
 {title:'EasyList',name:'easylist',file:'easylist-lightning.txt',sha:'68877f59e6e6a623a20fdcb7872fcd3b5bd022720e0fdd870d056e329d785389'},
 {title:'EasyPrivacy',name:'easyprivacy',file:'easyprivacy-lightning.txt',sha:'5e0cb101f1270258d0f726617d9ea95adf18b886ccd5eedc6d655524e5da6a6b'}
];
const sourceManifestHash='e9dae4dad986735b22a81ed0021ef2df131506f7cc687df9d04a0c8d48dc1f8d';
const licenseHash='f81173518830fa4b9efb09d3115ff39c9fbc9b432af01869c44637c83f874d90';
const ordinaryTypes=['script','stylesheet','image','font','xmlhttprequest','ping'];
const allTypes=new Set([...ordinaryTypes,'media','document','subdocument','object','websocket','other','webtransport','csp_report','popup','popunder']);
const cosmeticOptions=new Set(['generichide','elemhide','specifichide']);
const methods=['get','head'];
const blockPriority=10,allowPriority=100,safetyPriority=200;
const groupLimit=128,staticGuarantee=30000,maxRulesets=100,maxEnabledRulesets=50,chunkRules=5000;
const license='https://creativecommons.org/licenses/by-sa/3.0/';
const hostRe=/^(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i;
const localHost=/^(?:localhost|(?:\d{1,3}\.){3}\d{1,3})$/i;
const validHost=x=>x.length<=253&&(hostRe.test(x)||localHost.test(x));
const sub=(x,parent)=>x===parent||x.endsWith('.'+parent);
const related=(a,b)=>sub(a,b)||sub(b,a);
const uniqSort=x=>[...new Set(x)].sort();
const cmp=(a,b)=>a<b?-1:a>b?1:0;
const stable=x=>JSON.stringify(x);
const networkPatternRe=/^[!%&'()*+,\-./0-9:=?@A-Z\[\]_a-z~^|]+$/;
const sensitive=/(?:ad[-_.]?block|anti[-_.]?(?:ad[-_.]?block|bot)|bot[-_.]?(?:check|detect|guard|protect|defense|challenge)|admiral|perimeterx|humansecurity|captcha|turnstile|challenge|verif(?:y|ication)|authentication|oauth|access[-_.]?denied|paywall|premium|sign[-_.]?in|login|consent|cookie[-_.]?wall|blocked[-_.]?content)/i;
const media=/(?:youtube|googlevideo|ytimg|yt3\.ggpht|youtu\.be|twitch\.tv|ttvnw\.net|jtvnw\.net|netflix\.com|nflxvideo|disneyplus|hulu\.com|vimeo\.com|vimeocdn|dailymotion|tiktok|bilibili|primevideo|crunchyroll|peacocktv|videoplayback|\.m3u8|\.mpd|\.mp4|\.webm|\.m4s|(?:^|[/_.-])(?:hls|dash|drm|ssai|vast|vpaid)(?:$|[/_.-])|widevine|instream|pre[-_.]?roll|mid[-_.]?roll|post[-_.]?roll|ad[-_.]?break|video[-_.]?player|movie_player|\.ytp[-_.]|streaming[-_.]?manifest)/i;
const sharedDomains=uniqSort(['googlevideo.com','ytimg.com','ggpht.com','youtube-nocookie.com','ttvnw.net','jtvnw.net','nflxvideo.net','vimeocdn.com','twitch.tv','netflix.com','disneyplus.com','hulu.com','vimeo.com','dailymotion.com','tiktok.com','bilibili.com','primevideo.com','crunchyroll.com','peacocktv.com']);
const protectedRoutes=uniqSort(['/login','/signin','/sign-in','/oauth','/auth','/authorize','/authentication','/token','/captcha','/recaptcha','/hcaptcha','/challenge','/turnstile','/verify','/verification','/consent','/access-denied','/paywall','/videoplayback','/get_video_info','/youtubei/v1/player','/manifest','/playlist.m3u8','.mpd','.m4s','.mp4','.webm']);
const protectedDomains=uniqSort(['recaptcha.net','hcaptcha.com','challenges.cloudflare.com','accounts.google.com','login.microsoftonline.com','login.live.com','auth0.com','okta.com','perimeterx.com']);
function bump(stats,k,n=1){stats[k]=(stats[k]||0)+n}
function lines(text){return text.replace(/^\ufeff/,'').split(/\r?\n/).filter(s=>s&&!s.startsWith('!')&&!s.startsWith('['))}
function networkParts(line){
 const exc=line.startsWith('@@'),body=exc?line.slice(2):line,i=body.lastIndexOf('$');
 return {exc,pattern:i<0?body:body.slice(0,i),rawOptions:i<0?[]:body.slice(i+1).split(',')};
}
function canonical(line){
 const {exc,pattern,rawOptions}=networkParts(line);
 const opts=rawOptions.filter(x=>x!=='badfilter').map(x=>x.startsWith('domain=')?'domain='+uniqSort(x.slice(7).split('|')).join('|'):x);
 return (exc?'@@':'')+pattern+(opts.length?'$'+uniqSort(opts).join(','):'');
}
function targetHost(pattern){
 const m=pattern.match(/^\|\|([a-z0-9.-]+)(?=[\/^|])/)||pattern.match(/^\|https?:\/\/([a-z0-9.-]+)(?=[:\/^|])/i);
 return m&&validHost(m[1].toLowerCase())?m[1].toLowerCase():null;
}
function validPattern(pattern,allowWildcardHost=false){
 if(!pattern||pattern.length>2048||!networkPatternRe.test(pattern)||pattern.includes('$')||/[\x00-\x20\x7f-\uFFFF]/.test(pattern))return false;
 if(pattern.startsWith('/')&&pattern.endsWith('/'))return false; // regex
 const body=pattern.replace(/^\|\|?/,'').replace(/\|$/,'');
 if(body.includes('|')||!body)return false;
 if(pattern.startsWith('||')&&!targetHost(pattern)){
  // DNR's urlFilter supports the same domain anchor and wildcard. For
  // allow-only exceptions preserve the exact pattern without grouping.
  // Never allow such ambiguous destination anchors for blocking.
  if(!allowWildcardHost||!/^\|\|[a-z0-9.-]+\*[^|]+(?:\|)?$/i.test(pattern))return false;
 }
 if(pattern.startsWith('|')&&!pattern.startsWith('||')&&!/^\|https?:\/\//i.test(pattern))return false;
 return true;
}
function parseOptions(raw){
 const pos=new Set(),neg=new Set(),cos=new Set(),unknown=[];
 let source=null,party=null,caseSensitive=false,badfilter=false;
 for(const o of raw){
  if(!o){unknown.push('empty');continue}
  if(o==='badfilter'){badfilter=true;continue}
  if(o==='match-case'){caseSensitive=true;continue}
  if(o==='third-party'||o==='~third-party'){
   const t=o==='third-party'?'thirdParty':'firstParty';
   if(party&&party!==t)unknown.push('conflicting_party');party=t;continue;
  }
  if(o.startsWith('domain=')){
   if(source){unknown.push('duplicate_domain');continue}
   const include=[],exclude=[];
   for(let h of o.slice(7).split('|')){
    const n=h.startsWith('~');h=(n?h.slice(1):h).toLowerCase();
    if(!validHost(h)){unknown.push('ambiguous_domain');continue}
    (n?exclude:include).push(h);
   }
   source={include:uniqSort(include),exclude:uniqSort(exclude)};
   if(source.include.some(i=>source.exclude.some(e=>sub(i,e))))unknown.push('ambiguous_domain_precedence');
   continue;
  }
  if(cosmeticOptions.has(o)){cos.add(o);continue}
  if(allTypes.has(o)){pos.add(o);continue}
  if(o.startsWith('~')&&allTypes.has(o.slice(1))){neg.add(o.slice(1));continue}
  unknown.push(o);
 }
 return {pos,neg,source,party,caseSensitive,badfilter,cos,unknown};
}
function effective(o){return ordinaryTypes.filter(x=>(!o.pos.size||o.pos.has(x))&&!o.neg.has(x))}
function makeCondition(pattern,options,types){
 const c={resourceTypes:types,requestMethods:[...methods]};
 if(/^\|\|[a-z0-9.-]+\^$/i.test(pattern)&&!options.caseSensitive)c.requestDomains=[targetHost(pattern)];
 else {c.urlFilter=pattern;if(options.caseSensitive)c.isUrlFilterCaseSensitive=true;}
 if(options.party)c.domainType=options.party;
 if(options.source?.include.length)c.initiatorDomains=options.source.include;
 if(options.source?.exclude.length)c.excludedInitiatorDomains=options.source.exclude;
 return c;
}
function compileAtomic(line,cancelled,stats){
 if(!line.startsWith('@@')&&(line.includes('##')||line.includes('#@#')||line.includes('#?#')||line.includes('#$#')||line.includes('#%#')||line.includes('#@?#')||line.includes('#@$#')||line.includes('#@%#'))){
  bump(stats,'cosmetic_omitted');return {kind:'ignore'};
 }
 if(line.includes('#')){
  if(line.startsWith('@@')){
   // Unknown exception must not be silently interpreted as cosmetic data.
   // Suppress possible target blockers; without an exact host fail open globally.
   bump(stats,'unsupported_network_exception');return {kind:'unsafeException',host:targetHost(networkParts(line).pattern),reason:'unknown_hash_syntax'};
  }
  bump(stats,'unknown_non_network_omitted');return {kind:'ignore'};
 }
 const {exc,pattern,rawOptions}=networkParts(line),options=parseOptions(rawOptions),host=targetHost(pattern);
 if(options.badfilter){bump(stats,'badfilter_directive');return {kind:'ignore'}}
 if(cancelled.has(canonical(line))){bump(stats,'badfilter_cancelled');return {kind:'ignore'}}
 const types=effective(options);
 if(exc&&options.pos.has('document')){
  if(host&&validPattern(pattern)&&!options.unknown.length){
   // No document/frame rule. Protect whole top host instead of only this page.
   bump(stats,'document_exception_top_host_guard');return {kind:'documentGuard',host};
  }
  bump(stats,'unsupported_document_exception');return {kind:'unsafeException',host:null,reason:'document_unbounded'};
 }
 if(options.cos.size){
  if(exc&&options.pos.size===0&&options.neg.size===0&&!options.unknown.length){bump(stats,'cosmetic_only_exception_omitted');return {kind:'ignore'}}
  bump(stats,'ambiguous_cosmetic_option');return exc?{kind:'unsafeException',host,reason:'cosmetic_mixed'}:{kind:'ignore'};
 }
 // Unsupported exceptions outside safe types cannot affect any blocker.
 if(!types.length){bump(stats,exc?'exception_outside_supported_types':'block_outside_supported_types');return {kind:'ignore'}}
 if(options.unknown.length||!validPattern(pattern,exc)){
  bump(stats,exc?'unsupported_network_exception':'unsupported_block');
  return exc?{kind:'unsafeException',host,reason:options.unknown.length?'option':'pattern'}:{kind:'ignore'};
 }
 if(!exc){
  if(!host||!options.pos.size){bump(stats,'unanchored_or_untyped_block');return {kind:'ignore'}}
  if(!options.party&&!options.source?.include.length){bump(stats,'ambiguous_block_source');return {kind:'ignore'}}
  if(sensitive.test(pattern)||(media.test(pattern)&&pattern!=='||youtube.com/pagead/')){bump(stats,'protection_or_media_block_omitted');return {kind:'ignore'}}
  if(options.party!=='thirdParty'){
   if(pattern!=='||youtube.com/pagead/'||options.source?.include.join(',')!=='youtube.com'||options.party==='firstParty'){
    bump(stats,'ambiguous_firstparty_block');return {kind:'ignore'};
   }
  }
  if(options.pos.size!==types.length||[...options.neg].some(t=>ordinaryTypes.includes(t)))bump(stats,'block_type_scope_narrowed');
  bump(stats,'accepted_block_atoms');
  return {kind:'block',rule:{priority:blockPriority,action:{type:'block'},condition:makeCondition(pattern,options,types)},host};
 }
 if(options.pos.size&&options.pos.size!==types.length)bump(stats,'exception_type_scope_narrowed');
 bump(stats,'accepted_allow_atoms');
 return {kind:'allow',rule:{priority:allowPriority,action:{type:'allow'},condition:makeCondition(pattern,options,types)},host};
}
function groupAtomic(atoms){
 const hostBuckets=new Map(),other=new Map();let duplicates=0;
 for(const atom of atoms){
  const r=atom.rule,c=r.condition;
  if(c.requestDomains?.length===1&&!c.urlFilter){
   const {requestDomains,...rest}=c,key=stable({priority:r.priority,action:r.action,condition:rest});
   const b=hostBuckets.get(key)||{base:{priority:r.priority,action:r.action,condition:rest},hosts:new Set()};
   if(b.hosts.has(requestDomains[0]))duplicates++;b.hosts.add(requestDomains[0]);hostBuckets.set(key,b);
  }else{
   const key=stable(r);if(other.has(key))duplicates++;else other.set(key,r);
  }
 }
 const rules=[...other.values()];let hostGroups=0,groupedHosts=0;
 for(const [,bucket] of [...hostBuckets.entries()].sort((a,b)=>cmp(a[0],b[0]))){
  const hosts=uniqSort([...bucket.hosts]);groupedHosts+=hosts.length;
  for(let i=0;i<hosts.length;i+=groupLimit){rules.push({...bucket.base,condition:{...bucket.base.condition,requestDomains:hosts.slice(i,i+groupLimit)}});hostGroups++}
 }
 rules.sort((a,b)=>cmp(stable(a),stable(b)));
 return {rules,hostGroups,groupedHosts,duplicates};
}
function convert(inputGroups){
 const cancelled=new Set();
 for(const {rows} of inputGroups)for(const line of rows){
  if(line.includes('##')||line.includes('#@#'))continue;
  const {rawOptions,pattern,exc}=networkParts(line);
  if(rawOptions.includes('badfilter')){
   const opts=parseOptions(rawOptions);
   if(!opts.unknown.length&&validPattern(pattern,exc))cancelled.add(canonical(line));
  }
 }
 const documentHosts=new Set(),unsupported=[],bySource=new Map(),allAllow=[];
 for(const group of inputGroups){
  const stats={},blocks=[];
  for(const line of group.rows){
   const r=compileAtomic(line,cancelled,stats);
   if(r.kind==='block')blocks.push(r);
   else if(r.kind==='allow')allAllow.push(r);
   else if(r.kind==='documentGuard')documentHosts.add(r.host);
   else if(r.kind==='unsafeException')unsupported.push(r);
  }
  bySource.set(group.name,{stats,blocks,input:group.rows.length});
 }
 // Unsupported network exception cannot disappear: suppress all possibly
 // overlapping blocks; unknown target means fail-open globally.
 const allSuppressed=unsupported.some(e=>!e.host);
 const unsafeHosts=uniqSort(unsupported.map(e=>e.host).filter(Boolean));
 for(const v of bySource.values()){
  const keep=[];
  for(const b of v.blocks){
   if(allSuppressed||unsafeHosts.some(h=>related(h,b.host)))bump(v.stats,'suppressed_for_unsupported_exception');
   else keep.push(b);
  }
  v.stats.emitted_block_atoms=keep.length;v.grouped=groupAtomic(keep);delete v.blocks;
 }
 const groupedAllow=groupAtomic(allAllow),safety=[];
 const sc={resourceTypes:[...ordinaryTypes],requestMethods:[...methods]};
 // Allow-only guards never redirect or alter access; narrow optional blocking
 // for known security/media routes, and fail-open for document exceptions.
 for(const text of protectedRoutes)safety.push({priority:safetyPriority,action:{type:'allow'},condition:{...sc,urlFilter:text}});
 for(const hs of [sharedDomains,protectedDomains])safety.push({priority:safetyPriority,action:{type:'allow'},condition:{...sc,requestDomains:hs}});
 if(documentHosts.size)safety.push({priority:safetyPriority,action:{type:'allow'},condition:{...sc,topDomains:uniqSort([...documentHosts])}});
 safety.sort((a,b)=>cmp(stable(a),stable(b)));
 return {bySource,groupedAllow,safety,documentHosts:uniqSort([...documentHosts]),unsupportedExceptionCount:unsupported.length,unsafeHosts,allSuppressed};
}
function domainMatch(x,arr){return arr?.some(h=>sub(x,h))||false}
function mockMatch(rule,req){
 // Synthetic evaluator for tested URL-filter subset only; actual native
 // matching is verified by separate WebView2 capability tests.
 const c=rule.condition,u=new URL(req.url),host=u.hostname.toLowerCase();
 if(!c.resourceTypes.includes(req.type)||!c.requestMethods.includes(req.method))return false;
 if(c.requestDomains&&!domainMatch(host,c.requestDomains))return false;
 if(c.initiatorDomains&&!domainMatch(req.initiator,c.initiatorDomains))return false;
 if(c.excludedInitiatorDomains&&domainMatch(req.initiator,c.excludedInitiatorDomains))return false;
 if(c.topDomains&&!domainMatch(req.top,c.topDomains))return false;
 if(c.domainType&&c.domainType!==req.party)return false;
 if(c.urlFilter){
  let f=c.urlFilter,target=targetHost(f),v=req.url;
  if(!c.isUrlFilterCaseSensitive){f=f.toLowerCase();v=v.toLowerCase()}
  let hostAnchor=false;
  if(f.startsWith('||')){
   if(!target||!sub(host,target))return false;
   f=f.slice(2+target.length);if(f.startsWith('^'))f=f.slice(1);
   v=u.pathname+u.search;hostAnchor=true;
   if(!c.isUrlFilterCaseSensitive)v=v.toLowerCase();
  }
  const left=f.startsWith('|')||hostAnchor?'^':'',right=f.endsWith('|')?'$':'';
  f=f.replace(/^\|/,'').replace(/\|$/,'');
  if(f){
   const re=f.split(/([*^])/).map(t=>t==='*'?'.*':t==='^'?'(?:[^A-Za-z0-9_\\-.%]|$)':t.replace(/[.*+?^$(){}|[\]\\]/g,'\\$&')).join('');
   if(!new RegExp(left+re+right).test(v))return false;
  }
 }
 return true;
}
function mockBlocked(rules,req){const match=rules.filter(r=>mockMatch(r,req)).sort((a,b)=>b.priority-a.priority);return match[0]?.action.type==='block'}
function selftest(){
 const groups=[{name:'fake-a',rows:[
  '||ads.test^$script,image,subdocument,third-party,domain=publisher.test|~safe.publisher.test',
  '||ads2.test^$image,script,subdocument,third-party,domain=publisher.test|~safe.publisher.test',
  '@@||ads.test/keep.js$script,domain=publisher.test',
  '||tracker.test^$xmlhttprequest,ping,third-party',
  '||cancel.test^$image,third-party','||cancel.test^$third-party,badfilter,image',
  '||unknown.test^$script,third-party,redirect=noop.js',
  '||media.test^$media,third-party','||navigation.test^$document,third-party',
  '||ads.test/login$script,third-party','||shared.test/player/ad-break$xmlhttprequest,third-party',
  '@@||keep.test^$document','||badexception.test^$script,third-party',
  '@@||badexception.test/a$script,domain=~publisher.test|safe.publisher.test',
  'publisher.test##.ad-banner'
 ]},{name:'fake-b',rows:['||cdn.test/tracker.js$script,third-party,match-case']}];
 const c=convert(groups),r=[...c.groupedAllow.rules,...c.safety,...[...c.bySource.values()].flatMap(v=>v.grouped.rules)];
 const req=(url,opt={})=>({url,type:'script',method:'get',initiator:'publisher.test',top:'publisher.test',party:'thirdParty',...opt});
 assert(mockBlocked(r,req('https://sub.ads.test/ad.js')));
 assert(mockBlocked(r,req('https://ads2.test/a.png',{type:'image'})));
 assert(!mockBlocked(r,req('https://notads.test/?next=https://ads.test/ad.js')));
 assert(!mockBlocked(r,req('https://ads.test.invalid/ad.js')));
 for(const type of ['media','sub_frame','main_frame'])assert(!mockBlocked(r,req('https://ads.test/ad.js',{type})));
 assert(!mockBlocked(r,req('https://ads.test/ad.js',{method:'post'})));
 assert(!mockBlocked(r,req('https://ads.test/ad.js',{party:'firstParty'})));
 assert(!mockBlocked(r,req('https://ads.test/ad.js',{initiator:'unlisted.test'})));
 assert(!mockBlocked(r,req('https://ads.test/ad.js',{initiator:'safe.publisher.test'})));
 assert(!mockBlocked(r,req('https://ads.test/keep.js')));
 assert(!mockBlocked(r,req('https://ads.test/login')));
 assert(mockBlocked(r,req('https://tracker.test/pixel',{type:'xmlhttprequest'})));
 assert(!mockBlocked(r,req('https://tracker.test/pixel',{type:'media'})));
 assert(!mockBlocked(r,req('https://cancel.test/a',{type:'image'})));
 assert(!mockBlocked(r,req('https://unknown.test/a')));
 assert(!mockBlocked(r,req('https://navigation.test/a')));
 assert(!mockBlocked(r,req('https://badexception.test/a')));
 assert(!mockBlocked(r,req('https://ads.test/ad.js',{top:'sub.keep.test'})));
 assert(mockBlocked(r,req('https://cdn.test/tracker.js')));
 assert(!mockBlocked(r,req('https://cdn.test/Tracker.js')));
 assert(c.bySource.get('fake-a').stats.block_type_scope_narrowed>=2);
 assert.equal(c.bySource.get('fake-a').stats.badfilter_cancelled,1);
 assert.equal(c.bySource.get('fake-a').stats.suppressed_for_unsupported_exception,1);
 assert(c.bySource.get('fake-a').grouped.rules.some(x=>x.condition.requestDomains?.includes('ads.test')&&x.condition.requestDomains.includes('ads2.test')));
 assert.deepEqual(c.documentHosts,['keep.test']);
 const wildcard=compileAtomic('@@||example.*/normal.js$script,domain=publisher.test',new Set(),{});
 assert.equal(wildcard.kind,'allow');assert.equal(wildcard.rule.condition.urlFilter,'||example.*/normal.js');
 assert.equal(compileAtomic('||example.*/normal.js$script,third-party',new Set(),{}).kind,'ignore');
 const unknown=convert([{name:'x',rows:['||ads.test^$script,third-party','@@/unknown$script,unsupported=1']}]);
 assert(unknown.allSuppressed&&unknown.bySource.get('x').grouped.rules.length===0);
 const hashException=convert([{name:'x',rows:['||ads.test^$script,third-party','@@||ads.test/path#unknown$script']}]);
 assert(!hashException.allSuppressed&&hashException.bySource.get('x').grouped.rules.length===0&&hashException.unsupportedExceptionCount===1);
 console.log('Synthetic structural and policy tests PASS');
}
function writeJson(dir,name,val){const b=Buffer.from(JSON.stringify(val,null,name==='manifest.json'?2:0)+'\n','utf8');const dest=p.join(dir,name);fs.mkdirSync(p.dirname(dest),{recursive:true});fs.writeFileSync(dest,b);return {file:name,bytes:b.length,sha256:sha(b)}}
function validateFinal(rule){
 const c=rule.condition;
 assert(Number.isSafeInteger(rule.id)&&rule.id>0);
 assert(['block','allow'].includes(rule.action.type));
 assert(c.resourceTypes.length&&c.resourceTypes.every(x=>ordinaryTypes.includes(x)));
 assert.deepEqual(c.requestMethods,methods);
 assert(!c.regexFilter&&!c.responseHeaders&&!c.excludedResponseHeaders);
 if(c.requestDomains)assert(c.requestDomains.length<=groupLimit&&c.requestDomains.every(validHost));
 if(c.initiatorDomains)assert(c.initiatorDomains.every(validHost));
 if(c.excludedInitiatorDomains)assert(c.excludedInitiatorDomains.every(validHost));
 if(rule.action.type==='block'){assert(rule.priority===blockPriority);assert(!c.topDomains);assert(c.requestDomains||c.urlFilter);assert(c.domainType==='thirdParty'||(c.urlFilter==='||youtube.com/pagead/'&&c.initiatorDomains?.join(',')==='youtube.com'))}
 else assert(rule.priority>blockPriority);
}
function output(input,outputDir){
 const sm=fs.readFileSync(p.join(input,'sources.json'));assert.equal(sha(sm),sourceManifestHash);
 const manifest=JSON.parse(sm);assert(manifest.schema===1&&manifest.license==='CC-BY-SA-3.0');
 const groups=specs.map(s=>{
  const raw=fs.readFileSync(p.join(input,s.file));assert.equal(sha(raw),s.sha);
  const original=manifest.sources.find(x=>x.title===s.title&&x.file===s.file&&x.sha256===s.sha&&x.bytes===raw.length);assert(original);
  return {...s,source:original,rows:lines(raw.toString('utf8'))};
 });
 const c=convert(groups);assert(!c.allSuppressed,'unbounded unsupported exception means no DNR blocker proof');
 const extension=p.join(outputDir,'extension');fs.mkdirSync(extension,{recursive:true});
 let nextId=1,enabledCount=0;
 const resources=[],fileInfo=[];
 function emit(id,file,rules,enabled){
  assert(rules.length);
  const final=rules.map(r=>({id:nextId++,...r}));final.forEach(validateFinal);
  if(enabled)enabledCount+=final.length;
  const written=writeJson(extension,file,final);
  resources.push({id,enabled,path:file});fileInfo.push({...written,id,enabled,rules:final.length});
 }
 const allowRules=[...c.safety,...c.groupedAllow.rules];
 const blocks=groups.flatMap(g=>c.bySource.get(g.name).grouped.rules);
 // Two static sets: safety and source exceptions are inseparable from the
 // block set. If the reviewed list ever outgrows the guaranteed quota,
 // stop instead of silently enabling a subset or disabling any exception.
 if(allowRules.length+blocks.length>staticGuarantee)throw Error('Reviewed DNR pair exceeds guaranteed quota; review partitioning before enabling');
 emit('allow','rules/allow.json',allowRules,true);
 emit('blocks','rules/blocks.json',blocks,true);
 assert(resources.length===2&&resources.filter(x=>x.enabled).length===2&&enabledCount<=staticGuarantee&&enabledCount===nextId-1);
 const mv3={manifest_version:3,name:'Axiom Lightning reviewed AdBlock',version:'0.5.0',minimum_chrome_version:'145',description:'Local data-only ordinary advertising and tracking filtering',incognito:'not_allowed',options_page:'control.html',permissions:['declarativeNetRequest'],declarative_net_request:{rule_resources:resources}};
 fileInfo.unshift(writeJson(extension,'manifest.json',mv3));
 const control=Buffer.from('<!doctype html>\n<html lang="en"><meta charset="utf-8"><title>Lightning DNR control</title><p>Local Lightning filtering control page.</p></html>\n','utf8');
 fs.writeFileSync(p.join(extension,'control.html'),control);
 fileInfo.push({file:'control.html',bytes:control.length,sha256:sha(control)}); const legal=fs.readFileSync(p.join(input,'CC-BY-SA-3.0.html'));assert.equal(sha(legal),licenseHash);
 fs.writeFileSync(p.join(outputDir,'CC-BY-SA-3.0.html'),legal);
 const info=groups.map(g=>{const v=c.bySource.get(g.name);return {title:g.title,file:g.file,source_file_sha256:g.sha,upstream_url:g.source.upstream_url,upstream_version:g.source.upstream_version,upstream_commit:g.source.upstream_commit,upstream_sha256:g.source.upstream_sha256,input_rules:v.input,counts:v.stats,emitted_dnr_block_rules:v.grouped.rules.length,host_groups:v.grouped.hostGroups,grouped_host_atoms:v.grouped.groupedHosts,duplicate_block_atoms:v.grouped.duplicates}});
 const metadata={schema:1,proof:true,compiler_sha256:sha(fs.readFileSync(__filename)),source_manifest_sha256:sha(sm),license:'CC-BY-SA-3.0',license_url:license,attribution:'The EasyList authors (https://easylist.to/)',source_docs:'https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest',compatibility:'Chromium 145+ topDomains; non-incognito data-only static extension with inert local options page; browser-owned capability and quota verification required',safety_policy:'Only ordinary resource types and HTTP GET/HEAD; no media/frame/navigation/body/header/redirect/scriptlet rules. Allow-only guards preserve security/access/playback and document exceptions; unknown unsupported exceptions conservatively suppress overlapping blockers. Top-level domain guard must be validated by native QA before integration. Native legacy network rules are deliberately not transformed in this proof.',inputs:info,allow_rules:c.groupedAllow.rules.length,allow_host_groups:c.groupedAllow.hostGroups,allow_grouped_hosts:c.groupedAllow.groupedHosts,allow_duplicate_atoms:c.groupedAllow.duplicates,safety_rules:c.safety.length,document_exception_top_hosts:c.documentHosts,unsupported_exception_count:c.unsupportedExceptionCount,unsupported_exception_request_hosts:c.unsafeHosts,all_blocks_suppressed:c.allSuppressed,quota:{guaranteed_static_rules:staticGuarantee,max_declared_rulesets:maxRulesets,max_enabled_rulesets:maxEnabledRulesets,host_group_max_domains:groupLimit,total_rules:nextId-1,default_enabled_rules:enabledCount,default_enabled_rulesets:resources.filter(x=>x.enabled).length,optional_disabled_rulesets:resources.filter(x=>!x.enabled).length,activation_requires:'Runtime getAvailableStaticRuleCount + enabled rulesets check. Both allow and blocks must be enabled, allow never disabled while blocks active, otherwise native fallback. Refuse >30000 required static rules rather than partial coverage.'},extension_files:fileInfo};
 const notice=Buffer.from([
 '# Axiom Lightning DNR proof data notice','',
 'Adapted data from The EasyList authors (https://easylist.to/), EasyList and EasyPrivacy. The upstream lists are offered under GPL-3.0-or-later OR Creative Commons Attribution-ShareAlike 3.0 Unported or later; this adaptation retains CC BY-SA 3.0 Unported. License https://creativecommons.org/licenses/by-sa/3.0/ and included official legal code CC-BY-SA-3.0.html. Upstream terms https://easylist.to/pages/licence.html . No endorsement implied. MIT applies to compiler/application code, not the derived rule data.','',
 'Changes: translated supported reviewed ABP network rules into static declarativeNetRequest JSON, grouped identical host-only conditions, narrowed request/action/method coverage, omitted cosmetics and unsupported directives, retained ordinary matching exceptions and added conservative fail-open guards. One inert, static options page and no extension JavaScript, background worker, content scripts, redirects, header rewrites, document or media blockers. See metadata.json for exact source versions, hashes, output and counts. Runtime capability and quota checks required before any integration.','',
 ...info.map(s=>'- '+s.title+': '+s.upstream_url+' ('+s.upstream_commit+', version '+s.upstream_version+'). Source data SHA-256 '+s.source_file_sha256+'.'),''
 ].join('\n'),'utf8');
 fs.writeFileSync(p.join(outputDir,'NOTICE.md'),notice);
 metadata.license_sha256=sha(legal);metadata.notice_sha256=sha(notice);
 fs.writeFileSync(p.join(outputDir,'metadata.json'),JSON.stringify(metadata,null,2)+'\n');
 console.log(JSON.stringify(metadata,null,2));
}
if(require.main===module){selftest();const [input,out]=process.argv.slice(2);assert(input&&out,'Usage: node compile-dnr.cjs <vetted-data-dir> <fresh-output-dir>');output(p.resolve(input),p.resolve(out))}





