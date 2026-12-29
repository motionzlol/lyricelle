<div align="center">

<img src="docs/banner.svg" alt="Lyricelle: word-by-word lyrics for the MacBook Touch Bar" width="100%" />

**karaoke-style lyrics on your macbook's touch bar. and in the menu bar when you don't have one.**

<img src="docs/touchbar.gif" alt="Lyricelle showing John Wayne by Cigarettes After Sex on a MacBook Touch Bar, with the current lyric line sweeping word by word" width="100%" />

<img src="docs/menubar.gif" alt="Lyricelle showing the current lyric line in the macOS menu bar, sweeping word by word" width="60%" />

<sub>menu bar mode: the current line sweeps right next to the clock</sub>

<a href="https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-arm64.zip"><img src="docs/download-arm64.svg" alt="Download for Apple Silicon" height="54" /></a>&nbsp;&nbsp;<a href="https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-intel.zip"><img src="docs/download-intel.svg" alt="Download for Intel" height="54" /></a>

<sub>macOS 11 Big Sur or later &nbsp;·&nbsp; Apple Silicon and Intel &nbsp;·&nbsp; Rust, zero dependencies &nbsp;·&nbsp; MIT license</sub>

</div>

---

## what it does

lyricelle puts the song you're listening to on your macbook's touch bar and keeps it there while you use your mac. album cover, title and artist sit on the left, the current lyric fills in **word by word** in the middle, and the playback time and close button sit on the right. when nothing is playing, the bar shows a placeholder cover and *nothing playing*.

tap to play or pause, swipe right for the next track, swipe left to go back. switch apps and the bar stays put. when you don't need it, press ✕ and it folds into the control strip as a small **♪** until you tap it again.

no touch bar? the current line shows in the menu bar instead. you can also pick where lyrics show from the ♪ menu: menu bar, touch bar or both.

| feature | what it does |
|:--|:--|
| **word-by-word sweep** | each word lights up as it's sung, and background vocals in parentheses get their own lane and sweep |
| **long lines scroll** | the line slides sideways so the sweep stays in view instead of shrinking the text |
| **instrumental breaks** | intros, interludes and outros become three slowly filling dots |
| **menu bar mode** | the current line in the menu bar, auto on macs without a touch bar, or pick one with `--display menubar` / `both` |
| **any now playing app** | works with spotify, apple music and anything else that reports to macos now playing |
| **keeps the bar awake** | touch bar stays lit while a song plays and the bar is open, and sleeps when you pause, fold it or quit |
| **offline replays** | lyrics that have been found are cached on disk, so songs you've played before work without a connection |

## install

lyricelle is made for touch bar macbooks running macOS 11 big sur or later, on intel or apple silicon. on a mac without a touch bar, the current lyric line shows in the menu bar instead. the first time you play a song, lyricelle needs an internet connection to fetch lyrics. it's not available in the mac app store.

1. download the build for your mac from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest): `Lyricelle-arm64.zip` on apple silicon, or `Lyricelle-intel.zip` on intel.
2. unzip it and drag `Lyricelle.app` into **applications**.
3. open `Lyricelle.app`. on macOS 13 or later, allow it under **system settings → privacy & security → open anyway**. on macOS 11-12, use **system preferences → security & privacy → general → open anyway**.

> tested on macOS 26.7 on an intel touch bar macbook pro.

### updating

lyricelle checks github releases for a newer version in the background at launch. after a successful check it waits 24 hours before checking again. when an update exists it shows an alert with an **open release page** button. you can also choose **check for updates…** from the **♪** menu bar menu, or run `Lyricelle --check-update` in a terminal (or `/Applications/Lyricelle.app/Contents/MacOS/Lyricelle --check-update`). to turn off the automatic check, set `LYRICELLE_NO_UPDATE_CHECK=1`.

to update, quit lyricelle first, then download the zip for your mac from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest), unzip it, replace `Lyricelle.app` in **applications**, and open it again. replacing the app while the old copy is still running doesn't switch the running process to the new version.

## controls

| input | action |
|:--|:--|
| tap anywhere left of ✕ | play or pause |
| swipe right | next track |
| swipe left | previous track |
| ✕ | fold the bar into the control strip |
| ♪ in the control strip | bring the bar back |
| ♪ in the menu bar | show lyricelle, check for updates…, display, quit lyricelle |

when lyrics are shown in the menu bar (no touch bar, or `--display menubar` or `both`), the menu bar item shows the current line with the sung part lit up instead of **♪**. clicking it opens the menu. pressing ✕ on the touch bar or sending `SIGUSR2` folds it back to **♪**, and **show lyricelle** brings the line back. the **display** submenu switches between menu bar, touch bar and both live, and remembers the pick for next launch. on a mac without a touch bar, touch bar and both are greyed out.

the **♪** menu has **show lyricelle**, **check for updates…**, **display** and **quit lyricelle**. if you can't use the menu, `pkill -TERM -x Lyricelle` or activity monitor quits it too. try not to force quit, it can leave the control strip item behind until the touch bar service restarts.

## how lyrics work

lyricelle looks up lyrics from two community databases: [lrc.red](https://lrc.red) first for word-level timings, then [LRCLIB](https://lrclib.net) as a fallback. songs with line-level timings still get a smooth sweep across the line. instrumental tracks show *instrumental*, and tracks without synced lyrics show *no synced lyrics*.

lyrics and instrumental results are cached on disk under `~/Library/Caches/lyricelle/lyrics/`, so replays work without a connection. a line-only result is refreshed in the background once a day, so a cached song can pick up word-by-word timing if a provider adds it later. if a lookup fails because of a temporary network or provider problem, the bar shows *could not load lyrics* and retries by itself with a short backoff while the track stays current.

## troubleshooting

| what you see | what it means | what to do |
|:--|:--|:--|
| *finding lyrics…* | the lookup is still running | wait a sec |
| *instrumental* | the providers mark the track as instrumental | nothing, there are no lyrics to show |
| *no synced lyrics* | neither provider has word- or line-timed lyrics for this track | nothing, plain unsynced lyrics are never shown |
| *could not load lyrics* | the lookup failed because of a network or provider problem | lyricelle retries by itself while the track stays current. if it keeps happening, check your connection |
| macOS blocks `Lyricelle.app` on first launch | apps downloaded outside the app store need your approval | allow it under **open anyway** as described in [install](#install) |
| no bar appears | lyricelle may not be running, or the bar is folded into the control strip | make sure lyricelle is running, then tap **♪** in the control strip or choose **show lyricelle** from the **♪** menu bar menu |
| the version did not change after updating | the app was replaced while the old copy was still running | quit from the **♪** menu bar menu, replace `Lyricelle.app`, and open it again |

## for developers

lyricelle is a dependency-free rust app with no third-party crates. the json, xml, yaml and lrc parsers live in this repo, the touch bar views use raw objective-c runtime calls, and https requests go through the system `curl`. the module map, now-playing bridge and lyrics pipeline are described in [`docs/architecture.md`](docs/architecture.md).

build from source on a mac with the xcode command line tools and a stable rust toolchain:

```sh
git clone https://github.com/motionzlol/lyricelle.git
cd lyricelle

# cross-builds need both targets installed once:
rustup target add aarch64-apple-darwin x86_64-apple-darwin

./scripts/run.sh                             # build, replace any running copy, run in the foreground
./scripts/build-app.sh                       # build Lyricelle.app for this Mac only
./scripts/build-app.sh aarch64-apple-darwin  # cross-build the Apple Silicon app bundle
./scripts/build-app.sh x86_64-apple-darwin   # cross-build the Intel app bundle
```

run the checks before opening a pull request:

```sh
cargo fmt --check
cargo clippy --workspace --release --all-targets -- -D warnings
cargo test --workspace
```

`lyricelle [IDLE_TEXT]` sets the placeholder text shown when nothing is playing (default: `Nothing playing`). `--display auto|menubar|touchbar|both` picks where lyrics are shown (default `auto`: touch bar if this mac has one, menu bar otherwise) and overrides the mode saved from the menu bar's display submenu for that run. `--help` prints the full usage text and signals. issues and pull requests are welcome.

## license

[MIT](LICENSE) © 2026 max.

lyrics are provided by [lrc.red](https://lrc.red) and [LRCLIB](https://lrclib.net). lyricelle is not affiliated with apple, lrc.red or LRCLIB.

---

<div align="center">

<sub>built by <a href="https://github.com/motionzlol">max</a> in northamptonshire, england.</sub>

</div>
