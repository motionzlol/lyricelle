<div align="center">

# Lyricelle

**your lyrics, right on your mac's touch bar**

the song you're playing, lit up word by word. and if your mac doesn't have a touch bar, it sits in your menu bar instead.

<img src="docs/touchbar.gif" alt="Lyricelle on a MacBook Touch Bar showing John Wayne by Cigarettes After Sex, with each lyric word lighting up as it's sung" width="100%" />

<a href="https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-arm64.zip"><img src="docs/download-arm64.svg" alt="Download for Apple Silicon" height="54" /></a>&nbsp;&nbsp;<a href="https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-intel.zip"><img src="docs/download-intel.svg" alt="Download for Intel" height="54" /></a>

<sub>macOS 11 Big Sur or later &nbsp;·&nbsp; Apple Silicon and Intel &nbsp;·&nbsp; free and open source</sub>

</div>

---

## what it does

lyricelle sits quietly on your mac while you listen to music. the album cover, song title and artist are on the left. the current lyric line is in the middle and fills in as the words are sung. the playback time and a close button are on the right. when nothing's playing, you get a placeholder cover and *nothing playing*.

tap to play or pause, swipe right for the next track, swipe left to go back. change apps and it stays right where it is. when you want it out of the way, press ✕ and it folds into the control strip as a small **♪** until you tap it again.

no touch bar? the current line shows in your menu bar next to the clock instead. you can also pick where lyrics appear from the **♪** menu: menu bar, touch bar or both.

## what you get

| feature | what it does |
|:--|:--|
| **word-by-word sweep** | every word lights up as it's sung. backing vocals in parentheses get their own lane and sweep too. |
| **long lines scroll** | a line that doesn't fit slides sideways instead of shrinking, so it stays easy to read. |
| **instrumental breaks** | intros, interludes and outros turn into three slowly filling dots. |
| **menu bar mode** | the current line lives next to the clock. on by default on macs without a touch bar, or pick it yourself. |
| **works with any player** | spotify, apple music, and anything else that shows up in now playing. |
| **keeps the bar awake** | the touch bar stays lit while a song plays and sleeps when you pause or fold it. |
| **offline replays** | songs you've already played are remembered, so they work without a connection. |

## install

1. download the build for your mac from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest): `Lyricelle-arm64.zip` on apple silicon, or `Lyricelle-intel.zip` on intel.
2. unzip it and drag `Lyricelle.app` into **Applications**.
3. open it. the first launch needs your ok: on macOS 13 or later, allow it under **System Settings → Privacy & Security → Open Anyway**. on macOS 11–12, use **System Preferences → Security & Privacy → General → Open Anyway**.

the first time you play a song, lyricelle needs an internet connection to find the lyrics. after that it remembers them. it isn't on the mac app store.

## controls

| touch bar | what it does |
|:--|:--|
| tap anywhere left of ✕ | play or pause |
| swipe right | next track |
| swipe left | previous track |
| ✕ | fold the bar into the control strip |
| ♪ in the control strip | bring the bar back |

<img src="docs/menubar.gif" alt="Lyricelle showing the current lyric line in the macOS menu bar, sweeping word by word next to the clock" width="60%" />

<sub>menu bar mode: the line sweeps along next to the clock</sub>

the **♪** in the menu bar has **show lyricelle**, **check for updates…**, **display** and **quit lyricelle**. the **display** submenu switches between menu bar, touch bar and both straight away, and remembers what you picked. on a mac without a touch bar, touch bar and both are greyed out.

if you can't get to the menu, `pkill -TERM -x Lyricelle` in a terminal or activity monitor quits it too. try not to force quit though, it can leave the control strip item behind until the touch bar restarts.

## when something looks off

| what you see | what it means | what to do |
|:--|:--|:--|
| *finding lyrics…* | the lookup is still running | wait a sec |
| *instrumental* | the track has no vocals | nothing to do here |
| *no synced lyrics* | no word- or line-timed lyrics were found for this song | nothing to do here, plain unsynced lyrics are never shown |
| *could not load lyrics* | the lookup hit a network or provider problem | lyricelle retries on its own while the track plays. if it keeps happening, check your connection |
| macOS won't open `Lyricelle.app` | apps from outside the app store need your approval | allow it under **Open Anyway** as described in [install](#install) |
| no bar shows up | lyricelle may not be running, or the bar is folded into the control strip | make sure it's running, then tap **♪** in the control strip or pick **show lyricelle** from the **♪** menu |
| the version didn't change after updating | the old copy was still running when you replaced it | quit from the **♪** menu, replace `Lyricelle.app`, then open it again |

## updating

lyricelle checks github for a newer release in the background at launch, once a day at most. when there's one waiting, it shows an alert with an **open release page** button. you can also check by hand from **check for updates…** in the **♪** menu.

to update, quit lyricelle first. then download the zip for your mac from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest), unzip it, replace `Lyricelle.app` in **Applications**, and open it again. swapping the app while the old copy is still running won't switch you to the new version.

## about

lyrics come from two community databases: [lrc.red](https://lrc.red) and [LRCLIB](https://lrclib.net). lyricelle tries lrc.red first for word-by-word timing and falls back to LRCLIB. songs with line-level timing still get a smooth sweep across the line.

found lyrics are saved on your mac, so songs you've played before work offline. there's no account and no sign-in. lyricelle isn't affiliated with apple, lrc.red or LRCLIB.

---

<details>
<summary><b>for developers</b></summary>

lyricelle is a dependency-free rust app (no third-party crates). the parsers are in this repo, the touch bar views use the objective-c runtime directly, and https goes through the system `curl`. see [`docs/architecture.md`](docs/architecture.md) for the module map, now-playing bridge and lyrics pipeline.

build from source with the xcode command line tools and a stable rust toolchain:

```sh
git clone https://github.com/motionzlol/lyricelle.git
cd lyricelle

rustup target add aarch64-apple-darwin x86_64-apple-darwin

./scripts/run.sh                             # build, replace any running copy, run it
./scripts/build-app.sh                       # build Lyricelle.app for this Mac
./scripts/build-app.sh aarch64-apple-darwin  # cross-build the Apple Silicon app
./scripts/build-app.sh x86_64-apple-darwin   # cross-build the Intel app
```

checks to run before a pull request:

```sh
cargo fmt --check
cargo clippy --workspace --release --all-targets -- -D warnings
cargo test --workspace
```

a few extra options: `lyricelle [IDLE_TEXT]` changes the placeholder text (default `Nothing playing`), `--display auto|menubar|touchbar|both` picks where lyrics show for that run, and `LYRICELLE_NO_UPDATE_CHECK=1` turns off the background update check. `--help` lists the rest, including signals.

</details>

## license

[MIT](LICENSE) © 2026 max.

<div align="center">

<sub>built by <a href="https://github.com/motionzlol">max</a> in northamptonshire, england</sub>

</div>
