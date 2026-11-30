# Plinth

**An offline desktop music player for your own files. It can also pull audio from a YouTube link into your library.**

[![Check code quality](https://github.com/christufur/plinth/actions/workflows/quality-check.yaml/badge.svg)](https://github.com/christufur/plinth/actions/workflows/quality-check.yaml)
![Tauri 2](https://img.shields.io/badge/Tauri-2-24C8DB)
![SvelteKit](https://img.shields.io/badge/SvelteKit-Svelte_5-FF3E00)
![Rust](https://img.shields.io/badge/Rust-rodio%20%C2%B7%20lofty-000000)
![License: MIT](https://img.shields.io/badge/license-MIT-blue)

![Plinth library view](docs/media/hero.png)

## Overview

Streaming apps rent you music. Local players often feel old. Plinth is a fast, modern player for the music files you already own. It works with no network, starts up from a cache in a moment, and sees new files as you add them. Any online feature (lyrics, cover art, YouTube import) is optional, and it never changes a file unless you tell it to.

We built it as a team over one semester. The design started in Figma, and we changed it after **three rounds of user studies** (the last one had 7 participants in 5 sessions). Each round gave us a list of fixes, and each fix went in as its own pull request.

**Stack:** Tauri 2 (Rust back end, web front end) · SvelteKit with Svelte 5 runes · TypeScript · rodio for playback · lofty for tags · yt-dlp for YouTube audio · souvlaki for OS media controls

## Demo

[▶ Watch the 1-minute demo](docs/media/demo.mp4): library, playback, YouTube import, tag editing, smart playlists and lyrics.

## Features

### Library that keeps up with your folder
Choose a music folder, and Plinth reads the tags into a cache. The next launch opens the library from that cache right away, and a file watcher picks up added, removed or changed files. You can browse by Tracks, Albums, Artists and Playlists, and move through any list with the keyboard alone.

![Browsing the library](docs/media/library.gif)

### Playback
Gapless playback, so live albums and DJ mixes do not stop between tracks. You also get a play queue you can reorder, shuffle, repeat (all or one), favorites, and the hardware media keys with OS now-playing controls (macOS Now Playing, Linux MPRIS, Windows).

![Queue and gapless playback](docs/media/playback.gif)

### YouTube audio to your library
Paste a video link in the header. Plinth strips the audio to an `.m4a`, saves it to your music folder, tidies the title, and shows where it saved the file.

![Stripping audio from a YouTube link](docs/media/youtube.gif)

### Playlists and smart playlists
Make playlists by hand, with drag-to-reorder and a right-click menu. Or make a smart playlist from rules, for example *artist is X*, *year at least 2010*, or *added in the last 30 days*. It updates by itself when the library changes.

![Smart playlist editor](docs/media/smart-playlist.gif)

### Tag editor, lyrics and cover art
Edit title, artist, album, year, track and disc from the app. One click cleans up YouTube-style titles ("(Official Video)", "[4K]"). Synced lyrics (from LRCLIB) highlight on the Now Playing screen, and a click on a line seeks to it. Missing album art comes from MusicBrainz and the Cover Art Archive. Both are cached, and you can switch all online lookups off.

![Cleaning up a downloaded track's tags](docs/media/tag-editor.gif)

![Now Playing with synced lyrics](docs/media/now-playing.gif)

### Mini player and themes
A small always-on-top player window, a full Now Playing screen, and light and dark themes.

| Dark | Light | Mini player |
|---|---|---|
| ![Dark theme](docs/media/dark.png) | ![Light theme](docs/media/light.png) | ![Mini player](docs/media/mini-player.png) |

### Keyboard shortcuts
| Key | Action |
|---|---|
| Space | Play / pause |
| N / P | Next / previous track |
| S / R | Shuffle / repeat |
| M | Mute |
| ← / → | Seek |
| Shift + ↑ / ↓ | Volume |
| ↑ / ↓, Home / End, Enter | Move through a track list, play the selected track |
| ⌘/Ctrl + 1–5 | Tracks, Albums, Artists, Playlists, Now Playing |

## How it works

```mermaid
%%{init: {"flowchart": {"nodeSpacing": 28, "rankSpacing": 90, "padding": 18, "wrappingWidth": 330}, "themeVariables": {"fontSize": "18px"}}}%%
flowchart LR
  subgraph UI["Svelte 5 front end (web view)"]
    direction TB
    views["<b>Views</b><br/>TrackTable · PlayerBar · QueuePopover<br/>NowPlaying + lyrics panel<br/>TagEditor · SmartEditor dialogs"]
    stores["<b>Runes stores</b><br/>player: queue, history, shuffle, repeat<br/>library: tracks + folder<br/>playlists · online toggle · downloader"]
    logic["<b>Pure TypeScript</b><br/>queue.ts · smart.ts · selection.ts<br/>lrc.ts · tags.ts<br/>61 unit tests with bun test"]
    mini["<b>Mini player</b><br/>second window, always on top<br/>only asks main, owns no state"]
    views <--> stores
    stores --> logic
    mini <-. "popout_state / popout_cmd" .-> stores
  end

  subgraph RS["Rust back end (Tauri 2)"]
    direction TB
    audio["<b>player.rs · audio thread</b><br/>rodio decode + output<br/>gapless: next track staged 5 s early<br/><i>play · pause · seek · preload</i>"]
    scan["<b>lib.rs · library</b><br/>scan + read tags with lofty<br/>tag cache, written via temp file<br/>folder watcher with notify<br/><i>scan_folder · cached_tracks · write_tags</i>"]
    dl["<b>lib.rs · YouTube import</b><br/>yt-dlp + ffmpeg, installed on first use<br/>strips audio to .m4a<br/><i>download_audio</i>"]
    online["<b>online.rs · lookups</b><br/>reqwest, retries on 503<br/>art only when the file has none<br/><i>fetch_lyrics · fetch_cover</i>"]
    media["<b>lib.rs · OS integration</b><br/>souvlaki media controls<br/>playlists JSON · mini player window<br/><i>set_now_playing · save_playlists</i>"]
  end

  subgraph DISK["On disk"]
    direction TB
    music[("<b>Music folder</b><br/>mp3 · m4a · flac · …")]
    appdata[("<b>App data</b><br/>tags-v3.json cache<br/>playlists.json<br/>lyrics/ + covers/ cache")]
  end

  subgraph NET["Network: optional, one switch turns it off"]
    direction TB
    yt(["YouTube"])
    lrclib(["LRCLIB<br/>synced lyrics"])
    mb(["MusicBrainz +<br/>Cover Art Archive"])
  end

  UI == "invoke: Tauri commands" ==> RS
  RS -. "events: position · track_changed · track_ended<br/>library_changed · media_key · download_progress" .-> UI

  audio -- "decode" --> music
  scan <-- "read tags · watch · write tags" --> music
  scan --> appdata
  online -- "cache" --> appdata
  dl -- "save .m4a" --> music
  dl --> yt
  online --> lrclib
  online --> mb

  classDef default font-size:16px
```

Some decisions:
- **Audio is decoded in Rust, not in the web view.** A dedicated audio thread owns the rodio player. The next track is appended to it a few seconds before the current one ends, so no gap of silence falls between them.
- **Start from the cache, then check the disk.** The tag cache is written through a temp file, so a crash cannot corrupt it.
- **Online data never writes a file by itself.** Fetched lyrics and art stay in the app's data folder until you choose "Save into file" in the tag editor.

## Team and distribution of labor

| Member | Main contributions |
|---|---|
| **[@christufur](https://github.com/christufur)** | Project lead. Library and metadata view, persistent play queue, playlists and smart playlists, player bar, Figma-to-app restyle, mini player, Now Playing screen, gapless playback, media keys, tag editor, lyrics and cover art, folder watcher, fixes from the user studies |
| **Jason Pena** ([@awkless](https://github.com/awkless)) | YouTube audio stripping back end (yt-dlp), CI workflow for macOS, Linux and Windows, installation docs |
| **Josh** ([@joshmordi](https://github.com/joshmordi)) | Front page wireframe layout (sidebar, list header, player bar), light/dark theme switch, survey 3 UI changes (YouTube styling, tooltips, library labels) |

All work went through pull requests, with review and CI on each one. See the [closed PRs](https://github.com/christufur/plinth/pulls?q=is%3Apr+is%3Aclosed) for the history.

## Get started

### Prerequisites
- [Bun](https://bun.com/docs/installation)
- [Rust](https://rust-lang.org/tools/install/) (stable)
- Nothing else for YouTube import: Plinth downloads yt-dlp and ffmpeg into its app data the first time you use it
- **Linux only:** the WebKit and audio libraries

  ```sh
  sudo apt-get install -y libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libasound2-dev patchelf
  ```

### Run it
```sh
git clone https://github.com/christufur/plinth.git
cd plinth
bun install
bun run tauri dev      # dev build with hot reload
bun run tauri build    # release installer in src-tauri/target/release/bundle
```

### Test it
```sh
bun run check                       # Svelte + TypeScript type check
bun test                            # front-end unit tests (queue, selection, smart rules, tags, lyrics)
cd src-tauri && cargo test          # Rust tests
```

CI runs all three on macOS, Linux and Windows for each pull request.

## License

MIT. See [LICENSE](LICENSE).
