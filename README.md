<div align="center">

<img src="docs/banner.svg" alt="Lyricelle: word-by-word lyrics for the MacBook Touch Bar" width="100%" />

**Karaoke-style lyrics, right on your MacBook's Touch Bar.**

<img src="docs/touchbar.gif" alt="Lyricelle showing John Wayne by Cigarettes After Sex on a MacBook Touch Bar, with the current lyric line sweeping word by word" width="100%" />

<a href="https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-arm64.zip"><img src="docs/download-arm64.svg" alt="Download for Apple Silicon" height="54" /></a>&nbsp;&nbsp;<a href="https://github.com/motionzlol/lyricelle/releases/latest/download/Lyricelle-intel.zip"><img src="docs/download-intel.svg" alt="Download for Intel" height="54" /></a>

<sub>macOS 11 Big Sur or later &nbsp;·&nbsp; Apple Silicon and Intel &nbsp;·&nbsp; Rust, zero dependencies &nbsp;·&nbsp; MIT license</sub>

</div>

---

## What it does

Lyricelle puts the song you're listening to on your MacBook's Touch Bar and keeps it there while you use your Mac. The album cover, title, and artist sit on the left, the current lyric fills in **word by word** in the middle, and the playback time and close button sit on the right. When nothing is playing, the bar shows a placeholder cover and *Nothing playing*.

Tap to play or pause, swipe right for the next track, or swipe left to go back. Switch apps and the bar stays put. When you don't need it, press ✕ and it folds into the Control Strip as a small **♪** until you tap it again.

| Feature | Details |
|:--|:--|
| **Word-by-word sweep** | Each word lights up as it's sung, and background vocals in parentheses get their own lane and sweep. |
| **Long lines scroll** | The line slides sideways so the sweep stays in view instead of shrinking the text. |
| **Instrumental breaks** | Intros, interludes, and outros become three slowly filling dots. |
| **Menu bar fallback** | On a Mac without a Touch Bar the current line shows in the menu bar, or pick where it goes with `--display menubar|touchbar|both`. |
| **Any Now Playing app** | Works with Spotify, Apple Music, and anything else that reports to macOS Now Playing. |
| **Keeps the bar awake** | Keeps the Touch Bar lit while a song plays and the bar is open, and lets it sleep when you pause, collapse, or quit. |
| **Offline replays** | Lyrics that have been found are cached on disk, so songs you've played before work without a connection. |

## Install

Lyricelle is made for Touch Bar MacBooks running macOS 11 Big Sur or later, on Intel or Apple Silicon. On a Mac without a Touch Bar, the current lyric line is shown in the menu bar instead. The first time you play a song, Lyricelle needs an internet connection to fetch lyrics. It is not available in the Mac App Store.

1. Download the build for your Mac from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest): `Lyricelle-arm64.zip` on Apple Silicon, or `Lyricelle-intel.zip` on Intel.
2. Unzip it and drag `Lyricelle.app` into **Applications**.
3. Open `Lyricelle.app`. On macOS 13 or later, allow it under **System Settings → Privacy & Security → Open Anyway**. On macOS 11–12, use **System Preferences → Security & Privacy → General → Open Anyway**.

> Tested on macOS 26.7 on an Intel Touch Bar MacBook Pro.

### Updating

Lyricelle checks GitHub Releases for a newer version in the background at launch. After a successful check it waits 24 hours before checking again. When an update exists, it shows an alert with an **Open Release Page** button. You can also choose **Check for Updates…** from the **♪** menu bar menu, or run `Lyricelle --check-update` in a terminal (or `/Applications/Lyricelle.app/Contents/MacOS/Lyricelle --check-update`). To turn off the automatic check, set `LYRICELLE_NO_UPDATE_CHECK=1`.

To update, quit Lyricelle first, then download the zip for your Mac from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest), unzip it, replace `Lyricelle.app` in **Applications**, and open it again. Replacing the app while the old copy is still running does not switch the running process to the new version.

## Controls

| Input | Action |
|:--|:--|
| Tap anywhere left of ✕ | Play or pause |
| Swipe right | Next track |
| Swipe left | Previous track |
| ✕ | Collapse the bar into the Control Strip |
| ♪ in the Control Strip | Bring the bar back |
| ♪ in the menu bar | Show Lyricelle, Check for Updates…, Display (Menu Bar / Touch Bar / Both), Quit Lyricelle |

When lyrics are shown in the menu bar (no Touch Bar, or `--display menubar` or `both`), the menu bar item displays the current lyric line with the sung part highlighted instead of **♪**. Pressing ✕ on the Touch Bar or sending `SIGUSR2` folds it back to **♪**; **Show Lyricelle** brings the line back. Pick **Display** in the menu to switch between Menu Bar, Touch Bar, and Both live; the choice is saved for next launch. On a Mac without a Touch Bar the Touch Bar and Both choices are disabled.

While Lyricelle is running, a **♪** icon appears in the menu bar. Its menu has **Show Lyricelle**, **Check for Updates…**, **Display**, and **Quit Lyricelle**. If you cannot use the menu, `pkill -TERM -x Lyricelle` or Activity Monitor also quits it. Avoid force-quitting, which can leave the Control Strip item behind until the Touch Bar service restarts.

## How lyrics work

Lyricelle looks up lyrics from two community databases: [lrc.red](https://lrc.red) first for word-level timings, then [LRCLIB](https://lrclib.net) as a fallback. Songs with line-level timings still get a smooth sweep across the line. Instrumental tracks show *Instrumental*, and tracks without synced lyrics show *No synced lyrics*.

Lyrics and instrumental results are cached on disk under `~/Library/Caches/lyricelle/lyrics/`, so replays work without a connection. A line-only result is refreshed in the background once a day, so a cached song can pick up word-by-word timing if a provider adds it later. If a lookup fails because of a temporary network or provider problem, the bar shows *Could not load lyrics* and retries automatically with a short backoff while the track stays current.

## Troubleshooting

| What you see | What it means | What to do |
|:--|:--|:--|
| *Finding lyrics…* | The lookup is still running. | Wait a moment. |
| *Instrumental* | The providers mark the track as instrumental. | Nothing; there are no lyrics to show. |
| *No synced lyrics* | Neither provider has word- or line-timed lyrics for this track. | Nothing; plain unsynced lyrics are never shown. |
| *Could not load lyrics* | The lookup failed because of a network or provider problem. | Lyricelle retries by itself while the track stays current. If it keeps happening, check your connection. |
| macOS blocks `Lyricelle.app` on first launch | Apps downloaded outside the App Store need your approval. | Allow it under **Open Anyway** as described in [Install](#install). |
| No bar appears | Lyricelle may not be running, or the bar is collapsed into the Control Strip. | Make sure Lyricelle is running. Then tap **♪** in the Control Strip, or choose **Show Lyricelle** from the **♪** menu bar menu. |
| The version did not change after updating | The app was replaced while the old copy was still running. | Quit from the **♪** menu bar menu, replace `Lyricelle.app`, and open it again. |

## For developers

Lyricelle is a dependency-free Rust app with no third-party crates. The JSON, XML, YAML, and LRC parsers live in this repository, the Touch Bar views use raw Objective-C runtime calls, and HTTPS requests go through the system `curl`. The module map, now-playing bridge, and lyrics pipeline are described in [`docs/architecture.md`](docs/architecture.md).

Build from source on a Mac with the Xcode command line tools and a stable Rust toolchain:

```sh
git clone https://github.com/motionzlol/lyricelle.git
cd lyricelle

# Cross-builds need both targets installed once:
rustup target add aarch64-apple-darwin x86_64-apple-darwin

./scripts/run.sh                             # build, replace any running copy, run in the foreground
./scripts/build-app.sh                       # build Lyricelle.app for this Mac only
./scripts/build-app.sh aarch64-apple-darwin  # cross-build the Apple Silicon app bundle
./scripts/build-app.sh x86_64-apple-darwin   # cross-build the Intel app bundle
```

Run the checks before opening a pull request:

```sh
cargo fmt --check
cargo clippy --workspace --release --all-targets -- -D warnings
cargo test --workspace
```

`lyricelle [IDLE_TEXT]` sets the placeholder text shown when nothing is playing (default: `Nothing playing`). `--display auto|menubar|touchbar|both` picks where lyrics are shown (default `auto`: Touch Bar if this Mac has one, menu bar otherwise) and overrides the mode saved from the menu bar's Display submenu for that run. `--help` prints the full usage text and signals. Issues and pull requests are welcome.

## License

[MIT](LICENSE) © 2026 max.

Lyrics are provided by [lrc.red](https://lrc.red) and [LRCLIB](https://lrclib.net). Lyricelle is not affiliated with Apple, lrc.red, or LRCLIB.

---

<div align="center">

<sub>Built by <a href="https://github.com/motionzlol">max</a> in Northamptonshire, England.</sub>

</div>
