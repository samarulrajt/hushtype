// Network helper for content.js: downloads subtitle files and talks to the Hushtype
// app on this computer (which does the translating, offline).
const APP = 'http://127.0.0.1:47321';

async function handle(m) {
  if (m.type === 'fetch') {
    const r = await fetch(m.url, { credentials: 'omit' });
    if (!r.ok) throw new Error('subtitle download failed (' + r.status + ')');
    return { text: await r.text() };
  }
  if (m.type === 'status') {
    const r = await fetch(APP + '/status');
    return await r.json();
  }
  if (m.type === 'translate') {
    const r = await fetch(APP + '/translate', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ to: m.to, style: m.style, lines: m.lines }),
    });
    return { status: r.status, body: await r.json() };
  }
  if (m.type === 'listen') {
    const r = await fetch(APP + '/listen', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ to: m.to, style: m.style, since: m.since }),
    });
    return { status: r.status, body: await r.json() };
  }
  throw new Error('unknown request');
}

chrome.runtime.onMessage.addListener((m, sender, reply) => {
  handle(m).then((r) => reply({ ok: true, ...r }), (e) => reply({ ok: false, error: String(e && e.message || e) }));
  return true; // answer asynchronously
});

// Fallback when the page scripts can't see the player's downloads (Netflix may download in a
// worker): notice subtitle files on Netflix's servers by their type, fetch them again here,
// and give them to the tab. Covers Netflix, Prime Video and Hotstar's servers.
const seen = new Set();
const looksLikeSubs = (t) => t.trimStart().startsWith('WEBVTT') || /^\d+\r?\n[\d:.,]+\s*-->/.test(t.trimStart()) || (/<tt[\s>]/.test(t.slice(0, 2000)) && /begin="/.test(t));
chrome.webRequest.onHeadersReceived.addListener(
  (d) => {
    if (d.tabId < 0 || seen.has(d.url)) return;
    // The streaming sites' own downloads by type; on any other site only URLs that name a
    // subtitle file (so we don't download every page's data twice).
    const streaming = /^https:\/\/([^/]+\.)?(netflix\.com|primevideo\.com|amazon\.[a-z.]+|hotstar\.com|jiohotstar\.com)$/.test(d.initiator || '');
    const named = /\.(vtt|webvtt|dfxp|ttml2?|srt)(\?|$)|subtitle|caption/i.test(d.url);
    if (!streaming && !named) return;
    if (d.url.startsWith('http://127.0.0.1')) return;
    const h = (name) => ((d.responseHeaders || []).find((x) => x.name.toLowerCase() === name) || {}).value || '';
    if (!/xml|vtt|ttml|text\/plain|subrip/i.test(h('content-type'))) return;
    if (+h('content-length') > 3e6) return;
    seen.add(d.url);
    fetch(d.url, { credentials: 'omit' })
      .then((r) => r.text())
      .then((text) => {
        if (looksLikeSubs(text)) chrome.tabs.sendMessage(d.tabId, { type: 'subfile', url: d.url, text }, { frameId: d.frameId }).catch(() => {});
      })
      .catch(() => {});
  },
  { urls: ['<all_urls>'], types: ['xmlhttprequest', 'other'] },
  ['responseHeaders'],
);
