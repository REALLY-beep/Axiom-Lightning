/* Runs only in a private WebView2 isolated world in the main document. */
(args => {
  if (location.origin !== args.origin) return {error:'Origin changed'};
  const {action} = args;
  const text = () => (document.body?.innerText || '').slice(0, 16000);
  if (action === 'wait') return {found: (document.body?.innerText || '').includes(args.text)};
  const visible = e => e.isConnected && !!e.getClientRects().length &&
    e.checkVisibility({checkOpacity:true, checkVisibilityCSS:true}) && !e.closest('[inert],[aria-hidden=true]');
  const privateInput = e => e.matches('input[type=password],input[type=file],input[type=hidden]') ||
    /password|one-time-code|cc-|webauthn/i.test(e.getAttribute('autocomplete') || '');
  const labelledBy = e => (e.getAttribute('aria-labelledby') || '').split(/\s+/)
    .filter(Boolean).map(id => document.getElementById(id)?.textContent || '').join(' ').trim();
  const label = e => (labelledBy(e) || e.getAttribute('aria-label') ||
    [...(e.labels || [])].map(x=>x.innerText).join(' ') ||
    e.getAttribute('placeholder') || e.innerText || e.title || e.alt || '').trim().slice(0,140);
  const role = e => e.getAttribute('role')?.slice(0,64) || (e.matches('a')?'link':e.matches('textarea,input[type=text],input:not([type])')?'textbox':e.matches('input')?e.type:e.localName);
  const items = () => [...document.querySelectorAll('a[href],button,input,textarea,select,[role=button],[role=link],[contenteditable=true],[tabindex]')]
    .filter(e => !privateInput(e) && visible(e));
  const stamp = e => [role(e), label(e), e.getAttribute('href'),e.getAttribute('type')].join('\n');
  if (action === 'dom') {
    const raw = typeof args.selector === 'string' ? args.selector : '';
    const selector = raw.trim();
    if (!selector || raw.length > 256) return {error:'Invalid selector'};
    let all;
    try { all = document.querySelectorAll(selector); }
    catch { return {error:'Invalid selector'}; }
    const limit = args.limit === undefined ? 20 : args.limit;
    if (!Number.isInteger(limit) || limit < 1 || limit > 50) return {error:'Invalid limit'};
    const total = all.length;
    const count = Math.min(total, 5000);
    const take = Math.min(limit, count);
    const round = v => Number.isFinite(v) ? Math.round(v) : 0;
    const attr = (e, name, max) => {
      const v = e.getAttribute(name);
      return v === null ? undefined : v.slice(0, max);
    };
    const matches = [];
    for (let i = 0; i < take; i++) {
      const e = all[i];
      const style = getComputedStyle(e);
      const b = e.getBoundingClientRect();
      const attrs = {};
      for (const [name, max] of [['href',512],['title',256],['aria-label',256],['role',64],['type',64],['name',256],['alt',256],['placeholder',256]]) {
        const v = attr(e, name, max);
        if (v !== undefined) attrs[name] = v;
      }
      matches.push({
        tag: (e.localName || '').toLowerCase().slice(0, 64),
        id: (typeof e.id === 'string' ? e.id : '').slice(0, 128),
        classes: [...(e.classList || [])].slice(0, 16).map(c => c.slice(0, 64)),
        attrs,
        visible: !!visible(e),
        display: (style.display || '').slice(0, 32),
        visibility: (style.visibility || '').slice(0, 32),
        opacity: (style.opacity || '').slice(0, 16),
        text: (e.innerText || '').replace(/\s+/g, ' ').trim().slice(0, 160),
        rect: {x: round(b.x), y: round(b.y), width: round(b.width), height: round(b.height)}
      });
    }
    return {count, matches, truncated: total > limit};
  }
  if(action==='inspect'){
    const all=items(), refs=new Map();
    const elements=all.slice(0,200).map((e,i)=>{
      const ref='@'+(args.start+i);
      refs.set(ref,{e,stamp:stamp(e)});
      return {ref,role:role(e),name:label(e),disabled:e.matches(':disabled,[aria-disabled=true]')};
    });
    globalThis.lightningRefs=refs;
    return {elements,title:document.title.slice(0,256),text:text(),truncated:all.length>200};
  }
  let e;
  if(args.name){
    const matches=items().filter(el=>label(el)===args.name);
    if(matches.length>1) return {error:'Ambiguous label'};
    e=matches[0];
    if(!e) return {retry:true};
  }else{
    const entry=globalThis.lightningRefs?.get(args.ref);
    if(!entry || !visible(entry.e) || stamp(entry.e)!==entry.stamp) return {error:'Stale reference. Inspect again'};
    e=entry.e;
  }
  if(privateInput(e))return {error:'Protected control'};
  if(e.matches(':disabled,[aria-disabled=true]')) return {retry:true};
  e.scrollIntoView({block:'center',inline:'center',behavior:'instant'});
  const b=e.getBoundingClientRect();
  const hit=document.elementFromPoint(b.x+b.width/2,b.y+b.height/2);
  if(!hit||!e.contains(hit)) return {retry:true};
  const result={role:role(e),name:label(e)};
  if(args.probe){
    globalThis.lightningTarget={element:e,stamp:stamp(e)};
    return result;
  }
  if(globalThis.lightningTarget?.element!==e || globalThis.lightningTarget.stamp!==stamp(e))return {error:'Target changed'};
  if(action==='click'){
    if(e.matches('label') && e.control && privateInput(e.control))return {error:'Protected control'};
    e.click();
  }else if(action==='type'){
    if (!e.matches('textarea,input:not([type]),input[type=text],input[type=search],input[type=email],input[type=url],input[type=tel],input[type=number]') || e.readOnly) return {error:'Not an editable text field'};
    const proto=e.localName==='input'?HTMLInputElement.prototype:HTMLTextAreaElement.prototype;
    Object.getOwnPropertyDescriptor(proto,'value').set.call(e,args.text);
    e.dispatchEvent(new Event('input',{bubbles:true}));
    e.dispatchEvent(new Event('change',{bubbles:true}));
  }else return {error:'Unknown action'};
  return {...result,performed:true};
})
