// Shows Netflix subtitles in the viewer's language, exactly on time.
//
// inject.js reports the subtitle tracks of the title being played. We download one (the
// viewer's language if Netflix has it, otherwise English), have the Hushtype app translate
// the lines ahead of the playback position, and draw the line for the current moment over
// the video on every frame.
(() => {
  const S = { enabled: true, lang: 'ta', showOriginal: false, spoken: true };
  const tracksByMovie = new Map();
  let job = null; // the title being shown: cues, their translations, ...
  let loadingKey = null;
  let overlay, lineEl, origEl, chipEl, hideStyle;
  let chipTimer = 0;
  let watchSince = 0;
  let missingWarned = false;
  let gapLogged = 0;

  const log = (...a) => console.log('[Hushtype]', ...a);
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const send = (m) => new Promise((r) => chrome.runtime.sendMessage(m, (x) => r(x || { ok: false, error: chrome.runtime.lastError && chrome.runtime.lastError.message })));
  const langName = (c) => (HT_LANGUAGES.find(([k]) => k === c) || [c, c])[1];
  const movieId = () => (location.pathname.match(/\/watch\/(\d+)/) || [])[1];
  const video = () => document.querySelector('video');

  chrome.storage.sync.get(S, (v) => { Object.assign(S, v); refresh(); });
  chrome.storage.onChanged.addListener((ch, area) => {
    if (area !== 'sync') return;
    for (const k in ch) S[k] = ch[k].newValue;
    refresh();
  });

  window.addEventListener('message', (e) => {
    if (e.source !== window || !e.data) return;
    if (e.data.hushtype === 'subfile') return gotFile(e.data.text, 'page');
    if (e.data.hushtype !== 'tracks') return;
    const id = e.data.movieId || movieId();
    if (!id) return;
    tracksByMovie.set(id, e.data.tracks);
    log('subtitle tracks for', id + ':', e.data.tracks.map((t) => t.language + '/' + t.kind + (t.forced ? '/forced' : '')).join(', '));
    refresh();
  });
  chrome.runtime.onMessage.addListener((m) => {
    if (m && m.type === 'subfile') gotFile(m.text, 'network');
  });

  // Subtitle files the Netflix player downloads (the track chosen in Netflix's own menu), used
  // when we couldn't see the track list. Long titles come in pieces of a few minutes each:
  // every piece is added to what we have, so earlier parts keep working.
  const files = new Map(); // movie id → all cues seen so far, in time order
  const cueKey = (c) => c.start.toFixed(2) + '|' + c.text;
  function gotFile(text, how) {
    const id = movieId();
    if (!id) return;
    const cues = htParse(text);
    if (!cues.length) return;
    const have = files.get(id) || [];
    const known = new Set(have.map(cueKey));
    const add = cues.filter((c) => !known.has(cueKey(c)));
    if (!add.length) return;
    const all = have.concat(add).sort((a, b) => a.start - b.start);
    files.set(id, all);
    log(`subtitle piece seen (${how}): ${cues.length} lines, ${Math.round(cues[0].start)}s–${Math.round(cues[cues.length - 1].end)}s; ${all.length} lines in all`);
    if (tracksByMovie.get(id)) return;
    if (job && job.movieId === id && job.fromFile) setCues(job, all);
    else refresh();
  }

  function setCues(j, cues) {
    j.cues = cues;
    j.segs = cues.map((c) => htSegments(c.text));
  }

  // The line to show for cue i: translated text, '' for nothing, or null if not translated yet.
  function lineFor(j, i) {
    const segs = j.segs[i];
    if (!segs.length) return '';
    if (j.native) return segs.join('\n');
    const t = segs.map((x) => j.trans[x]);
    return t.every((x) => x !== undefined) ? t.join('\n') : null;
  }

  // ---------- choosing and loading a title's subtitles ----------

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

  // Translations are kept per title and language (sentence → translation), so rewatching,
  // seeking back or reloading is instant.
  const cacheKey = (j) => 'ht2:' + j.movieId + ':' + j.lang + ':' + j.style;
  async function loadCache(j) {
    const k = cacheKey(j);
    const v = (await chrome.storage.local.get(k))[k];
    j.trans = (v && v.trans) || {};
  }
  let saveTimer = 0;
  function saveCache(j) {
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => chrome.storage.local.set({ [cacheKey(j)]: { trans: j.trans, at: Date.now() } }), 2000);
  }

  function stop() {
    job = null;
    if (hideStyle) hideStyle.disabled = true;
  }

  async function refresh() {
    const id = movieId();
    if (!S.enabled || !id) return stop();
    const tracks = tracksByMovie.get(id);
    const file = files.get(id);
    const style = S.spoken ? 'spoken' : 'formal';
    const key = id + ':' + S.lang + ':' + style + (tracks ? ':tracks' : ':file');
    if ((job && job.key === key) || loadingKey === key) return;
    if (!tracks && !file) return stop();
    loadingKey = key;
    stop();
    try {
      let track = { language: 'file' }, native = false, cues;
      if (tracks) {
        ({ track, native } = chooseTrack(tracks, S.lang));
        if (!track) throw new Error('this title has no subtitles to translate.');
        cues = htParse(await download(track));
      } else {
        cues = file;
      }
      if (!cues.length) throw new Error('could not read this title\'s subtitles.');
      const j = { key, movieId: id, lang: S.lang, style, fromFile: !tracks, native, trans: {} };
      setCues(j, cues);
      if (!native) await loadCache(j);
      if (loadingKey !== key || movieId() !== id) return;
      if (j.fromFile) setCues(j, files.get(id) || j.cues); // pieces that arrived meanwhile
      job = j;
      log(`${j.cues.length} lines from ${tracks ? 'the ' + track.language + ' track' : 'Netflix\'s subtitle files'}; ${native ? 'shown as they are' : `${Object.keys(j.trans).length} sentences already translated into ${S.lang}`}`);
      chip(native ? `Hushtype · ${langName(S.lang)} subtitles` : `Hushtype · ${langName(S.lang)} · translating ahead of the film`, 4000);
      pump();
    } catch (e) {
      chip('Hushtype: ' + e.message, 8000, true);
    } finally {
      if (loadingKey === key) loadingKey = null;
    }
  }

  // ---------- translating ahead of playback ----------

  let pumping = false;
  async function pump() {
    if (pumping) return;
    pumping = true;
    try {
      while (job && !job.native) {
        const j = job;
        const v = video();
        const t = v ? v.currentTime : 0;
        // The next untranslated lines from here. Small batch when one is due soon, so it's ready
        // in time; bigger batches once we're ahead.
        const want = [];
        let firstAt = null;
        for (let i = htNextCue(j.cues, t); i < j.cues.length; i++) {
          if (j.cues[i].start - t > 1800) break; // 30 minutes ahead is plenty
          const todo = j.segs[i].filter((x) => j.trans[x] === undefined && !want.includes(x));
          if (!todo.length) continue;
          if (firstAt === null) firstAt = j.cues[i].start;
          const limit = firstAt - t < 15 ? 3 : 10;
          if (want.length && want.length + todo.length > limit) break;
          want.push(...todo);
        }
        if (!want.length) break;
        const r = await send({ type: 'translate', to: j.lang, style: j.style, lines: want.slice(0, 20) });
        if (job !== j) continue;
        if (!r.ok) {
          chip('Hushtype app isn\'t running. Open Hushtype to translate subtitles.', 6000, true);
          await sleep(5000);
          continue;
        }
        if (r.status === 202) {
          const b = r.body || {};
          chip(b.translator === 'downloading' ? `Hushtype is downloading the translator (one time)… ${b.pct || 0}%` : 'Hushtype is loading the translator…', 3000);
          await sleep(1500);
          continue;
        }
        if (r.status !== 200) {
          chip('Hushtype: ' + ((r.body && r.body.error) || 'error ' + r.status), 10000, true);
          await sleep(15000);
          continue;
        }
        want.slice(0, 20).forEach((x, k) => (j.trans[x] = r.body.lines[k] || ''));
        saveCache(j);
      }
    } finally {
      pumping = false;
    }
  }
  setInterval(pump, 1000);
  // Netflix changes title without reloading the page.
  setInterval(refresh, 1000);

  // ---------- drawing ----------

  function ensureOverlay() {
    if (!overlay) {
      overlay = document.createElement('div');
      overlay.id = 'hushtype-subs';
      overlay.innerHTML = '<div class="ht-chip"></div><div class="ht-line"></div><div class="ht-orig"></div>';
      const st = document.createElement('style');
      st.textContent = `
#hushtype-subs{position:fixed;left:5%;right:5%;bottom:9vh;z-index:2147483647;pointer-events:none;text-align:center;font-family:-apple-system,"Segoe UI",Roboto,"Noto Sans","Noto Sans Tamil","Nirmala UI",sans-serif}
#hushtype-subs .ht-line{display:inline-block;white-space:pre-line;color:#fff;font-size:clamp(18px,2.4vw,52px);line-height:1.35;font-weight:500;text-shadow:0 0 4px #000,0 0 2px #000,1px 1px 3px #000}
#hushtype-subs .ht-line.ht-pending{opacity:.6;font-style:italic}
#hushtype-subs .ht-orig{white-space:pre-line;color:#ddd;font-size:clamp(13px,1.4vw,28px);margin-top:.3em;text-shadow:0 0 3px #000,1px 1px 2px #000}
#hushtype-subs .ht-chip{display:none;margin:0 auto 1em;width:max-content;max-width:90%;padding:.4em .9em;border-radius:999px;background:rgba(20,20,20,.85);color:#fff;font-size:14px}
#hushtype-subs .ht-chip.ht-err{background:rgba(150,30,30,.9)}`;
      overlay.appendChild(st);
      [chipEl, lineEl, origEl] = overlay.querySelectorAll('.ht-chip,.ht-line,.ht-orig');
      hideStyle = document.createElement('style');
      // While we show subtitles, hide Netflix's own so they don't overlap.
      hideStyle.textContent = '.player-timedtext{visibility:hidden!important}';
      hideStyle.disabled = true;
      document.documentElement.appendChild(hideStyle);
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

  function set(el, text) {
    if (el.textContent !== text) el.textContent = text;
  }

  function frame() {
    requestAnimationFrame(frame);
    if (!document.body) return;
    ensureOverlay();
    const v = video();
    const watching = !!movieId() && !!v;
    overlay.style.display = watching && S.enabled ? '' : 'none';
    if (!watching) { watchSince = 0; missingWarned = false; return; }
    if (!watchSince) watchSince = performance.now();
    if (!job) {
      set(lineEl, ''); set(origEl, '');
      if (S.enabled && !missingWarned && performance.now() - watchSince > 12000 && !tracksByMovie.get(movieId()) && !files.get(movieId())) {
        missingWarned = true;
        chip('Hushtype: turn on English subtitles in Netflix\'s player (the speech-bubble icon). Hushtype will show them in ' + langName(S.lang) + ' instead.', 15000, true);
      }
      return;
    }
    hideStyle.disabled = false;
    const i = htCueAt(job.cues, v.currentTime);
    if (i < 0) {
      set(lineEl, ''); set(origEl, '');
      const c = job.cues, t = v.currentTime;
      if (!v.paused && (t < c[0].start - 60 || t > c[c.length - 1].end + 60) && performance.now() - gapLogged > 30000) {
        gapLogged = performance.now();
        log(`no subtitles loaded for ${Math.round(t)}s yet (have ${Math.round(c[0].start)}s–${Math.round(c[c.length - 1].end)}s)`);
      }
      return;
    }
    const original = job.segs[i].join('\n');
    const out = lineFor(job, i);
    lineEl.classList.toggle('ht-pending', out === null);
    set(lineEl, out === null ? original : out); // not translated yet: show the original meanwhile
    set(origEl, S.showOriginal && out !== null && !job.native ? original : '');
  }
  requestAnimationFrame(frame);
})();
