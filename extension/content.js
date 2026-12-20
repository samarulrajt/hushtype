// Shows streaming subtitles in the viewer's language, exactly on time (Netflix, Prime Video,
// Hotstar).
//
// Where the lines come from (inject.js / background.js find them):
// - the site's list of subtitle tracks (Netflix, Prime): the whole film's lines up front;
// - subtitle files the player downloads when its subtitles are on (any site, often in pieces);
// - the player's own text tracks (video.textTracks), when it uses them.
// The Hushtype app translates those lines ahead of the playback position, so they're ready.
//
// When each line shows:
// - If the site's own subtitles are on, we follow them: whatever line the site is showing now,
//   we show its translation in the same instant (and hide the site's). Timing is the site's.
// - Otherwise, by the video clock and the lines' times.
// - If the site has subtitles in the viewer's language, those are shown as they are.
(() => {
  const SITES = [
    {
      id: 'netflix',
      host: /(^|\.)netflix\.com$/,
      captions: '.player-timedtext',
      titleId: () => (location.pathname.match(/\/watch\/(\d+)/) || [])[1],
    },
    {
      id: 'prime',
      host: /(^|\.)(primevideo\.com|amazon\.(com|co\.uk|de|in|ca|fr|it|es|co\.jp|com\.au|com\.br|com\.mx|nl))$/,
      captions: '.atvwebplayersdk-captions-text',
      titleId: () => location.pathname.replace(/\/ref=.*$/, ''),
    },
    {
      id: 'hotstar',
      host: /(^|\.)(hotstar\.com|jiohotstar\.com)$/,
      // The site's class names change; the checks in captionEl() keep these to real subtitles.
      // Tried in this order: the player's subtitle box first, then looser guesses.
      captions: ['.shaka-text-container', '[class*="subtitle" i]', '[class*="caption" i]'],
      generic: true,
      titleId: () => location.pathname,
    },
    {
      id: 'youtube',
      host: /(^|\.)(youtube\.com|youtube-nocookie\.com)$/,
      // YouTube's automatic captions roll in word by word, so we never follow its on-screen
      // text: we read its caption file and show whole lines by the video clock, hiding its own.
      captions: '.ytp-caption-window-container',
      follow: false,
      titleId: () => new URLSearchParams(location.search).get('v') || (location.pathname.match(/\/(?:shorts|embed|live)\/([\w-]+)/) || [])[1],
    },
    {
      // Any other site with a video: subtitle files its player downloads, the browser's own
      // subtitle tracks, or the subtitle text it shows on the page.
      id: 'web',
      host: /./,
      captions: [
        '.shaka-text-container', '.vjs-text-track-display', '.jw-captions', '.plyr__captions',
        '.bmpui-ui-subtitle-overlay', '.dplayer-subtitle', '.art-subtitle',
        '[class*="subtitle" i]', '[class*="caption" i]',
      ],
      generic: true,
      titleId: () => location.origin + location.pathname,
    },
  ];
  const site = SITES.find((s) => s.host.test(location.hostname));
  if (!site || location.protocol === 'chrome-extension:') return;

  const S = { enabled: true, lang: 'ta', showOriginal: false, spoken: true, source: 'auto' };
  const log = (...a) => console.log('[Hushtype]', ...a);
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  // After the extension is reloaded or updated, this old copy in an open tab can no longer talk
  // to Chrome: stop quietly (reloading the tab starts the new copy).
  const alive = () => { try { return !!chrome.runtime.id; } catch (e) { return false; } };
  const send = (m) => new Promise((r) => {
    if (!alive()) return r({ ok: false, error: 'extension reloaded: reload this tab' });
    try {
      chrome.runtime.sendMessage(m, (x) => r(x || { ok: false, error: chrome.runtime.lastError && chrome.runtime.lastError.message }));
    } catch (e) {
      r({ ok: false, error: String(e.message || e) });
    }
  });
  const langName = (c) => (HT_LANGUAGES.find(([k]) => k === c) || [c, c])[1];
  const titleId = () => site.titleId() || '';
  const stripTags = (s) => s.replace(/<[^>]*>/g, '').trim();

  // ---------- what we know about each title ----------

  const tracksBy = new Map(); // title → subtitle tracks the site listed
  const filesBy = new Map(); // title → cues from subtitle files seen, merged, in time order
  // The title on screen: its lines (cues), translations, and where they came from.
  let T = null;
  let checking = false;

  function video() {
    let best = null, area = 0;
    for (const v of document.querySelectorAll('video')) {
      const r = v.getBoundingClientRect();
      const a = r.width * r.height;
      if (v.readyState > 0 && r.width >= 200 && r.height >= 112 && a > area) { best = v; area = a; }
    }
    return best;
  }

  chrome.storage.onChanged.addListener((ch, area) => {
    if (area !== 'sync') return;
    for (const k in ch) S[k] = ch[k].newValue;
    check();
  });

  window.addEventListener('message', (e) => {
    if (e.source !== window || !e.data) return;
    if (e.data.hushtype === 'subfile') return gotFile(e.data.text, 'page');
    if (e.data.hushtype !== 'tracks') return;
    // Netflix names the title; on other sites the list belongs to what's on screen now.
    const id = (site.id === 'netflix' && e.data.movieId) || titleId();
    if (!id) return;
    tracksBy.set(id, e.data.tracks);
    log('subtitle tracks for', id + ':', e.data.tracks.map((t) => t.language + '/' + t.kind + (t.forced ? '/forced' : '')).join(', '));
    if (T && T.id === id) T.tracksUsed = false;
    check();
  });
  chrome.runtime.onMessage.addListener((m) => {
    if (m && m.type === 'subfile') gotFile(m.text, 'network');
  });

  // A subtitle file the player downloaded (the track chosen in the site's own menu). Long titles
  // come in pieces; each piece is added to what we have.
  const cueKey = (c) => c.start.toFixed(2) + '|' + c.text;
  function gotFile(text, how) {
    const id = titleId();
    if (!id) return;
    const cues = htParse(text);
    if (!cues.length) return;
    // A whole caption file (YouTube) replaces what we had (e.g. the viewer picked another track);
    // pieces of one (Netflix) are added together.
    const have = text.trimStart().startsWith('{') ? [] : filesBy.get(id) || [];
    const known = new Set(have.map(cueKey));
    const add = cues.filter((c) => !known.has(cueKey(c)));
    if (!add.length && have.length) return;
    const all = have.concat(add).sort((a, b) => a.start - b.start);
    filesBy.set(id, all);
    log(`subtitle piece seen (${how}): ${cues.length} lines, ${Math.round(cues[0].start)}s–${Math.round(cues[cues.length - 1].end)}s; ${all.length} lines in all`);
    if (T && T.id === id && !T.fromTracks) setCues(T, all, false);
  }

  function setCues(t, cues, native) {
    t.cues = cues;
    t.segs = cues.map((c) => htSegments(c.text));
    t.native = native;
  }

  function chooseTrack(tracks, lang) {
    const usable = tracks.filter((t) => !t.forced);
    const is = (t, l) => (t.language || '').toLowerCase().split('-')[0] === l;
    const best = (l) => usable.find((t) => is(t, l) && t.kind === 'subtitles') || usable.find((t) => is(t, l));
    const native = best(lang);
    if (native) return { track: native, native: true };
    return { track: best('en') || usable[0], native: false };
  }

  async function download(track) {
    const formats = Object.keys(track.urls).sort((a, b) => (b.includes('webvtt') ? 1 : 0) - (a.includes('webvtt') ? 1 : 0));
    let last = 'no subtitle file';
    for (const f of formats) {
      for (const url of track.urls[f]) {
        const r = await send({ type: 'fetch', url });
        if (r.ok) return r.text;
        last = r.error;
      }
    }
    throw new Error(last);
  }

  // Translations are kept per title, language and style (sentence → translation), so rewatching,
  // seeking back or reloading is instant.
  const cacheKey = (t) => 'ht3:' + site.id + ':' + t.id + ':' + t.lang + ':' + t.style;
  let saveTimer = 0;
  function saveCache(t) {
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => alive() && chrome.storage.local.set({ [cacheKey(t)]: { trans: t.trans, at: Date.now() } }).catch(() => {}), 2000);
  }

  // Called often: notices a new title or setting, and loads the title's lines when they appear.
  async function check() {
    if (checking) return;
    checking = true;
    try {
      const id = titleId();
      // Nothing to do until something plays (Prime's player lives on Amazon shop pages).
      if (!S.enabled || !id || (!video() && !tracksBy.get(id))) { T = null; return; }
      const style = S.spoken ? 'spoken' : 'formal';
      if (!T || T.id !== id || T.lang !== S.lang || T.style !== style) {
        const t = { id, lang: S.lang, style, trans: {}, cues: [], segs: [], native: false, fromTracks: false, tracksUsed: false };
        const k = cacheKey(t);
        const v = await chrome.storage.local.get(k).then((r) => r[k], () => null);
        t.trans = (v && v.trans) || {};
        T = t;
        log(`${site.id}: ${langName(t.lang)} (${style}); ${Object.keys(t.trans).length} sentences already translated`);
      }
      const t = T;
      const tracks = tracksBy.get(id);
      if (tracks && !t.tracksUsed) {
        t.tracksUsed = true;
        const { track, native } = chooseTrack(tracks, t.lang);
        if (track) {
          try {
            const cues = htParse(await download(track));
            if (cues.length && T === t) {
              t.fromTracks = true;
              setCues(t, cues, native);
              log(`${cues.length} lines from the ${track.language} track${native ? ', shown as they are' : ''}`);
              chip(native ? `Hushtype · ${langName(t.lang)} subtitles` : `Hushtype · ${langName(t.lang)} · translating ahead`, 4000);
            }
          } catch (e) {
            log('subtitle track download failed:', e.message);
          }
        }
      }
      if (!t.fromTracks) {
        const f = filesBy.get(id);
        if (f && f !== t.cues) setCues(t, f, false);
      }
      textTrackCues(t);
      captionsOn(t);
    } finally {
      checking = false;
    }
  }
  // YouTube only sends its captions while CC is on: switch it on (once per video), and since we
  // hide YouTube's own captions, the viewer sees only ours.
  function captionsOn(t) {
    if (site.id !== 'youtube' || t.cues.length || t.ccClicked || !video()) return;
    const b = document.querySelector('.ytp-subtitles-button');
    if (!b || b.style.display === 'none') return;
    t.ccClicked = true;
    if (b.getAttribute('aria-pressed') === 'false') {
      b.click();
      log('turned on YouTube captions');
    }
  }
  setInterval(() => alive() && check().catch((e) => log('check:', e.message)), 1000);

  // The player's own text tracks, when it uses them: all their lines, with exact times.
  function textTrackCues(t) {
    const v = video();
    if (!v || t.fromTracks) return;
    for (const tt of v.textTracks || []) {
      if (tt.mode === 'disabled' || !tt.cues || tt.cues.length <= t.cues.length) continue;
      const cues = Array.from(tt.cues)
        .map((c) => ({ start: c.startTime, end: c.endTime, text: stripTags(c.text || '') }))
        .filter((c) => c.text)
        .sort((a, b) => a.start - b.start);
      setCues(t, cues, false);
      log(`${cues.length} lines from the player's text track`);
    }
  }

  // ---------- translating ----------

  const BATCH = 3;
  const urgent = []; // sentences on screen now without a translation
  function translated(t, segs) {
    if (t.native) return segs.join('\n');
    const out = segs.map((x) => t.trans[x]);
    if (out.every((x) => x !== undefined)) return out.join('\n');
    for (const x of segs) if (t.trans[x] === undefined && !urgent.includes(x)) urgent.push(x);
    return null;
  }

  // Progress in the console every 15 s: how far ahead translation is.
  let reported = 0;
  function report(t, now) {
    if (performance.now() - reported < 15000) return;
    reported = performance.now();
    let ahead = now;
    for (let i = htNextCue(t.cues, now); i < t.cues.length; i++) {
      if (t.segs[i].some((x) => t.trans[x] === undefined)) break;
      ahead = t.cues[i].end;
    }
    log(`translated ${Object.keys(t.trans).length} sentences; ready up to ${Math.round(ahead - now)}s ahead of the video (${t.cues.length} lines known)`);
  }

  let pumping = false;
  async function pump() {
    if (pumping) return;
    pumping = true;
    try {
      while (T && !T.native) {
        const t = T;
        const v = video();
        const now = v ? v.currentTime : 0;
        // First what's on screen, then the next lines from here (small batch when one is due
        // soon, so it's ready in time; bigger once we're ahead).
        const want = urgent.splice(0).filter((x) => t.trans[x] === undefined);
        let firstAt = null;
        for (let i = htNextCue(t.cues, now); i < t.cues.length; i++) {
          if (t.cues[i].start - now > 1800) break; // 30 minutes ahead is plenty
          const todo = t.segs[i].filter((x) => t.trans[x] === undefined && !want.includes(x));
          if (!todo.length) continue;
          if (firstAt === null) firstAt = t.cues[i].start;
          // Small batches (each line takes the app about a second), so a line that appears on
          // screen untranslated never waits long behind work for later in the film.
          if (want.length && want.length + todo.length > BATCH) break;
          want.push(...todo);
        }
        if (!want.length) break;
        const batch = want.slice(0, BATCH);
        // Lines left over go first next time if they're on screen.
        for (const x of want.slice(BATCH)) if (!urgent.includes(x)) urgent.push(x);
        const r = await send({ type: 'translate', to: t.lang, style: t.style, lines: batch });
        if (!r.ok) {
          chip('Hushtype app isn\'t running. Open Hushtype to translate subtitles.', 6000, true);
          await sleep(5000);
          continue;
        }
        if (r.status === 202) {
          const b = r.body || {};
          chip(b.translator === 'downloading' ? `Hushtype is downloading the translator (one time)… ${b.pct || 0}%` : 'Hushtype is getting the translator ready (the very first time takes about a minute)…', 3000);
          await sleep(1500);
          continue;
        }
        if (r.status !== 200) {
          chip('Hushtype: ' + ((r.body && r.body.error) || 'error ' + r.status), 10000, true);
          await sleep(15000);
          continue;
        }
        batch.forEach((x, k) => (t.trans[x] = r.body.lines[k] || ''));
        saveCache(t);
        report(t, now);
      }
    } finally {
      pumping = false;
    }
  }
  setInterval(() => alive() && pump().catch((e) => log('translate:', e.message)), 500);

  // ---------- the site's own subtitles ----------

  const hidden = new Set(); // site subtitle elements we've made invisible
  // Subtitle text has words: a clock ("2:29:28"), a counter or a title card isn't a subtitle.
  const hasWords = (s) => /\p{L}{2}/u.test(s) && !/^[\d:.\s\/-]+$/.test(s);
  let lastPick = '';
  function captionEl(v) {
    const vr = v.getBoundingClientRect();
    const sels = Array.isArray(site.captions) ? site.captions : [site.captions];
    for (const [k, sel] of sels.entries()) {
      for (const el of document.querySelectorAll(sel)) {
        if (overlay && overlay.contains(el)) continue;
        if (site.generic) {
          const r = el.getBoundingClientRect();
          if (!r.width || r.top < vr.top + vr.height * 0.3 || r.bottom > vr.bottom + 4) continue; // lower part of the video only
          if (el.querySelector('button,input,a,[role=button],[role=menu],[role=menuitem],[role=slider],progress')) continue; // controls, not subtitles
          if (el.closest('button,[role=button],[role=slider],[role=toolbar]')) continue;
          if (el.querySelector(sel)) continue; // the innermost match
          // Only the player's own subtitle box may be empty (between lines); a loose guess must
          // be showing words right now.
          if (k > 0 && !hasWords(el.innerText || '')) continue;
        }
        const pick = el.tagName.toLowerCase() + '.' + String(el.className || '').trim().split(/\s+/).join('.');
        if (pick !== lastPick) { lastPick = pick; log('following the site\'s subtitles in', pick); }
        return el;
      }
    }
    return null;
  }
  // Text the site is showing right now ('' for none), or null if it isn't showing subtitles at all.
  function siteText(v) {
    if (site.follow === false) {
      // Hide the site's own captions once we have the lines to show instead.
      if (S.enabled && T && T.cues.length) {
        for (const el of document.querySelectorAll(site.captions)) {
          el.style.setProperty('opacity', '0', 'important');
          hidden.add(el);
        }
      }
      return null;
    }
    const el = captionEl(v);
    if (el) {
      if (S.enabled) {
        el.style.setProperty('opacity', '0', 'important');
        hidden.add(el);
      }
      const text = el.innerText.trim();
      if (text.length < 400) return text;
    }
    for (const tt of v.textTracks || []) {
      if (tt.mode === 'showing' && tt.activeCues) {
        return Array.from(tt.activeCues).map((c) => stripTags(c.text || '')).join('\n');
      }
    }
    return el ? '' : null;
  }
  function unhide() {
    for (const el of hidden) el.style.removeProperty('opacity');
    hidden.clear();
  }

  // ---------- listening (videos without subtitles) ----------
  // The Hushtype app listens to what the computer plays and sends back what is said, translated,
  // as it is said: a quick draft first, then the finished line.

  const L = { since: 0, text: '', kind: '', at: 0, state: '', key: '' };
  let listenWanted = 0, listening = false;
  async function listenLoop() {
    if (listening) return;
    listening = true;
    try {
      while (alive() && T && performance.now() - listenWanted < 1200) {
        const t = T;
        const key = t.lang + '|' + t.style;
        if (L.key !== key) Object.assign(L, { since: 0, text: '', state: '', key });
        const r = await send({ type: 'listen', to: t.lang, style: t.style, since: L.since });
        if (!r.ok) {
          chip('Hushtype app isn\'t running. Open Hushtype to get subtitles.', 6000, true);
          await sleep(3000);
          continue;
        }
        const b = r.body || {};
        if (r.status !== 200) {
          chip('Hushtype: ' + (b.error || 'error ' + r.status), 8000, true);
          await sleep(5000);
          continue;
        }
        if (b.next < L.since) { L.since = 0; continue; } // the app started listening afresh
        for (const e of b.events || []) {
          if (e.id < L.since) continue;
          Object.assign(L, { text: e.text, kind: e.kind, at: performance.now() });
        }
        L.since = b.next;
        if (b.state !== L.state) {
          L.state = b.state;
          if (b.state === 'listening') chip(`Hushtype · listening · ${langName(t.lang)}`, 3000);
          else if (b.state === 'error') chip('Hushtype: ' + b.error, 10000, true);
        }
        if (b.state === 'starting' && b.status) chip('Hushtype: ' + b.status, 2000);
        await sleep(250);
      }
    } finally {
      listening = false;
    }
  }
  setInterval(() => alive() && listenLoop().catch((e) => log('listen:', e.message)), 300);

  function showHeard() {
    const hold = L.kind === 'line' ? Math.min(7000, 2000 + 60 * L.text.length) : 5000;
    if (!L.text || performance.now() - L.at > hold) return show('', false, '');
    return show(L.text, false, '');
  }

  // ---------- drawing ----------

  let overlay, lineEl, origEl, chipEl, cueStyle;
  let chipTimer = 0, watchSince = 0, lastPlaying = 0;

  function ensureOverlay() {
    if (!overlay) {
      overlay = document.createElement('div');
      overlay.id = 'hushtype-subs';
      overlay.innerHTML = '<div class="ht-chip"></div><div class="ht-line"></div><div class="ht-orig"></div>';
      const st = document.createElement('style');
      st.textContent = `
#hushtype-subs{position:fixed;z-index:2147483647;pointer-events:none;text-align:center;font-family:-apple-system,"Segoe UI",Roboto,"Noto Sans","Noto Sans Tamil","Nirmala UI",sans-serif}
#hushtype-subs .ht-line{display:inline-block;white-space:pre-line;color:#fff;line-height:1.35;font-weight:500;text-shadow:0 0 4px #000,0 0 2px #000,1px 1px 3px #000}
#hushtype-subs .ht-line.ht-pending{opacity:.6;font-style:italic}
#hushtype-subs .ht-orig{white-space:pre-line;color:#ddd;margin-top:.3em;text-shadow:0 0 3px #000,1px 1px 2px #000}
#hushtype-subs .ht-chip{display:none;margin:0 auto 1em;width:max-content;max-width:90%;padding:.4em .9em;border-radius:999px;background:rgba(20,20,20,.85);color:#fff;font-size:14px}
#hushtype-subs .ht-chip.ht-err{background:rgba(150,30,30,.9)}`;
      overlay.appendChild(st);
      [chipEl, lineEl, origEl] = overlay.querySelectorAll('.ht-chip,.ht-line,.ht-orig');
      cueStyle = document.createElement('style');
      // Players that draw subtitles with the browser's text tracks: hide those while we show ours.
      cueStyle.textContent = 'video::cue{color:transparent!important;background:transparent!important;text-shadow:none!important}';
      cueStyle.disabled = true;
      document.documentElement.appendChild(cueStyle);
    }
    const parent = document.fullscreenElement || document.body;
    if (parent && overlay.parentNode !== parent) parent.appendChild(overlay);
  }

  function chip(text, ms, error) {
    if (!chipEl) return;
    chipEl.textContent = text;
    chipEl.classList.toggle('ht-err', !!error);
    chipEl.style.display = 'block';
    clearTimeout(chipTimer);
    chipTimer = setTimeout(() => (chipEl.style.display = 'none'), ms);
  }

  const set = (el, text) => { if (el.textContent !== text) el.textContent = text; };
  function show(text, pending, original) {
    lineEl.classList.toggle('ht-pending', !!pending);
    set(lineEl, text);
    set(origEl, original);
  }

  function frame() {
    requestAnimationFrame(frame);
    if (!document.body) return;
    ensureOverlay();
    const v = video();
    const on = S.enabled && !!v && !!titleId() && !!T;
    overlay.style.display = on ? '' : 'none';
    if (!on) {
      watchSince = 0;
      unhide();
      cueStyle.disabled = true;
      return;
    }
    // Sit over the bottom of the video, sized to it (works in a page and full screen).
    const r = v.getBoundingClientRect();
    overlay.style.left = r.left + r.width * 0.05 + 'px';
    overlay.style.width = r.width * 0.9 + 'px';
    overlay.style.bottom = Math.max(0, innerHeight - r.bottom) + r.height * 0.09 + 'px';
    const size = Math.max(16, Math.min(52, r.width * 0.024));
    lineEl.style.fontSize = size + 'px';
    origEl.style.fontSize = size * 0.6 + 'px';
    if (!watchSince) watchSince = performance.now();
    const t = T;

    cueStyle.disabled = false;
    const live = siteText(v); // also hides the site's own subtitles

    // No subtitles to read (or the viewer asked): listen to the video instead. Kept on through
    // short pauses so it doesn't start again each time.
    if (!v.paused && !v.ended) lastPlaying = performance.now();
    const subs = t.native || t.cues.length > 0 || (live && hasWords(live));
    const recent = performance.now() - lastPlaying < 20000;
    if (recent && (S.source === 'listen' ? !t.native : !subs && performance.now() - watchSince > 1500)) {
      listenWanted = performance.now();
      return showHeard();
    }
    if (!t.native) {
      // 1. Following the site's own subtitles.
      if (live && hasWords(live)) {
        const segs = htSegments(live);
        if (!segs.length) return show('', false, '');
        const out = translated(t, segs);
        const original = segs.join('\n');
        return show(out === null ? original : out, out === null, S.showOriginal && out !== null ? original : '');
      }
      if (live === '' && site.generic) return show('', false, ''); // site subtitles on, between lines
    }

    // 2. By the clock.
    if (!t.cues.length) return show('', false, '');
    const i = htCueAt(t.cues, v.currentTime);
    if (i < 0) return show('', false, '');
    const original = t.segs[i].join('\n');
    const out = translated(t, t.segs[i]);
    show(out === null ? original : out, out === null, S.showOriginal && out !== null && !t.native ? original : '');
  }
  requestAnimationFrame(frame);
  chrome.storage.sync.get(S, (v) => { Object.assign(S, v); check(); });
})();
