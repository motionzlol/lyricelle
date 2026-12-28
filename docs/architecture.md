# Architecture

Lyricelle is a small, dependency-free Rust app that owns a system-modal Touch
Bar from a background (`LSUIElement`) process. It displays the system's current
Now Playing track, playback time, and the current word-timed lyric line with an
Apple Music-style left-to-right sweep. This document records the module
boundaries, the lifecycle of the bar, and the now-playing and lyrics pipelines.

## Layers

Dependencies point downward only:

```text
main.rs
  ├── config.rs             pure CLI parsing and usage text
  ├── app.rs                AppKit lifecycle, delegate callbacks, main timer, 60 fps lyric timer
  │     ├── signals.rs      POSIX signal flags (no AppKit knowledge)
  │     ├── sync.rs         mutex locking that tolerates poisoned locks
  │     ├── now_playing/
  │     │     ├── mod.rs        helper process lifecycle, pending slots, commands
  │     │     └── frames.rs     metadata/timing frame parser
  │     ├── lyrics/
  │     │     ├── mod.rs        module map and re-exports
  │     │     ├── model.rs      lyric model, active-line/dot/sweep math
  │     │     ├── service.rs    worker-thread lookup service, cache, generations
  │     │     ├── http.rs       /usr/bin/curl GET helper and percent encoding
  │     │     ├── json.rs       dependency-free JSON reader
  │     │     ├── providers/
  │     │     │     ├── mod.rs      fetch orchestration and shared provider types
  │     │     │     ├── lrc_red.rs  lrc.red search and TTML fetch
  │     │     │     ├── lrclib.rs   LRCLIB get/search and cooldown
  │     │     │     └── matching.rs candidate scoring
  │     │     └── parse/
  │     │           ├── mod.rs      shared raw model, finalization, backing-vocal merge
  │     │           ├── ttml.rs     lrc.red TTML parser
  │     │           ├── lyricsfile.rs Lyricsfile YAML parser
  │     │           └── lrc.rs      enhanced LRC fallback
  │     └── touchbar/
  │           ├── mod.rs        Touch Bar policy, playback clock, dynamic regions, lifecycle
  │           ├── build.rs      AppKit construction of the bar views and strip item
  │           ├── track.rs      title/artist/cover updates and lyric-region sizing
  │           ├── time.rs       playback time formatting
  │           ├── awake.rs      keep-awake assertions while the bar is shown
  │           ├── backlight.rs  Intel Touch Bar HID backlight guard
  │           ├── private.rs    private DFRFoundation / NSTouchBar lookups
  │           └── lyrics/
  │                 ├── mod.rs      lyric state, slot transitions, 60 fps refresh
  │                 ├── views.rs    lyric/dot AppKit view creation and helpers
  │                 └── render.rs   slot rendering, clip/marquee math, dot brightness
  │                 └── objc.rs     raw runtime, AppKit, strings, geometry
  └── (lyrics uses only std + the system curl binary; no third-party crates)

crates/adapter/            separate cdylib loaded by /usr/bin/perl
  src/lib.rs               entry points and poll/stream loop
  src/ffi.rs               minimal Objective-C, libc, and libdispatch bindings
  src/mediaremote.rs       MediaRemote loading, query block, snapshot queries
  src/snapshot.rs          snapshot extraction and timing sanitization
  src/protocol.rs          frame encoding and timing-change detection
  src/commands.rs          stdin playback commands forwarded to MediaRemote
```

- **`objc.rs`** is the only app module with raw `objc_msgSend` calls. It exposes
  the `msg!` macro, class/selector helpers, a guarded class-method lookup,
  `nsstring`, and the CoreGraphics grayscale-color helper used for dot
  brightness. It contains no product logic.
- **`touchbar/private.rs`** is the only module that knows about the private
  Touch Bar hooks. `PrivateApi::load` resolves every required symbol or method
  and returns a readable error if one is missing.
- **`touchbar/mod.rs`** owns the bar's policy and single `Mutex<Option<State>>`.
  Its crate-visible surface is small: `install(delegate, idle_text)`,
  `set_now_playing(&Track)`, `set_playback_timing(PlaybackTiming, observed_at)`,
  `refresh_playback_time()`, `set_lyrics_status(LyricsStatus)`,
  `refresh_lyrics()`, `present()`, `minimize()`, and `dismiss()`. It holds the
  shared `TimeAnchor` playback clock and the lyric region geometry.
  `touchbar/build.rs` constructs the AppKit views, `touchbar/track.rs` applies
  now-playing metadata and dynamic label widths, `touchbar/time.rs` formats
  the `0:15 / 3:42` label, and `touchbar/awake.rs` keeps the bar from sleeping.
  No Objective-C pointers escape this module tree.
- **`touchbar/lyrics/`** drives the lyric area inside the gesture surface.
  `mod.rs` owns the two reusable slots, the 60 fps refresh, and slide/fade
  transitions; `views.rs` builds the slot labels, clipped sweep view, and
  three dot views; `render.rs` loads line content and computes clip widths,
  marquee offsets, and dot brightness per frame. `LyricsStatus` is stored in an
  `Arc` so the refresh can borrow lyrics while mutating view state.
- **`lyrics/model.rs`** owns the normalized model (`Lyrics`, `LyricLine`,
  `LyricWord`) and pure timing helpers (`Lyrics::active_line`, `sweep_position`,
  `dots_progress`). **`lyrics/service.rs`** keeps a generation counter, an
  in-memory per-track cache, and one pending result. A lookup runs on a
  short-lived `lyrics-fetch` thread; stale results are never published.
  **`lyrics/cache.rs`** persists successful results (`Ready` and
  `Instrumental`) as versioned binary files under
  `~/Library/Caches/lyricelle/lyrics/`; a disk hit answers immediately without
  the network, and corrupt entries are treated as misses.
- **`lyrics/providers/`** implements lrc.red-first lookup (`lrc_red.rs`) with
  LRCLIB fallback (`lrclib.rs`) and the title/artist/duration matcher
  (`matching.rs`). `http.rs` wraps the system `/usr/bin/curl` for HTTPS GETs
  and status codes; `json.rs` is a minimal JSON reader; `parse/` turns lrc.red
  TTML, LRCLIB Lyricsfile YAML, and enhanced LRC into the shared line model.
- **`now_playing/`** owns the helper process and the reader thread. The thread
  parses binary frames into `Track` and `PlaybackTiming` values
  (`frames.rs`), stamps each timing frame with `Instant::now()` as
  `TimingSample`, and leaves the newest ones in pending slots; the main-loop
  timer takes them and calls into `touchbar` and `lyrics`.
- **`crates/adapter`** is a separate `cdylib` with no dependency on the app
  crate. `lib.rs` exposes `lyricelle_adapter_stream` to Perl and runs the poll
  loop; `ffi.rs` holds the raw bindings, `mediaremote.rs` loads MediaRemote
  and runs its async query block, `snapshot.rs` extracts metadata and timing,
  `protocol.rs` encodes frames, and `commands.rs` reads command bytes from
  stdin.
- **`app.rs`** owns the `NSApplication` lifecycle and the generated Objective-C
  delegate class (`LyricelleAppDelegate`). The delegate receives the AppKit
  callbacks, the Touch Bar button actions (`showBar:`, `closeBar:`), the
  gesture actions (`mediaPan:`, `mediaTap:`), the 0.1 s main tick
  (`onMainLoopTick:`), and the 60 fps lyric animation tick (`onLyricTick:`,
  added to the main run loop's common modes so tracking cannot pause it).
  `swipe_command` maps a horizontal translation to a media command and is
  unit-tested.
- **`signals.rs`** is tiny on purpose: the C signal handler only sets atomics.
  AppKit work always happens later on the main thread.
- **`config.rs`** is pure Rust and unit-tested; no Cocoa is initialized in tests.

## Now Playing data flow

Direct MediaRemote access is rejected on macOS 15.4+ (`Operation not
permitted`) because ordinary apps lack the required entitlement. `/usr/bin/perl`
still has it, so the app starts:

```text
/usr/bin/perl -MDynaLoader -e <loader> <Contents/Resources/liblyricelle_adapter.dylib>
```

The loader loads the dylib with `DynaLoader::dl_load_file`, installs the exported
`lyricelle_adapter_stream` function as an XSUB, and calls it. That function:

1. Opens `MediaRemote.framework` with `dlopen`/`dlsym` (inside Perl, so the
   entitlement applies) and resolves `MRMediaRemoteGetNowPlayingInfo`,
   `MRMediaRemoteSendCommand`, the title/artist/album/artwork keys, and the
   elapsed/duration/playback-rate/timestamp keys.
2. Calls `MRMediaRemoteGetNowPlayingInfo` with a global Objective-C block whose
   callback copies the strings and artwork bytes into a plain Rust `Snapshot`.
   A dispatch semaphore makes the query synchronous inside the helper. The
   elapsed value is advanced to the current time using the reported playback
   rate and `kMRMediaRemoteNowPlayingInfoTimestamp` (MediaRemote otherwise
   keeps returning the track-start position for the whole song).
3. Compares metadata (title/artist/album/artwork) and timing separately. It
   writes a metadata frame only when the track changes; it writes a timing
   frame only when the playback rate changes, the duration changes, or the
   reported position jumps by more than a second (a seek), then sleeps 500 ms
   and polls again.
4. A second thread reads single-byte playback commands from stdin and calls
   `MRMediaRemoteSendCommand` for `P` (previous), `T` (toggle play/pause), and
   `N` (next). `MRMediaRemoteSendCommand` returns a Boolean; failures are
   logged and otherwise ignored.

Frame formats (little-endian):

```text
"LYRICE01" | title_len:u32 | artist_len:u32 | album_len:u32 | art_len:u32
title_utf8 | artist_utf8 | album_utf8 | artwork_bytes

"LYRITM01" | elapsed:f64 | duration:f64 | rate:f64
```

All-zero metadata lengths mean nothing is playing. Timing frames are a fixed
32 bytes: seconds and a rate (1.0 playing, 0.0 paused), so timing updates never
re-send artwork. In `now_playing/mod.rs`, a reader thread runs `read_message`
(from `frames.rs`) in a loop, dispatches on the 8-byte magic, validates sizes/values, stores the newest
`Track` and `PlaybackTiming` in separate pending slots, and drops them if the
helper exits. `now_playing::stop` closes the pipe, kills, and reaps the child on
normal termination.

The helper is located at `Contents/Resources/liblyricelle_adapter.dylib` in the
bundle, at `liblyricelle_adapter.dylib` next to a development binary, or at
`LYRICELLE_ADAPTER_PATH` if set.

## Lifecycle

1. `main` parses CLI arguments (`lyricelle [IDLE_TEXT]`, default
   `"Nothing playing"`).
2. `app::run` installs signal handlers, creates an accessory `NSApplication`,
   and registers a runtime-built Objective-C delegate class.
3. `applicationDidFinishLaunching:` asks `touchbar` to install the UI (the
   initial state is the idle placeholder), schedules a 0.1 s repeating main
   timer and a 60 fps repeating lyric timer (common run-loop modes), presents
   the bar, and starts the
   now-playing helper. A helper start failure is logged and non-fatal.
4. The bar stays up across app switches because it is presented with
   `presentSystemModalTouchBar:placement:systemTrayItemIdentifier:` using
   placement `1` (the expanded, system-modal bar).
5. Tapping **✕** invokes `closeBar:`, which calls
   `minimizeSystemModalTouchBar:`. The bar folds back into its Control Strip
   item (the **♪** badge). Tapping the badge invokes `showBar:`, which presents
   the same bar again.
6. `SIGINT`, `SIGTERM`, or `SIGHUP` set the stop flag. The timer calls
   `-[NSApplication terminate:]`, which runs `applicationWillTerminate:`;
   `touchbar::dismiss()` calls `dismissSystemModalTouchBar:`, clears Control
   Strip presence, removes the tray item, and resets the lyric views;
   `lyrics::stop()` invalidates pending lookups; and `now_playing::stop()` kills
   the helper. These are idempotent and are called again after the event loop
   returns as a safety net.

On each 0.1 s tick, `onMainLoopTick:` handles signals, takes any pending timing
and track updates, pushes them into `touchbar::set_playback_timing` /
`touchbar::set_now_playing`, starts or reuses a lyric lookup for a new track,
takes a finished lyric result if any, and calls `touchbar::refresh_playback_time`.
The 60 fps `onLyricTick:` calls `touchbar::refresh_lyrics`. All AppKit work
stays on the main thread.

## Keeping the Touch Bar awake

The Touch Bar dims and then switches off after roughly 30-75 seconds without
input, regardless of which bar is showing. Lyricelle keeps it awake in two
layers while the bar is presented, and releases both when it is minimized or
dismissed:

- `touchbar/awake.rs` holds an IOKit `PreventUserIdleDisplaySleep` power
  assertion and refreshes `IOPMAssertionDeclareUserActivity` every 15 seconds
  from the main-loop tick. Refreshing is skipped while the main display is
  asleep so a manual display sleep is not undone.
- On Intel/T2 Macs the Touch Bar backlight is an Apple HID device (`05ac:8102`,
  usage page `0xff12`). `touchbar/backlight.rs` opens it and reads feature
  report 1 up to four times a second. Byte 2 is the dimming step (1 = normal,
  2 = dimmed, 3+ = off) and bytes 7..10 hold the brightness factor. When the
  system raises the step on idle, the report is written back with step 1 and
  the last factor seen in the normal state, so the panel never stays dimmed or
  off. If reads start failing the handle is dropped and reopened on the next
  retry interval.
- On Apple Silicon Macs there is no HID backlight; TouchBarServer drives the
  same idle ladder through the private `DFRBrightness.framework`.
  `touchbar/dfr.rs` opens a `DFRBrightnessClient` when `getDFRDisplayID`
  reports a DFR display (positive display ID) and polls `getDimmingStep` four times a
  second. If the step is above 1 it restores step 1 with
  `dimToStep:1 withPeriod:0.0` (and calls `turnOn` for the low-power off step).
  Missing symbols fall back silently to the HID backend or no backlight guard.
  The client is released when the guard is dropped.

No permissions are required; the Apple Silicon backend uses private APIs that
`dfr.rs` resolves dynamically and checks before use.

## Playback time

The helper sends a timing anchor `(elapsed, duration, rate)` captured at query
time. The reader thread stamps the frame with `Instant::now()` when it arrives;
`touchbar::set_playback_timing` stores that instant as the local anchor, so
waiting up to one 0.1 s main-loop tick does not delay the clock. Locally the
app computes

```text
elapsed_now = clamp(elapsed + rate * seconds_since_anchor, 0, duration)
```

and renders `m:ss / m:ss` (floor to whole seconds, clamping at the duration).
When the track pauses, the helper's rate change produces a timing frame with
`rate = 0`, so the label holds; when a seek happens, the adapter's jump
detection sends a fresh anchor. The label is only updated through
`setStringValue:` when the formatted text actually changes, and a monospaced
digit font keeps it from jittering. While nothing is playing the label is
cleared.

## Lyrics pipeline

```text
adapter metadata + timing frame
        │
        ▼
app::on_main_loop_tick ──► lyrics::request(&Track, duration)
        │                         │ cache hit / idle → Ready(status)
        │                         └ otherwise → Started, spawns one "lyrics-fetch" thread
        │                                              │
        │                                              ▼
        │                                   providers::fetch(track, duration)
        │                                              │
        │                     lrc.red search → match → ISRC metadata → TTML
        │                     LRCLIB get → search → Lyricsfile / enhanced LRC
        │                                              │
        │                         pending result stored only if generation matches
        ▼                                              ▼
lyrics::take_update() ──► touchbar::set_lyrics_status(status) ──► refresh_lyrics()
                                                                          │
                                                           every 1/30 s from onLyricTick:
                                                           clock_elapsed → active_line → sweep_position
                                                           → clip width, marquee, slide/fade
```

**Lookup order.** lrc.red is queried first (`/search.json?q=...`). Hits are
scored by normalized title, core title (text before `(`, `[`, or ` - `),
artist (including featured-artist prefixes removed), and duration; the top
three accepted hits are checked via `/s/<ISRC>.json`. A `sync: "word"` entry
fetches `/s/<ISRC>.ttml`, which is parsed and returned. A `sync: "line"` entry
is kept as a fallback while the remaining candidates are checked for word
sync. If lrc.red yields no word-synced lyrics, LRCLIB is tried:
`/api/get` with title, artist, album, and rounded duration first, then
`/api/search`. LRCLIB records marked `hasWordSync` (Lyricsfile `lines[].words`)
are preferred; otherwise their `lyricsfile` or `syncedLyrics` is parsed. A
word-synced result from either provider wins over a line-synced result; a
line-synced result is used only if no word-synced one exists. The HTTP client
is `/usr/bin/curl` (12 s timeout, response-size cap, identifying
`User-Agent`). Each lookup runs sequentially on its own worker thread. A 429
or 503 from LRCLIB starts a cooldown of at least its `Retry-After` header plus
one second, during which LRCLIB is skipped; lrc.red is still tried.

**Parsing.** All parsers produce `LyricLine { text, start, end, words }` with
each word holding a character range and start/end seconds.

- TTML: `<p>` elements become lines, `<span>` elements become timing ranges;
  adjacent spans without whitespace between them are syllables of the same
  displayed word and concatenate naturally. Background-vocal spans
  (`ttm:role="x-bg"`) are included inline: their inner timed spans become
  words, while wrapper spans that contain timed children do not duplicate
  them. XML entities and numeric references are decoded. Line-synced `<p>`
  text becomes a single synthetic word spanning the line.
- Lyricsfile: the `lines` list is parsed directly (single/double-quoted and
  plain YAML scalars, both lrclib's zero-indent and lrc.red's indented list
  styles). Word fragments are concatenated to form the displayed text and
  character ranges. Missing word `end_ms` values are inferred from the next
  word's start, and the last word ends with the line. A line without `words`
  becomes one synthetic word.
- Enhanced LRC is a fallback if a LRCLIB record has no usable `lyricsfile`.
  Inline `<mm:ss.xx>` tags become word ranges; plain LRC lines become one
  linear word.

After parsing, lines are sorted and trimmed, missing line ends prefer the last
word end and then the next line start (last line: +2.5 s), word coverage is
extended to the first/last character of the line, and empty/invalid entries are
dropped. Overlapping backing lines are folded into the lead line: when the
next line overlaps a previous line and is parenthesized or contained within it
(tolerance 0.75 s, or 1.5 s for parenthesized lines), it is appended as
` (backing phrase)` in the same font, with its words' character ranges and
timings shifted accordingly. A parenthesized line that starts slightly before
its lead is reordered behind the lead. The adapter's metadata/timing frame for
a track arrives together, so the duration is already available when lyrics
are requested.

**Active line, dots, and sweep.** `Lyrics::line_entry(i)` is
`max(lines[i].start - LINE_LEAD, max end of all earlier lines)`, with
`LINE_LEAD = 0.55 s`. `active_line(elapsed)` returns the latest line whose
entry time has been reached (the first line owns the whole intro), so a line
is never preempted before its final word finishes; contiguous lines hand off
exactly when the previous line ends. `active_content(elapsed, duration)` maps
the position to `Line(index)` or `Dots { since, until }`:

- Intro: if the first line starts at least `DOTS_MIN_GAP` (4 s) in, dots run
  from `0` until the first line's entry, otherwise the first line is shown
  dimmed from the start.
- Interlude: if `next.start - line.end >= 4 s`, dots run from `line.end` until
  the next line's entry.
- Outro: if the track duration leaves at least 4 s after the last line, dots
  run from `line.end` to the duration (unknown duration uses a 20 s fallback).
- Anything shorter holds the finished line until its entry time.

Dots fill once and slowly: `dots_progress(since, until, elapsed)` is
`(elapsed - since) / (until - since)` clamped to 0..1, so the fill is spread
across the entire silence, freezes when paused, and stays full once complete.
It never loops.

`sweep_position(line, elapsed)` walks the line's words and returns a
fractional character index: linear across each word, gliding through gaps and
spaces, resting at the line end. `touchbar::refresh_lyrics` runs at 60 fps,
adds `LYRIC_SWEEP_LEAD_SECONDS` (0.28 s) to the extrapolated playback position
to offset Touch Bar render/scanout latency, and passes the track duration for
the dot-outro decision. Because the wipe uses proportional glyph widths,
`touchbar/lyrics/render.rs` measures the pixel width of every character prefix when a
line is loaded. The bright label lives inside a layer-backed clip view whose
width is `text_x + head_px + 5 pt`, revealing glyph overhang so the end of the
sweep is not clipped; the label frame itself is 16 pt wider than the measured
text so AppKit's cell padding never cuts the final glyph. The dim base label
underneath always shows the whole line. No per-frame text re-layout is needed,
only clip width, dot colors, alpha, and frame changes inside a
disabled-action `CATransaction`.

**Line changes and dots.** Two slots alternate, each holding either a line or
the dot content. At a change, the outgoing content fades out and moves up 8 pt
during the first 42% of a 0.42 s transition; the incoming content waits until
30% has elapsed, then fades in while rising 8 pt from below. Seek and rapid
changes settle on the entering slot and restart from there. When paused, the
sweep, dots, and clock hold; the wall-clock transition still finishes.

For dots, each slot owns three 8 pt round layer-backed views (13 pt apart),
hidden while a text line is shown. Their brightness follows a soft sweep
front traveling across the three centers (`DOT_FRONT_WIDTH = 0.62` dot
spacings): each dot's grayscale value moves smoothly from the 0.36 unsung
level to white 1.0 with overlapping eased ramps. Nothing is clipped inside a
dot, so the group reads as one slow sweep rather than three tiny progress
bars.

**Font, long lines, dynamic area, statuses.** The lyric font is SF Pro semibold
18 pt in white (100% sung, 36% unsung), single-line, regardless of length.
`update_now_text_layout` measures the current title and artist strings and
sizes those labels to `min(text width + 20 pt, 300 pt)` using tail truncation
(NSLineBreakByTruncatingTail = 4). The lyric area starts at
`NOW_TEXT_X + max(label widths, 20 pt) + 8 pt` and ends at
`TIME_LABEL_X - 8 pt`; `lyrics::set_region` moves the slots and status label
accordingly. The time label frame is 88 pt wide (right-aligned, ending 10 pt
left of the close button), so the lyric area usually spans roughly 550–660 pt.
A line that fits that region with 12 pt margin is centered; a wider line stays
left-aligned at first, then scrolls horizontally so the sweep head stays
around 62% across, with 8 pt of end padding. `Loading`, `Instrumental`, and
`Unavailable` are shown as a 14 pt centered status label (`Finding lyrics…`,
`Instrumental`, `No synced lyrics`); `Idle` hides the lyric area.

**Caching and cancellation.** The service caches completed statuses per track
key (lowercased title/artist/album + rounded duration) for the session (max 64
entries). Each request advances a generation; a worker only publishes its
result if both generation and track key still match. Requesting an empty track
cancels pending work and returns `Idle`; `stop()` clears state at quit.

**Limits.** The lyric area shows one line (or the dot break) at a time.
Background vocals marked in TTML or given as overlapping contained lines are
included inline; overlapping lines that extend well past the lead (some duets)
are shown sequentially at their entry times instead. Plain unsynced lyrics are
never shown. Text layout is Latin-oriented; the system font and width
measurement handle any Unicode text the providers return. lrc.red and LRCLIB
are independent community services, so a lookup can legitimately return
`No synced lyrics` even when the song has lyrics.

## Touch Bar contents

The bar is resolved from `templateItems` (an `NSSet` of prebuilt items) rather
than an `NSTouchBarDelegate`.

Item row, left to right:

```text
fixed small margin | main item | fixed small margin
```

- `com.lyricelle.touchbar.main` — one 980 × 30 pt `NSView` container that holds:
  - A full-height **gesture surface** (`NSView`, everything left of the close
    button) with `allowedTouchTypes = direct` and two AppKit gesture recognizers
    (`allowedTouchTypes = direct`, `numberOfTouchesRequired = 1`):
    - `NSPanGestureRecognizer` → `mediaPan:`. On ended, its horizontal
      `translationInView:` is passed to `swipe_command`: right (≥ +20 pt) sends
      `Next`, left (≤ −20 pt) sends `Previous`.
    - `NSClickGestureRecognizer` → `mediaTap:`. A recognized single tap sends
      `TogglePlayPause`.
    - Because the recognizers live on the gesture surface, touches on the
      cover, labels, time label, and lyric area all count. The close button is
      a sibling above the surface and never triggers a tap.
  - The far-left now-playing block (inside the gesture surface):
    - A 26 × 26 pt rounded cover box (`NSView` with a layer: dark background,
      0.5 pt subtle border, 5 pt corner radius), 2 pt from the top. The
      `NSImageView` inside fills the box, stretches the square artwork, and is
      clipped by the same corner radius.
    - A **♪** placeholder label inside the box, shown when no artwork is
      available (and while idle).
    - A bold 13 pt white title label and an 11 pt grey artist label below it,
      both single-line with tail truncation. Their frames are sized to the
      actual text + 20 pt padding, capped at 300 pt. If the track has no
      artist, the album name fills the secondary line.
    - When no track is playing, the placeholder note stays visible, the image
      view is cleared/hidden, and the title label shows the idle text in grey.
  - The lyric area (inside the gesture surface): everything from 8 pt right of
    the actual title/artist text block to 8 pt left of the time label's frame,
    typically 550–660 pt wide for short track info. Each of the two alternating
    slots contains a transparent container clipped to the region, a dim base
    label, a bright label inside a narrower clip view whose width follows the
    sweep head, and three round dot views for instrumental breaks. The slot
    container's vertical frame and alpha animate content changes. A separate
    14 pt gray status label occupies the same region for `Finding lyrics…`,
    `Instrumental`, and `No synced lyrics`.
  - The playback time label: an 88 pt wide right-aligned 12 pt
    monospaced-digit label, grey-white, ending 10 pt left of the close button.
    It shows `0:15 / 3:42`, falls back to elapsed only when duration is unknown,
    and is empty when idle.
  - The close button: a 72 pt `NSButton` titled `✕` with a dark bezel and an
    accessibility label, pinned to the far right inside the container. Its
    action is `closeBar:`.
- `com.lyricelle.touchbar.escape` — a zero-width hidden item used as
  `escapeKeyReplacementItemIdentifier`, so the system Escape slot adds no visual
  width.
- `com.lyricelle.touchbar.strip` — an `NSButton` titled `♪` registered with
  `addSystemTrayItem:` and `DFRElementSetControlStripPresenceForIdentifier`.
  Its action is `showBar:`. A one-glyph title avoids the Control Strip
  truncating the app name.

`DFRSystemModalShowsCloseBoxWhenFrontMost(false)` suppresses the system close
box; the bar carries its own close button instead. There is no principal item:
the lyric views occupy the open center of the single main item. Gesture
recognizers are public AppKit API, but they only fire on views we own; the
system's default volume/brightness sliders in the Control Strip are separate
Apple controls, not a generic swipe API.

Absolute layout inside the 1004 pt Touch Bar (item origin at 16 pt): cover
16–42 pt, title/artist block starts at 50 pt (dynamic width up to 300 pt), the
lyric area starts 8 pt after the widest of those two labels and ends at
abs 822 pt, the time label's 88 pt frame ends at abs 914 pt (text is
right-aligned, typically visible around 852–911 pt), and the close button
spans 924–996 pt.

## Signals

| Signal | Flag | Main-thread action |
|---|---|---|
| `SIGHUP`, `SIGINT`, `SIGTERM` | stop | `-[NSApplication terminate:]` |
| `SIGUSR1` | open | `touchbar::present()` |
| `SIGUSR2` | close | `touchbar::minimize()` |

The signal handler uses only atomic stores, so it is async-signal-safe. The
timer polls these flags on the main thread, avoiding AppKit calls from a signal
handler.

## Packaging

The Touch Bar service only accepts registrations from a real `.app` bundle, so
`scripts/build-app.sh` runs `cargo build --workspace --release`, then creates
`build/Lyricelle.app`. Releases publish one archive per architecture: Intel
(`x86_64-apple-darwin`, built on `macos-15-intel`) and Apple Silicon
(`aarch64-apple-darwin`, built on `macos-15`). Both run the shared
`build-app.sh` script with their Rust target triple:

```text
Contents/
  Info.plist
  MacOS/Lyricelle
  Resources/liblyricelle_adapter.dylib
```

It copies `packaging/Info.plist`, validates it with `plutil`, ad-hoc signs the
nested adapter dylib first and then the bundle, and verifies with
`codesign --verify --deep --strict`. No developer account or Xcode project is
needed.

`LSUIElement` makes the app an accessory process: no Dock icon, no menu bar, and
it never becomes the frontmost app. The `setActivationPolicy:` call in
`app::run` is a no-op for the bundled app (AppKit reports `NO` because the plist
already made it an accessory) but keeps a bare binary usable for development.

## Extension points

- **Timing logic stays pure.** `lyrics/model.rs` and `lyrics/parse/` contain
  no AppKit code and are unit-tested; keep new lyric math there.
- **AppKit stays behind `touchbar`.** `app.rs` owns only lifecycle, timers,
  gesture actions, and the pump; new rendering belongs in `touchbar/lyrics/`.
- **Keep closing independent of playback.** Closing the bar only minimizes it;
  `SIGUSR1`/the **♪** badge re-presents it with the current lyric state because
  the lyric views are static subviews of the same bar and the service keeps
  running in the background.
- **Keep the cover, title, and artist permanent.** The lyric renderer owns only
  the dynamic region between the current text block and the time label;
  `update_now_text_layout` in `touchbar/track.rs` is the single place that
  changes those boundaries (300 pt title cap, 20 pt label padding, 88 pt time
  frame).
- **Reuse the timing anchors.** Both the time label and lyric sweep read the
  same `TimeAnchor`. If new timing fields are ever needed, version the adapter
  frames (`LYRICE01`/`LYRITM01`) rather than changing them in place.
- **Adding a lyrics source.** Extend `lyrics/providers/mod.rs` and normalize
  its output through `lyrics/parse/mod.rs` into `Lyrics`; the service
  generation/cache logic and all Touch Bar rendering stay unchanged.

## Update check

`update.rs` queries `https://api.github.com/repos/motionzlol/lyricelle/releases/latest`
through the shared curl helper on a background thread at launch. It compares
the release tag (semver `major.minor.patch`, optional leading `v`, ignoring
`-pre`/`+build` suffixes) with `CARGO_PKG_VERSION`; only a strictly newer
version triggers a Notification Center banner via `/usr/bin/osascript`.
Automatic checks are skipped when `LYRICELLE_NO_UPDATE_CHECK=1` is set or when
`~/Library/Caches/lyricelle/update-check.stamp` is less than 24 hours old.
Any network, HTTP, or JSON failure is logged and ignored so the app keeps
working offline. `--check-update` bypasses the throttle and opt-out, runs the
check synchronously, prints the result, and exits.

## Private API risk

`touchbar/private.rs` checks every selector and symbol during `install`, and
`now_playing/mod.rs` treats a missing helper or blocked MediaRemote as non-fatal.
Two private dependencies can break in future macOS releases: the Touch Bar
system-modal hooks and the MediaRemote entitlement workaround through
`/usr/bin/perl`. If either changes, Lyricelle should fail visibly or fall back
to the idle placeholder; any change in semantics needs a fresh test on real
Touch Bar hardware with music playing.
