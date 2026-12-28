<div align="center">

<img src="docs/touchbar.gif" alt="Lyricelle showing Love The Way You Lie by Eminem on a MacBook Touch Bar, with the current lyric line sweeping word by word" width="100%" />

# Lyricelle

**Karaoke-style lyrics, right on your MacBook's Touch Bar.**

[![Download](https://img.shields.io/github/v/release/motionzlol/lyricelle?style=for-the-badge&label=download&color=ff375f&labelColor=1c1c1e)](https://github.com/motionzlol/lyricelle/releases/latest)
![macOS 11+](https://img.shields.io/badge/macOS%2011%2B-Touch%20Bar-1c1c1e?style=for-the-badge&logo=apple&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-0%20dependencies-dea584?style=for-the-badge&logo=rust&logoColor=white)
[![License](https://img.shields.io/github/license/motionzlol/lyricelle?style=for-the-badge&label=license&color=34c759&labelColor=1c1c1e)](LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/motionzlol/lyricelle/ci.yml?style=for-the-badge&label=ci&labelColor=1c1c1e)](https://github.com/motionzlol/lyricelle/actions/workflows/ci.yml)

[What it does](#what-it-does) · [Install](#install) · [Controls](#controls) · [Lyrics](#how-lyrics-work) · [Troubleshooting](#troubleshooting) · [For developers](#for-developers) · [License](#license)

</div>

---

## What it does

Lyricelle puts the song you're listening to on your MacBook's Touch Bar and keeps it there while you use your Mac. The album cover, title, and artist sit on the left, the current lyric sits in the middle and fills in **word by word**, and the playback time and a close button sit on the right. When nothing is playing, the bar shows a placeholder cover and *Nothing playing*.

Tap to play or pause, swipe right for the next track, or swipe left to go back. Switch apps and the bar stays put. When you don't need it, press ✕ and it folds into the Control Strip as a small **♪** until you tap it again.

- Each word lights up as it's sung, and background vocals in parentheses get their own timing.
- Long lines scroll so the sweep stays in view instead of shrinking the text.
- Instrumental intros, interludes, and outros show three slowly filling dots.
- Works with any app that reports to macOS Now Playing, including Spotify and Apple Music.
- Keeps the Touch Bar awake while a song is playing and the bar is open, and lets it sleep when you pause, collapse the bar, or quit.
- Cached lyrics let you replay songs you've heard before without a connection.

## Install

You need a Touch Bar MacBook running macOS 11 Big Sur or later, on Intel or Apple Silicon. The first time you play a song, Lyricelle needs an internet connection to fetch lyrics. It is not available in the Mac App Store.

1. Download the zip for your Mac from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest): `Lyricelle-arm64.zip` on Apple Silicon, or `Lyricelle-intel.zip` on Intel.
2. Unzip it and drag `Lyricelle.app` into **Applications**.
3. Open `Lyricelle.app`. On macOS 13 or later, allow it under **System Settings → Privacy & Security → Open Anyway**. On macOS 11–12, use **System Preferences → Security & Privacy → General → Open Anyway**.

> Tested on macOS 26.7 on an Intel Touch Bar MacBook Pro.

### Updating

Lyricelle checks GitHub Releases for a newer version in the background at launch, at most once every 24 hours, and shows an alert with an **Open Release Page** button when one is available. You can also choose **Check for Updates…** from the **♪** menu bar menu, or run `Lyricelle --check-update` in a terminal (or `/Applications/Lyricelle.app/Contents/MacOS/Lyricelle --check-update`). To turn off the automatic check, set `LYRICELLE_NO_UPDATE_CHECK=1`.

To update, quit Lyricelle first, then download the zip from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest), unzip it, replace `Lyricelle.app` in **Applications**, and open it again. Replacing the app while the old copy is still running does not switch the running process to the new version.

## Controls

| Input | Action |
|:--|:--|
| Tap anywhere left of ✕ | Play or pause |
| Swipe right | Next track |
| Swipe left | Previous track |
| ✕ | Collapse the bar into the Control Strip |
| ♪ in the Control Strip | Bring the bar back |
| ♪ in the menu bar | Show Lyricelle, Check for Updates…, Quit Lyricelle |

While Lyricelle is running, a **♪** icon appears in the menu bar. Its menu has **Show Lyricelle**, **Check for Updates…**, and **Quit Lyricelle**. If you cannot use the menu, `pkill -TERM -x Lyricelle` or Activity Monitor also quits it. Avoid force-quitting, which can leave the Control Strip item behind until the Touch Bar service restarts.

## How lyrics work

Lyricelle looks up lyrics from two community databases: [lrc.red](https://lrc.red) first for word-level timings, then [LRCLIB](https://lrclib.net) as a fallback. Songs with line-level timings still get a smooth sweep across the line. Instrumental tracks show *Instrumental*, and tracks without synced lyrics show *No synced lyrics*.

Fetched lyrics are cached on disk under `~/Library/Caches/lyricelle/lyrics/`, so replays and songs you've played before work without a connection. A line-only result is refreshed in the background once a day, so a cached song can pick up word-by-word timing if a provider adds it later. If a lookup fails because of a temporary network or provider problem, the bar shows *Could not load lyrics* and retries automatically while the song plays.

## Troubleshooting

| What you see | What it means | What to do |
|:--|:--|:--|
| *Finding lyrics…* | The lookup is still running. | Wait a moment. |
| *Instrumental* | The providers mark the track as instrumental. | Nothing; there are no lyrics to show. |
| *No synced lyrics* | Neither provider has word- or line-timed lyrics for this track. | Nothing; plain unsynced lyrics are never shown. |
| *Could not load lyrics* | The lookup failed because of a network or provider problem. | Lyricelle retries by itself while the song plays. If it keeps happening, check your connection. |
| macOS blocks `Lyricelle.app` on first launch | Apps downloaded outside the App Store need your approval. | Allow it under **Open Anyway** as described in [Install](#install). |
| No bar appears | The bar might be collapsed into the Control Strip. | Tap **♪** in the Control Strip, or choose **Show Lyricelle** from the **♪** menu bar menu. |
| The version did not change after updating | The app was replaced while the old copy was still running. | Quit from the **♪** menu bar menu, replace `Lyricelle.app`, and open it again. |

## For developers

Lyricelle is a dependency-free Rust app with no third-party crates. The JSON, XML, YAML, and LRC parsers live in this repository, the Touch Bar views use raw Objective-C runtime calls, and HTTPS requests go through the system `curl`. The module map, now-playing bridge, and lyrics pipeline are described in [`docs/architecture.md`](docs/architecture.md).

Build from source on a Mac with the Xcode command line tools and a stable Rust toolchain:

```sh
git clone https://github.com/motionzlol/lyricelle.git
cd lyricelle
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

`lyricelle [IDLE_TEXT]` sets the placeholder text shown when nothing is playing (default: `Nothing playing`). `--help` prints the full usage text and signals. Issues and pull requests are welcome.

## License

[MIT](LICENSE) © 2026 max.

Lyrics are provided by [lrc.red](https://lrc.red) and [LRCLIB](https://lrclib.net). Lyricelle is not affiliated with Apple, lrc.red, or LRCLIB.

---

<div align="center">

<a href="https://github.com/motionzlol/lyricelle/releases/latest"><img src="https://img.shields.io/badge/download-latest%20release-ff375f?style=for-the-badge&logo=apple&logoColor=white" alt="Download the latest release" /></a>

<sub>Built by <a href="https://github.com/motionzlol">max</a> · Northamptonshire, England</sub>

</div>
