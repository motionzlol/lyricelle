# Lyricelle

Word-by-word lyrics for the MacBook Touch Bar.

The bar shows the system's **Now Playing** track: a small album-cover box with
the song title and artist at the **far left**, the current lyric line sweeping
left to right in the middle like Apple Music, and the elapsed / total time
(`0:15 / 3:42`) just left of a **✕** close button at the **far right**. New
lyric lines slide and fade in shortly before they are sung. Tap anywhere left
of **✕** to play/pause, swipe right for the next track, or swipe left for the
previous track.

![Lyricelle showing an album cover, song title, artist, word-by-word lyric line, and playback time on the Touch Bar](docs/touchbar.png)

## Try it

Requirements: a MacBook with a Touch Bar, a Rust toolchain, and the Xcode
Command Line Tools (`codesign` and `plutil` are used to package the app).

```sh
./scripts/run.sh                    # show whatever is playing
./scripts/run.sh "Nothing here"     # custom text when nothing is playing
```

`run.sh` builds `build/Lyricelle.app`, stops any earlier copy, and runs the app
in the foreground. **Ctrl-C** quits and removes the Touch Bar cleanly. The idle
text defaults to `"Nothing playing"`.

Play something in Spotify, Music, or any other app that reports to macOS Now
Playing. The Touch Bar updates within about a second when the track or album
cover changes; long titles are truncated at the tail. The elapsed time ticks
locally while playing and holds while paused. An internet connection is needed
the first time a track is played so its lyrics can be fetched.

## Lyrics

Lyricelle looks up synchronized lyrics automatically whenever the track changes
and caches the result for the rest of the session.

1. **lrc.red is the default source.** Lyricelle searches lrc.red, picks the
   result whose title, artist, and duration best match the playing track, and
   reads its word-timed TTML.
2. **LRCLIB is the fallback.** If lrc.red has no matching word-synced entry,
   Lyricelle tries LRCLIB by exact title/artist/album/duration and then by
   search. Lyricsfile word timings are preferred; enhanced LRC is also parsed.
3. **Word sync wins over line sync.** A line-synced entry is only shown if
   neither provider has word timings for the track. In that case the line still
   sweeps smoothly from left to right across its full duration.
4. **Instrumental or missing lyrics** show `Instrumental` or
   `No synced lyrics` in the lyric area; `Finding lyrics…` appears while a
   lookup is in flight.
5. **Long instrumental gaps** (intro, breaks, or outro of 4 seconds or more)
   show Apple Music-style three dots. They fill smoothly from left to right
   across the whole silence once, then stay lit until the next line arrives.

The current line uses the system font (SF Pro, semibold 18 pt). Sung words are
bright white and unsung words are dim grey; the boundary wipes left to right
tracking each word's timing, including syllable-level timings and pauses.
Background vocals are kept inline in parentheses with their own timings.
A new line fades/slides in before its first word, while the old line fades out
and moves up; the previous line always finishes its last word before the
hand-off. Lines wider than the lyric area keep the same font size and scroll
horizontally to follow the sweep instead of shrinking or wrapping. The lyric
area stretches between the actual title/artist text and the time label, so
short track info leaves more room for lyrics. Pausing freezes the time, sweep,
and dots; seeking or skipping updates the displayed content immediately.

Lyrics come from third-party community databases (lrc.red and LRCLIB); coverage
and timing accuracy depend on their catalogs. Lookups run on a worker thread
using the system's `/usr/bin/curl`, so a slow network never blocks the Touch
Bar.

### Controls

| Action | Result |
|---|---|
| **Swipe right** on the bar | Skip to the next track |
| **Swipe left** on the bar | Go back to the previous track |
| **Tap** anywhere left of **✕** | Toggle play/pause |
| **✕** at the far right of the Touch Bar | Collapse the bar back to the Control Strip |
| **♪** in the Control Strip | Bring the Lyricelle bar back |
| **Ctrl-C** in the terminal | Quit and dismiss the bar |
| `SIGUSR1` | Show the bar |
| `SIGUSR2` | Collapse the bar to the Control Strip |

Swipes need at least 20 pt of horizontal travel; the **✕** button is excluded
from the gesture area, so tapping it only closes the bar.

The bar is system-modal: it stays up when you switch apps. The **♪** badge is
narrower than the app name on purpose, because the Control Strip truncates
longer labels.

From another terminal:

```sh
PID="$(pgrep -f 'Lyricelle.app/Contents/MacOS/Lyricelle')"
kill -USR2 "$PID"   # close the bar
kill -USR1 "$PID"   # reopen it
kill -TERM "$PID"   # quit for real
```

### Build without running

```sh
./scripts/build-app.sh
open build/Lyricelle.app
pkill -TERM -f 'Lyricelle.app/Contents/MacOS/Lyricelle'   # quit the background copy
```

Exit with a signal (`SIGTERM`, `SIGINT`, `SIGHUP`) rather than `SIGKILL`: the
app catches those signals, dismisses its modal Touch Bar, and stops its
now-playing helper. A hard kill can leave the Touch Bar blank until
`TouchBarServer` restarts and can orphan the helper until the next track change.

`lyricelle --help` prints the CLI and signal reference.

## Keeping the Touch Bar awake

The Touch Bar normally dims and then switches off after about 30-75 seconds
without input. While the bar is on screen, Lyricelle holds a display-sleep
power assertion and refreshes user activity every 15 seconds so the Touch Bar
stays lit and keeps updating with the lyrics. Minimizing the bar to the Control
Strip (or quitting) releases both immediately, so normal sleep behavior returns
when the bar is not shown. It uses public IOKit power-management APIs and needs
no extra permissions.

## Now Playing on modern macOS

Since macOS 15.4, `mediaremoted` rejects MediaRemote reads from ordinary apps
with `Operation not permitted`. Apple's `/usr/bin/perl` still carries the
entitlement, so Lyricelle bundles a tiny helper dylib (`crates/adapter`) and
runs it inside Perl:

```text
/usr/bin/perl -MDynaLoader ... liblyricelle_adapter.dylib
        │  stdout: LYRICE01 metadata + artwork, LYRITM01 elapsed/duration/rate
        │  stdin:  P (previous) / T (toggle play-pause) / N (next)
        ▼
src/now_playing.rs ──► main-loop timer ──► touchbar::set_now_playing
                                        └─► touchbar::set_playback_timing
```

The adapter polls the system-wide now-playing dictionary every 500 ms. A
metadata frame (title, artist, album, artwork bytes) is sent only when the track
changes, so artwork crosses the pipe once per track. A tiny 32-byte timing frame
is sent when playback starts/stops, when the duration appears, or when the
position jumps (seek); between those events the app advances the displayed time
locally with a monotonic clock. Gestures on the Touch Bar are interpreted by
AppKit gesture recognizers in the app, and the resulting single-byte commands
travel down the helper's stdin to `MRMediaRemoteSendCommand`.

If the helper cannot start or MediaRemote returns nothing, the bar simply stays
on the placeholder cover with the idle text. This is a private-API workaround:
it works on macOS 26.7.5 today but is not guaranteed to survive future releases.

## Project layout

```text
src/
  main.rs                 entry point: parse CLI, start the app, map errors to exit codes
  config.rs               CLI parsing and usage text (+ unit tests)
  app.rs                  NSApplication lifecycle, delegate callbacks, 0.1 s main tick, 60 fps lyric tick
  signals.rs              async-signal-safe POSIX signal flags
  sync.rs                 mutex locking that tolerates poisoned locks
  now_playing/
    mod.rs                helper process lifecycle, pending track/timing slots, commands
    frames.rs             metadata and timing frame parser (+ tests)
  lyrics/
    mod.rs                module map and re-exports
    model.rs              lyric model, active-line/dot/sweep math (+ tests)
    service.rs            worker-thread lookup service, cache, request generations
    http.rs               /usr/bin/curl GET wrapper and URL encoding (+ tests)
    json.rs               dependency-free JSON reader for the two APIs (+ tests)
    providers/
      mod.rs              fetch orchestration and shared provider types
      lrc_red.rs          lrc.red search and TTML fetch
      lrclib.rs           LRCLIB get/search, cooldown handling
      matching.rs         title/artist/duration candidate scoring (+ tests)
    parse/
      mod.rs              shared raw line model, finalization, backing-vocal merge
      ttml.rs             lrc.red TTML parser (+ tests)
      lyricsfile.rs       Lyricsfile YAML parser (+ tests)
      lrc.rs              enhanced LRC fallback (+ tests)
  touchbar/
    mod.rs                bar policy, playback clock, dynamic regions, lifecycle
    build.rs              AppKit construction of the bar views and strip item
    track.rs              title/artist/cover updates and lyric-region sizing
    time.rs               playback time formatting (+ tests)
    awake.rs              keeps the Touch Bar from sleeping while the bar is shown (+ tests)
    private.rs            guarded lookups of the private Touch Bar APIs
    lyrics/
      mod.rs              lyric state, slot transitions, 60 fps refresh
      views.rs            lyric/dot AppKit view creation and property helpers
      render.rs           slot rendering, clip/marquee math, dot brightness (+ tests)
  objc.rs                 raw Objective-C/AppKit bindings, msg! macro, geometry, strings
crates/
  adapter/
    src/lib.rs            entry points and poll/stream loop
    src/ffi.rs            minimal Objective-C, libc, and libdispatch bindings
    src/mediaremote.rs    MediaRemote loading, query block, snapshot queries
    src/snapshot.rs       now-playing snapshot extraction, timing sanitization (+ tests)
    src/protocol.rs       frame encoding and timing-change detection (+ tests)
    src/commands.rs       stdin playback commands forwarded to MediaRemote (+ tests)
packaging/
  Info.plist              app bundle metadata (LSUIElement, bundle id, version)
.github/workflows/
  ci.yml                  fmt, clippy, tests, and app bundle build on macOS
scripts/
  build-app.sh            release build of app + adapter -> ad-hoc signed Lyricelle.app
  run.sh                  build, replace an older instance, run in the foreground
docs/
  architecture.md         module boundaries, lifecycle, now-playing/lyrics data flow, UI details
  touchbar.png            capture from a real Touch Bar
```

There are no third-party Rust crates. The app links only against system
frameworks (`AppKit`, `Foundation`, `QuartzCore`, `objc`) and loads
`DFRFoundation` / `MediaRemote` through private framework paths at runtime.
Lyrics lookups shell out to the system `/usr/bin/curl`; parsing is done in
plain Rust.

## Private APIs

- Touch Bar (background accessory ownership): `presentSystemModalTouchBar`,
  `minimizeSystemModalTouchBar`, `dismissSystemModalTouchBar`,
  `addSystemTrayItem:` / `removeSystemTrayItem:`,
  `DFRElementSetControlStripPresenceForIdentifier`,
  `DFRSystemModalShowsCloseBoxWhenFrontMost`.
- Now Playing: `MediaRemote.framework` via the entitled Perl + adapter bridge
  (`MRMediaRemoteGetNowPlayingInfo`, `MRMediaRemoteSendCommand`), plus the
  `kMRMediaRemoteNowPlayingInfo*` metadata and timing keys.

Every private symbol and method is resolved defensively. Missing Touch Bar
hooks abort startup with a readable error; a missing or blocked now-playing
source just leaves the placeholder visible. Fine for personal use, not suitable
for the App Store. Tested on macOS 26.7.5 (MacBookPro16,1).

## Lyrics timing notes

- The sweep is driven by the same extrapolated playback clock as the time
  label, so it stays smooth between adapter polls and freezes exactly when
  paused.
- Timing frames are anchored at the instant the reader thread receives them,
  not at the next 0.1 s tick, and the lyric clock runs at 60 fps. The lyric
  clock adds a small lead (0.28 s) so Touch Bar render/scanout latency does not
  make the sweep trail the singer.
- A line never gets cut off by the next line's lead-in: the hand-off waits
  until the previous line's last word has finished. Contiguous lines therefore
  change right at the previous line's end instead of half a second earlier.
- lrc.red background-vocal spans (`ttm:role="x-bg"`) are included inline in
  parentheses, and overlapping backing lines from Lyricsfile/LRC are folded
  into the lead line rather than replacing it.
- If a track has no word-synced entry, a line-synced entry is used with a
  linear sweep across the line. Instrumental and unavailable states are shown
  in the lyric area rather than leaving a stale line behind.
- Network lookup failures degrade to `No synced lyrics`; playback, time, and
  transport gestures keep working.

See [docs/architecture.md](docs/architecture.md) for the module details and
data flow.

## Development checks

```sh
cargo fmt --check
cargo clippy --workspace --release --all-targets -- -D warnings
cargo test --workspace
./scripts/run.sh
```
