<div align="center">

<img src="docs/touchbar.gif" alt="Lyricelle showing word-by-word lyrics on a MacBook Touch Bar" width="100%" />

# Lyricelle

**Karaoke-style lyrics, right on your MacBook's Touch Bar.**

<br />

[![Download](https://img.shields.io/github/v/release/motionzlol/lyricelle?style=for-the-badge&label=download&color=ff375f&labelColor=1c1c1e)](https://github.com/motionzlol/lyricelle/releases/latest)
![macOS](https://img.shields.io/badge/macOS-Touch%20Bar-1c1c1e?style=for-the-badge&logo=apple&logoColor=white)
![Rust](https://img.shields.io/badge/built%20with-Rust-dea584?style=for-the-badge&logo=rust&logoColor=white)
![Zero dependencies](https://img.shields.io/badge/dependencies-0-34c759?style=for-the-badge)

</div>

---

## 🎤 What is Lyricelle?

Lyricelle puts the song you're listening to on your Touch Bar and keeps it there while you use your Mac. Album cover, title and artist on the left — the current lyric in the middle — playback time and a close button on the right. As the song plays, the lyric fills in **word by word**, the same way it does in Apple Music.

Tap to play or pause, swipe right for the next track, swipe left to go back. Switch apps and the bar stays put. Don't need it? Fold it into the Control Strip and it waits as a tiny ♪ until you tap it again.

<table>
<tr>
<td width="50%" valign="top">

### ⚡ The good stuff

- **Word-by-word timing** — each word lights up as it's sung
- **Background vocals** in parentheses with their own timing
- **Next line preview** fades in before it starts
- **Long lines scroll** instead of shrinking
- **Instrumental breaks** turn into three slowly filling dots
- **Works with any app** that reports to macOS Now Playing — Spotify, Apple Music, anything

</td>
<td width="50%" valign="top">

### 🎛 Controls

| Input | Action |
|:--|:--|
| Tap anywhere left of ✕ | Play / pause |
| Swipe right | Next track |
| Swipe left | Previous track |
| ✕ | Collapse to the Control Strip |
| ♪ in the Control Strip | Bring the bar back |

</td>
</tr>
</table>

## 📦 Get it

1. Grab the build for your Mac from the [latest release](https://github.com/motionzlol/lyricelle/releases/latest): **`Lyricelle-arm64.zip`** on Apple Silicon, or **`Lyricelle-intel.zip`** on Intel.
2. Unzip it and drag `Lyricelle.app` into **Applications**
3. Open it — first launch, allow it under **System Settings → Privacy & Security → Open Anyway**

> Built for Touch Bar MacBooks (Intel and Apple Silicon). Requires an internet connection the first time you play a song so the lyrics can be fetched; after that they are cached locally and work offline. Not from the App Store and not affiliated with Apple, lrc.red, or LRCLIB.

## 🛠 Under the hood

Lyricelle is a **dependency-free Rust app** — no third-party crates. JSON, XML, YAML and LRC parsing are written right in the repo, the Touch Bar views are built with raw Objective-C runtime calls, and lyrics are fetched through the system `curl`.

Lyrics come from community databases: [lrc.red](https://lrc.red) first for word-level timings, falling back to [LRCLIB](https://lrclib.net). Line-only songs still get a smooth sweep; instrumental tracks say *Instrumental*; no synced lyrics? It tells you straight. Fetched lyrics are cached on disk under `~/Library/Caches/lyricelle/lyrics/` so replays and previously played songs work without a connection.

It also keeps the Touch Bar awake while the bar is open, so the lyrics don't vanish mid-chorus — and lets it sleep normally once you close it.

On launch, Lyricelle checks GitHub Releases for a newer version in the background (at most once every 24 hours) and shows a notification if one exists. Set `LYRICELLE_NO_UPDATE_CHECK=1` to skip the automatic check. You can run the check manually from a terminal with `Lyricelle --check-update` (or `/Applications/Lyricelle.app/Contents/MacOS/Lyricelle --check-update`).

### For developers

```sh
git clone https://github.com/motionzlol/lyricelle.git
cd lyricelle
./scripts/run.sh                             # build, replace any running copy, run in the foreground
./scripts/build-app.sh                       # build Lyricelle.app for this Mac only
./scripts/build-app.sh aarch64-apple-darwin  # cross-build the Apple Silicon app bundle
./scripts/build-app.sh x86_64-apple-darwin   # cross-build the Intel app bundle
```

Checks:

```sh
cargo fmt --check
cargo clippy --workspace --release --all-targets -- -D warnings
cargo test --workspace
```

---

<div align="center">

<a href="https://github.com/motionzlol/lyricelle/releases/latest"><img src="https://img.shields.io/badge/download-latest%20release-ff375f?style=for-the-badge&logo=apple&logoColor=white" /></a>

<sub>Built by <a href="https://github.com/motionzlol">max</a> · Northamptonshire, England</sub>

</div>
