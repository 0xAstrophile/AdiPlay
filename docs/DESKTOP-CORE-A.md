# Desktop Core A (v3.2.0-native)

Scope: items 3, 4, 5, 6, 7, 9 of the AdiPlay development list, desktop only.
Base: v3.1.3 (`0xAstrophile/AdiPlay`). The proven layered stream foundation
is unchanged; this work adds to it, it does not replace it.

## 3. Visual parity with v2.9.9

- Palette already matched the v2.9.9 tokens (`--bg #000`, `--main-bg #121212`,
  `--card #181818`, `--card-hover #282828`, accent `#1ed760`, Figtree).
- Panel corner radius now follows the v2.9.9 `--radius-lg: 12px` token
  (sidebar boxes, center panel, now-playing panel, hero, mini player)
  instead of 18–20px.
- Lyrics use the v2.9.9 alpha scale: past 0.72, active 1.0, upcoming 0.38.
- Cards get a hover shadow (`0 6px 24px rgba(0,0,0,.43)`) plus the existing
  lift/press/heart-pop/play-morph animations. Reduced-motion still disables
  all of it.
- Button audit: every interactive element routes through `hit()`/`pill()`/
  `icon_btn()` with a hover label and focus ring; no `todo!`/placeholder
  handlers exist in `src/` (checked by grep). New controls (EQ, podcast,
  local, lyrics romanize/translate, stats period) all perform real actions.

## 4. Fast click + wide prefetch, measured

- Hover prefetch (existing) now tracks warm/inflight state (25 min warm TTL,
  matching the 30 min stream cache) and skips local/podcast tracks.
- Wide prefetch scheduler (`core_a::plan_prefetch`): queue next 5 >
  radio > related > search results > home > favorites > history,
  deduplicated, max 2 starts per 2.5 s cycle, max 3 concurrent.
  Data-saver (Hemat) restricts it to queue-next + hover only.
  Toggle: Settings → "Prefetch luas (klik cepat)".
- CDN warm-up raised from 16 KB to 64 KB (fMP4 init + first segment).
- Measurement: every manual play records click → first-sound latency
  (wall clock, floored by the engine's `first_sound_ms`) into
  `store.click_latency_ms` (last 50). Settings shows last / median / p95.
  This is the honest on-device number; network conditions dominate it.
  Local verification: planner + latency statistics are unit-tested
  (`core_a::tests::prefetch_plan_and_latency`).

## 5. Lyrics translation + romanization

- Romanization is fully offline (`core_a::romanize`): Hangul (Revised
  Romanization, simplified final consonants), kana incl. digraphs/sokuon/
  long vowel, Cyrillic, Greek, Arabic, Hebrew, Armenian, Georgian, and
  Latin diacritic folding. Hanzi/kanji cannot be romanized reliably without
  a dictionary, so those lines are reported as partial and left as-is.
- Translation is opt-in (Lyrics tab → "Terjemahan"): Indonesian or English
  via MyMemory, line-aligned, cached per track+language in the store.
  The UI states that lyric text is sent to that service. Quota/HTTP
  failures surface as a toast, never as fake text.

## 6. EQ + normalization (safe defaults)

- 5-band peaking EQ (60 / 230 / 910 / 3.6k / 14k Hz, ±12 dB, Q=1),
  10 presets + custom sliders, applied live in the audio source
  (`WsolaSource::pull_frame`) before time-stretch, on both crossfade decks.
- Normalization is ON by default and conservative: slow RMS tracker,
  target ≈ −15 dBFS RMS, boost capped at +4 dB, cut capped at −8 dB,
  automatic preamp compensation for EQ boosts, and a soft-knee limiter
  with a hard 0.89 ceiling. Flat EQ + normalization off is transparent
  (unit-tested); aggressive presets cannot clip past the ceiling
  (unit-tested).

## 7. Podcast + local music

- Podcast: subscribe by RSS URL (Library → Podcast), iTunes RSS parsing
  (`core_a::parse_podcast_rss`), episodes stream from the enclosure URL,
  playback position is saved per episode and resumed, refresh/unsubscribe
  included. Speed control reuses the existing WSOLA speed.
- Local music: recursive folder scan (MP3/M4A/AAC/FLAC/WAV/OGG, depth 8,
  cap 5000), "Artist - Title" filename parsing, one-tap Music-folder scan,
  rescan, clear list, and drag-and-drop of files/folders onto the window.
  Local/podcast tracks never hit the YouTube next/lyrics/prefetch paths.

## 9. Statistics / Wrapped

- Listening events are recorded per play (seconds accumulate while playing,
  capped at 5000 events). Legacy stores without events synthesize Wrapped
  from the existing per-track stats.
- Wrapped page: period filter (30 days / 1 year / all), total plays/minutes,
  unique songs/artists, active days, current streak, average per active
  day, peak hour, repeat rate, discoveries, longest session, weekday and
  24-hour pattern charts, top songs (clickable) and top artists, and a
  richer share card. Day/hour use the local timezone offset.

## Limits

- Translation depends on MyMemory's anonymous quota; romanization of
  hanzi/kanji is partial by design (see above).
- Podcast/local duration for local files is learned on first play
  (no metadata tag parsing yet; titles come from filenames).
- Latency numbers are device/network dependent; the in-app median/p95 is
  the measurement to trust, not a lab figure.
