const $ = (id) => document.getElementById(id);
const defaults = { enabled: true, lang: 'ta', showOriginal: false, spoken: true, source: 'auto' };

for (const [code, name] of HT_LANGUAGES) {
  const o = document.createElement('option');
  o.value = code;
  o.textContent = name;
  $('lang').appendChild(o);
}

chrome.storage.sync.get(defaults, (s) => {
  $('enabled').checked = s.enabled;
  $('lang').value = s.lang;
  $('showOriginal').checked = s.showOriginal;
  $('spoken').checked = s.spoken;
  $('source').value = s.source;
});
$('source').onchange = (e) => chrome.storage.sync.set({ source: e.target.value });
$('spoken').onchange = (e) => chrome.storage.sync.set({ spoken: e.target.checked });
$('enabled').onchange = (e) => chrome.storage.sync.set({ enabled: e.target.checked });
$('lang').onchange = (e) => chrome.storage.sync.set({ lang: e.target.value });
$('showOriginal').onchange = (e) => chrome.storage.sync.set({ showOriginal: e.target.checked });

chrome.runtime.sendMessage({ type: 'status' }, (r) => {
  const el = $('status');
  if (!r || !r.ok) {
    el.textContent = 'The Hushtype app isn\'t running on this computer. Open it to translate subtitles (it does the translating, offline).';
    el.className = 'status bad';
    return;
  }
  if (!r.can_use) {
    el.textContent = 'Your Hushtype free trial has ended. Open Hushtype to buy or enter a license key.';
    el.className = 'status bad';
    return;
  }
  const tr = { ready: 'translator ready', idle: 'translator loads when you play something', loading: 'loading the translator…', downloading: `downloading the translator… ${r.pct || 0}%`, failed: 'translator failed: ' + r.error }[r.translator] || r.translator;
  el.textContent = `Connected to Hushtype ${r.version} · ${r.license} · ${tr}`;
});
