<div align="center">

# Lyricelle

**your lyrics, right on your mac's touch bar**

the song you're playing, lit up word by word. and if your mac doesn't have a touch bar, it sits in your menu bar instead.

<img src="docs/touchbar.gif" alt="Lyricelle on a MacBook Touch Bar showing John Wayne by Cigarettes After Sex, with each lyric word lighting up as it's sung" width="100%" />

<a href="https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-arm64.zip"><img src="docs/download-arm64.svg" alt="Download for Apple Silicon" height="54" /></a>&nbsp;&nbsp;<a href="https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-intel.zip"><img src="docs/download-intel.svg" alt="Download for Intel" height="54" /></a>

<sub>macOS 11 Big Sur or later &nbsp;·&nbsp; Apple Silicon and Intel &nbsp;·&nbsp; free and open source</sub>

</div>

---

<a id="what-it-is" name="what-it-is"></a>
<img src="docs/readme/what-it-is.svg" alt="what it is" width="100%" />

a small mac app that puts the lyrics of whatever you're listening to on your touch bar. no extra window, no browser tab, no reaching for your phone halfway through a song.

the bar is split into three parts: the album art, track name and artist on the left, the live lyric line in the middle, and the playback clock plus a close button on the right.

when nothing's playing, it shows a placeholder cover and your idle message (default: *nothing playing*).

<a id="on-the-bar" name="on-the-bar"></a>
<img src="docs/readme/on-the-bar.svg" alt="on the bar" width="100%" />

- **tap** anywhere to the left of <kbd>✕</kbd> to play or pause
- **swipe right** for the next track
- **swipe left** to go back one
- **tap <kbd>✕</kbd>** to tuck the bar into the control strip as a small <kbd>♪</kbd>
- **tap <kbd>♪</kbd>** to bring it back out

the bar doesn't care which app is in front. switch windows all you like, it stays where it is. the touch bar also stays lit while a song is playing and goes to sleep when you pause, fold it away or quit.

<a id="what-makes-it-nice" name="what-makes-it-nice"></a>
<img src="docs/readme/what-makes-it-nice.svg" alt="what makes it nice" width="100%" />

- **karaoke sweep:** each word brightens the moment it's sung. lines with backing vocals in parentheses get a second lane that runs alongside the main one.
- **no squinting:** when a line is too long it slides sideways instead of shrinking, keeping the words big and readable.
- **instrumentals:** intros, mid-song breaks and outros become three dots that fill up slowly.
- **plays well with everything:** spotify, apple music, youtube in a browser. if it shows up in now playing, lyricelle follows it.
- **works offline:** once lyrics have loaded for a song, they're saved on your mac, so replaying it later works without a connection.
- **same line in the menu bar:** on macs without a touch bar, the live line sits next to the clock instead.

<a id="menu-bar" name="menu-bar"></a>
<img src="docs/readme/menu-bar.svg" alt="no touch bar? no problem" width="100%" />

<p align="center">
  <img src="docs/menubar.gif" alt="Lyricelle showing the current lyric line in the macOS menu bar, sweeping word by word next to the clock" width="60%" />
  <br />
  <sub>the live line, sweeping right beside the clock</sub>
</p>

without a touch bar, the menu bar item *is* the lyric line. words you've already passed are lit, the rest are dimmed, and long lines scroll. click it and the <kbd>♪</kbd> menu drops down:

- **show lyricelle:** unfold the bar or bring the menu bar line back
- **check for updates…:** ask github if there's a newer version
- **display:** pick **menu bar**, **touch bar** or **both**. your choice sticks between launches
- **quit lyricelle:** close the app

on macs without a touch bar the touch bar options appear greyed out. if lyrics show in both places, folding the bar with <kbd>✕</kbd> turns the menu bar line back into a plain <kbd>♪</kbd> until you choose **show lyricelle**.

<a id="install" name="install"></a>
<img src="docs/readme/install.svg" alt="install" width="100%" />

**before you start:** you need macOS 11 big sur or later, on apple silicon or intel.

1. download the right build from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest) (`Lyricelle-arm64.zip` for apple silicon, `Lyricelle-intel.zip` for intel) or hit one of the buttons at the top
2. unzip the file and drag `Lyricelle.app` into **Applications**
3. open it. the very first launch needs your permission:
   - **macOS 13+:** **System Settings → Privacy & Security → Open Anyway**
   - **macOS 11–12:** **System Preferences → Security & Privacy → General → Open Anyway**

> [!NOTE]
> every song needs an internet connection the first time lyricelle looks it up. once found, the lyrics are saved and work offline from then on.

> [!IMPORTANT]
> lyricelle isn't on the mac app store, which is why macOS asks you to confirm the first launch.

<a id="updating" name="updating"></a>
<img src="docs/readme/updating.svg" alt="updating" width="100%" />

lyricelle quietly checks github for a new release at launch. after a successful check it waits 24 hours before checking again. if there's something newer, you'll get a popup with an **open release page** button. you can also look right away via **check for updates…** in the menu bar menu.

to update yourself, tick these off:

- [ ] quit lyricelle from the menu bar menu
- [ ] download the zip for your mac from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest)
- [ ] unzip it and swap the new `Lyricelle.app` for the old one in **Applications**
- [ ] open it again

> [!WARNING]
> don't replace the app while the old copy is still running. the running copy keeps going, and you'll still be on the old version until you quit and reopen it.

<a id="troubleshooting" name="troubleshooting"></a>
<img src="docs/readme/troubleshooting.svg" alt="if something's off" width="100%" />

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

the lookup ran into a network or provider hiccup. lyricelle retries on its own while the track stays on screen. if it keeps failing, check your connection.

</details>

<details>
<summary><b>macOS won't let me open the app</b></summary>

that's the first-launch approval. allow it under **Open Anyway** as shown in [install](#install).

</details>

<details>
<summary><b>i can't see the bar</b></summary>

first make sure lyricelle is running. then tap <kbd>♪</kbd> in the control strip or choose **show lyricelle** from the menu bar menu, since the bar may just be folded away.

</details>

<details>
<summary><b>the version number didn't change after updating</b></summary>

you probably replaced the app while the old one was still open. quit lyricelle from the menu bar menu, replace `Lyricelle.app`, and open it again.

</details>

<details>
<summary><b>i can't reach the menu to quit</b></summary>

`pkill -TERM -x Lyricelle` in a terminal or activity monitor will quit it as well. avoid force quitting if you can. it can leave the control strip item behind until the touch bar service restarts.

</details>

<a id="lyrics-and-privacy" name="lyrics-and-privacy"></a>
<img src="docs/readme/lyrics-and-privacy.svg" alt="lyrics and privacy" width="100%" />

lyric sources are two community-run databases: [lrc.red][lrc] first, then [LRCLIB][lrclib] as a backup.[^1] both can supply word-by-word timing, though lrc.red gets checked first. if a song only has line-level timing, lyricelle still gives it a smooth sweep across the line.

> no account, no sign-in, no ads, no analytics. just lyrics.

found lyrics are stored locally on your mac. lyricelle isn't affiliated with apple, lrc.red or LRCLIB.

---

<details>
<summary><b>building from source</b></summary>

<br />

lyricelle is a dependency-free rust app with no third-party crates. the json, xml, yaml and lrc parsers, the raw objective-c touch bar calls, and the https client (a thin wrapper around the system `curl`) all live in this repo. the internals are written up in [`docs/architecture.md`](docs/architecture.md).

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

- `lyricelle [IDLE_TEXT]` sets the placeholder text when nothing's playing (default `Nothing playing`)
- `--display auto|menubar|touchbar|both` picks where lyrics show for this run (default `auto`)
- `LYRICELLE_NO_UPDATE_CHECK=1` skips the background update check
- `--check-update` checks for a newer release from a terminal and exits
- `--help` lists the full usage and signals

tested on macOS 26.7 on an intel touch bar macbook pro.

</details>

## license

[MIT](LICENSE) © 2026 max. pull requests and issues are welcome.

[^1]: both are free, volunteer-run projects.

[lrc]: https://lrc.red
[lrclib]: https://lrclib.net

---

<div align="center">

<sub>built by <a href="https://github.com/motionzlol">max</a> in northamptonshire, england</sub>

</div>
