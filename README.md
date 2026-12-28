<h1 align="center">Lyricelle</h1>

<p align="center">
  <strong>Word-by-word lyrics for the MacBook Touch Bar.</strong><br>
  A permanent, system-modal bar that turns whatever is playing into an Apple Music–style sing-along — cover art, title, artist, playback time, and lyrics that light up as they are sung.
</p>

<p align="center">
  <img alt="Platform: macOS Touch Bar" src="https://img.shields.io/badge/platform-macOS%20Touch%20Bar-000000?style=flat-square&amp;logo=apple&amp;logoColor=white">
  <img alt="Rust: zero dependencies" src="https://img.shields.io/badge/Rust-zero%20dependencies-dea584?style=flat-square&amp;logo=rust&amp;logoColor=white">
  <img alt="Lyrics: lrc.red + LRCLIB" src="https://img.shields.io/badge/lyrics-lrc.red%20%2B%20LRCLIB-ff5c8a?style=flat-square">
  <a href="docs/architecture.md"><img alt="Docs: architecture" src="https://img.shields.io/badge/docs-architecture-4c8dff?style=flat-square&amp;logo=readthedocs&amp;logoColor=white"></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/touchbar-dark.gif">
    <source media="(prefers-color-scheme: light)" srcset="docs/touchbar-light.gif">
    <img src="docs/touchbar-light.gif" alt="Lyricelle on the Touch Bar: album cover, title and artist on the left, a word-by-word lyric line sweeping in the middle, elapsed and total time beside the close button on the right" width="100%">
  </picture>
</p>

## Highlights

- **Karaoke, not progress bars.** The current line uses the system font: sung words are bright white, unsung words are dim grey, and the boundary glides left to right tracking every word, syllable, and pause. When a line ends, the next one slides and fades in.
- **Built for real songs.** Background vocals are kept inline in parentheses with their own timings. Overlong lines keep the same font size and scroll to follow the sweep. Instrumental intros, breaks, and outros of 4 seconds or more show three dots that fill smoothly once across the silence.
- **Always there, never asleep.** The bar is system-modal, so it stays visible over every app. While it is shown, Lyricelle keeps the Touch Bar from dimming off; minimizing it to the ♪ Control Strip badge restores normal sleep.
- **Uses every point of the bar.** The lyric area stretches between the actual title/artist text and the time label — typically 550–660 pt instead of a fixed strip.
- **No setup, no dependencies.** Zero third-party Rust crates. Lyrics come from lrc.red with LRCLIB as a fallback; playback comes from macOS Now Playing and MediaRemote.

## Try it

**Requirements**

- A MacBook with a Touch Bar (developed and tested on macOS 26.7.5, MacBookPro16,1).
- A player that reports to macOS Now Playing — Spotify, Apple Music, browser players, and most native players work.
- A Rust toolchain and the Xcode Command Line Tools to build (`codesign` and `plutil` package the app).
- An internet connection the first time each track is played so its lyrics can be fetched.

```sh
git clone https://github.com/motionzlol/lyricelle.git
cd lyricelle
./scripts/run.sh                 # show whatever is playing
./scripts/run.sh "Nothing here"  # custom text when nothing is playing
```

`run.sh` builds `build/Lyricelle.app`, replaces any earlier instance, and runs in the foreground. **Ctrl-C** quits and removes the bar cleanly. The idle text defaults to `"Nothing playing"`; `lyricelle --help` prints the CLI and signal reference.

Play something in Spotify, Music, or any other app that reports to Now Playing. The Touch Bar updates within about a second when the track or album cover changes; long titles truncate at the tail. Elapsed time ticks locally while playing and holds while paused. Pausing freezes the time, sweep, and dots; seeking or skipping updates the bar immediately.

### Build without running

```sh
./scripts/build-app.sh
open build/Lyricelle.app
pkill -TERM -f 'Lyricelle.app/Contents/MacOS/Lyricelle'   # quit the background copy
```

Exit with a signal (`SIGTERM`, `SIGINT`, or `SIGHUP`) rather than `SIGKILL`: the app catches those, dismisses its modal Touch Bar, and stops its now-playing helper. A hard kill can leave the Touch Bar blank until `TouchBarServer` restarts and can orphan the helper until the next track change.

### Controls

| Action | Result |
|---|---|
| **Tap** anywhere left of **✕** | Toggle play/pause |
| **Swipe right** on the bar | Skip to the next track |
| **Swipe left** on the bar | Go back to the previous track |
| **✕** at the far right | Collapse the bar to the Control Strip |
| **♪** in the Control Strip | Bring the Lyricelle bar back |
| **Ctrl-C** in the terminal | Quit and dismiss the bar |
| `SIGUSR1` / `SIGUSR2` | Show / collapse the bar |

Swipes need at least 20 pt of horizontal travel; the **✕** button sits outside the gesture area, so tapping it only closes the bar.

From another terminal:

```sh
PID="$(pgrep -f 'Lyricelle.app/Contents/MacOS/Lyricelle')"
kill -USR2 "$PID"   # close the bar
kill -USR1 "$PID"   # reopen it
kill -TERM "$PID"   # quit for real
```

## How lyrics work

Lyricelle looks up synchronized lyrics automatically whenever the track changes and caches the result for the rest of the session.

1. **lrc.red is the default source.** Lyricelle searches lrc.red, picks the result whose title, artist, and duration best match the playing track, and reads its word-timed TTML — including background-vocal (`ttm:role="x-bg"`) spans inline.
2. **LRCLIB is the fallback.** If lrc.red has no matching word-synced entry, Lyricelle tries LRCLIB by exact title/artist/album/duration and then by search. Lyricsfile word timings are preferred; enhanced LRC is also parsed. Overlapping backing lines are folded into the lead line as parentheticals.
3. **Word sync wins over line sync.** A line-synced entry is shown only if neither provider has word timings; it still sweeps smoothly left to right across the line's duration.
4. **Every state has a place.** `Finding lyrics…` appears while a lookup is in flight; `Instrumental` and `No synced lyrics` are shown in the lyric area instead of leaving a stale line behind. Lookups run on a worker thread using the system's `/usr/bin/curl`, so a slow network never blocks the Touch Bar.
5. **Long gaps breathe.** Intros, interludes, and outros of 4 seconds or more show three dots that fill once, slowly, over the whole silence.
6. **Lines are never cut off.** The next line waits until the previous line's final word finishes before sliding in, so contiguous lines hand off exactly when the last word ends.

Lyrics come from third-party community databases; coverage and timing accuracy depend on their catalogs. Instrumental tracks are recognized when a provider marks them as such.

## Keeping the Touch Bar awake

The Touch Bar normally dims and then switches off after roughly 30–75 seconds without input. While the bar is on screen, Lyricelle holds a display-sleep power assertion and refreshes user activity every 15 seconds, so the idle timer the Touch Bar follows never expires and lyrics keep sweeping. Minimizing the bar to the Control Strip (or quitting) releases both immediately so normal sleep resumes. This uses public IOKit power-management APIs and needs no extra permissions.

## Now Playing on modern macOS

Since macOS 15.4, `mediaremoted` rejects MediaRemote reads from ordinary apps with `Operation not permitted`. Apple's `/usr/bin/perl` still carries the entitlement, so Lyricelle bundles a tiny helper dylib (`crates/adapter`) and runs it inside Perl:

```text
/usr/bin/perl -MDynaLoader ... liblyricelle_adapter.dylib
        │  stdout: LYRICE01 metadata + artwork, LYRITM01 elapsed/duration/rate
        │  stdin:  P (previous) / T (toggle play-pause) / N (next)
        ▼
src/now_playing/ ──► main-loop timer ──► touchbar::set_now_playing
                                     └─► touchbar::set_playback_timing
```

The adapter polls the system-wide now-playing dictionary every 500 ms. A metadata frame (title, artist, album, artwork bytes) is sent only when the track changes, so artwork crosses the pipe once per track. A tiny 32-byte timing frame is sent when playback starts or stops, when the duration appears, or when the position jumps on a seek; between those events the app advances the displayed time locally with a monotonic clock. Gestures on the Touch Bar are interpreted by AppKit gesture recognizers in the app, and the resulting single-byte commands travel down the helper's stdin to `MRMediaRemoteSendCommand`.

If the helper cannot start or MediaRemote returns nothing, the bar simply stays on the placeholder cover with the idle text.

## Project layout

```text
src/
  main.rs, config.rs        CLI entry point and argument parsing
  app.rs                    AppKit lifecycle, delegate callbacks, main tick, 60 fps lyric tick
  signals.rs, sync.rs       async-signal-safe signal flags, poison-tolerant mutex helper
  now_playing/              helper process, binary frame parser, playback commands
  lyrics/
    model.rs, service.rs    lyric model, sweep/dot timing, worker lookup cache
    parse/                  TTML, Lyricsfile YAML, and enhanced LRC parsers
    providers/              lrc.red, LRCLIB, candidate matching
    http.rs, json.rs        curl wrapper and dependency-free JSON reader
  touchbar/
    mod.rs, build.rs, ...   bar policy, AppKit views, metadata, time, keep-awake
    lyrics/                 lyric/dot views, per-frame rendering, transitions
    private.rs              guarded lookups of the private Touch Bar APIs
  objc.rs                   raw Objective-C/AppKit bindings, msg! macro, geometry
crates/adapter/             MediaRemote helper dylib loaded by /usr/bin/perl
docs/                       architecture notes and Touch Bar captures (GIF + PNG poster)
scripts/                    build-app.sh, run.sh
packaging/Info.plist        bundle metadata (LSUIElement, bundle id, version)
```

There are no third-party Rust crates. The app links only against system frameworks (`AppKit`, `Foundation`, `QuartzCore`, `CoreGraphics`, `IOKit`, `objc`) and loads `DFRFoundation` / `MediaRemote` through private framework paths at runtime. See [docs/architecture.md](docs/architecture.md) for module boundaries, data flow, and design notes.

## Private APIs and limitations

- **Touch Bar (background accessory ownership):** `presentSystemModalTouchBar:placement:systemTrayItemIdentifier:`, `minimizeSystemModalTouchBar:`, `dismissSystemModalTouchBar:`, `addSystemTrayItem:` / `removeSystemTrayItem:`, `DFRElementSetControlStripPresenceForIdentifier`, and `DFRSystemModalShowsCloseBoxWhenFrontMost`.
- **Now Playing:** `MediaRemote.framework` through the entitled Perl + adapter bridge (`MRMediaRemoteGetNowPlayingInfo`, `MRMediaRemoteSendCommand`) and the `kMRMediaRemoteNowPlayingInfo*` metadata and timing keys.

Every private symbol and method is resolved defensively. Missing Touch Bar hooks abort startup with a readable error; a missing or blocked now-playing source just leaves the placeholder visible. This is a private-API workaround that works on macOS 26.7.5 today but is not guaranteed to survive future releases. It is fine for personal use and not suitable for the App Store.

## Development checks

```sh
cargo fmt --check
cargo clippy --workspace --release --all-targets -- -D warnings
cargo test --workspace
./scripts/run.sh
```

Unit tests cover CLI parsing, frame parsing, lyric parsing and timing math, candidate matching, rendering math, time formatting, and keep-awake scheduling. The workflow in `.github/workflows/ci.yml` runs the same checks and builds the app bundle on macOS for every push.

<p align="center"><sub>Lyrics from <a href="https://lrc.red">lrc.red</a> and <a href="https://lrclib.net">LRCLIB</a>. Not affiliated with Apple.</sub></p>
