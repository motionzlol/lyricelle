<h1 align="center">Lyricelle</h1>

<p align="center">Word-by-word lyrics for the MacBook Touch Bar.</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/touchbar-dark.gif">
    <source media="(prefers-color-scheme: light)" srcset="docs/touchbar-light.gif">
    <img src="docs/touchbar-light.gif" alt="Lyricelle on the Touch Bar, showing Teenage Dirtbag by Wheatus with lyrics sweeping word by word" width="100%">
  </picture>
</p>

<p align="center">
  <img alt="macOS Touch Bar" src="https://img.shields.io/badge/macOS-Touch%20Bar-000000?style=flat-square&amp;logo=apple&amp;logoColor=white">
  <img alt="Rust, no third-party dependencies" src="https://img.shields.io/badge/Rust-no%20dependencies-dea584?style=flat-square&amp;logo=rust&amp;logoColor=white">
  <img alt="Lyrics from lrc.red and LRCLIB" src="https://img.shields.io/badge/lyrics-lrc.red%20%2B%20LRCLIB-ff5c8a?style=flat-square">
</p>

Lyricelle is a small Touch Bar app that shows whatever song is playing: the cover, title, and artist on the left, the current lyric line in the middle, and the elapsed and total time next to a close button on the right. The lyric fills in word by word like it does in Apple Music, and the next line slides up when the singer moves on.

The bar sits above every app, not just your music player. Tap it to play or pause, swipe right for the next track, and swipe left to go back. When you're done, the close button folds it into a small ♪ button in the Control Strip, where it can stay out of the way until you tap it again.

## Getting started

You'll need a MacBook with a Touch Bar, a Rust toolchain, and the Xcode command line tools (`codesign` and `plutil` are used to build the app bundle). I've developed and tested this on macOS 26.7.5 on a 16-inch Intel MacBook Pro (MacBookPro16,1); other macOS versions and Apple Silicon machines haven't been tested yet.

```sh
git clone https://github.com/motionzlol/lyricelle.git
cd lyricelle
./scripts/run.sh
```

`run.sh` builds `build/Lyricelle.app`, replaces any earlier copy, and runs it in the foreground. Press **Ctrl-C** to quit and remove the bar. You can pass your own text to show when nothing is playing:

```sh
./scripts/run.sh "Paused"
```

If you only want the app bundle, run `./scripts/build-app.sh` and open `build/Lyricelle.app`. Either way, quit with **Ctrl-C** or `SIGTERM` rather than force-killing it; a hard kill can leave the Touch Bar blank until `TouchBarServer` restarts.

Play something in Spotify, Apple Music, or any other app that reports to macOS Now Playing. The bar updates within about a second when the track changes. Elapsed time ticks locally while playing and stops when you pause. Lyrics are fetched the first time you play a song, so you'll need an internet connection for that.

## Controls

| Input | What it does |
|---|---|
| Tap anywhere left of **✕** | Play or pause |
| Swipe right | Next track |
| Swipe left | Previous track |
| **✕** | Collapse the bar to the Control Strip |
| **♪** in the Control Strip | Bring the bar back |
| **Ctrl-C**, `SIGTERM`, `SIGINT`, or `SIGHUP` | Quit and remove the bar |
| `SIGUSR1` / `SIGUSR2` | Show / collapse the bar |

Swipes need about 20 pt of horizontal travel, and the **✕** button sits outside the gesture area, so tapping it only closes the bar. You can also show or hide the bar from another terminal:

```sh
PID="$(pgrep -f 'Lyricelle.app/Contents/MacOS/Lyricelle')"
kill -USR2 "$PID"   # collapse to the Control Strip
kill -USR1 "$PID"   # show it again
kill -TERM "$PID"   # quit
```

## Lyrics

Lyrics are matched to the current track by title, artist, and duration. lrc.red is checked first because it has word-level timings for most tracks, including background vocals, which are shown inline in parentheses with their own timing. If lrc.red doesn't have a match, Lyricelle falls back to LRCLIB and parses either its Lyricsfile word timings or its enhanced LRC. A line-synced result is only used when neither source has word timings; in that case the line still sweeps smoothly across its duration.

A few details you'll notice while using it:

- Long lines keep the same font size and scroll sideways to follow the sweep instead of shrinking or wrapping.
- The title and artist labels only take up as much room as their text needs, so the lyric area usually gets 550–660 pt of space.
- Instrumental intros, breaks, and outros of four seconds or more show three dots that fill once over the gap, then stay lit.
- The next line waits for the previous line's last word to finish before coming in, so lines don't get cut off early.
- While a lookup is running you'll see `Finding lyrics…`. If a track has no lyrics you'll get `Instrumental` or `No synced lyrics` instead of a stale line from the previous song.

Results are cached for the session, and lookups run on a worker thread using the system `/usr/bin/curl`, so a slow network never blocks the Touch Bar.

## Keeping the Touch Bar awake

The Touch Bar normally dims after about 30 seconds without input and turns off a little later. That's not very useful when the whole point is to have lyrics sitting there while a song plays. While the bar is on screen, Lyricelle holds a `PreventUserIdleDisplaySleep` power assertion and refreshes `IOPMAssertionDeclareUserActivity` every 15 seconds, which keeps the Touch Bar from timing out. Closing the bar releases both, so normal sleep behavior comes back when you're not using it. These are public IOKit APIs, so there are no extra permissions involved.

## How it works

Touch Bar apps get their track info from MediaRemote. Since macOS 15.4, `mediaremoted` rejects MediaRemote reads from ordinary apps, but `/usr/bin/perl` still has the entitlement needed to ask. So Lyricelle bundles a tiny helper dylib (`crates/adapter`) and loads it inside Perl:

```text
/usr/bin/perl -MDynaLoader ... liblyricelle_adapter.dylib
        │  stdout: LYRICE01 metadata + artwork, LYRITM01 elapsed/duration/rate
        │  stdin:  P (previous) / T (toggle play-pause) / N (next)
        ▼
src/now_playing/ ──► main-loop timer ──► touchbar::set_now_playing
                                     └─► touchbar::set_playback_timing
```

The adapter checks the now-playing dictionary every 500 ms. A metadata frame (title, artist, album, artwork bytes) is only sent when the track changes, so the artwork crosses the pipe once per song. A 32-byte timing frame is sent when playback starts or stops, when the duration appears, or when you seek; between those events the app advances the displayed time with a monotonic clock. Playback commands travel the other way as single bytes on the helper's stdin and end up at `MRMediaRemoteSendCommand`.

The Touch Bar itself is owned through the private system-modal methods that Control Strip widgets use (`presentSystemModalTouchBar:…` and friends, plus two functions from `DFRFoundation`). Those are the only private Touch Bar APIs involved, and each one is looked up defensively at startup. If a future macOS removes one, the app exits with a readable error instead of crashing.

Everything is plain Rust with no third-party crates: JSON, XML, YAML, and LRC parsing are all done in the repo, and HTTP goes through `/usr/bin/curl`.

## Good to know

- This leans on private APIs (the system-modal Touch Bar hooks and the MediaRemote-through-Perl trick). It works on macOS 26.7.5 today, but an OS update could break it. It's fine for personal use and not something to put on the App Store.
- Lyrics come from community databases, so a song you love might not have a synced entry, or the timings might be a little off. Plain unsynced lyrics aren't shown.
- It's only been tested on the setup above: an Intel MacBookPro16,1 with a Touch Bar running macOS 26.7.5.
- Lyricelle isn't affiliated with Apple, lrc.red, or LRCLIB.

## Development

```sh
cargo fmt --check
cargo clippy --workspace --release --all-targets -- -D warnings
cargo test --workspace
./scripts/run.sh
```

Tests cover the CLI, frame parsing, lyric parsers and timing math, candidate matching, rendering math, time formatting, and the keep-awake timer. The workflow in `.github/workflows/ci.yml` runs the same checks and builds the app on macOS for each push.

The code is organized by job: `src/app.rs` owns the AppKit lifecycle and timers, `src/touchbar/` is the bar UI, lyric renderer, and keep-awake helper, `src/lyrics/` handles lookup, parsing, and timing, `src/now_playing/` manages the helper process and frames, and `crates/adapter/` is the MediaRemote dylib. [docs/architecture.md](docs/architecture.md) goes into the module boundaries and data flow in more detail.

<p align="center"><sub>Lyrics from <a href="https://lrc.red">lrc.red</a> and <a href="https://lrclib.net">LRCLIB</a>.</sub></p>
