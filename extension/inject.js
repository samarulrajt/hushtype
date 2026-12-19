// Runs inside the video site's page (not the extension's sandbox) to find the subtitles of
// the title being played, and hands them to content.js. Two ways, since players change:
// 1. The list of subtitle tracks in the data the player loads when a title starts ("tracks"):
//    Netflix "timedtexttracks", Prime Video "subtitleUrls".
// 2. The subtitle file itself, as the player downloads it ("subfile"): any site.
(() => {
  const WEBVTT = 'webvtt-lssdh-ios8';
  const post = (m) => window.postMessage({ hushtype: m.kind, ...m }, location.origin);

  // ---- 1. track lists ----

  function trackList(arr) {
    const tracks = [];
    for (const t of arr) {
      if (!t || typeof t !== 'object' || t.isNoneTrack) continue;
      const dl = t.ttDownloadables || t.downloadables;
      if (!dl || typeof dl !== 'object') continue;
      const urls = {};
      for (const [format, d] of Object.entries(dl)) {
        let list = [];
        if (d && Array.isArray(d.urls)) list = d.urls.map((u) => (typeof u === 'string' ? u : u && u.url)).filter(Boolean);
        else if (d && d.downloadUrls) list = Object.values(d.downloadUrls);
        if (list.length) urls[format] = list;
      }
      if (Object.keys(urls).length) {
        tracks.push({ language: t.language || t.bcp47, name: t.languageDescription, forced: !!t.isForcedNarrative, kind: t.rawTrackType || t.trackType, urls });
      }
    }
    return tracks;
  }

  // Prime Video: [{url, languageCode: "en-us", type: "subtitle" | "sdh" | "forced", displayName}]
  function primeList(arr, forced) {
    return arr
      .filter((t) => t && typeof t.url === 'string')
      .map((t) => ({
        language: t.languageCode || t.language,
        name: t.displayName,
        forced: forced || t.type === 'forced',
        kind: t.type === 'sdh' ? 'closedcaptions' : 'subtitles',
        urls: { dfxp: [t.url] },
      }));
  }

  // Look a few levels deep for a "timedtexttracks" list (its place moves between player versions).
  function find(o, depth, movieId) {
    if (!o || typeof o !== 'object' || depth > 5) return;
    if (Array.isArray(o)) {
      for (const x of o.slice(0, 20)) find(x, depth + 1, movieId);
      return;
    }
    const id = o.movieId || o.viewableId || movieId;
    for (const k of Object.keys(o)) {
      const v = o[k];
      if (Array.isArray(v) && /^timedtexttracks$/i.test(k)) {
        const tracks = trackList(v);
        if (tracks.length) post({ kind: 'tracks', movieId: id ? String(id) : '', tracks });
      } else if (Array.isArray(v) && k === 'subtitleUrls') {
        const tracks = primeList(v, false).concat(Array.isArray(o.forcedNarratives) ? primeList(o.forcedNarratives, true) : []);
        if (tracks.length) post({ kind: 'tracks', movieId: '', tracks });
      } else if (v && typeof v === 'object') {
        find(v, depth + 1, id);
      }
    }
  }
  const check = (r) => {
    try { find(r, 0, null); } catch (e) { /* never break the page */ }
  };

  // Track lists only exist on Netflix and Prime Video: elsewhere these hooks stay off.
  const listSite = /(^|\.)(netflix\.com|primevideo\.com|amazon\.[a-z.]+)$/.test(location.hostname);
  const parse = JSON.parse;
  if (listSite) JSON.parse = function (...args) {
    const r = parse.apply(this, args);
    if (typeof args[0] === 'string' && args[0].length > 200 && /timedtexttracks|subtitleUrls/i.test(args[0])) check(r);
    return r;
  };

  const json = Response.prototype.json;
  if (listSite) Response.prototype.json = function (...args) {
    return json.apply(this, args).then((r) => {
      check(r);
      return r;
    });
  };

  // Ask for subtitles as WebVTT too (simpler to read); the player ignores formats it doesn't use.
  const stringify = JSON.stringify;
  JSON.stringify = function (...args) {
    const d = args[0];
    try {
      if (/netflix\.com$/.test(location.hostname) && d && typeof d.url === 'string' && d.url.includes('manifest')) {
        for (const v of Object.values(d)) {
          if (v && Array.isArray(v.profiles) && !v.profiles.includes(WEBVTT)) v.profiles.unshift(WEBVTT);
        }
      }
    } catch (e) { /* never break the page */ }
    return stringify.apply(this, args);
  };

  // ---- 2. subtitle files as they are downloaded ----

  const looksLikeSubs = (t) => {
    if (typeof t !== 'string' || t.length < 50) return false;
    const h = t.trimStart();
    return h.startsWith('WEBVTT') || /^\d+\r?\n[\d:.,]+\s*-->/.test(h) || // WebVTT, SRT
      (/<tt[\s>]/.test(h.slice(0, 2000)) && /begin="/.test(h)) ||
      (h.startsWith('{') && h.slice(0, 2000).includes('"events"') && h.includes('tStartMs')); // YouTube
  };
  const seen = new Set();
  function maybeFile(url, text) {
    if (!looksLikeSubs(text) || seen.has(url)) return;
    seen.add(url);
    post({ kind: 'subfile', url, text });
  }
  // Video comes from the same servers: look at the first bytes before decoding anything big.
  function fromBytes(url, buf) {
    if (!buf || buf.byteLength > 3e6) return;
    const head = new TextDecoder().decode(new Uint8Array(buf, 0, Math.min(400, buf.byteLength))).trimStart();
    if (head.startsWith('WEBVTT') || head.startsWith('<?xml') || head.startsWith('<tt') || head.startsWith('{') || /^\d+\r?\n/.test(head)) maybeFile(url, new TextDecoder().decode(buf));
  }
  // Netflix's subtitle servers, or a URL that names a subtitle file (Prime, Hotstar, …).
  const isSubtitleFile = (url) => /nflxvideo\.net|nflxso\.net|timedtext|subtitle|caption|\.(vtt|webvtt|dfxp|ttml2?|srt)(\?|$)/i.test(String(url || ''));

  const fetch0 = window.fetch;
  window.fetch = function (...args) {
    const p = fetch0.apply(this, args);
    try {
      const url = typeof args[0] === 'string' ? args[0] : args[0] && args[0].url;
      if (isSubtitleFile(url)) {
        p.then((r) => {
          const len = +(r.headers.get('content-length') || 0);
          if (len > 3e6 || /video|audio/.test(r.headers.get('content-type') || '')) return;
          return r.clone().arrayBuffer().then((b) => fromBytes(url, b));
        }).catch(() => {});
      }
    } catch (e) { /* never break the page */ }
    return p;
  };

  const open0 = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (method, url, ...rest) {
    if (isSubtitleFile(url)) {
      this.addEventListener('load', () => {
        try {
          const rt = this.responseType;
          if (rt === '' || rt === 'text') maybeFile(String(url), this.responseText);
          else if (rt === 'json' && this.response && this.response.events) maybeFile(String(url), JSON.stringify(this.response));
          else if (rt === 'arraybuffer') fromBytes(String(url), this.response);
          else if (rt === 'json' && listSite) check(this.response);
        } catch (e) { /* never break the page */ }
      });
    }
    return open0.call(this, method, url, ...rest);
  };
  console.log('[Hushtype] page hooks ready');
})();
