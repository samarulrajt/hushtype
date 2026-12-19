// Subtitle file parsing and text helpers, shared by the content script, the popup and the tests.

const HT_LANGUAGES = [
  ['ta', 'Tamil'], ['hi', 'Hindi'], ['te', 'Telugu'], ['ml', 'Malayalam'], ['kn', 'Kannada'],
  ['bn', 'Bengali'], ['mr', 'Marathi'], ['gu', 'Gujarati'], ['pa', 'Punjabi'], ['ur', 'Urdu'],
  ['si', 'Sinhala'], ['en', 'English'], ['es', 'Spanish'], ['fr', 'French'], ['de', 'German'],
  ['it', 'Italian'], ['pt', 'Portuguese'], ['nl', 'Dutch'], ['pl', 'Polish'], ['ru', 'Russian'],
  ['uk', 'Ukrainian'], ['tr', 'Turkish'], ['ar', 'Arabic'], ['fa', 'Persian'], ['zh', 'Chinese'],
  ['ja', 'Japanese'], ['ko', 'Korean'], ['id', 'Indonesian'], ['ms', 'Malay'], ['vi', 'Vietnamese'],
  ['th', 'Thai'],
];

// "00:01:02.345", "01:02.345", "1234567t" (ticks), "12.5s" → seconds.
function htTime(s, tickRate) {
  s = String(s).trim();
  if (s.endsWith('t')) return parseInt(s, 10) / (tickRate || 10000000);
  if (s.endsWith('ms')) return parseFloat(s) / 1000;
  if (s.endsWith('s')) return parseFloat(s);
  const p = s.replace(',', '.').split(':').map(Number);
  return p.reduce((acc, v) => acc * 60 + v, 0);
}

function htDecode(s) {
  return s.replace(/&amp;/g, '&').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;|&apos;/g, "'").replace(/&nbsp;/g, ' ');
}

// WebVTT → [{start, end, text}] (text keeps its line breaks, tags removed).
function htParseVtt(src) {
  const cues = [];
  const blocks = src.replace(/\r/g, '').split(/\n\n+/);
  for (const b of blocks) {
    const lines = b.split('\n');
    const i = lines.findIndex((l) => l.includes('-->'));
    if (i < 0) continue;
    const [a, z] = lines[i].split('-->');
    const text = htDecode(lines.slice(i + 1).join('\n').replace(/<[^>]*>/g, '')).trim();
    if (text) cues.push({ start: htTime(a), end: htTime(z.trim().split(/\s+/)[0]), text });
  }
  return cues;
}

// TTML / DFXP (Netflix's other subtitle format) → [{start, end, text}].
function htParseTtml(src) {
  const rate = (src.match(/tickRate="(\d+)"/) || [])[1];
  const cues = [];
  const re = /<p\b([^>]*)>([\s\S]*?)<\/p>/g;
  let m;
  while ((m = re.exec(src))) {
    const begin = (m[1].match(/\bbegin="([^"]+)"/) || [])[1];
    const end = (m[1].match(/\bend="([^"]+)"/) || [])[1];
    if (!begin || !end) continue;
    const text = htDecode(m[2].replace(/<br\s*\/?>/g, '\n').replace(/<[^>]*>/g, '')).replace(/[ \t]+/g, ' ').trim();
    if (text) cues.push({ start: htTime(begin, rate && +rate), end: htTime(end, rate && +rate), text });
  }
  return cues;
}

// YouTube's caption format ("json3"). Captions people wrote come as whole lines; automatic
// captions come word by word, so those words are grouped into lines at pauses and sentence ends.
function htParseJson3(src) {
  let d;
  try { d = JSON.parse(src); } catch (e) { return []; }
  const events = (d.events || []).filter((e) => Array.isArray(e.segs) && typeof e.tStartMs === 'number');
  const byWord = events.some((e) => e.segs.some((x) => x.tOffsetMs > 0));
  if (!byWord) {
    return events
      .map((e) => ({ start: e.tStartMs / 1000, end: (e.tStartMs + (e.dDurationMs || 2000)) / 1000, text: e.segs.map((x) => x.utf8 || '').join('').trim() }))
      .filter((c) => c.text);
  }
  const words = [];
  for (const e of events) {
    if (e.aAppend) continue; // just a line break
    for (const x of e.segs) {
      const w = (x.utf8 || '').replace(/\s+/g, ' ').trim();
      if (w) words.push({ t: (e.tStartMs + (x.tOffsetMs || 0)) / 1000, w });
    }
  }
  words.sort((a, b) => a.t - b.t);
  const cues = [];
  let cur = null;
  const flush = (next) => {
    if (!cur) return;
    const last = cur.words[cur.words.length - 1];
    let end = Math.max(last.t + 1.2, cur.start + 1.5);
    if (next !== undefined) end = Math.min(end, next);
    cues.push({ start: cur.start, end, text: cur.words.map((x) => x.w).join(' ') });
    cur = null;
  };
  for (const x of words) {
    if (cur) {
      const last = cur.words[cur.words.length - 1];
      const n = cur.words.length;
      if (x.t - last.t > 1.0 || n >= 14 || (n >= 4 && /[.?!]$/.test(last.w))) flush(x.t);
    }
    if (!cur) cur = { start: x.t, words: [] };
    cur.words.push(x);
  }
  flush();
  return cues;
}

function htParse(src) {
  const head = src.trimStart();
  const cues = head.startsWith('{') ? htParseJson3(src) : head.startsWith('WEBVTT') || /^\d+\r?\n[\d:.,]+\s*-->/.test(head) ? htParseVtt(src) : htParseTtml(src);
  return cues.sort((a, b) => a.start - b.start);
}

// Remove things that aren't speech: [door slams], (laughs), ♪ lyrics ♪, "JOHN:" speaker labels.
function htClean(line) {
  return line
    .replace(/\[[^\]]*\]|\([^)]*\)/g, '')
    .replace(/♪[^♪]*♪?/g, '')
    .replace(/^\s*-?\s*[A-Z][A-Z .'-]{1,24}:\s*/, (s) => (s.trim().startsWith('-') ? '- ' : ''))
    .replace(/\s+/g, ' ')
    .trim();
}

// A cue's text → the sentences to translate. Lines are joined (sentences often wrap), except
// lines starting with "-", which are different people talking.
function htSegments(text) {
  const segs = [];
  for (const raw of text.split('\n')) {
    const line = htClean(raw);
    if (!line || line === '-') continue;
    if (line.startsWith('-') || !segs.length) segs.push(line);
    else segs[segs.length - 1] += ' ' + line;
  }
  return segs;
}

// Index of the cue showing at time t (seconds), or -1.
function htCueAt(cues, t) {
  let lo = 0, hi = cues.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (cues[mid].start <= t) lo = mid + 1;
    else hi = mid - 1;
  }
  for (let i = hi; i >= 0 && i > hi - 3; i--) if (cues[i].start <= t && t < cues[i].end) return i;
  return -1;
}

// Index of the first cue that hasn't ended by time t.
function htNextCue(cues, t) {
  let lo = 0, hi = cues.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (cues[mid].end <= t) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

if (typeof module !== 'undefined') module.exports = { HT_LANGUAGES, htTime, htParse, htParseVtt, htParseTtml, htParseJson3, htClean, htSegments, htCueAt, htNextCue };
