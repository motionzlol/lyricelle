<div align="center">

# Lyricelle

**word-by-word lyrics for your touch bar and menu bar**

whatever you're playing, right where you can see it. spotify, apple music, anything that shows up in macOS now playing.

<img src="docs/touchbar.gif" alt="Lyricelle on a MacBook Touch Bar showing John Wayne by Cigarettes After Sex, with each lyric word lighting up as it's sung" width="100%" />

<a href="https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-arm64.zip"><img src="docs/download-arm64.svg" alt="Download for Apple Silicon" height="54" /></a>&nbsp;&nbsp;<a href="https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-intel.zip"><img src="docs/download-intel.svg" alt="Download for Intel" height="54" /></a>

<sub>macOS 11 Big Sur or later &nbsp;·&nbsp; Apple Silicon and Intel &nbsp;·&nbsp; free and open source</sub>

<br /><br />

[what it does](#what-it-does) &nbsp;·&nbsp; [menu bar](#menu-bar-mode) &nbsp;·&nbsp; [install](#install) &nbsp;·&nbsp; [troubleshooting](#troubleshooting) &nbsp;·&nbsp; [build from source](#build-from-source)

</div>

---

## what it does

lyricelle puts the song you're listening to in your touch bar or menu bar. no extra window, no browser tab, no reaching for your phone halfway through a song.

the current lyric fills in word by word, with the album art, title, artist and playback time alongside it on the touch bar. switch apps all you like, it stays put.

<p align="center">
  <img src="docs/readme/modes.svg" alt="Two cards: on the touch bar, cover, title and artist sit on the left, the live lyric line in the middle and the clock plus close button on the right; in the menu bar, the live line sits next to the clock" width="100%" />
</p>

when nothing's playing, you get a placeholder cover and your idle message (default: *nothing playing*).

### touch bar controls

<p align="center">
  <img src="docs/readme/controls.svg" alt="Touch bar gestures: tap to play or pause, swipe right for next track, swipe left for previous track, tap the x to fold into the control strip, tap the note to bring the bar back" width="100%" />
</p>

tap anywhere except <kbd>✕</kbd> to play or pause. swipe right for the next track, or left to go back. press <kbd>✕</kbd> to fold lyricelle into the control strip, then tap <kbd>♪</kbd> to bring it back.

the touch bar stays lit while a song is playing and goes to sleep when you pause, fold it away or quit.

## menu bar mode

no touch bar? lyricelle sits in your menu bar instead. the words you've already passed are lit, the rest are dimmed, and long lines scroll to keep the current word in view.

<p align="center">
  <img src="docs/menubar.gif" alt="Lyricelle showing the current lyric line in the macOS menu bar, sweeping word by word next to the clock" width="80%" />
  <br />
  <sub>the live line, sweeping right beside the clock</sub>
</p>

click the lyric to open the menu:

- `Show Lyricelle` unfolds the touch bar or brings the menu bar line back.
- `Check for Updates…` checks github for a newer version.
- `Display` lets you pick menu bar, touch bar or both. your choice sticks between launches.
- `Quit Lyricelle` closes the app.

on macs without a touch bar, the touch bar options are greyed out. if you're using both displays, folding the touch bar with <kbd>✕</kbd> turns the menu bar line back into a plain <kbd>♪</kbd> until you choose `Show Lyricelle`.

## made for listening

<p align="center">
  <img src="docs/readme/features.svg" alt="Six feature cards: word by word lyrics light up as they're sung and backing vocals get their own lane; long lines glide sideways instead of shrinking; intros and outros fill three dots; works with any music app in now playing; loaded lyrics are saved for offline replays; the touch bar stays lit while a song plays" width="100%" />
</p>

each word lights up as it's sung. backing vocals in parentheses get their own lane, long lines scroll sideways, and instrumental breaks become three filling dots.

found lyrics are cached on your mac, so replays work offline. no account, no sign-in, no ads, no analytics. just lyrics.

## install

you'll need macOS 11 Big Sur or later on an Apple Silicon or Intel mac. a touch bar is optional.

1. Download [Apple Silicon](https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-arm64.zip) or [Intel](https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-intel.zip).
2. Unzip the download and move `Lyricelle.app` into **Applications**.
3. Open it. if macOS asks for approval, allow it under **System Settings → Privacy & Security → Open Anyway**. on macOS 11 or 12, use **System Preferences → Security & Privacy → General → Open Anyway**.

> [!NOTE]
> lyricelle needs an internet connection the first time it looks up a song. once found, the lyrics are saved and work offline.

> [!IMPORTANT]
> lyricelle isn't on the mac app store, which is why macOS asks you to approve the first launch.

## updating

lyricelle checks github for a newer release when it launches. after a successful check, it waits 24 hours before checking again. if there's an update, you'll get a popup with an **Open Release Page** button. you can also choose `Check for Updates…` from the menu bar.

to install an update:

1. Quit lyricelle from the menu bar.
2. Download the zip for your mac from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest).
3. Unzip it and replace `Lyricelle.app` in **Applications**.
4. Open lyricelle again.

> [!WARNING]
> quit before replacing the app. the running copy won't switch to the updated version until you close and reopen it.

## troubleshooting

<details>
<summary><b>it says "finding lyrics…"</b></summary>

still searching. give it a couple of seconds.

</details>

<details>
<summary><b>it says "instrumental"</b></summary>

the track has no vocals, at least according to the databases. nothing to show here.

</details>

<details>
<summary><b>it says "no synced lyrics"</b></summary>

lyricelle couldn't find word- or line-timed lyrics for this track. plain unsynced lyrics aren't shown, so there's nothing to fix here.

</details>

<details>
<summary><b>it says "could not load lyrics"</b></summary>

the lookup hit a network or provider problem. lyricelle retries on its own while the track stays on screen. if it keeps failing, check your connection.

</details>

<details>
<summary><b>macOS won't let me open the app</b></summary>

that's the first-launch approval. allow it under **Open Anyway** as shown in [install](#install).

</details>

<details>
<summary><b>i can't see the lyrics</b></summary>

make sure lyricelle is running. then tap <kbd>♪</kbd> in the control strip or choose `Show Lyricelle` from the menu bar. the touch bar may just be folded away.

</details>

<details>
<summary><b>the version number didn't change after updating</b></summary>

you probably replaced the app while the old one was still open. quit lyricelle from the menu bar, replace `Lyricelle.app`, and open it again.

</details>

<details>
<summary><b>i can't reach the menu to quit</b></summary>

run `pkill -TERM -x Lyricelle` in a terminal or use activity monitor. avoid force quitting if you can. it can leave the control strip item behind until the touch bar service restarts.

</details>

## lyrics and privacy

lyricelle checks [lrc.red](https://lrc.red) first, then LyricsPlus and [Unison](https://unison.boidu.dev) as backups. all three are free, volunteer-run databases that can provide word-by-word timing. if a song only has line-level timing, lyricelle gives it a smooth sweep across the line.

found lyrics are stored locally on your mac. lyricelle isn't affiliated with Apple, lrc.red, LyricsPlus or Unison.

## build from source

lyricelle is a rust app with zero third-party dependencies. the json, xml and lrc parsers, the raw objective-c touch bar calls, and the https client (a thin wrapper around the system `curl`) all live in this repo. there's more detail in [`docs/architecture.md`](docs/architecture.md).

you'll need the xcode command line tools and a stable rust toolchain:

```sh
git clone https://github.com/motionzlol/lyricelle.git
cd lyricelle

# install both targets once if you want to cross-build
rustup target add aarch64-apple-darwin x86_64-apple-darwin

./scripts/run.sh                             # build and run in the foreground
./scripts/build-app.sh                       # build Lyricelle.app for this mac
./scripts/build-app.sh aarch64-apple-darwin  # cross-build for apple silicon
./scripts/build-app.sh x86_64-apple-darwin   # cross-build for intel
```

run these before opening a pr:

```sh
cargo fmt --check
cargo clippy --workspace --release --all-targets -- -D warnings
cargo test --workspace
```

handy options:

- `lyricelle [IDLE_TEXT]` sets the idle text (default: `Nothing playing`).
- `--display auto|menubar|touchbar|both` picks where lyrics show for this run (default: `auto`).
- `LYRICELLE_NO_UPDATE_CHECK=1` skips the background update check.
- `--check-update` checks for a release and exits.
- `--help` lists the full usage and signals.

tested on macOS 26.7 on an intel touch bar macbook pro.

## license

[MIT](LICENSE) © 2026 max. pull requests and issues are welcome.

---

<div align="center">

<sub>built by <a href="https://github.com/motionzlol">max</a> in northamptonshire, england</sub>

</div>
