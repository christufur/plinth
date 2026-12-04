//! The Rust side of Plinth, an offline desktop audio player built on Tauri.
//!
//! The Svelte frontend owns the UI, the play queue and the settings; this crate does everything
//! that needs the OS. Each `#[tauri::command]` function here is called from the frontend with
//! `invoke`, and the backend reports back with Tauri events. In brief:
//!
//! - **Library**: [`scan_folder`] walks a folder for audio files and reads their tags with
//!   `lofty`, keeping a tag cache (`tags-v3.json` in app data) so unchanged files are not read
//!   again. [`cached_tracks`] answers from that cache alone so the list shows at once on launch.
//!   A file watcher then rescans on changes and emits `library_changed`.
//! - **Playback**: [`play`], [`pause`], [`seek`] and friends forward to the audio thread in
//!   [`player`], which emits the playback events.
//! - **Tags**: [`write_tags`] edits a file's tags; [`save_online_tags`] embeds fetched art and
//!   lyrics.
//! - **Online look-ups**: [`fetch_lyrics`] and [`fetch_cover`] call free web services through
//!   [`online`], which caches the answers in app data.
//! - **Downloads**: [`download_audio`] runs yt-dlp to save a URL's audio into the library,
//!   emitting `download_progress`.
//! - **Playlists**: [`load_playlists`] and [`save_playlists`] keep `playlists.json` in app data.
//! - **Windows and the OS**: [`open_popout`] opens the always-on-top mini player, and
//!   [`set_now_playing`] feeds the OS media controls, whose keys arrive as `media_key` events.
//!
//! Commands that touch the disk run their work through `spawn_blocking`, so the UI never waits on
//! file I/O. Errors go back to the frontend as plain `String` messages.
//!
//! Almost everything in this crate is private, so build these docs with
//! `cargo doc --document-private-items --open`.
#![allow(rustdoc::private_intra_doc_links)]
use std::{path::{Path, PathBuf}, sync::{mpsc::Sender, Mutex}, time::Duration};
use notify_debouncer_mini::{
    new_debouncer,
    notify::{RecommendedWatcher, RecursiveMode},
    DebounceEventResult, DebouncedEventBatch, Debouncer,
};
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, PlatformConfig};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tokio::{io::{AsyncBufReadExt, AsyncReadExt, BufReader}, process::Command};

mod online;
mod player;

/// One audio file in the library, as the frontend sees it. Also the value stored in the tag cache.
///
/// Every file found is listed, even one whose tags cannot be read: it then has its filename as
/// the title and no other metadata (see [`read_track_with`]).
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Track {
    /// Full path to the file; it is also the track's identity everywhere.
    path: String,
    /// The tagged title, or the filename without its extension (and without a leading track
    /// number) when the file has none.
    title: String,
    /// The track artist tag.
    artist: Option<String>,
    /// The album artist tag, preferred over `artist` for grouping and look-ups.
    album_artist: Option<String>,
    /// The album tag.
    album: Option<String>,
    /// Track number from the tags, else from a filename like `01 - Song.mp3`.
    track_no: Option<u32>,
    /// Disc number.
    disc: Option<u32>,
    /// Release year.
    year: Option<u32>,
    /// Length in seconds; `0.0` when the audio could not be parsed.
    secs: f64,
    /// When the file was added: its creation time in unix seconds (see [`added_at`]).
    ///
    /// `#[serde(default)]` lets a cache file written before this field existed still load; its
    /// entries get a real value on the next scan.
    #[serde(default)]
    added: u64,
}

/// A file's creation time in unix seconds, its mtime where the OS keeps no birth time, else 0.
fn added_at(m: Option<&std::fs::Metadata>) -> u64 {
    m.and_then(|m| m.created().or_else(|_| m.modified()).ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// Reads a [`Track`] from the file at `path`. Never fails; see [`read_track_with`].
fn read_track(path: &Path) -> Track {
    let meta = std::fs::metadata(path).ok();
    read_track_with(path, meta.as_ref())
}

/// Reads a [`Track`] from the file at `path`, as completely as the file allows.
///
/// `meta` is the file's metadata when the caller already read it, so the added date costs no
/// second `stat`.
///
/// This never fails. A file whose audio is damaged is read again for its tags alone (its length
/// is then `0.0`), and a file with no readable tags at all keeps its filename as the title. When
/// the tags have no track number it is taken from the filename (see [`filename_number`]), and
/// for an untagged title that number is also stripped from the front of the name.
fn read_track_with(path: &Path, meta: Option<&std::fs::Metadata>) -> Track {
    use lofty::{prelude::*, tag::ItemKey};
    let stem = path.file_stem().map_or(String::new(), |s| s.to_string_lossy().into_owned());
    let mut t = Track {
        path: path.to_string_lossy().into_owned(),
        title: stem,
        artist: None,
        album_artist: None,
        album: None,
        track_no: None,
        disc: None,
        year: None,
        secs: 0.0,
        added: added_at(meta),
    };
    // Truncated/mislabeled audio fails the strict read but its tags are often intact: retry without
    // parsing audio properties (duration stays 0). Still unreadable: keep it listed by filename.
    let file = lofty::read_from_path(path).or_else(|_| -> Result<_, Box<dyn std::error::Error>> {
        Ok(lofty::probe::Probe::open(path)?
            .options(lofty::config::ParseOptions::new().read_properties(false))
            .read()?)
    });
    let mut tagged_title = false;
    if let Ok(f) = &file {
        t.secs = f.properties().duration().as_secs_f64();
    }
    if let Some(tag) = file.as_ref().ok().and_then(|f| f.primary_tag().or_else(|| f.first_tag())) {
        let own = |s: Option<std::borrow::Cow<str>>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        if let Some(title) = own(tag.title()) {
            t.title = title;
            tagged_title = true;
        }
        t.artist = own(tag.artist());
        t.album = own(tag.album());
        t.album_artist = own(tag.get_string(ItemKey::AlbumArtist).map(Into::into));
        t.track_no = tag.track();
        t.disc = tag.disk();
        t.year = tag.date().map(|d| d.year as u32);
    }
    // mixtapes often carry the order only in filenames: "01 - Song.mp3"
    if t.track_no.is_none() {
        t.track_no = filename_number(path);
    }
    // an untagged title is the filename; drop its "08 - " prefix once that became the track number
    if !tagged_title && t.track_no.is_some() {
        let rest = t.title.trim_start_matches(|c: char| c.is_ascii_digit());
        t.title = rest.trim_start_matches(|c: char| matches!(c, '-' | '.' | '_' | ' ')).to_string();
    }
    t
}

/// The track number at the start of a filename, as in `01 - Song.mp3` or `7. Song.mp3`.
///
/// Only one to three digits followed by a separator (`-`, `.`, `_` or a space) and more text
/// count, so `1999.mp3` and `2024 Mix.mp3` are not read as track numbers.
fn filename_number(path: &Path) -> Option<u32> {
    let stem = path.file_stem()?.to_str()?;
    let digits: String = stem.chars().take_while(|c| c.is_ascii_digit()).collect();
    let rest = &stem[digits.len()..];
    // require a separator so "2 Chainz.mp3" or "1999.mp3" aren't read as track numbers
    let sep = rest.starts_with(|c: char| matches!(c, '-' | '.' | '_' | ' ') ) && rest.len() > 1;
    (!digits.is_empty() && digits.len() <= 3 && sep).then(|| digits.parse().ok()).flatten()
}

/// The editable tags for [`write_tags_at`]. Each field replaces the file's tag; `None` removes it.
struct Tags {
    /// Title.
    title: Option<String>,
    /// Track artist.
    artist: Option<String>,
    /// Album.
    album: Option<String>,
    /// Album artist.
    album_artist: Option<String>,
    /// Release year; must fit in a `u16`.
    year: Option<u32>,
    /// Track number.
    track_no: Option<u32>,
    /// Disc number.
    disc: Option<u32>,
}

/// Writes `t` into the primary tag of the audio file at `path` and returns the file re-read as a
/// [`Track`].
///
/// A file with no tag yet gets one of its format's usual kind (ID3v2 for MP3, Vorbis comments for
/// FLAC, and so on). Other tags in the file are left alone.
///
/// # Errors
///
/// When the path is not a file, is not an audio file by extension, cannot be parsed, cannot
/// hold tags, or cannot be saved, or when the year does not fit in a `u16`.
fn write_tags_at(path: &Path, t: Tags) -> Result<Track, String> {
    use lofty::{config::WriteOptions, file::AudioFile, prelude::*, tag::{items::Timestamp, Tag}};
    if !path.is_file() {
        return Err(format!("No such file: {}", path.display()));
    }
    if !is_audio(path) {
        return Err(format!("Not an audio file: {}", path.display()));
    }
    let mut file = lofty::read_from_path(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    // a file with no tag yet gets one of its own format's; a stray secondary tag is left as it is
    if file.primary_tag().is_none() {
        let tag_type = file.primary_tag_type();
        file.insert_tag(Tag::new(tag_type));
    }
    let tag = file.primary_tag_mut().ok_or_else(|| format!("{} cannot hold tags", path.display()))?;
    match t.title {
        Some(v) => tag.set_title(v),
        None => tag.remove_title(),
    }
    match t.artist {
        Some(v) => tag.set_artist(v),
        None => tag.remove_artist(),
    }
    match t.album {
        Some(v) => tag.set_album(v),
        None => tag.remove_album(),
    }
    // album artist has no accessor, only the item key
    match t.album_artist {
        Some(v) => {
            tag.insert_text(ItemKey::AlbumArtist, v);
        }
        None => tag.remove_key(ItemKey::AlbumArtist),
    }
    match t.year {
        Some(y) => tag.set_date(Timestamp {
            year: u16::try_from(y).map_err(|_| format!("Year {y} is out of range"))?,
            ..Default::default()
        }),
        None => tag.remove_date(),
    }
    match t.track_no {
        Some(n) => tag.set_track(n),
        None => tag.remove_track(),
    }
    match t.disc {
        Some(n) => tag.set_disk(n),
        None => tag.remove_disk(),
    }
    file.save_to_path(path, WriteOptions::default())
        .map_err(|e| format!("Could not save {}: {e}", path.display()))?;
    Ok(read_track(path))
}

/// Embeds fetched art and lyrics into the audio file at `path`, leaving every other tag as it is.
///
/// - `art` replaces the file's front cover. Any other pictures (a back cover, say) are kept.
/// - `lyrics` stores the plain text if there is any, else the synced LRC text. ID3v2 files get it
///   in the unsynchronised-lyrics frame, other formats in their lyrics field.
///
/// Passing `None` for both still re-saves the file but changes nothing.
///
/// # Errors
///
/// When the path is not a file, is not an audio file, or cannot be read or saved.
fn write_online_at(path: &Path, art: Option<Vec<u8>>, lyrics: Option<online::Lyrics>) -> Result<(), String> {
    use lofty::{
        config::WriteOptions,
        file::AudioFile,
        picture::{Picture, PictureType},
        prelude::*,
        tag::{ItemKey, Tag},
    };
    if !path.is_file() {
        return Err(format!("No such file: {}", path.display()));
    }
    if !is_audio(path) {
        return Err(format!("Not an audio file: {}", path.display()));
    }
    let mut file = lofty::read_from_path(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    if file.primary_tag().is_none() {
        let tag_type = file.primary_tag_type();
        file.insert_tag(Tag::new(tag_type));
    }
    let tag = file.primary_tag_mut().ok_or_else(|| format!("{} cannot hold tags", path.display()))?;
    if let Some(bytes) = art {
        // the frame must say what the bytes are: without a MIME most readers skip the picture
        let mime = online::image_mime(&bytes);
        let pic = Picture::unchecked(bytes).pic_type(PictureType::CoverFront).mime_type(mime).build();
        // a second front cover confuses every reader, so the old one goes; other pictures stay as they are
        tag.remove_picture_type(PictureType::CoverFront);
        tag.push_picture(pic);
    }
    if let Some(l) = lyrics {
        if let Some(text) = l.plain.or(l.synced) {
            // ID3v2 has no field for a synced sheet, only for plain text; UnsyncLyrics is that one
            let key = if tag.tag_type() == lofty::tag::TagType::Id3v2 { ItemKey::UnsyncLyrics } else { ItemKey::Lyrics };
            tag.insert_text(key, text);
        }
    }
    file.save_to_path(path, WriteOptions::default())
        .map_err(|e| format!("Could not save {}: {e}", path.display()))
}

/// **Command.** Writes the tag editor's fields into a file and returns the updated [`Track`].
///
/// Strings are trimmed, and a blank one removes that tag, so the editor can send its text boxes
/// as they are. Numbers set to `None` are removed too. See [`write_tags_at`] for the errors.
#[tauri::command]
async fn write_tags(
    path: String,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    album_artist: Option<String>,
    year: Option<u32>,
    track_no: Option<u32>,
    disc: Option<u32>,
) -> Result<Track, String> {
    // blank fields read as "remove", so the UI can send its text boxes untouched
    let own = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let tags = Tags {
        title: own(title),
        artist: own(artist),
        album: own(album),
        album_artist: own(album_artist),
        year,
        track_no,
        disc,
    };
    let path = PathBuf::from(path);
    // writing is disk I/O: keep it off the main thread, like scan_folder
    tauri::async_runtime::spawn_blocking(move || write_tags_at(&path, tags))
        .await
        .map_err(|e| e.to_string())?
}

/// Makes sure yt-dlp and ffmpeg are installed under `<app data>/libs`, downloading them on first
/// use, and returns the path to the yt-dlp executable.
async fn ensure_binaries(app: &AppHandle) -> Result<PathBuf, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let libs_dir = base.join("libs");
    let downloads_dir = base.join("downloads");

    // Download binaries using yt-dlp crate helper if not already present
    yt_dlp::Downloader::with_new_binaries(&libs_dir, &downloads_dir)
        .await
        .map_err(|e| format!("Installing yt-dlp/ffmpeg failed: {e}"))?;

    #[cfg(target_os = "windows")]
    let binary = libs_dir.join("yt-dlp.exe");
    #[cfg(not(target_os = "windows"))]
    let binary = libs_dir.join("yt-dlp");

    Ok(binary)
}

/// Marks yt-dlp's progress lines on stdout, so they can be told apart from the final file path.
const PROGRESS_TAG: &str = "PLINTH_PROGRESS";

/// Parses a progress line, `PLINTH_PROGRESS <downloaded> <total> <estimate>`, into a fraction in
/// `0.0..=1.0`.
///
/// yt-dlp writes `NA` for a value it does not know. The exact total is used when known, else the
/// estimate. Returns `None` for any other line, or when neither total is known.
fn progress_frac(line: &str) -> Option<f64> {
    let mut it = line.strip_prefix(PROGRESS_TAG)?.split_whitespace().map(|v| v.parse::<f64>().ok());
    let (done, total, est) = (it.next()??, it.next().flatten(), it.next().flatten());
    let total = total.or(est).filter(|t| *t > 0.0)?;
    Some((done / total).clamp(0.0, 1.0))
}

/// **Command.** Downloads the audio of a web page (anything yt-dlp supports) as an M4A file and
/// returns it as a [`Track`].
///
/// The file is saved in `dir` (the user's library folder) or, without one, in
/// `<app data>/downloads`, named after the video's title, with its metadata and thumbnail
/// embedded. yt-dlp and ffmpeg are fetched on first use (see [`ensure_binaries`]). While it runs,
/// `download_progress` events carry the progress as a fraction from `0.0` to `1.0`.
///
/// # Errors
///
/// When the URL is not `http(s)`, the tools cannot be installed, yt-dlp fails (its stderr is
/// included), or it finishes without naming the file it wrote.
#[tauri::command]
async fn download_audio(
    app: AppHandle,
    url: String,
    dir: Option<String>,
) -> Result<Track, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("Not a valid URL".into());
    }

    let binary = ensure_binaries(&app).await?;
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let libs_dir = base.join("libs");
    // save into the user's chosen library folder, else the app-data fallback
    let downloads_dir = dir.map(PathBuf::from).unwrap_or_else(|| base.join("downloads"));

    std::fs::create_dir_all(&downloads_dir).map_err(|e| e.to_string())?;

    let output_template = downloads_dir.join("%(title)s.%(ext)s");

    // TODO: Figure out how to use yt_dlp without timeout issues instead of using a system call
    // to access yt_dlp directly.
    let mut child = Command::new(&binary)
        .arg("-x")
        .arg("--audio-format")
        .arg("m4a")
        .arg("--audio-quality")
        .arg("0")
        .arg("--embed-metadata")
        .arg("--embed-thumbnail")
        .arg("--convert-thumbnails")
        .arg("jpg")
        .arg("--ffmpeg-location")
        .arg(&libs_dir)
        .arg("-o")
        .arg(&output_template)
        .arg("--no-playlist")
        .arg("--force-ipv4")
        // --print implies quiet, so progress needs asking for explicitly
        .arg("--newline")
        .arg("--progress")
        .arg("--progress-template")
        .arg(format!("download:{PROGRESS_TAG} %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s"))
        .arg("--print")
        .arg("after_move:filepath")
        .arg(&url)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to execute process: {e}"))?;

    // drain stderr concurrently so a full pipe can't stall yt-dlp
    let mut stderr = child.stderr.take().unwrap();
    let err_task = tauri::async_runtime::spawn(async move {
        let mut buf = String::new();
        let _ = stderr.read_to_string(&mut buf).await;
        buf
    });

    // progress lines carry the tag; the last other non-empty line is the final file path
    let mut final_path = String::new();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(f) = progress_frac(&line) {
            let _ = app.emit("download_progress", f);
        } else if !line.trim().is_empty() {
            final_path = line.trim().to_string();
        }
    }

    let status = child.wait().await.map_err(|e| e.to_string())?;
    if !status.success() {
        let err_msg = err_task.await.unwrap_or_default();
        return Err(format!("yt-dlp failed: {err_msg}"));
    }

    if final_path.is_empty() {
        return Err("Download completed but no file path was returned.".into());
    }

    Ok(read_track(Path::new(&final_path)))
}

/// Tauri-managed state: the channel to the audio thread started by [`player::spawn`].
struct Audio(Mutex<Sender<player::Cmd>>);

/// Sends a command to the audio thread. If the thread is gone (no audio device) it is dropped.
fn send(a: &State<Audio>, c: player::Cmd) {
    let _ = a.0.lock().unwrap().send(c);
}

/// File extensions treated as audio, compared case-insensitively.
const AUDIO_EXT: &[&str] = &["mp3", "flac", "wav", "ogg", "aac", "m4a"];

/// Recursively collects every audio file under `dir` into `out`. Folders that cannot be read are
/// skipped.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out);
        } else if is_audio(&path) {
            out.push(path);
        }
    }
}

/// Whether `path` has one of the [`AUDIO_EXT`] extensions. Only the name is checked, not the
/// contents.
fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXT.contains(&e.to_ascii_lowercase().as_str()))
}

/// Tauri-managed state: the watcher on the library folder, if one is running.
///
/// There is only ever one; [`watch`] replaces it when the library folder changes, and dropping
/// the old one stops it.
struct Watch(Mutex<Option<Debouncer<RecommendedWatcher>>>);

/// How long the folder must stay quiet before a rescan, so a file copy or a download triggers one
/// rescan rather than one per chunk written.
const WATCH_DEBOUNCE: Duration = Duration::from_secs(1);

/// The watcher's event: the folder it scanned along with its tracks. A scan of the folder the user
/// just switched away from can finish last, and the frontend must be able to tell it apart.
#[derive(serde::Serialize, Clone)]
struct LibraryChanged {
    /// The library folder that was scanned.
    root: String,
    /// Every track in it, sorted as [`sort_tracks`] does.
    tracks: Vec<Track>,
}

/// Starts watching `root` recursively, replacing any earlier watcher (see [`Watch`]).
///
/// When audio files or folders change, it waits for [`WATCH_DEBOUNCE`] of quiet, rescans the
/// whole folder through the tag cache at `cache`, and emits `library_changed` with a
/// [`LibraryChanged`]. If the folder has gone (an unplugged drive, say) it does not rescan, so the
/// cache and the list are not wiped.
fn watch(app: &AppHandle, root: PathBuf, cache: PathBuf) -> Result<(), String> {
    let (emit_app, scan_root, scan_cache) = (app.clone(), root.clone(), cache);
    let mut debouncer = new_debouncer(WATCH_DEBOUNCE, move |res: DebounceEventResult| {
        // Rescan is the backend saying it dropped events: take it as "something changed"
        let changed = match &res {
            Ok(DebouncedEventBatch::Rescan) => true,
            // a folder event (no extension) means audio moved with it
            Ok(DebouncedEventBatch::Events(events)) => {
                events.iter().any(|e| is_audio(&e.path) || e.path.extension().is_none())
            }
            _ => false,
        };
        if !changed {
            return;
        }
        let (app, root, cache) = (emit_app.clone(), scan_root.clone(), scan_cache.clone());
        tauri::async_runtime::spawn_blocking(move || {
            // an unplugged drive reads as an empty folder: scanning it would wipe the cache and the list
            if !root.is_dir() {
                return;
            }
            let tracks = scan(&[root.clone()], Some(&cache));
            let root = root.to_string_lossy().into_owned();
            let _ = app.emit("library_changed", LibraryChanged { root, tracks });
        });
    })
    .map_err(|e| e.to_string())?;
    debouncer
        .watcher()
        .watch(&root, RecursiveMode::Recursive)
        .map_err(|e| e.to_string())?;
    // dropping the old one stops it
    *app.state::<Watch>().0.lock().unwrap() = Some(debouncer);
    Ok(())
}

/// **Command.** Scans a library folder and returns all its tracks, sorted as [`sort_tracks`] does.
///
/// Uses and refreshes the tag cache, so only new or changed files are read. Afterwards it starts
/// a watcher on the folder (see [`watch`]) for live updates; if that fails the scan result is
/// still returned.
///
/// # Errors
///
/// When the folder does not exist. This is an error rather than an empty list so that a missing
/// drive cannot wipe the tag cache.
#[tauri::command]
async fn scan_folder(app: AppHandle, path: String) -> Result<Vec<Track>, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let (root, cache) = (PathBuf::from(path), base.join("tags-v3.json"));
    // a missing folder (drive unplugged) must not scan as empty: that would wipe the tag cache
    if !root.is_dir() {
        return Err(format!("Folder not found: {}", root.display()));
    }
    let (scan_root, scan_cache) = (root.clone(), cache.clone());
    // sync commands run on the main thread; tag reads would freeze the UI
    let tracks = tauri::async_runtime::spawn_blocking(move || scan(&[scan_root], Some(&scan_cache)))
        .await
        .map_err(|e| e.to_string())?;
    // no watcher only means no live updates; the scan itself still worked
    let _ = watch(&app, root, cache);
    Ok(tracks)
}

/// **Command.** The tracks the tag cache holds for a folder, without reading any audio file.
///
/// The frontend calls this on launch to show the library at once, then calls [`scan_folder`] to
/// catch up with whatever changed.
#[tauri::command]
async fn cached_tracks(app: AppHandle, path: String) -> Result<Vec<Track>, String> {
    let cache = app.path().app_data_dir().map_err(|e| e.to_string())?.join("tags-v3.json");
    tauri::async_runtime::spawn_blocking(move || cached(&cache, Path::new(&path)))
        .await
        .map_err(|e| e.to_string())
}

/// The tag cache, as stored in `tags-v3.json`: file path to `((mtime, size), track)`.
///
/// An entry is reused while the file's mtime and size still match its stamp (see [`stamp`]).
type Cache = std::collections::HashMap<String, ((u64, u64), Track)>;

/// Reads a file's metadata and its cache stamp, `(mtime in unix seconds, size in bytes)`, with a
/// single `stat`. Values that cannot be read are `0`.
fn stamp(p: &Path) -> (Option<std::fs::Metadata>, (u64, u64)) {
    let m = std::fs::metadata(p).ok();
    let mtime = m
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let size = m.as_ref().map_or(0, |m| m.len());
    (m, (mtime, size))
}

/// Writes a cache file through a temp beside it, then renames over it: two scans writing at once, or
/// one that dies midway, leave the previous file whole rather than half of two.
fn write_atomic(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = file.with_extension(format!("{n}.tmp"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, file)
}

/// Finds every audio file under `roots` and returns them as sorted [`Track`]s.
///
/// With a `cache_file`, a file whose stamp matches its cache entry is taken from the cache and
/// only the rest are read. The cache is then rewritten with just the files seen, so deleted files
/// drop out. Without one every file is read.
fn scan(roots: &[PathBuf], cache_file: Option<&Path>) -> Vec<Track> {
    let mut files = Vec::new();
    for r in roots {
        walk(r, &mut files);
    }
    files.sort();
    // roots may overlap (library folder inside app data)
    files.dedup();

    let old: Cache = cache_file
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut fresh = Cache::new();
    let mut out = Vec::with_capacity(files.len());
    for p in &files {
        let key = p.to_string_lossy().into_owned();
        let (meta, st) = stamp(p);
        let mut t = match old.get(&key) {
            Some((s, t)) if *s == st => t.clone(),
            _ => read_track_with(p, meta.as_ref()),
        };
        // set on every scan, cache hit or not: entries written before this field existed get a real
        // value here, and a file moved into the folder keeps its own creation time
        t.added = added_at(meta.as_ref());
        // only seen files survive: deleted ones are pruned
        fresh.insert(key, (st, t.clone()));
        out.push(t);
    }
    if let (Some(f), Ok(b)) = (cache_file, serde_json::to_vec(&fresh)) {
        // a second scan may be writing too: never half a file
        let _ = write_atomic(f, &b);
    }

    sort_tracks(&mut out);
    out
}

/// Sorts tracks into library order: by album artist (else artist), album, disc, track number,
/// then path, ignoring case. Tracks missing a field sort before those that have it.
///
/// Both [`scan`] and [`cached`] use it, so the list does not reorder when the scan replaces the
/// cached view.
fn sort_tracks(tracks: &mut [Track]) {
    tracks.sort_by_cached_key(|t| {
        (
            t.album_artist.as_ref().or(t.artist.as_ref()).map(|s| s.to_lowercase()),
            t.album.as_ref().map(|s| s.to_lowercase()),
            t.disc,
            t.track_no,
            t.path.to_lowercase(),
        )
    });
}

/// The cache entries for files under `root`, sorted, without touching the files themselves.
/// A missing or unreadable cache gives an empty list.
fn cached(cache_file: &Path, root: &Path) -> Vec<Track> {
    let cache: Cache = std::fs::read(cache_file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut out: Vec<Track> = cache
        .into_values()
        .map(|(_, t)| t)
        .filter(|t| Path::new(&t.path).starts_with(root))
        .collect();
    sort_tracks(&mut out);
    out
}

/// **Command.** A track's cover art as a `data:` URL, from local sources only; never the network.
///
/// It tries, in order: the picture embedded in the file (see [`find_cover`]), an image beside the
/// file, and art fetched earlier by [`fetch_cover`]. `artist` and `title` are the cleaned names
/// that look-up used, so art fetched for a download with no album tag is found again. `None` when
/// there is no art anywhere.
#[tauri::command]
async fn cover_art(
    app: AppHandle,
    path: String,
    artist: Option<String>,
    title: Option<String>,
) -> Option<String> {
    let base = app.path().app_data_dir().ok();
    tauri::async_runtime::spawn_blocking(move || {
        let path = Path::new(&path);
        find_cover(path).or_else(|| online::cached_cover(&base?, &read_track(path), artist.as_deref(), title.as_deref()))
    })
    .await
    .ok()
    // offline is the normal case: no art is not an error
    .flatten()
}

/// **Command.** Lyrics for a track, from the cache or from LRCLIB. See [`online::fetch_lyrics`].
///
/// `artist` and `title` are the frontend's cleaned-up names, sent when the tags are only a video
/// title; the tags are used otherwise. `Ok(None)` means no lyrics were found.
///
/// # Errors
///
/// When the request fails (offline, for instance) or the answer cannot be cached. The frontend
/// treats that as "no lyrics".
#[tauri::command]
async fn fetch_lyrics(
    app: AppHandle,
    path: String,
    artist: Option<String>,
    title: Option<String>,
) -> Result<Option<online::Lyrics>, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let t = read_track(Path::new(&path));
    online::fetch_lyrics(&base, &t, artist.as_deref(), title.as_deref()).await
}

/// **Command.** Lyrics already cached for a track, with no request made. The lyrics panel uses
/// this when online look-ups are switched off.
#[tauri::command]
async fn cached_lyrics(app: AppHandle, path: String) -> Result<Option<online::Lyrics>, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let t = read_track(Path::new(&path));
    tauri::async_runtime::spawn_blocking(move || online::cached_lyrics(&base, &t))
        .await
        .map_err(|e| e.to_string())
}

/// **Command.** Album art from MusicBrainz and the Cover Art Archive, as a `data:` URL. See
/// [`online::fetch_cover`].
///
/// A track with no album tag is searched for by song instead, using `artist` and `title` (the
/// same cleaned names as [`fetch_lyrics`]). `Ok(None)` means no art was found.
#[tauri::command]
async fn fetch_cover(
    app: AppHandle,
    path: String,
    artist: Option<String>,
    title: Option<String>,
) -> Result<Option<String>, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let t = read_track(Path::new(&path));
    online::fetch_cover(&base, &t, artist.as_deref(), title.as_deref()).await
}

/// The answer of [`cached_online`]: which fetched items are cached for a track.
#[derive(serde::Serialize)]
struct Cached {
    /// Fetched cover art is cached.
    art: bool,
    /// Fetched lyrics are cached.
    lyrics: bool,
}

/// **Command.** Which fetched items the online cache holds for a track, so the tag editor only
/// offers "Save into file" when there is something to save. Never touches the network.
#[tauri::command]
async fn cached_online(app: AppHandle, path: String) -> Result<Cached, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let path = PathBuf::from(path);
    tauri::async_runtime::spawn_blocking(move || {
        let (art, lyrics) = online::cached(&base, &read_track(&path));
        Cached { art: art.is_some(), lyrics: lyrics.is_some() }
    })
    .await
    .map_err(|e| e.to_string())
}

/// **Command.** Embeds the cached art and lyrics into the file itself (see [`write_online_at`])
/// and returns the re-read [`Track`].
///
/// Only called on an explicit click in the tag editor; fetching alone never writes to a file.
///
/// # Errors
///
/// When nothing has been fetched for the track yet, or the file cannot be written.
#[tauri::command]
async fn save_online_tags(app: AppHandle, path: String) -> Result<Track, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let path = PathBuf::from(path);
    tauri::async_runtime::spawn_blocking(move || {
        let t = read_track(&path);
        let (art, lyrics) = online::cached(&base, &t);
        if art.is_none() && lyrics.is_none() {
            return Err("Nothing fetched for this track yet".into());
        }
        write_online_at(&path, art, lyrics)?;
        Ok(read_track(&path))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Cover art stored with the file at `path`, as a `data:` URL.
///
/// It tries the front cover embedded in the file's tags (or, failing that, its first picture),
/// then a JPEG or PNG in the same folder whose name starts with `cover`, `folder` or `front`.
fn find_cover(path: &Path) -> Option<String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use lofty::{picture::PictureType, prelude::*};
    let data_url = |mime: &str, bytes: &[u8]| format!("data:{mime};base64,{}", STANDARD.encode(bytes));

    if let Ok(f) = lofty::read_from_path(path) {
        if let Some(tag) = f.primary_tag().or_else(|| f.first_tag()) {
            let pics = tag.pictures();
            let pic = pics.iter().find(|p| p.pic_type() == PictureType::CoverFront).or(pics.first());
            if let Some(p) = pic {
                let mime = p.mime_type().map_or("image/jpeg", |m| m.as_str());
                return Some(data_url(mime, p.data()));
            }
        }
    }
    for entry in std::fs::read_dir(path.parent()?).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let mime = match name.rsplit_once('.') {
            Some((_, "jpg" | "jpeg")) => "image/jpeg",
            Some((_, "png")) => "image/png",
            _ => continue,
        };
        if ["cover", "folder", "front"].iter().any(|k| name.starts_with(k)) {
            return std::fs::read(entry.path()).ok().map(|b| data_url(mime, &b));
        }
    }
    None
}

/// A user playlist, as stored in `playlists.json`.
#[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
struct Playlist {
    /// A unique ID chosen by the frontend.
    id: String,
    /// The name shown to the user.
    name: String,
    /// Track paths in playlist order. The same path may appear more than once.
    tracks: Vec<String>,
    /// A smart playlist's rules, or `None` for a plain playlist.
    ///
    /// Kept as raw JSON because the frontend owns their shape. Playlists saved before rules
    /// existed load without them, and a plain playlist is saved without the key at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rules: Option<serde_json::Value>,
}

/// Reads the playlists file at `path`. A missing file is the first run and gives no playlists.
///
/// # Errors
///
/// When the file exists but cannot be read or parsed. This is an error rather than an empty list
/// so the next save cannot overwrite the user's playlists.
fn read_playlists(path: &Path) -> Result<Vec<Playlist>, String> {
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("Failed to read playlists.json: {e}")),
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("Failed to parse playlists.json: {e}")),
    }
}

/// Saves `playlists` to `path`, creating its folder if needed.
///
/// It writes `playlists.json.tmp` and then renames it over the real file, so a crash mid-write
/// cannot leave a half-written file behind.
fn write_playlists(path: &Path, playlists: &[Playlist]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec(playlists).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, bytes).map_err(|e| format!("Failed to write playlists.json.tmp: {e}"))?;
    std::fs::rename(tmp, path).map_err(|e| format!("Failed to rename playlists.json.tmp to playlists.json: {e}"))
}

/// The path of `playlists.json` in the app data folder.
fn playlists_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("playlists.json"))
}

/// **Command.** Loads the user's playlists. See [`read_playlists`].
#[tauri::command]
fn load_playlists(app: AppHandle) -> Result<Vec<Playlist>, String> {
    read_playlists(&playlists_file(&app)?)
}

/// **Command.** Saves the user's playlists, replacing all of them. See [`write_playlists`].
#[tauri::command]
fn save_playlists(app: AppHandle, playlists: Vec<Playlist>) -> Result<(), String> {
   write_playlists(&playlists_file(&app)?, &playlists)
}

/// **Command.** Plays a file now, from `start_at` seconds in (from the start if absent). See
/// [`player::Cmd::Play`].
#[tauri::command]
fn play(path: String, start_at: Option<f64>, a: State<Audio>) {
    send(&a, player::Cmd::Play(path, start_at.unwrap_or(0.0)))
}

/// **Command.** Stages the next track behind the playing one so it starts with no gap; `None`
/// cancels the staged track. See [`player::Cmd::Preload`].
#[tauri::command]
fn preload(path: Option<String>, a: State<Audio>) {
    send(&a, player::Cmd::Preload(path))
}

/// **Command.** Pauses playback.
#[tauri::command]
fn pause(a: State<Audio>) {
    send(&a, player::Cmd::Pause)
}

/// **Command.** Resumes paused playback.
#[tauri::command]
fn resume(a: State<Audio>) {
    send(&a, player::Cmd::Resume)
}

/// **Command.** Jumps to `secs` seconds into the current track.
#[tauri::command]
fn seek(secs: f64, a: State<Audio>) {
    send(&a, player::Cmd::Seek(secs))
}

/// **Command.** Sets the volume, from `0.0` (silent) to `1.0` (full).
#[tauri::command]
fn set_volume(vol: f32, a: State<Audio>) {
    send(&a, player::Cmd::Volume(vol))
}

/// Where the mini player's last position and size are kept: `popout-frame.txt` in app data.
fn popout_frame_file(app: &AppHandle) -> Option<std::path::PathBuf> {
    Some(app.path().app_data_dir().ok()?.join("popout-frame.txt"))
}

/// The mini player's saved frame as logical `(x, y, width, height)`, if one was saved and reads
/// as four numbers.
fn load_popout_frame(app: &AppHandle) -> Option<(f64, f64, f64, f64)> {
    let text = std::fs::read_to_string(popout_frame_file(app)?).ok()?;
    let n: Vec<f64> = text.split_whitespace().filter_map(|v| v.parse().ok()).collect();
    (n.len() == 4).then(|| (n[0], n[1], n[2], n[3]))
}

/// Saves the mini player's position and size (in logical pixels) so it reopens where it was.
///
/// Best effort: if this fails, the popout only opens in its default spot next time.
fn save_popout_frame(window: &tauri::Window) {
    let (Ok(pos), Ok(size), Ok(scale)) = (window.outer_position(), window.inner_size(), window.scale_factor()) else {
        return;
    };
    let Some(file) = popout_frame_file(window.app_handle()) else { return };
    let (pos, size) = (pos.to_logical::<f64>(scale), size.to_logical::<f64>(scale));
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, format!("{} {} {} {}", pos.x, pos.y, size.width, size.height));
}

/// The mini player's default width, in logical pixels.
const POPOUT_W: f64 = 360.0;
/// The mini player's default height, in logical pixels.
const POPOUT_H: f64 = 104.0;
/// The gap between the mini player and the screen edges when it opens in its default spot.
const POPOUT_MARGIN: f64 = 12.0;

/// **Command.** Opens the mini player ("popout") and hides the main window. If the popout is
/// already open it is brought to the front instead.
///
/// The popout is borderless, stays on top and shows on every workspace. It reopens at its saved
/// position and size, unless the screen it was on is gone. Otherwise it opens at
/// [`POPOUT_W`] × [`POPOUT_H`] in the top-right corner of the screen the main window is on.
/// Closing it shows the main window again (see [`run`]).
///
/// It is `async` because building a window in a sync command deadlocks on Windows.
#[tauri::command]
async fn open_popout(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("popout") {
        w.unminimize().map_err(|e| e.to_string())?;
        w.show().map_err(|e| e.to_string())?;
        return w.set_focus().map_err(|e| e.to_string());
    }
    let main = app.get_webview_window("main");
    // resizes both ways within these limits; it opens as a strip, and only a drag makes it tall
    let mut popout = WebviewWindowBuilder::new(&app, "popout", WebviewUrl::App("popout".into()))
        .title("Plinth Mini")
        .min_inner_size(240.0, 56.0)
        .max_inner_size(640.0, 480.0)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .decorations(false)
        .maximizable(false);
    let screens = app.available_monitors().unwrap_or_default();
    // the last spot, unless the screen it was on has gone
    let saved = load_popout_frame(&app).filter(|&(x, y, _, _)| {
        screens.iter().any(|m| {
            let (s, p, z) = (m.scale_factor(), m.position(), m.size());
            let (left, top) = (p.x as f64 / s, p.y as f64 / s);
            x >= left && y >= top && x < left + z.width as f64 / s && y < top + z.height as f64 / s
        })
    });
    if let Some((x, y, w, h)) = saved {
        popout = popout.position(x, y).inner_size(w, h);
    } else {
        popout = popout.inner_size(POPOUT_W, POPOUT_H);
        // first run: top right of the screen main is on, inside the menu bar and dock
        if let Some(screen) = main.as_ref().and_then(|w| w.current_monitor().ok().flatten()) {
            let (scale, area) = (screen.scale_factor(), screen.work_area());
            let right = (area.position.x as f64 + area.size.width as f64) / scale;
            popout = popout.position(right - POPOUT_W - POPOUT_MARGIN, area.position.y as f64 / scale + POPOUT_MARGIN);
        }
    }
    popout.build().map_err(|e| e.to_string())?;
    if let Some(main) = main {
        main.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Tauri-managed state: the OS media controls (MPRIS on Linux, the Now Playing widget on macOS,
/// SMTC on Windows). Media keys come in through it and now-playing info goes out.
///
/// `None` when the platform integration could not start; the app then simply has no media keys.
struct NowPlaying(Mutex<Option<MediaControls>>);

/// The main window's HWND, which the Windows media controls must be attached to.
#[cfg(target_os = "windows")]
fn window_handle(app: &AppHandle) -> Option<*mut std::ffi::c_void> {
    app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as *mut std::ffi::c_void)
}

/// Only Windows needs a window handle for the media controls, so this is always `None`.
#[cfg(not(target_os = "windows"))]
fn window_handle(_app: &AppHandle) -> Option<*mut std::ffi::c_void> {
    None
}

/// Starts the OS media controls and forwards their keys to the frontend as `media_key` events,
/// with one of `"play"`, `"pause"`, `"toggle"`, `"next"` or `"prev"`. Other controls (seek,
/// volume, shuffle) are ignored.
///
/// Returns `None`, after logging why, when the platform integration is not available.
///
/// Must run on the main thread, since macOS only accepts the registration there; Tauri's `setup`
/// hook does.
fn init_now_playing(app: &AppHandle) -> Option<MediaControls> {
    let hwnd = window_handle(app);
    // souvlaki panics without an HWND, so a missing window must skip the whole thing
    #[cfg(target_os = "windows")]
    if hwnd.is_none() {
        eprintln!("OS media controls unavailable: no window handle");
        return None;
    }
    let config = PlatformConfig { display_name: "Plinth", dbus_name: "plinth", hwnd };
    let mut controls = match MediaControls::new(config) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("OS media controls unavailable: {e}");
            return None;
        }
    };
    let handle = app.clone();
    // the queue lives in the frontend, so the keys only name the action
    if let Err(e) = controls.attach(move |event| {
        let key = match event {
            MediaControlEvent::Play => "play",
            MediaControlEvent::Pause => "pause",
            MediaControlEvent::Toggle => "toggle",
            MediaControlEvent::Next => "next",
            MediaControlEvent::Previous => "prev",
            // seek, volume, shuffle: not wired up
            _ => return,
        };
        let _ = handle.emit("media_key", key);
    }) {
        eprintln!("OS media keys unavailable: {e}");
        return None;
    }
    Some(controls)
}

/// **Command.** Updates what the OS media controls show: the title, artist, album and whether it
/// is playing. A `None` or blank title means nothing is loaded, and marks playback as stopped.
///
/// The update runs on the main thread, the only place macOS accepts now-playing info. Does
/// nothing when the media controls are unavailable.
#[tauri::command]
fn set_now_playing(
    app: AppHandle,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    playing: bool,
) {
    // commands run on a worker thread; the controls belong to the main one
    let main = app.clone();
    let _ = app.run_on_main_thread(move || {
        let np = main.state::<NowPlaying>();
        let Ok(mut guard) = np.0.lock() else { return };
        let Some(controls) = guard.as_mut() else { return };
        let non_empty = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let (title, artist, album) = (non_empty(title), non_empty(artist), non_empty(album));
        let _ = controls.set_metadata(MediaMetadata {
            title: title.as_deref(),
            artist: artist.as_deref(),
            album: album.as_deref(),
            // cover art needs a file URL on MPRIS and a data URL elsewhere; skipped
            cover_url: None,
            duration: None,
        });
        let playback = match (title.is_some(), playing) {
            (false, _) => MediaPlayback::Stopped,
            (true, true) => MediaPlayback::Playing { progress: None },
            (true, false) => MediaPlayback::Paused { progress: None },
        };
        let _ = controls.set_playback(playback);
    });
}

/// Builds and runs the Tauri app; called from `main`.
///
/// It registers the plugins and every command, starts the audio thread, the (empty) folder watcher
/// slot and the OS media controls as managed state, and handles the mini player's window events:
/// saving its frame when it closes and showing the main window again once it is gone.
///
/// # Panics
///
/// When Tauri fails to start.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            app.manage(Audio(Mutex::new(player::spawn(app.handle().clone()))));
            app.manage(Watch(Mutex::new(None)));
            app.manage(NowPlaying(Mutex::new(init_now_playing(app.handle()))));
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "popout" && matches!(event, WindowEvent::CloseRequested { .. }) {
                save_popout_frame(window);
            }
            // the popout hid main when it opened, so closing it must bring main back
            if window.label() == "popout" && matches!(event, WindowEvent::Destroyed) {
                if let Some(main) = window.app_handle().get_webview_window("main") {
                    let _ = main.show();
                    let _ = main.set_focus();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            scan_folder,
            cached_tracks,
            cover_art,
            fetch_lyrics,
            cached_lyrics,
            fetch_cover,
            cached_online,
            save_online_tags,
            write_tags,
            play,
            preload,
            pause,
            resume,
            seek,
            set_volume,
            download_audio,
            load_playlists,
            save_playlists,
            open_popout,
            set_now_playing
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_audio_recursively() {
        let dir = std::env::temp_dir().join("plinth_scan_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.MP3"), b"").unwrap();
        std::fs::write(dir.join("sub/b.flac"), b"").unwrap();
        std::fs::write(dir.join("c.txt"), b"").unwrap();
        let got = scan(&[dir.clone()], None);
        assert_eq!(got.len(), 2);
        // unreadable files stay listed: filename title, no tags, zero duration
        assert_eq!(got[0].title, "a");
        assert!(got[0].artist.is_none() && got[0].secs == 0.0);
        assert!(Path::new(&got[1].path).ends_with("sub/b.flac"));
    }

    #[test]
    fn reads_tags() {
        use lofty::{config::WriteOptions, prelude::*, tag::{Tag, TagType}};
        // minimal valid 44-byte-header WAV (0.1s mono 8-bit silence) with an ID3v2 tag
        let mut wav = Vec::new();
        let data = vec![128u8; 800];
        wav.extend(b"RIFF");
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 1, 0]);
        wav.extend(8000u32.to_le_bytes());
        wav.extend(8000u32.to_le_bytes());
        wav.extend([1, 0, 8, 0]);
        wav.extend(b"data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(data);
        let p = std::env::temp_dir().join("plinth_tag_test.wav");
        std::fs::write(&p, wav).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title("Song".into());
        tag.set_artist("Band".into());
        tag.set_album("Record".into());
        tag.set_track(3);
        tag.save_to_path(&p, WriteOptions::default()).unwrap();
        let t = read_track(&p);
        assert_eq!((t.title.as_str(), t.artist.as_deref(), t.album.as_deref(), t.track_no),
                   ("Song", Some("Band"), Some("Record"), Some(3)));
        assert!((t.secs - 0.1).abs() < 0.01);
    }

    #[test]
    fn writes_tags_round_trip() {
        use lofty::{config::WriteOptions, prelude::*, tag::{Tag, TagType}};
        // a copy of reads_tags' minimal WAV, so the write starts from a file that already has tags to replace
        let mut wav = Vec::new();
        let data = vec![128u8; 800];
        wav.extend(b"RIFF");
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 1, 0]);
        wav.extend(8000u32.to_le_bytes());
        wav.extend(8000u32.to_le_bytes());
        wav.extend([1, 0, 8, 0]);
        wav.extend(b"data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(data);
        let p = std::env::temp_dir().join("plinth_write_tags_test.wav");
        std::fs::write(&p, wav).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title("Old".into());
        tag.set_artist("Old Band".into());
        tag.save_to_path(&p, WriteOptions::default()).unwrap();

        let tags = |artist: Option<&str>| Tags {
            title: Some("New Song".into()),
            artist: artist.map(Into::into),
            album: Some("New Record".into()),
            album_artist: Some("Various".into()),
            year: Some(2024),
            track_no: Some(7),
            disc: Some(2),
        };
        let t = write_tags_at(&p, tags(Some("New Band"))).unwrap();
        assert_eq!(
            (t.title.as_str(), t.artist.as_deref(), t.album.as_deref(), t.album_artist.as_deref()),
            ("New Song", Some("New Band"), Some("New Record"), Some("Various"))
        );
        assert_eq!((t.year, t.track_no, t.disc), (Some(2024), Some(7), Some(2)));
        // it landed in the file, not just the return value
        assert_eq!(read_track(&p).title, "New Song");

        // None removes: the field reads back empty, the rest stay
        let t = write_tags_at(&p, tags(None)).unwrap();
        assert_eq!((t.title.as_str(), t.artist, t.album.as_deref()), ("New Song", None, Some("New Record")));

        // not audio, and not there at all: an error, never a panic
        let bad = std::env::temp_dir().join("plinth_write_tags_test.txt");
        std::fs::write(&bad, b"not audio").unwrap();
        assert!(write_tags_at(&bad, tags(None)).is_err());
        assert!(write_tags_at(&std::env::temp_dir().join("plinth_write_tags_missing.wav"), tags(None)).is_err());
    }

    #[test]
    fn cache_reuses_unchanged_and_prunes_deleted() {
        let dir = std::env::temp_dir().join("plinth_cache_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.mp3"), dir.join("b.mp3"));
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&b, b"y").unwrap();
        let cf = dir.join("tags.json");
        // seed a poisoned entry for a.mp3: if the cache is used, the fake title survives
        let mut seeded = scan(&[dir.clone()], Some(&cf));
        assert_eq!(seeded.len(), 2);
        // a real file's added date is its creation time, so it is never 0
        assert!(seeded.iter().all(|t| t.added > 0));
        let mut c: Cache = serde_json::from_slice(&std::fs::read(&cf).unwrap()).unwrap();
        let key = a.to_string_lossy().into_owned();
        c.get_mut(&key).unwrap().1.title = "cached".into();
        // an old cache file has no `added` key, so its entries load as 0; the scan fills them anyway
        c.get_mut(&key).unwrap().1.added = 0;
        std::fs::write(&cf, serde_json::to_vec(&c).unwrap()).unwrap();
        seeded = scan(&[dir.clone()], Some(&cf));
        assert!(seeded.iter().any(|t| t.title == "cached"));
        assert!(seeded.iter().all(|t| t.added > 0));
        // changing the file invalidates its entry
        std::fs::write(&a, b"longer content").unwrap();
        assert!(scan(&[dir.clone()], Some(&cf)).iter().all(|t| t.title != "cached"));
        // deleting a file prunes it from the cache
        std::fs::remove_file(&b).unwrap();
        scan(&[dir.clone()], Some(&cf));
        let c: Cache = serde_json::from_slice(&std::fs::read(&cf).unwrap()).unwrap();
        assert!(!c.contains_key(&b.to_string_lossy().into_owned()));
    }

    #[test]
    fn cache_writes_land_whole() {
        let dir = std::env::temp_dir().join("plinth_atomic_cache_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("tags.json");
        write_atomic(&f, b"one").unwrap();
        write_atomic(&f, b"two").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"two");
        // the temp alongside it is renamed away, not left behind
        let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(leftovers, vec![std::ffi::OsString::from("tags.json")]);
    }

    #[test]
    fn cached_reads_only_the_given_folder() {
        let dir = std::env::temp_dir().join("plinth_cached_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        std::fs::write(dir.join("lib/a.mp3"), b"x").unwrap();
        std::fs::write(dir.join("b.mp3"), b"y").unwrap();
        let cf = dir.join("tags.json");
        assert_eq!(scan(&[dir.clone()], Some(&cf)).len(), 2);
        // no file reads at all: the cache alone, filtered to the folder, in scan order
        let got = cached(&cf, &dir.join("lib"));
        assert_eq!(got.len(), 1);
        assert!(Path::new(&got[0].path).ends_with("lib/a.mp3"));
        assert!(got[0].title == "a");
        // the files can go: the entries still come back
        std::fs::remove_dir_all(dir.join("lib")).unwrap();
        assert_eq!(cached(&cf, &dir.join("lib")).len(), 1);
    }

    #[test]
    fn parses_progress() {
        assert_eq!(progress_frac("PLINTH_PROGRESS 50 200 NA"), Some(0.25));
        // falls back to estimate
        assert_eq!(progress_frac("PLINTH_PROGRESS 50 NA 100"), Some(0.5));
        // total unknown
        assert_eq!(progress_frac("PLINTH_PROGRESS 5 NA NA"), None);
        // clamped
        assert_eq!(progress_frac("PLINTH_PROGRESS 300 200 NA"), Some(1.0));
        // a path is not progress
        assert_eq!(progress_frac("/music/PLINTH_PROGRESS.m4a"), None);
    }

    #[test]
    fn filename_numbers() {
        let n = |s: &str| filename_number(Path::new(s));
        assert_eq!(n("01 - Monster.mp3"), Some(1));
        assert_eq!(n("12 - 3Hunna (Remix).mp3"), Some(12));
        assert_eq!(n("7. Song.mp3"), Some(7));
        assert_eq!(n("03_Song.mp3"), Some(3));
        // ponytail: ambiguous with a title, accepted
        assert_eq!(n("2 Chainz.mp3"), Some(2));
        assert_eq!(n("1999.mp3"), None);
        assert_eq!(n("Song.mp3"), None);
        // 4 digits = a year, not a track
        assert_eq!(n("2024 Mix.mp3"), None);
    }

    #[test]
    fn finds_folder_cover() {
        let dir = std::env::temp_dir().join("plinth_cover_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.mp3"), b"").unwrap();
        assert!(find_cover(&dir.join("a.mp3")).is_none());
        std::fs::write(dir.join("Folder.JPG"), b"img").unwrap();
        assert!(find_cover(&dir.join("a.mp3")).unwrap().starts_with("data:image/jpeg;base64,"));
    }

    #[test]
    fn unreadable_file_keeps_order_and_clean_title() {
        let dir = std::env::temp_dir().join("plinth_broken_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("08 - Broke Boi.mp3");
        std::fs::write(&p, b"not audio").unwrap();
        let t = read_track(&p);
        assert_eq!((t.title.as_str(), t.track_no, t.secs), ("Broke Boi", Some(8), 0.0));
    }

    #[test]
    fn writes_online_art_and_lyrics_without_touching_the_rest() {
        use lofty::{config::WriteOptions, prelude::*, tag::{Tag, TagType}};
        // the same minimal WAV the tag tests use, already titled
        let mut wav = Vec::new();
        let data = vec![128u8; 800];
        wav.extend(b"RIFF");
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 1, 0]);
        wav.extend(8000u32.to_le_bytes());
        wav.extend(8000u32.to_le_bytes());
        wav.extend([1, 0, 8, 0]);
        wav.extend(b"data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(data);
        let p = std::env::temp_dir().join("plinth_write_online_test.wav");
        std::fs::write(&p, wav).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title("Song".into());
        tag.set_artist("Band".into());
        // a back cover the user had: it must stay, once
        let back = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'B', b'A', b'C', b'K'];
        tag.push_picture(
            lofty::picture::Picture::unchecked(back.clone())
                .pic_type(lofty::picture::PictureType::CoverBack)
                .mime_type(lofty::picture::MimeType::Jpeg)
                .build(),
        );
        tag.save_to_path(&p, WriteOptions::default()).unwrap();

        let lyrics = online::Lyrics { synced: Some("[00:01.00]hi".into()), plain: Some("hi\nthere".into()) };
        // 1x1 JPEG header is enough: the writer only copies the bytes
        let art = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F'];
        write_online_at(&p, Some(art.clone()), Some(lyrics)).unwrap();

        let t = read_track(&p);
        // tags it had survive
        assert_eq!((t.title.as_str(), t.artist.as_deref()), ("Song", Some("Band")));
        let f = lofty::read_from_path(&p).unwrap();
        let tag = f.primary_tag().unwrap();
        let front: Vec<_> = tag.pictures().iter().filter(|p| p.pic_type() == lofty::picture::PictureType::CoverFront).collect();
        // the new front cover and the old back one
        assert_eq!((tag.pictures().len(), front.len()), (2, 1));
        assert_eq!(front[0].data(), art.as_slice());
        // plain wins over the LRC lines, and it reads back
        assert_eq!(tag.get_string(ItemKey::UnsyncLyrics), Some("hi\nthere"));

        // a second save replaces the cover rather than stacking another front one, or another back one
        write_online_at(&p, Some(art.clone()), Some(online::Lyrics { synced: Some("[00:02.00]x".into()), plain: None }))
            .unwrap();
        let f = lofty::read_from_path(&p).unwrap();
        let pics = f.primary_tag().unwrap().pictures();
        assert_eq!(pics.len(), 2);
        assert!(pics.iter().any(|p| p.pic_type() == lofty::picture::PictureType::CoverBack && p.data() == back.as_slice()));
        // synced-only still lands, as the LRC text
        assert_eq!(f.primary_tag().unwrap().get_string(ItemKey::UnsyncLyrics), Some("[00:02.00]x"));

        // nothing cached, and not audio: errors, never a panic
        assert!(write_online_at(&p, None, None).is_ok());
        let bad = std::env::temp_dir().join("plinth_write_online_test.txt");
        std::fs::write(&bad, b"not audio").unwrap();
        assert!(write_online_at(&bad, Some(art), None).is_err());
    }

    #[test]
    fn playlists_round_trip() {
        let dir = std::env::temp_dir().join("plinth_playlists_round_trip");
        let _ = std::fs::remove_dir_all(&dir);
        // dir doesn't exist yet: write must create it
        let p = dir.join("playlists.json");
        // missing file = empty
        assert_eq!(read_playlists(&p).unwrap(), vec![]);
        let want = vec![Playlist {
            id: "1".into(),
            name: "Late Night Study".into(),
            // duplicates are allowed
            tracks: vec!["a.mp3".into(), "a.mp3".into()],
            rules: None,
        }];
        write_playlists(&p, &want).unwrap();
        assert_eq!(read_playlists(&p).unwrap(), want);
        std::fs::write(&p, b"not json").unwrap();
        // damaged file must not read as empty
        assert!(read_playlists(&p).is_err());
    }

    #[test]
    fn playlist_rules_round_trip_and_plain_ones_keep_their_file() {
        let dir = std::env::temp_dir().join("plinth_playlist_rules");
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("playlists.json");
        // a file written before rules existed: no key, and it must still load
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&p, br#"[{"id":"1","name":"Gig","tracks":["a.mp3"]}]"#).unwrap();
        let old = read_playlists(&p).unwrap();
        assert_eq!(old[0].rules, None);
        // and saving it back leaves the same shape, without a "rules": null
        write_playlists(&p, &old).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), r#"[{"id":"1","name":"Gig","tracks":["a.mp3"]}]"#);

        // a smart playlist's rules survive a save and load untouched
        let smart = vec![Playlist {
            id: "2".into(),
            name: "Smart".into(),
            tracks: vec![],
            rules: Some(serde_json::json!({ "match": "all", "rules": [] })),
        }];
        write_playlists(&p, &smart).unwrap();
        assert_eq!(read_playlists(&p).unwrap(), smart);
    }
}
