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
  ├── settings.rs           tiny saved display-mode file
  ├── app.rs                AppKit lifecycle, delegate callbacks and actions, main timer, on-demand 60 fps lyric timer
  │     ├── display.rs      display mode, output routing and live switching for the Touch Bar and menu bar
  │     ├── signals.rs      POSIX signal flags (no AppKit knowledge)
  │     ├── sync.rs         mutex locking that tolerates poisoned locks
  │     ├── menubar/
  │     │     ├── mod.rs        status item and menu
  │     │     ├── alerts.rs     update-check alerts
  │     │     └── lyrics.rs     menu bar lyric line renderer and window math
  │     ├── now_playing/
  │     │     ├── mod.rs        helper process lifecycle, pending slots, commands
  │     │     └── frames.rs     metadata/timing frame parser
  │     ├── lyrics/
  │     │     ├── mod.rs        module map and re-exports
  │     │     ├── model.rs      lyric model (lead + backing vocal), active-line/dot/sweep math
  │     │     ├── service.rs    worker-thread lookup service, cache, generations
  │     │     ├── cache.rs      on-disk lyric cache
  │     │     ├── cache/codec.rs versioned binary cache encoding
  │     │     ├── http.rs       /usr/bin/curl GET helper and percent encoding
  │     │     ├── json.rs       dependency-free JSON reader
  │     │     ├── providers/
  │     │     │     ├── mod.rs      fetch orchestration and shared provider types
  │     │     │     ├── lrc_red.rs  lrc.red search and TTML fetch
  │     │     │     ├── lyricsplus.rs LyricsPlus/KPoe lookup
  │     │     │     ├── unison.rs   Unison lookup
  │     │     │     └── matching.rs   candidate scoring
  │     │     └── parse/
  │     │           ├── mod.rs      shared raw model
  │     │           ├── finalize.rs raw-to-model finalization and word normalization
  │     │           ├── backing.rs  inline/overlapping backing-vocal attachment
  │     │           ├── ttml.rs     lrc.red TTML parser
  │     │           ├── kpoe.rs       LyricsPlus/KPoe JSON parser
  │     │           └── lrc.rs      enhanced LRC fallback
  │     └── touchbar/
  │           ├── mod.rs        Touch Bar policy, playback clock, dynamic regions, lifecycle
  │           ├── build.rs      AppKit construction of the bar views and strip item
  │           ├── track.rs      title/artist/cover updates and lyric-region sizing
  │           ├── time.rs       playback time formatting and anchor back-dating
  │           ├── awake.rs      keep-awake assertions while playing with the bar open
  │           ├── backlight.rs  Intel Touch Bar HID backlight guard
  │           ├── private.rs    private DFRFoundation / NSTouchBar lookups
  │           └── lyrics/
  │                 ├── mod.rs      lyric state, slot transitions, 60 fps refresh
  │                 ├── views.rs    lead/backing lane and dot AppKit view creation
  │                 ├── render.rs   slot content loading and per-frame rendering
  │                 ├── lane.rs     lane measurement, clip/marquee math, sweep drawing
  │                 └── dots.rs     instrumental break geometry and brightness sweep
  ├── objc.rs               raw runtime, AppKit, strings, geometry
  └── (lyrics uses only std + the system curl binary; no third-party crates)

crates/adapter/            separate cdylib loaded by /usr/bin/perl
  src/lib.rs               entry points and poll/stream loop
  src/ffi.rs               minimal Objective-C, libc, and libdispatch bindings
  src/mediaremote.rs       MediaRemote loading, query block, snapshot queries
  src/snapshot.rs          snapshot extraction
  src/timing.rs            timing extrapolation, tracker, monotonic clock
  src/protocol.rs          frame encoding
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
  `set_now_playing(&Track)`,
  `set_playback_timing(PlaybackTiming, observed_at, transit)`,
  `refresh_playback_time()`, `set_lyrics_status(LyricsStatus)`,
  `refresh_lyrics()`, `present()`, `minimize()`, and `dismiss()`. It holds the
  shared `TimeAnchor` playback clock and the lyric region geometry.
  `touchbar/build.rs` constructs the AppKit views, `touchbar/track.rs` applies
  now-playing metadata and dynamic label widths, `touchbar/time.rs` formats
  the `0:15 / 3:42` label, and `touchbar/awake.rs` keeps the bar from sleeping.
  `mod.rs` also decides when the bar needs 60 fps updates (`needs_lyric_animation`)
  and when sleep prevention should be held (`should_keep_awake`). No
  Objective-C pointers escape this module tree.
- **`touchbar/lyrics/`** drives the lyric area inside the gesture surface.
  `mod.rs` owns the two reusable slots, the 60 fps refresh, and slide/fade
  transitions; `views.rs` builds each slot's lead and backing-vocal lanes,
  clipped sweep views, and three dot views; `render.rs` loads line/backing
  content and chooses one- or two-lane layout per frame; `lane.rs` computes
  clip widths and marquee offsets and draws a lane; `dots.rs` draws the
  instrumental break. `LyricsStatus` is stored in an `Arc` so the refresh can
  borrow lyrics while mutating view state.
- **`lyrics/model.rs`** owns the normalized model (`Lyrics`, `LyricLine`,
  `BackingVocal`, `LyricWord`) and pure timing helpers (`Lyrics::active_line`,
  `sweep_position`, `dots_progress`). **`lyrics/service.rs`** keeps a generation counter, an
  in-memory per-track cache, and one pending result. A lookup runs on a
  short-lived `lyrics-fetch` thread; stale results are never published.
  **`lyrics/cache.rs`** persists successful results (`Ready` and
  `Instrumental`) as versioned binary files under
  `~/Library/Caches/lyricelle/lyrics/`; a disk hit answers immediately without
  the network, and corrupt entries are treated as misses.
- **`lyrics/providers/`** implements lrc.red-first lookup (`lrc_red.rs`), then
  LyricsPlus (`lyricsplus.rs`) and Unison (`unison.rs`), plus the
  title/artist/duration matcher (`matching.rs`). `http.rs` wraps the system
  `/usr/bin/curl` for HTTPS GETs and status codes; `json.rs` is a minimal JSON
  reader; `parse/` turns TTML, KPoe JSON, and enhanced LRC into the shared
  line model.
- **`now_playing/`** owns the helper process and the reader thread. The thread
  parses binary frames into `Track` and `PlaybackTiming` values (`frames.rs`),
  computes each timing frame's transit from its monotonic capture stamp, stores
  a `TimingSample` with the receipt instant and transit in a pending slot, and
  leaves the newest samples for the main-loop timer to pass into `touchbar`
  and `lyrics`.
- **`crates/adapter`** is a separate `cdylib` with no dependency on the app
  crate. `lib.rs` exposes `lyricelle_adapter_stream` to Perl and runs the poll
  loop; `ffi.rs` holds the raw bindings, `mediaremote.rs` loads MediaRemote
  and runs its async query block, `snapshot.rs` extracts metadata and raw
  timing observations, `timing.rs` holds the pure monotonic `TimingTracker`,
  `protocol.rs` encodes frames, and `commands.rs` reads command bytes from
  stdin.
- **`app.rs`** owns the `NSApplication` lifecycle and the generated Objective-C
  delegate class (`LyricelleAppDelegate`). The delegate receives the AppKit
  callbacks, the Touch Bar button actions (`showBar:`, `closeBar:`), the menu
  actions (`quitApp:`, `checkForUpdates:`), the gesture actions (`mediaPan:`,
  `mediaTap:`), the 0.1 s main tick (`onMainLoopTick:`), and the on-demand
  60 fps lyric animation tick (`onLyricTick:`, added to the main run loop's
  common modes while running so tracking cannot pause it). `swipe_command`
  maps a horizontal translation to a media command and is unit-tested.
  Lifecycle callbacks delegate to `display::start`, `display::tick`,
  `display::present`, `display::minimize`, and `display::shutdown`.
- **`display.rs`** resolves `--display auto|menubar|touchbar|both` against
  Touch Bar availability (`touchbar::available()` probes the backlight
  backend) and keeps the active outputs. A requested Touch Bar with no
  hardware, or a failed `touchbar::install`, falls back to the menu bar. When
  the Mac has a Touch Bar it is installed at launch even if the menu bar mode
  is active, then parked with `touchbar::suspend()`; both outputs stay wired
  to playback state, so `select()` (the menu bar Display submenu) only calls
  `touchbar::present()` / `suspend()` and `menubar::lyrics::set_enabled` /
  `set_presented` — nothing is rebuilt or replayed on a switch. `tick` fans
  timing, track, and lyric status out to both; duration is kept here for lyric
  lookup. The chosen mode is saved with `settings::save_display`. `resolve`
  and `effective_choice` are pure and unit-tested.
- **`settings.rs`** reads and writes the display mode picked from the menu bar
  as a `display=` line in `~/Library/Application Support/lyricelle/settings`.
  `--display` on the command line overrides it for that run. Parsing is pure
  and unit-tested.
- **`menubar/`** builds the app-level AppKit chrome outside the Touch Bar:
  `mod.rs` owns the `♪` `NSStatusItem` + `NSMenu` and exports
  `install_status_item(target) -> button` plus
  `set_display_menu_state(choice, has_touchbar)`; `alerts.rs` owns the
  `NSAlert` used for update notices and `show_pending_notice()`; `lyrics.rs`
  renders the lyric line into the status button's attributed title when the
  menu bar is an active output. The delegate actions stay in `app.rs`. Alerts
  are guarded so a nested main-loop tick cannot re-enter `runModal`, and
  notices queue in `update.rs`.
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
2. Calls `MRMediaRemoteGetNowPlayingInfo` with a stack block that captures its
   query generation (`QueryInbox::begin`). The MediaRemote API copies the block;
   each callback copies the strings and artwork bytes into a plain Rust
   `Snapshot` and delivers it to the process-wide `QueryInbox`, a mutex +
   condition-variable mailbox. `deliver` accepts only the active generation, so
   a slow callback from a query that already timed out is discarded rather than
   resolved against a later query, and waits up to 2 s. On timeout the stream
   loop keeps its previous snapshot instead of emitting an empty track and
   retries quickly inside the 100 ms settle window rather than adding a full
   500 ms poll interval. The stream starts inside that fast-poll window too so
   the first state arrives promptly. Timing fields are read first and stamped with
   the shared monotonic clock (`CLOCK_UPTIME_RAW`) and wall clock before the
   artwork copy. `TimingTracker` anchors a new
   `(elapsed, rate, timestamp)` tuple from
   `kMRMediaRemoteNowPlayingInfoTimestamp` (MediaRemote otherwise keeps
   returning the track-start position for the whole song) and advances an
   unchanged tuple monotonically, so wall-clock steps and missing timestamps do
   not disturb steady playback. A computed elapsed that overshoots the track
   duration by more than 2 s marks the timestamp as stale and falls back to
   MediaRemote's elapsed value. While a tuple is unchanged, the anchored
   elapsed is compared with the wall-clock value from the tuple: any nonzero
   difference up to 3 s nudges the anchor, so even a small error does not stick
   for the rest of the track, while larger jumps are treated as wall-clock
   steps and ignored.
3. Compares metadata (title/artist/album/artwork) and track identity
   (title/artist). It writes a metadata frame only when metadata changes and
   resets the tracker only on a title/artist change after the first poll, so
   album or artwork enrichment does not move the playback clock and joining a
   song mid-way at launch keeps its legitimate timestamp. `reset_after_track_change`
   remembers the ended track's tuple: if MediaRemote carries the old timing
   (identical tuple, or a timestamp older than the ended track's) together
   with the new metadata, the tracker starts the new track at zero instead of
   anchoring on the stale tuple, which otherwise persisted until the user
   paused. A tuple that jumped away from the previous track's trajectory while
   metadata was still old is treated as the next track's timing arriving
   early, so it is kept instead of being guarded as stale. Comparing
   timestamps rather than change-detection time means a poll that notices the
   switch late still keeps a fresh timestamp. After any metadata frame write finishes, it computes timing
   from the monotonic tracker, stamps the shared monotonic capture instant, and
   writes a timing frame on every poll.
4. A second thread reads single-byte playback commands from stdin and calls
   `MRMediaRemoteSendCommand` for `P` (previous), `T` (toggle play/pause), and
   `N` (next). `MRMediaRemoteSendCommand` returns a Boolean; failures are
   logged and otherwise ignored. After each command it pings the poll loop over
   an mpsc channel, which wakes the loop immediately and polls at 100 ms for a
   1.2 s settle window, so the new track or rate reaches the app quickly instead
   of waiting out the 500 ms poll interval.

Frame formats (little-endian):

```text
"LYRICE01" | title_len:u32 | artist_len:u32 | album_len:u32 | art_len:u32
title_utf8 | artist_utf8 | album_utf8 | artwork_bytes

"LYRITM02" | elapsed:f64 | duration:f64 | rate:f64 | captured_monotonic_ns:u64
```

All-zero metadata lengths mean nothing is playing. Timing frames are a fixed
40 bytes: seconds, a rate (1.0 playing, 0.0 paused), and the monotonic instant
when `elapsed` was computed, so timing updates never re-send artwork. In
`now_playing/mod.rs`, a reader thread runs `read_message` (from `frames.rs`) in
a loop, dispatches on the 8-byte magic, validates sizes/values, subtracts
`captured_monotonic_ns` from its own `CLOCK_UPTIME_RAW` receipt instant to get
the frame's transit time, stages a new `Track` until the same poll's timing
frame arrives, and commits the `Track` and `TimingSample` together into one
pending `PendingUpdate`, so a track is never paired with the previous poll's
timing. Everything is dropped if the helper exits.
`now_playing::stop` closes the pipe, kills, and reaps the child on normal
termination.

The helper is located at `Contents/Resources/liblyricelle_adapter.dylib` in the
bundle, at `liblyricelle_adapter.dylib` next to a development binary, or at
`LYRICELLE_ADAPTER_PATH` if set.

## Lifecycle

1. `main` parses CLI arguments (`lyricelle [IDLE_TEXT]`, default
   `"Nothing playing"`).
2. `app::run` installs signal handlers, creates an accessory `NSApplication`,
   and registers a runtime-built Objective-C delegate class.
3. `applicationDidFinishLaunching:` installs the menu bar status item (`♪`
   with Show Lyricelle, Check for Updates…, Display, Quit Lyricelle), then
   resolves the display choice (`--display`, else the saved setting, else
   `auto`) and calls `display::start` with it and the status button.
   `display::start` resolves the outputs, installs the Touch Bar UI whenever
   this Mac has one (falling back to the menu bar on failure) and presents or
   suspends it per the resolved mode, installs the menu bar lyric renderer
   always and enables it when active, and updates the Display menu checkmarks.
   It then schedules a 0.1 s repeating
   main timer in common run-loop modes and starts the now-playing helper. A
   helper start failure is logged and non-fatal. The 60 fps lyric timer is
   created lazily by `set_lyric_timer_running` only while
   `display::needs_lyric_animation()` reports work (playing lyrics or an
   unfinished slide/fade transition), and is invalidated when paused, static,
   or collapsed.
4. The bar stays up across app switches because it is presented with
   `presentSystemModalTouchBar:placement:systemTrayItemIdentifier:` using
   placement `1` (the expanded, system-modal bar).
5. Tapping **✕** invokes `closeBar:`, which calls
   `minimizeSystemModalTouchBar:`. The bar folds back into its Control Strip
   item (the **♪** badge). Tapping the badge invokes `showBar:`, which presents
   the same bar again. `present()` also re-registers the tray item so the badge
   returns if the Touch Bar service restarted. Opening the app again (for
   example from Finder) reaches
   `applicationShouldHandleReopen:hasVisibleWindows:`, which calls `present()`
   too.
6. Quitting is available from the menu bar **Quit Lyricelle** item
   (`quitApp:`), and `SIGINT`, `SIGTERM`, or `SIGHUP` set the stop flag. Both
   call `-[NSApplication terminate:]`, which runs `applicationWillTerminate:`;
   `display::shutdown()` calls `touchbar::dismiss()` (which calls
   `dismissSystemModalTouchBar:`, clears Control Strip presence, removes the
   tray item, and resets the lyric views) and drops the active-output state;
   `lyrics::stop()` invalidates pending lookups and retry state; and
   `now_playing::stop()` kills the helper. The status item is retained for the
   life of the process and disappears when the app exits. These are idempotent
   and are called again after the event loop returns as a safety net.

On each 0.1 s tick, `onMainLoopTick:` handles signals, calls `display::tick`,
starts or stops the 60 fps lyric timer from `display::needs_lyric_animation()`,
and calls `menubar::show_pending_notice()` to show a queued update-check
notice as an NSAlert (unless one is already open). `display::tick` takes any
pending timing and track updates, pushes them to the active displays, starts or
reuses a lyric lookup for a new track, takes a finished lyric result if any,
calls `lyrics::maybe_retry()` to retry a transient failure once its backoff has
elapsed, and calls `touchbar::refresh_playback_time` when the Touch Bar is
active. `onLyricTick:` calls `display::refresh_lyrics` while the timer is
running. All AppKit work stays on the main thread.

## Keeping the Touch Bar awake

The Touch Bar dims and then switches off after roughly 30-75 seconds without
input, regardless of which bar is showing. Lyricelle keeps it awake in two
layers only while the bar is presented, a non-empty track is showing, and the
playback rate is positive (`should_keep_awake`). Pausing, clearing the track,
collapsing the bar, or quitting releases both layers so normal display sleep
and screen locking resume:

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

The helper sends a timing anchor `(elapsed, duration, rate)` together with the
shared monotonic instant (`captured_monotonic_ns`) at which `elapsed` was
computed. The reader measures how long the frame spent in transit;
`touchbar::set_playback_timing` back-dates the receipt instant by that transit
before storing the local `TimeAnchor`, so artwork transfer, pipe latency,
reader scheduling, and waiting up to one 0.1 s main-loop tick do not delay the
clock. Timing frames are sent on every poll (500 ms normally, 100 ms for a
short window after playback commands), keeping unchanged MediaRemote tuples on
one monotonic trajectory and replacing stale or delayed anchors automatically
(small persistent anchor errors are nudged back toward the tuple's wall-clock
value). Locally the app computes

```text
elapsed_now = clamp(elapsed + rate * seconds_since_anchor, 0, duration)
```

and renders `m:ss / m:ss` (floor to whole seconds, clamping at the duration).
When the track pauses, the helper's `rate = 0` holds the label; when a seek or
track change happens, the adapter re-anchors and the next poll delivers it. A
future-dated player timestamp is kept as a negative internal offset and clamped
at zero for display until the reference passes. The label is only updated
through `setStringValue:` when the formatted text actually changes, and a
monospaced digit font keeps it from jittering. While nothing is playing the
label is cleared.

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
        │                     LyricsPlus GET → KPoe JSON (word or line)
        │                     Unison GET → TTML / enhanced LRC
        │                                              │
        │                         pending result stored only if generation matches
        ▼                                              ▼
lyrics::take_update() ──► touchbar::set_lyrics_status(status) ──► refresh_lyrics()
                                                                          │
                                                           every 1/60 s from onLyricTick (only while animating):
                                                           clock_elapsed → active_line → sweep_position
                                                           → clip width, marquee, slide/fade
```

**Lookup order.** lrc.red is queried first (`/search.json?q=...`). Hits are
scored by normalized title, core title (text before `(`, `[`, or ` - `),
artist (including featured-artist prefixes removed), and duration; the top
three accepted hits are checked via `/s/<ISRC>.json`. A `sync: "word"` entry
fetches `/s/<ISRC>.ttml`, which is parsed and returned. A `sync: "line"` entry
is kept as a fallback while the remaining candidates are checked for word
sync. If lrc.red yields no word-synced lyrics, LyricsPlus is tried: one GET to
`lyricsplus.binimum.org/v2/lyrics/get` with title, artist, album, and rounded
duration, plus a `source` order of
`apple,lyricsplus,musixmatch,spotify,qq,deezer,musixmatch-word`. The KPoe
response carries `lyrics[]` entries with `syllabus[]` fragments in
milliseconds (fractional values are seconds); `isBackground` fragments become
the line's backing lane. `type: "Line"` responses stay line-synced. If that
also misses, Unison is tried (`unison.boidu.dev/lyrics?song=&artist=&album=&duration=`):
the JSON `data.lyrics` body is TTML or enhanced LRC depending on `format`, and
`syncType: "plain"` results are skipped since plain lyrics are never shown. A
word-synced result from any provider wins over a line-synced one; line-synced
results are kept in provider order (lrc.red, LyricsPlus, Unison) and used only
if no word-synced result exists. The HTTP client is `/usr/bin/curl` (12 s
timeout, HTTPS-only redirects via `--proto-redir =https`, identifying
`User-Agent`, and a response-size cap enforced while streaming stdout so older
curl versions that ignore `--max-filesize` for chunked responses cannot buffer
past the limit). Each lookup runs sequentially on its own worker thread.
Transport errors, HTTP 408/429/5xx, and invalid JSON mark a provider result
transient. If no provider yields lyrics or an instrumental flag, the combined
status is `Failed` when any provider was transient, and `Unavailable` only
when all gave definitive answers.

**Parsing.** All parsers produce `LyricLine { text, start, end, words, backing }`
with each word holding a character range and start/end seconds. `backing` is an
optional `BackingVocal { text, words }` whose text is parenthesized and whose
timings are kept separate from the lead line.

- TTML: `<p>` elements become lines and `<span>` elements become timing ranges;
  adjacent spans without whitespace between them are syllables of the same
  displayed word and concatenate naturally. Spans with
  `ttm:role="x-bg"` (and their timed children) build the line's backing vocal
  instead of being appended to the lead text. A background wrapper that holds
  timed children does not duplicate them; a timed wrapper with plain text forms
  one backing word. XML entities and numeric references are decoded.
  Line-synced `<p>` text becomes a single synthetic word spanning the line.
- KPoe JSON: each `lyrics[]` entry's `syllabus[]` fragments concatenate into
  the line text with per-fragment times; `isBackground` fragments form the
  backing lane. Entries without syllables (or `type: "Line"` responses) become
  one synthetic word spanning the line.
- Enhanced LRC backs Unison `format: "lrc"` results.
  Inline `<mm:ss.xx>` tags become word ranges; plain LRC lines become one
  linear word. A `[offset:ms]` tag shifts every line and word timestamp, with a
  positive offset moving lyrics earlier. A `<` that does not start a valid timestamp is kept as literal
  text, so malformed tags such as `<3`, `<i>`, or a lone `<` cannot stall the
  parser. Untimed text before the first inline tag becomes its own word
  starting at the line's `[mm:ss]` time, and the final word's end comes from a
  trailing timestamp or a short estimated tail.

After parsing, lines are sorted and trimmed; a line's end prefers its explicit
end or the final word's own end. A word-timed line whose final word has no end
gets a short tail (the previous word's length, or 0.5 s) capped at the next
line start, so the next line still gets its lead-in. Line-synced lines fall
back to the next line start (last line: +2.5 s), and a missing word end never
borrows an earlier word's end. Word coverage
is extended to the first/last character of the line, and empty/invalid entries
are dropped. Backing vocals are separated from the lead:

- TTML `x-bg` phrases become backing phrases on their line and never extend the
  lead's `end`. A word-timed lead with backing is also capped to its own final
  lead word so a stretched `<p>` end cannot delay or swallow the next line. A
  backing-only `<p>` is promoted to a lead line instead of being discarded.
- Enhanced LRC or KPoe word fragments with a trailing parenthetical or
  bracketed phrase (for example `Hello (ooh yeah)`) split at the matching `(`
  or `[` when word boundaries are clean (a word that only carries leading
  whitespace before the bracket still splits), leaving the lead text in `text`
  and the backing phrase in `backing`.
- Remaining overlapping lines are attached as backing when the next line starts
  before the lead ends and is parenthesized or contained within it (tolerance
  0.75 s, or 1.5 s for parenthesized lines). Unparenthesized backing text is
  wrapped in parentheses, and a parenthesized line that starts slightly before
  its lead is attached behind it. Multiple backing phrases are joined in time
  order into one backing lane. Overlapping lines that extend well past the lead
  (some duets) stay sequential at their entry times.

The adapter writes the metadata frame (when needed) followed immediately by a
timing frame on every poll, so the duration is already available when lyrics
are requested.

**Active line, dots, and sweep.** With `LINE_LEAD = 0.55 s`, line `i`'s entry
time is `max(lines[i].start - LINE_LEAD, max end of earlier lines)`, except
when an earlier line is still running at the new line's start
(`previous end > lines[i].start`): then the new line preempts it exactly at
`lines[i].start`, never earlier. `active_line(elapsed)` returns the latest line
whose entry time has been reached (the first line owns the whole intro). Backing
tails never delay the next line, and normal non-overlapping lines still hand off
without cutting the previous line's final word short.

`LyricLine::tail_end()` is `max(end, backing.end)` and is used for gap/dots
decisions only. `active_content(elapsed, duration)` maps the position to
`Line(index)` or `Dots { since, until }`:

- Intro: if the first line starts at least `DOTS_MIN_GAP` (4 s) in, dots run
  from `0` until the first line's entry, otherwise the first line is shown
  dimmed from the start.
- Interlude: if `next.start - tail_end >= 4 s`, dots run from `tail_end` until
  the next line's entry.
- Outro: if the track duration leaves at least 4 s after `tail_end`, dots run
  from `tail_end` to the duration (unknown duration uses a 20 s fallback).
- Anything shorter holds the finished line until its entry time.

Dots fill once and slowly: `dots_progress(since, until, elapsed)` is
`(elapsed - since) / (until - since)` clamped to 0..1, so the fill is spread
across the entire silence, freezes when paused, and stays full once complete.
It never loops.

`sweep_position(line, elapsed)` walks the lead line's words and returns a
fractional character index: linear across each word, gliding through gaps and
spaces, resting at the line end. `BackingVocal::sweep_position(elapsed)` runs
the same math over the backing words, so the backing lane has an independent
sweep head. `touchbar::refresh_lyrics` runs at 60 fps while the on-demand timer
is active, passes the extrapolated playback position straight to the sweep
(no lead offset), and passes the track duration for the dot-outro decision. Because the wipe uses proportional
glyph widths, `touchbar/lyrics/lane.rs` measures the pixel width of every
character prefix when a line is loaded. Each lane's bright label lives inside
its own layer-backed clip view whose width is `text_x + head_px + 5 pt`,
revealing glyph overhang so the end of the sweep is not clipped; the label
frame itself is 16 pt wider than the measured text so AppKit's cell padding
never cuts the final glyph. The dim base label underneath always shows the
whole line. No per-frame text re-layout is needed, only clip width, dot
colors, alpha, and frame changes inside a disabled-action `CATransaction`.

**Line changes and dots.** Two slots alternate, each holding either a line (and
its optional backing lane) or the dot content. At a change, the outgoing
content fades out and moves up 8 pt during the first 42% of the transition,
while the incoming content starts fading in immediately and rises 8 pt from
below. Line transitions last at most 0.42 s and end by the line's sung start,
so a back-to-back or overlapping line swaps in immediately instead of fading
in late. Seek and rapid changes settle on the entering slot and restart from
there. When paused, the sweep, dots, and clock hold; the wall-clock transition
still finishes.

For dots, each slot owns three 8 pt round layer-backed views (13 pt apart),
hidden while a text line is shown. Their brightness follows a soft sweep
front traveling across the three centers (`DOT_FRONT_WIDTH = 0.62` dot
spacings): each dot's grayscale value moves smoothly from the 0.36 unsung
level to white 1.0 with overlapping eased ramps. Nothing is clipped inside a
dot, so the group reads as one slow sweep rather than three tiny progress
bars.

**Font, long lines, dynamic area, statuses.** A line without backing uses SF
Pro semibold 18 pt in white (100% sung, 36% unsung), single-line, in a 24 pt
frame at y = 3 pt. A line with backing switches the slot to two stacked lanes:
the lead shrinks to 14 pt semibold in a 16 pt frame at y = 14 pt, and the
parenthetical backing vocal sits below in an 11 pt semibold 14 pt frame at
y = 0 pt. Both lanes center or scroll independently using the same 12 pt fit
margin, 62% sweep focus, and 8 pt end padding. `update_now_text_layout`
measures the current title and artist strings and sizes those labels to
`min(text width + 20 pt, 300 pt)` using tail truncation
(NSLineBreakByTruncatingTail = 4). The lyric area starts at
`NOW_TEXT_X + max(label widths, 20 pt) + 8 pt` and ends at
`TIME_LABEL_X - 8 pt`; `lyrics::set_region` moves the slots and status label
accordingly. The time label frame is 88 pt wide (right-aligned, ending 10 pt
left of the close button), so the lyric area usually spans roughly 550–660 pt.
A line that fits that region with 12 pt margin is centered; a wider line stays
left-aligned at first, then scrolls horizontally so the sweep head stays
around 62% across, with 8 pt of end padding. `Loading`, `Instrumental`,
`Unavailable`, and `Failed` are shown as a 14 pt centered status label
(`Finding lyrics…`, `Instrumental`, `No synced lyrics`, `Could not load
lyrics`); `Idle` hides the lyric area.

**Caching, retries, and revalidation.** The service caches definitive statuses
(`Ready`, `Instrumental`, `Unavailable`) per track key (lowercased
title/artist/album + rounded duration) for the session (max 64 entries).
Transient `Failed` results are never cached. Results are ranked word-synced
lyrics > line-synced lyrics > instrumental > definitive miss; a worker result
never downgrades a better cached entry, and a current failure does not replace
cached lyrics. Superseded workers may keep only positive results that improve
on what is cached (never a negative outcome, so a skipped track cannot poison
the cache), and publish them if the user has meanwhile returned to that key.
A `Failed` lookup for the current track publishes `Could not load lyrics` and
schedules an automatic retry while the track remains current, with exponential
backoff (5 s, 10 s, 20 s, 40 s, capped at 60 s). Each request advances a
generation; a worker is current only when both generation and track key match.
Requesting an empty track cancels pending work and returns `Idle`; `stop()`
clears state at quit.

`lyrics/cache.rs` writes `Ready` and `Instrumental` entries to
`~/Library/Caches/lyricelle/lyrics/` in a versioned binary format
(`LYRCACHE3`, encoded/decoded in `lyrics/cache/codec.rs`) that records the
fetch time, provider, and optional backing-vocal lane alongside the lyric
payload. A disk hit answers immediately without the network. Word-synced
lyrics and instrumentals are served from disk as-is; a line-synced entry older
than 24 hours is still shown immediately but also starts a background
`lyrics-refresh` worker. Only a word-synced result replaces the cached lyrics
(and updates the UI if the track is current); repeated line-synced answers
refresh the timestamp, and failures leave the cached lyrics intact.
`LYRCACHE2` and older entries are treated as misses.

**Limits.** The lyric area shows one lead line plus an optional backing-vocal
lane (or the dot break) at a time. Backing vocals marked in TTML, split from
inline parentheses, or given as overlapping contained lines keep their own
text and sweep; overlapping lines that extend well past the lead (some duets)
are shown sequentially at their entry times instead. Plain unsynced lyrics are
never shown. Text layout is Latin-oriented; the system font and width
measurement handle any Unicode text the providers return. lrc.red, LyricsPlus,
and Unison are independent community services, so a lookup can legitimately return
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
      available (and while idle). Its frame height is set to the label's
      intrinsic line height and centered vertically in the box, because
      `NSTextField` otherwise draws the line at the top of its frame.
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
- `com.lyricelle.touchbar.strip` — an `NSButton` titled `♪`, registered with
  `addSystemTrayItem:` inside `present()`. The first present adds it; later
  presents remove and re-add it when `removeSystemTrayItem:` is available, so a
  Touch Bar service restart cannot leave the badge missing without risking
  duplicates (if the private remove method is absent, re-registration is
  skipped). It is also registered with
  `DFRElementSetControlStripPresenceForIdentifier`. Its action is `showBar:`. A
  one-glyph title avoids the Control Strip truncating the app name.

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

## Menu bar item

`menubar/mod.rs` installs an `NSStatusItem` (`♪`, `NSVariableStatusItemLength`,
tooltip "Lyricelle") with an `NSMenu` containing:

- **Show Lyricelle** → `showBar:` → `display::present()`
- **Check for Updates…** → `checkForUpdates:` → `update::spawn_manual_check()`
- separator, then the **Display** submenu (Menu Bar / Touch Bar / Both, item
  tags 0/1/2, auto-enabling off) → `selectDisplay:` →
  `display::select(choice)`
- separator, then **Quit Lyricelle** → `quitApp:` →
  `-[NSApplication terminate:]`

The menu items target the app delegate. The status item is created before
`display::start` and retained for the life of the process (the system removes
it when the app exits). `menubar::set_display_menu_state` sets the radio
checkmark on the active mode and disables Touch Bar and Both when
`display` reports no usable Touch Bar; the item pointers live in a static
`AtomicPtr` array. `menubar::show_pending_notice` skips while an alert is open
so nested main-loop ticks cannot stack modal alerts; notices stay queued in
`update.rs` until the open alert returns. The status item is the discoverable
way to quit an `LSUIElement` app (and the only route to a manual update check
outside the terminal).

When the menu bar is an active lyric display (`--display menubar` or `both`,
or any mode on a Mac without a Touch Bar), `menubar/lyrics.rs` draws the
current line into an image for the status button; the menu stays attached.
The symbol `♪` and status text (`Finding lyrics…`, etc.) use an attributed
title in `labelColor` / `secondaryLabelColor` equivalents chosen from the
button's effective appearance (dark or light), which is re-checked each draw.
For a lyric line, the full line is rasterized once per line and appearance
into dim and bright `CGImage`s, then each frame blits clipped slices of both
into a reusable max-width `CGBitmapContext` and sets the result as the button
image. Long lines scroll smoothly around the sweep head using prefix widths
measured with `sizeWithAttributes:` (the same 62% focus fraction as the Touch
Bar), capped at 220 pt; `window_geometry` is pure and unit-tested. The renderer
holds its own playback clock anchor so `touchbar/` stays untouched, updates at
most every 21 ms (48 fps) from the 60 fps timer (status item updates are the
expensive part), fades whichever edge of a scrolled line is cut off, feathers
the leading edge of the bright sweep fill into the dim text, and slides a new
line up while fading it in over 180 ms. It shows `♪` when idle,
paused/collapsed (`SIGUSR2`/✕), or between lines. Backing vocals and the
scrolling dots are not shown in the menu bar.

## Signals

| Signal | Flag | Main-thread action |
|---|---|---|
| `SIGHUP`, `SIGINT`, `SIGTERM` | stop | `-[NSApplication terminate:]` |
| `SIGUSR1` | open | `display::present()` |
| `SIGUSR2` | close | `display::minimize()` |

The signal handler uses only atomic stores, so it is async-signal-safe. The
timer polls these flags on the main thread, avoiding AppKit calls from a signal
handler. **Quit Lyricelle** in the menu bar item reaches the same
`-[NSApplication terminate:]` path through `quitApp:`.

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
  Resources/LICENSE
  Resources/liblyricelle_adapter.dylib
```

It copies `packaging/Info.plist` and `LICENSE`, validates the plist with
`plutil`, ad-hoc signs the nested adapter dylib first and then the bundle, and
verifies with `codesign --verify --deep --strict`. The script exports
`MACOSX_DEPLOYMENT_TARGET=11.0` (unless the caller overrides it), matching
`LSMinimumSystemVersion` 11.0 — the Apple Silicon minimum and the oldest macOS
the app claims to support. The plist carries the MIT copyright string. No
developer account or Xcode project is needed. `CFBundleShortVersionString` and
`CFBundleVersion` are updated by hand alongside `Cargo.toml` when a release is
tagged.

`LSUIElement` makes the app an accessory process: no Dock icon and no app menu
bar. It still shows the `♪` menu bar status item, and the update alert
activates the app while it is on screen. The `setActivationPolicy:` call in
`app::run` is a no-op for the bundled app (AppKit reports `NO` because the plist
already made it an accessory) but keeps a bare binary usable for development.

## Extension points

- **Timing logic stays pure.** `lyrics/model.rs` and `lyrics/parse/` contain
  no AppKit code and are unit-tested; keep new lyric math there.
- **AppKit is split by ownership.** `touchbar/` owns everything that draws on
  or controls the Touch Bar; `menubar/` owns app-level chrome outside it
  (status item, menu, menu bar lyrics, update alerts); `display.rs` decides
  which outputs are active and routes state; `app.rs` stays lifecycle, timers,
  delegate actions, and the pump. New Touch Bar rendering belongs in
  `touchbar/lyrics/`, menu bar rendering in `menubar/lyrics.rs`.
- **Gate sleep prevention and 60 fps work.** Sleep prevention is decided by
  `touchbar::should_keep_awake` (presented + track + playing). New animated
  lyric states must be reported by `touchbar::needs_lyric_animation` so the
  60 fps timer only runs while there is something to animate.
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
  frames (`LYRICE01`/`LYRITM02`) rather than changing them in place.
- **Adding a lyrics source.** Extend `lyrics/providers/mod.rs` and normalize
  its output through `lyrics/parse/mod.rs` into `Lyrics`; the service
  generation/cache logic and all Touch Bar rendering stay unchanged.

## Update check

`update.rs` queries `https://api.github.com/repos/motionzlol/lyricelle/releases/latest`
through the shared curl helper on a background thread at launch. It compares
the release tag (semver `major.minor.patch`, optional leading `v`, ignoring
`-pre`/`+build` suffixes) with `CARGO_PKG_VERSION`. Only a strictly newer
version queues an `UpdateAvailable` notice; automatic checks are skipped when
`LYRICELLE_NO_UPDATE_CHECK` is set to a non-empty value other than `0`, or when
`~/Library/Caches/lyricelle/update-check.stamp` is less than 24 hours old.
Network, HTTP, or JSON failures are logged and ignored so the app keeps working
offline.

Notices are queued in `update.rs` (bounded to four) and drained one at a time on
the main-loop tick by `menubar::show_pending_notice`, which shows each as an
`NSAlert`; while an alert is open, further notices stay queued for later ticks.
An `UpdateAvailable` alert shows the new and current versions, with **Open
Release Page** (opens the validated release URL through `NSWorkspace`) and
**Later** buttons; `UpToDate` and `Failed` alerts (from a manual check) have a
single OK button. **Check for Updates…** in the menu bar item calls
`spawn_manual_check`, which bypasses the throttle and opt-out and always queues
a notice. `--check-update` bypasses everything, runs the check synchronously,
prints the result, and exits.

## Private API risk

`touchbar/private.rs` checks every selector and symbol during `install`, and
`now_playing/mod.rs` treats a missing helper or blocked MediaRemote as non-fatal.
Two private dependencies can break in future macOS releases: the Touch Bar
system-modal hooks and the MediaRemote entitlement workaround through
`/usr/bin/perl`. If either changes, Lyricelle should fail visibly or fall back
to the idle placeholder; any change in semantics needs a fresh test on real
Touch Bar hardware with music playing.
