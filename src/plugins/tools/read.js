// One user gesture starts or stops reading in the current document.
(async () => {
  if (!window.speechSynthesis) return 'unsupported';
  const synth = window.speechSynthesis;
  const key = Symbol.for('lightning.read');
  if (window[key]) {
    window[key] = null;
    synth.cancel();
    return 'stopped';
  }
  const selected = window.getSelection()?.toString().trim();
  const content = document.querySelector('article,main,[role=main]') || document.body;
  const text = (selected || content?.innerText || '').trim();
  if (!text) return 'empty';
  // Do not pass page text to remote voices.
  const job = {};
  window[key] = job;
  if (!synth.getVoices().length) {
    await new Promise(resolve => {
      const finish = () => {
        clearTimeout(timer);
        synth.removeEventListener('voiceschanged', finish);
        resolve();
      };
      const timer = setTimeout(finish, 1500);
      synth.addEventListener('voiceschanged', finish, {once:true});
    });
  }
  if (window[key] !== job) return 'stopped';
  const voices = synth.getVoices().filter(voice => voice.localService);
  const lang = (document.documentElement.lang || navigator.language || '').split('-')[0].toLowerCase();
  const voice = voices.find(v => v.lang.toLowerCase().split('-')[0] === lang) || voices[0];
  if (!voice) {
    delete window[key];
    return 'no_voice';
  }
  let index = 0;
  function readNext() {
    if (window[key] !== job) return;
    if (index >= text.length) {
      delete window[key];
      return;
    }
    const end = Math.min(index + 240, text.length);
    let cut = end;
    if (end < text.length) {
      const space = text.lastIndexOf(' ', end);
      if (space > index + 60) cut = space + 1;
      else if (/[\uD800-\uDBFF]/.test(text[end-1])) cut--;
    }
    const utterance = new SpeechSynthesisUtterance(text.slice(index, cut));
    index = cut;
    utterance.voice = voice;
    utterance.lang = voice.lang;
    utterance.onend = readNext;
    utterance.onerror = () => { if (window[key] === job) delete window[key]; };
    job.current = utterance;
    synth.speak(utterance);
  }
  readNext();
  return 'reading';
})()
