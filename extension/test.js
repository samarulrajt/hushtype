// Tests for subtitle parsing: `node extension/test.js`
const assert = require('assert');
const h = require('./subtitles.js');

const vtt = `WEBVTT

NOTE Netflix style

1
00:00:23.000 --> 00:00:24.500 position:50.00%,middle align:middle size:80.00% line:84.67%
<c.bg_transparent>You're a jerk, Thom.</c>

2
00:00:25.000 --> 00:00:27.000
- [door slams]
- Look Celia, we have to

3
00:01:01.000 --> 00:01:03.000
CELIA: This is pretty &amp; freaky.

4
00:01:04.000 --> 00:01:05.000
♪ la la la ♪
`;
const c = h.htParse(vtt);
assert.strictEqual(c.length, 4);
assert.deepStrictEqual(c[0], { start: 23, end: 24.5, text: "You're a jerk, Thom." });
assert.deepStrictEqual(h.htSegments(c[1].text), ['- Look Celia, we have to']);
assert.deepStrictEqual(h.htSegments(c[2].text), ['This is pretty & freaky.']);
assert.deepStrictEqual(h.htSegments(c[3].text), []);
assert.deepStrictEqual(h.htSegments('you have your robotics, and I\njust want to be awesome'), ['you have your robotics, and I just want to be awesome']);
assert.deepStrictEqual(h.htSegments('- Hi.\n- Hello there.'), ['- Hi.', '- Hello there.']);

const ttml = `<?xml version="1.0" encoding="utf-8"?>
<tt xmlns="http://www.w3.org/ns/ttml" ttp:tickRate="10000000"><body><div>
<p begin="230000000t" end="245000000t" region="r1">You're a jerk,<br/>Thom.</p>
<p begin="250000000t" end="270000000t"><span style="s1">Look Celia</span></p>
</div></body></tt>`;
const t = h.htParse(ttml);
assert.deepStrictEqual(t[0], { start: 23, end: 24.5, text: "You're a jerk,\nThom." });
assert.strictEqual(t[1].text, 'Look Celia');
assert.strictEqual(h.htTime('01:02:03.500'), 3723.5);

assert.strictEqual(h.htCueAt(c, 23.5), 0);
assert.strictEqual(h.htCueAt(c, 24.7), -1);
assert.strictEqual(h.htCueAt(c, 26), 1);
assert.strictEqual(h.htNextCue(c, 24.7), 1);
assert.strictEqual(h.htNextCue(c, 0), 0);
assert.strictEqual(h.htNextCue(c, 999), 4);

const srt = h.htParse('1\n00:00:01,500 --> 00:00:03,000\nHi there.\n\n2\n00:00:04,000 --> 00:00:05,000\nBye.\n');
assert.deepStrictEqual(srt[0], { start: 1.5, end: 3, text: 'Hi there.' });
assert.strictEqual(srt.length, 2);

// YouTube: written captions (whole lines) and automatic captions (word by word).
const yt = h.htParse(JSON.stringify({ events: [
  { tStartMs: 0, dDurationMs: 5000, id: 1, wWinId: 1 },
  { tStartMs: 1000, dDurationMs: 2000, segs: [{ utf8: 'Hello there.' }] },
  { tStartMs: 3500, dDurationMs: 1500, segs: [{ utf8: 'How are ' }, { utf8: 'you?' }] },
] }));
assert.deepStrictEqual(yt, [{ start: 1, end: 3, text: 'Hello there.' }, { start: 3.5, end: 5, text: 'How are you?' }]);
const asr = h.htParse(JSON.stringify({ events: [
  { tStartMs: 1000, dDurationMs: 3000, wWinId: 1, segs: [{ utf8: 'so' }, { utf8: ' today', tOffsetMs: 300 }, { utf8: ' we', tOffsetMs: 600 }, { utf8: ' cook', tOffsetMs: 900 }] },
  { tStartMs: 2500, aAppend: 1, wWinId: 1, segs: [{ utf8: '\n' }] },
  { tStartMs: 5000, dDurationMs: 2000, wWinId: 1, segs: [{ utf8: 'rice' }, { utf8: ' first', tOffsetMs: 400 }] },
] }));
assert.deepStrictEqual(asr.map((x) => x.text), ['so today we cook', 'rice first']);
assert.strictEqual(asr[0].start, 1);
assert.ok(asr[0].end <= 5 && asr[1].start === 5);
console.log('extension tests passed');
