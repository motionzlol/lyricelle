<h1 align="center">Lyricelle</h1>

<p align="center">Karaoke-style lyrics on your MacBook's Touch Bar.</p>

<p align="center">
  <img src="docs/touchbar.gif" alt="Lyricelle on the Touch Bar, showing Teenage Dirtbag by Wheatus with the lyrics filling in word by word" width="100%">
</p>

Lyricelle puts the song you're listening to on your Touch Bar and keeps it there while you use your Mac. You get the album cover, song title and artist on the left, the current lyric line in the middle, and the playback time next to a close button on the right. As the song plays, the lyric fills in word by word, the same way it does in Apple Music.

Tap the bar to play or pause, swipe right for the next track, and swipe left to go back. The bar stays visible when you switch apps. When you don't need it, the ✕ button folds it down to a small ♪ button in the Control Strip, and tapping that brings it back.

## What you get

- **Lyrics that follow the singing.** Each word lights up as it's sung. Background vocals appear in parentheses with their own timing, and the next line fades in before it starts.
- **Handles real songs.** Long lines scroll sideways instead of shrinking. Instrumental breaks of four seconds or more turn into three dots that slowly fill in over the silence.
- **Works with your music app.** Anything that shows up in macOS Now Playing works, including Spotify and Apple Music. The cover, title, and artist update within about a second when the track changes.
- **Stays awake while you use it.** The Touch Bar normally dims after a minute or so; Lyricelle keeps it lit while the bar is open and lets it sleep normally once you close it.

## Install

1. Download `Lyricelle-intel.zip` from the [Releases page](https://github.com/motionzlol/lyricelle/releases).
2. Unzip it and drag `Lyricelle.app` to your Applications folder.
3. Open Lyricelle. The first time, macOS will warn that it can't check the app because it isn't from the App Store. Go to **System Settings → Privacy & Security**, scroll down, and click **Open Anyway**. You only need to do this once.

Lyricelle is built for Intel Touch Bar MacBooks. Start playing something in Spotify, Music, or any other app that reports to macOS Now Playing and the bar will appear.

To quit Lyricelle later, close the bar to the Control Strip and quit it from Activity Monitor, or run this in Terminal:

```sh
pkill -TERM -f 'Lyricelle.app/Contents/MacOS/Lyricelle'
```

## Controls

| Input | What it does |
|---|---|
| Tap anywhere left of **✕** | Play or pause |
| Swipe right | Next track |
| Swipe left | Previous track |
| **✕** | Collapse the bar to the Control Strip |
| **♪** in the Control Strip | Bring the bar back |

Swipes need about 20 pt of horizontal movement to register. The **✕** button sits outside the tap area, so tapping it only closes the bar.

## About the lyrics

Lyricelle looks up lyrics automatically when a song starts and remembers them for the rest of the session. It checks lrc.red first, since that's where most word-by-word timings come from, and falls back to LRCLIB when lrc.red doesn't have the song. If a song only has line-by-line timings, the line still sweeps smoothly from left to right, just without word-level precision.

While a lookup is running the lyric area says `Finding lyrics…`. If there are no synced lyrics for a track you'll see `No synced lyrics`, and instrumental tracks show `Instrumental`. You need an internet connection the first time you play a song so the lyrics can be fetched. Lyrics come from community databases, so a song you like might not have a synced entry, or the timing might be slightly off.

## Keeping the Touch Bar awake

The Touch Bar usually dims after about 30 seconds without input and turns off completely a little later. While the Lyricelle bar is on screen, the app keeps the Touch Bar awake so the lyrics don't disappear in the middle of a song. Closing the bar releases that hold, so the Touch Bar and display sleep normally again when you're not using it.

## Good to know

- **Requires a MacBook with a Touch Bar.** Tested on macOS 26.7.5; other macOS versions haven't been tried and a future update could break it.
- **First launch needs internet.** Lyrics are fetched the first time each song is played.
- **The bar stays over other apps.** It stays visible when you switch apps, until you close it to the Control Strip.
- **Lyricelle isn't from the App Store** and isn't affiliated with Apple, lrc.red, or LRCLIB. It uses a few undocumented system features to show a permanent bar and read the Now Playing info, which is why it isn't sandboxed or notarized.

## For developers

Lyricelle is a dependency-free Rust app: no third-party crates, with JSON, XML, YAML, and LRC parsing written in the repo. Touch Bar views are built with raw Objective-C runtime calls, and lyrics are fetched through the system `/usr/bin/curl`.

```sh
git clone https://github.com/motionzlol/lyricelle.git
cd lyricelle
./scripts/run.sh                          # build, replace any running copy, run in the foreground
./scripts/build-app.sh                    # build Lyricelle.app for this Mac only
./scripts/build-app.sh x86_64-apple-darwin  # cross-build the Intel app bundle
```

Checks:

```sh
cargo fmt --check
cargo clippy --workspace --release --all-targets -- -D warnings
cargo test --workspace
```

The helpers behind the scenes:

- **Touch Bar:** private system-modal methods on `NSTouchBar` (`presentSystemModalTouchBar:placement:systemTrayItemIdentifier:`, minimize and dismiss) plus `DFRElementSetControlStripPresenceForIdentifier` and `DFRSystemModalShowsCloseBoxWhenFrontMost` from `DFRFoundation`. Every symbol is resolved at startup and missing ones produce a readable error instead of a crash.
- **Now Playing:** since macOS 15.4, MediaRemote refuses requests from ordinary apps, so a small dylib (`crates/adapter`) is loaded inside `/usr/bin/perl`, which still has the needed entitlement. It streams metadata and timing frames on stdout and takes playback commands on stdin. See [docs/architecture.md](docs/architecture.md) for the frame formats and data flow.
- **Keeping the Touch Bar awake:** a `PreventUserIdleDisplaySleep` IOKit power assertion refreshed with `IOPMAssertionDeclareUserActivity` every 15 seconds, plus a HID guard on Intel Macs that resets the Touch Bar backlight's dimming step to normal whenever macOS dims or switches it off.
- **Lyrics:** lrc.red is searched first, then LRCLIB; results are cached per track and lookups run on a worker thread.

The code is grouped into `src/app.rs` (AppKit lifecycle and timers), `src/touchbar/` (bar views, lyric rendering, keep-awake), `src/lyrics/` (lookup, parsers, timing math), `src/now_playing/` (helper process and frame parser), and `crates/adapter/` (the MediaRemote dylib). Module boundaries and data flow are documented in [docs/architecture.md](docs/architecture.md).

Two workflows live in `.github/workflows/`: `ci.yml` runs the format, lint, test, and bundle checks on every push, and `build-intel.yml` builds the Intel `Lyricelle-intel.zip` artifact and attaches it to a GitHub Release when a `v*` tag is pushed. To publish a build:

```sh
git tag v0.1.0
git push origin v0.1.0
```
