/* Deterministic offline data-only compiler for a reviewed ABP subset.
 * No input rule is executed. Data adaptation is CC BY-SA 3.0; this compiler is MIT.
 * Usage: node build-safe-lists.cjs <dir with official snapshots> <output dir>
 */
const fs=require('node:fs'), p=require('node:path'), crypto=require('node:crypto'), assert=require('node:assert/strict');
const input=p.resolve(process.argv[2]||__dirname), out=p.resolve(process.argv[3]||p.join(input,'package'));
const sha=b=>crypto.createHash('sha256').update(b).digest('hex');
const license='https://creativecommons.org/licenses/by-sa/3.0/';
const sourceLicense='https://easylist.to/pages/licence.html';
const attribution='The EasyList authors (https://easylist.to/)';
const specs=[
  {name:'easylist',title:'EasyList',url:'https://easylist.to/easylist/easylist.txt',commit:'cb690a89ed8a411c7363c724649f755f5866fc15',version:'202612312036',sha:'0e05f101d3034144303153366c11ae5fbaef3265e1a8ead205672486e7e006df'},
  {name:'easyprivacy',title:'EasyPrivacy',url:'https://easylist.to/easylist/easyprivacy.txt',commit:'a6dfcd65c24456bed56c500ddb8d30512f877b48',version:'202612312049',sha:'3789671554160c4efa5008aa8107fec2a92ace369b40940cb1195819a9a09663'}
];
const netSections=new Set([
 'easylist/easylist_adservers.txt','easylist/easylist_thirdparty.txt','easylist/easylist_specific_block.txt',
 'easyprivacy/easyprivacy_trackingservers_general.txt','easyprivacy/easyprivacy_trackingservers_thirdparty.txt',
 'easyprivacy/easyprivacy_trackingservers.txt','easyprivacy/easyprivacy_trackingservers_international.txt',
 'easyprivacy/easyprivacy_thirdparty.txt','easyprivacy/easyprivacy_thirdparty_international.txt',
 'easyprivacy/easyprivacy_specific.txt','easyprivacy/easyprivacy_specific_international.txt'
]);
const dedicated=new Set(['easylist/easylist_adservers.txt','easyprivacy/easyprivacy_trackingservers_general.txt','easyprivacy/easyprivacy_trackingservers_thirdparty.txt','easyprivacy/easyprivacy_trackingservers.txt','easyprivacy/easyprivacy_trackingservers_international.txt']);
const trackingDedicated=new Set([...dedicated].filter(x=>x.startsWith('easyprivacy/')));
const cssSections=new Set(['easylist/easylist_general_hide.txt','easylist/easylist_specific_hide.txt','easylist/easylist_allowlist_general_hide.txt']);
const allowSections=new Set(['easylist/easylist_allowlist.txt','easylist/easylist_allowlist_dimensions.txt','easyprivacy/easyprivacy_allowlist.txt','easyprivacy/easyprivacy_allowlist_international.txt']);
const safeTypes=['script','image','stylesheet','font','ping','subdocument'];
const knownTypes=new Set([...safeTypes,'xmlhttprequest','media','document','other','object','websocket','webtransport']);
const exceptionOptions=new Set(['generichide','elemhide','specifichide']);
const sensitive=/(?:ad[-_.]?block|block[-_.]?adblock|anti[-_.]?(?:ad[-_.]?block|bot)|bot[-_.]?(?:check|detect|guard|protect|defense|challenge)|admiral|perimeterx|humansecurity|captcha|turnstile|cloudflare[-_.\/]?(?:challenge|turnstile)|cf[-_.]?challenge|challenge|verif(?:y|ication)|authentication|oauth|access[-_.]?denied|paywall|premium|sign[-_.]?in|login|consent|cookie[-_.]?wall|blocked[-_.]?content)/i;
const media=/(?:youtube|googlevideo|ytimg|yt3\.ggpht|youtu\.be|twitch\.tv|ttvnw\.net|jtvnw\.net|netflix\.com|nflxvideo|disneyplus|hulu\.com|vimeo\.com|vimeocdn|dailymotion|tiktok|bilibili|primevideo|crunchyroll|peacocktv|videoplayback|\.m3u8|\.mpd|\.mp4|\.webm|\.m4s|(?:^|[/_.-])(?:hls|dash|drm|ssai|vast|vpaid)(?:$|[/_.-])|widevine|instream|pre[-_.]?roll|mid[-_.]?roll|post[-_.]?roll|ad[-_.]?break|video[-_.]?player|movie_player|\.ytp[-_.]|streaming[-_.]?manifest)/i;
const hostRe=/^(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i;
const ordinaryCss=/(?:^|[-_#.\[\s"'=])(?:ad(?:s|slot|banner|container|unit|wrapper|frame|server|box|box|vert|vertisement|vertising|[0-9]+)?|adsbygoogle|doubleclick|banner|promo(?:ted|tion)?|sponsored|gpt[-_]?ad)(?:$|[-_.#\[\s"'=\]\d])/i;
function parseOptions(options){
 const params=[], posit=[], negat=[];
 if(!options)return {params,posit,negat};
 for(const raw of options.split(',')){
  const n=raw.toLowerCase();
  if(knownTypes.has(n))posit.push(n);
  else if(n.startsWith('~')&&knownTypes.has(n.slice(1)))negat.push(n.slice(1));
  else if(['third-party','~third-party','match-case'].includes(n))params.push(raw);
  else if(n.startsWith('domain=')&&raw.slice(7).split('|').every(h=>hostRe.test(h.replace(/^~/,''))))params.push(raw);
  else if(exceptionOptions.has(n))params.push(n);
  else return null;
 }
 return {params,posit,negat};
}
function sectionRows(bytes){
 let section='';const rows=[];
 for(let line of bytes.toString('utf8').replace(/^\ufeff/,'').split(/\r?\n/)){
  const s=line.match(/^! \*\*\* easylist:(.+) \*\*\*$/);
  if(s)section=s[1];
  if(!line||line.startsWith('!')||line.startsWith('['))continue;
  rows.push({line,section})
 }
 return rows;
}
function canonical(line){
 const i=line.lastIndexOf('$');
 if(i<0)return line;
 return line.slice(0,i)+'$'+line.slice(i+1).split(',').filter(o=>o!=='badfilter').sort().join(',');
}
function blockOrAllow(line,section,cancelled){
 const exc=line.startsWith('@@');
 if(cancelled.has(canonical(line))||/\$.*(?:^|,)badfilter(?:,|$)|\$badfilter(?:,|$)/.test(line))return [null,'badfilter'];
 if(!exc&&!netSections.has(section))return [null,'excluded_section'];
 if(exc&&!allowSections.has(section)&&!netSections.has(section))return [null,'excluded_section'];
 if(!exc&&(sensitive.test(line)||media.test(line)))return [null,'sensitive_or_media'];
 if(line.length>(exc?16384:1024)||/[\x00-\x20\x7f-\x9f{};]/.test(line))return [null,'syntax'];
 const body=exc?line.slice(2):line;
 // The raw pattern is not JS/regex; permit only ordinary ASCII URL filter syntax.
 if(body.startsWith('/')&&body.endsWith('/'))return [null,'regex'];
 const i=body.lastIndexOf('$'), pattern=i<0?body:body.slice(0,i), options=i<0?'':body.slice(i+1);
 if(pattern.startsWith('/')&&pattern.endsWith('/'))return [null,'regex'];
 if(!pattern&&exc){
  const e=parseOptions(options);
  if(e&&e.params.some(x=>x.startsWith('domain='))&&e.params.some(x=>exceptionOptions.has(x))&&e.posit.length===0&&e.negat.length===0)return [line,'network_exception'];
 }
 if(!pattern||pattern.includes('$')||! /^[!%&'()*+,\-./0-9:=?@A-Z\[\]_a-z~^|]+$/.test(pattern))return [null,'syntax'];
 const parsed=parseOptions(options);
 if(!parsed)return [null,'unsupported_option'];
 const {params,posit,negat}=parsed;
 if(!exc&&params.some(x=>exceptionOptions.has(x.toLowerCase())))return [null,'unsupported_option'];
 const anchored=pattern.match(/^\|\|([^\/^|*?:]+)(?:\^|\/|\|)/);
 const exact=pattern.match(/^\|https?:\/\/([^\/^|*?:]+)(?:\^|\/|\|)/i);
 const target=(anchored||exact)?.[1]||'';
 if(!exc){
  if(!target||!hostRe.test(target)||/^\d+(?:\.\d+){3}$/.test(target))return [null,'unanchored'];
  if(params.includes('~third-party'))return [null,'first_party_only'];
  // An ordinary dedicated server may be an entire host; for other sources
  // require a URL path/suffix, not a whole shared content origin.
  const wholeHost=/^\|\|[^\/^|*?:]+\^$/.test(pattern);
  if(wholeHost&&!dedicated.has(section))return [null,'whole_host_not_dedicated'];
  const types=[...safeTypes];
  // XHR only on vetted dedicated EasyPrivacy tracker host rules and for
  // third-party requests; independent runtime adapter still excludes media.
  if(wholeHost&&trackingDedicated.has(section))types.push('xmlhttprequest');
  const chosen=types.filter(t=>(!posit.length||posit.includes(t))&&!negat.includes(t));
  if(!chosen.length)return [null,'no_safe_resource_type'];
  const extra=params.includes('third-party')?params:[...params,'third-party'];
  // A normalized type allowset deliberately narrows every blocking rule.
  return [pattern+'$'+[...chosen,...extra].join(','),'network_block'];
 }
 // Exception rules can only permit ordinary content. Preserve safe @@ filters,
 // including document/generic-hide exceptions and safely parsed negated types,
 // so the matching engine can retain upstream corrections.
 // Unscoped ordinary exceptions only permit content; keep them to avoid false positives.
 if(target&&!hostRe.test(target))return [null,'syntax'];
 return [line,'network_exception'];
}
function cosmetic(line,section){
 if(!cssSections.has(section))return [null,'excluded_section'];
 const m=line.match(/^([^#]*)(#@#|##)(.+)$/);
 if(!m)return [null,'unsupported_cosmetic'];
 let [,scope,kind,sel]=m;
 if(kind==='##'&&(sensitive.test(line)||media.test(line)))return [null,'sensitive_or_media'];
 if(scope&&!scope.split(',').every(h=>hostRe.test(h.replace(/^~/,''))))return [null,'unsupported_cosmetic_scope'];
 // Deliberately exclude pseudo classes, extended selectors, declarations,
 // functions, scripts, CSS escapes and URL() to keep this data-only.
 if(sel.length>240||! /^[A-Za-z0-9.#_\-\s\[\]=*^$"'~|+>]+$/.test(sel)||/[\r\n\t]/.test(sel))return [null,'unsupported_cosmetic_selector'];
 if((sel.match(/\[/g)||[]).length!==(sel.match(/\]/g)||[]).length||(sel.match(/"/g)||[]).length%2||(sel.match(/'/g)||[]).length%2)return [null,'unsupported_cosmetic_selector'];
 if(!/[.#\[]/.test(sel)||/(?:^|[ >+])(?:html|body|video|audio|iframe|main|button|input|form)(?:$|[ >+])/i.test(sel))return [null,'broad_cosmetic'];
 if(kind==='##'&&/(?:video|audio|player|playback|stream|skip|media)/i.test(sel))return [null,'media_cosmetic'];
 if(kind==='##'&&!scope&&!ordinaryCss.test(sel))return [null,'ambiguous_generic_cosmetic'];
 return [line,kind==='#@#'?'cosmetic_exception':'cosmetic_hide'];
}
const reviewedVideoSiteNetwork=new Map([
 ['||youtube.com/pagead/','||youtube.com/pagead/$script,image,stylesheet,domain=youtube.com'],
 ['||googlesyndication.com^$domain=blogto.com|youtube.com','||googlesyndication.com^$script,image,stylesheet,font,ping,subdocument,third-party,domain=blogto.com|youtube.com'],
 ['@@||youtube.com/get_video_info?$xmlhttprequest,domain=music.youtube.com|tv.youtube.com','@@||youtube.com/get_video_info?$xmlhttprequest,domain=music.youtube.com|tv.youtube.com'],
 ['@@||music.youtube.com^$generichide','@@||music.youtube.com^$generichide'],
 ['@@||tv.youtube.com^$generichide','@@||tv.youtube.com^$generichide'],
 ['@@||www.youtube.com^$generichide','@@||www.youtube.com^$generichide']
]);
const reviewedVideoSiteCosmetics=new Set([
 'ads.google.com,youtube.com#@#.video-ads',
 'youtube.com##.ytd-section-list-renderer > .ytd-item-section-renderer > ytd-search-pyv-renderer.ytd-item-section-renderer',
 'youtube.com##.ytd-two-column-browse-results-renderer > ytd-rich-grid-renderer > #masthead-ad.ytd-rich-grid-renderer',
 'youtube.com##.ytd-watch-flexy > .ytd-watch-next-secondary-results-renderer > ytd-ad-slot-renderer.ytd-watch-next-secondary-results-renderer',
 'm.youtube.com##lazy-list > ad-slot-renderer',
 'm.youtube.com##ytm-companion-slot[data-content-type] > ytm-companion-ad-renderer',
 'youtube.com##.grid.ytd-browse > #primary > .style-scope > .ytd-rich-grid-renderer > .ytd-rich-grid-renderer > .ytd-ad-slot-renderer',
 'youtube.com##.ytd-rich-item-renderer.style-scope > .ytd-rich-item-renderer > .ytd-ad-slot-renderer.style-scope',
 'youtube.com##ytd-item-section-renderer > .ytd-item-section-renderer > ytd-ad-slot-renderer.style-scope'
]);
function select(line,section,cancelled){
 // Reviewed exact ordinary ad-specific source rules outside player's controls.
 // No shared CDN, ad-break/player API modification, media, access or notice
 // filtering is added. All other streaming-specific lines are excluded.
 if(reviewedVideoSiteNetwork.has(line)&&!cancelled.has(canonical(line))&&(netSections.has(section)||allowSections.has(section)))return [reviewedVideoSiteNetwork.get(line),line.startsWith('@@')?'network_exception':'network_block'];
 if(reviewedVideoSiteCosmetics.has(line)&&cssSections.has(section))return [line,line.includes('#@#')?'cosmetic_exception':'cosmetic_hide'];
 // No scriptlets, HTML filters, CSS injection or extended syntax. Any case
 // containing exotic delimiters is explicitly rejected rather than reinterpreted.
 if(/#(?:@?\$|@?\?|@?%|@?^|@?\+js|@?##\+js)/.test(line)||/##\s*\+js\(/.test(line)||/#@?#\^/.test(line))return [null,'executable_or_extended'];
 if(line.includes('##')||line.includes('#@#'))return cosmetic(line,section);
 if(line.includes('#'))return [null,'unsupported_cosmetic'];
 return blockOrAllow(line,section,cancelled);
}
if(require.main===module){
 const inputs=specs.map(spec=>{
  const bytes=fs.readFileSync(p.join(input,spec.name+'.upstream.txt'));
  assert.equal(sha(bytes),spec.sha,'pinned official snapshot SHA-256 mismatch');
  const h=bytes.toString('utf8').slice(0,2048);
  assert(h.includes('! Commit: '+spec.commit)&&h.includes('! Version: '+spec.version)&&h.includes('! Licence: '+sourceLicense),'source header mismatch');
  return {...spec,bytes,rows:sectionRows(bytes)};
 });
 const cancelled=new Set();
 for(const x of inputs)for(const {line} of x.rows)if(/\$(?:[^$]*,)?badfilter(?:,|$)/.test(line))cancelled.add(canonical(line));
 // Safety regression cases; synthetic fixture host only.
 const ads='easylist/easylist_adservers.txt', trackers='easyprivacy/easyprivacy_trackingservers_general.txt', cosmetics='easylist/easylist_general_hide.txt', allow='easylist/easylist_allowlist.txt';
 assert.equal(select('||ads.test.example^',ads,new Set())[0],'||ads.test.example^$script,image,stylesheet,font,ping,subdocument,third-party');
 assert(select('||tracking.test.example^',trackers,new Set())[0].includes('xmlhttprequest'));
 assert.equal(select('||ads.test.example^$media',ads,new Set())[0],null);
 assert.equal(select('||googlevideo.com^',ads,new Set())[0],null);
 assert.equal(select('||youtube.com/youtubei/v1/player/ad_break','easylist/easylist_specific_block.txt',new Set())[0],null);
 assert.equal(select('||youtube.com/pagead/','easylist/easylist_specific_block.txt',new Set())[0],'||youtube.com/pagead/$script,image,stylesheet,domain=youtube.com');
 assert.equal(select('youtube.com##.ytp-ad-skip-button','easylist/easylist_specific_hide.txt',new Set())[0],null);
 assert.equal(select('ads.google.com,youtube.com#@#.video-ads','easylist/easylist_allowlist_general_hide.txt',new Set())[0],'ads.google.com,youtube.com#@#.video-ads');
 assert.equal(select('||ads.test.example/verification.js',ads,new Set())[0],null);
 assert.equal(select('||ads.test.example^$redirect=noop.js',ads,new Set())[0],null);
 assert.equal(select('||ads.test.example^$removeparam=utm_source',ads,new Set())[0],null);
 assert.equal(select('||ads.test.example^$csp=script-src-unsafe',ads,new Set())[0],null);
 assert.equal(select('@@||ads.test.example/content.js$script,domain=ordinary.example',allow,new Set())[0],'@@||ads.test.example/content.js$script,domain=ordinary.example');
 assert.equal(select('@@||recaptcha.net/recaptcha/$script',allow,new Set())[0],'@@||recaptcha.net/recaptcha/$script');
 assert.equal(select('@@$generichide,domain=ordinary.example',allow,new Set())[0],'@@$generichide,domain=ordinary.example');
 assert.equal(select('hulu.com#@#.ad-root','easylist/easylist_allowlist_general_hide.txt',new Set())[0],'hulu.com#@#.ad-root');
 assert.equal(select('||recaptcha.net/recaptcha/',ads,new Set())[0],null);
 assert.equal(select('##.adsbygoogle',cosmetics,new Set())[0],'##.adsbygoogle');
 assert.equal(select('##.antibot-challenge',cosmetics,new Set())[0],null);
 assert.equal(select('example.com##+js(foo)',cosmetics,new Set())[0],null);
 assert.equal(select('##body',cosmetics,new Set())[0],null);
 assert.equal(select('example.com#@#.ad-banner','easylist/easylist_allowlist_general_hide.txt',new Set())[0],'example.com#@#.ad-banner');
 assert.equal(select('||ads.test.example^',ads,new Set(['||ads.test.example^']))[0],null);
 fs.mkdirSync(out,{recursive:true});
 const info=[];
 for(const spec of inputs){
  const stats={},seen=new Set(),lines=[];
  for(const {line,section} of spec.rows){
   let [value,why]=select(line,section,cancelled);
   if(value&&seen.has(value)){value=null;why='duplicate'}
   stats[why]=(stats[why]||0)+1;
   if(value){seen.add(value);lines.push(value)}
  }
  const keep=(stats.network_block||0)+(stats.network_exception||0)+(stats.cosmetic_hide||0)+(stats.cosmetic_exception||0);
  assert.equal(keep,lines.length);assert.equal(Object.values(stats).reduce((a,b)=>a+b,0),spec.rows.length);
  const header=['[Adblock Plus 2.0]','! Title: '+spec.title+' - Lightning reviewed data-only subset','! Attribution: '+attribution,'! Source: '+spec.url,'! Upstream version: '+spec.version,'! Upstream commit: '+spec.commit,'! Upstream SHA-256: '+spec.sha,'! Source licence: '+sourceLicense,'! Adapted data licence: CC BY-SA 3.0 Unported ('+license+')','! Changes: excluded unsupported and sensitive rules; narrowed blocking to ordinary resource types and third parties. Not endorsed by EasyList authors.','!'];
  const bytes=Buffer.from([...header,...lines,''].join('\n'),'utf8');
  const file=spec.name+'-lightning.txt';
  fs.writeFileSync(p.join(out,file),bytes);
  info.push({title:spec.title,upstream_url:spec.url,upstream_version:spec.version,upstream_commit:spec.commit,upstream_sha256:spec.sha,upstream_bytes:spec.bytes.length,file,sha256:sha(bytes),bytes:bytes.length,input_rules:spec.rows.length,retained:keep,stats});
 }
 const legal=fs.readFileSync(p.join(input,'CC-BY-SA-3.0.html'));
 assert.equal(sha(legal),'f81173518830fa4b9efb09d3115ff39c9fbc9b432af01869c44637c83f874d90');
 fs.writeFileSync(p.join(out,'CC-BY-SA-3.0.html'),legal);
 const srcLicBytes=fs.readFileSync(p.join(input,'upstream-licence.html'));
 assert.equal(sha(srcLicBytes),'dcfd0e22357406e59b1b1a9a31776b4e407262f991fc04b9c83f3477364cf20d');
 const manifest={schema:1,compiler_version:1,compiler_sha256:sha(fs.readFileSync(__filename)),attribution,license:'CC-BY-SA-3.0',license_url:license,source_license_url:sourceLicense,source_license_snapshot_sha256:sha(srcLicBytes),license_file:'CC-BY-SA-3.0.html',license_sha256:sha(legal),modifications:'Data-only adaptation: allowlisted source sections; unsupported and positive protection/verification and streaming-specific rules removed; parsed allow-only exceptions retained; network blocks narrowed to approved resource types and third parties apart from a single reviewed ordinary page-ad route; simple CSS only. No scriptlet, redirect, CSP, removeparam, arbitrary network or media rules.',sources:info};
 fs.writeFileSync(p.join(out,'sources.json'),JSON.stringify(manifest,null,2)+'\n');
 const notice=[
 '# EasyList / EasyPrivacy data notices',
 '',
 'The EasyList authors (https://easylist.to/) created the original EasyList and EasyPrivacy filtering data. Their published repository contents are available under GPL-3.0-or-later OR CC BY-SA 3.0 Unported or later, unless noted otherwise. Lightning chooses CC BY-SA 3.0 Unported for the two adapted data files in this directory.',
 '',
 'License: https://creativecommons.org/licenses/by-sa/3.0/ ; the official English legal code is included as CC-BY-SA-3.0.html. Upstream license: https://easylist.to/pages/licence.html . The separate adapted list data retains this license; it is not re-licensed under the browser code MIT license. EasyList authors do not endorse Lightning.',
 '',
 'Lightning changed the selection and normalized network resource restrictions: unsupported directives, positive site access/security and media-related rules, unanchored blocking patterns and complex cosmetics are omitted; safe allow-only exceptions for security and playback are retained; positive rules are limited to ordinary resource kinds and third-party requests, apart from a single reviewed ordinary page-ad route scoped to its own site. Selected ordinary outside-player ad-slot selectors and upstream exceptions are retained. Some normal ads and trackers can remain. Matching never guarantees filtering in-stream video advertisements. See sources.json for the pinned versions, commits, source SHA-256, derivative hashes and rule counts. Original source snapshots can be retrieved from the upstream distribution/repository and verified against their hashes.',
 '',
 ...info.flatMap(x=>['- '+x.title+': '+x.upstream_url+' (revision '+x.upstream_commit+', version '+x.upstream_version+').','  Adapted as '+x.file+'.']),
 ''
 ].join('\n');
 fs.writeFileSync(p.join(out,'NOTICE.md'),notice);
 console.log(JSON.stringify(manifest,null,2));
}



