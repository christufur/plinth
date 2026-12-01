//! Album art and lyrics from free web services, cached in the app data folder.
//!
//! - **Lyrics** come from [LRCLIB](https://lrclib.net): an exact match on artist, title, album
//!   and length first, then a search that accepts a hit within two seconds of the track's length.
//! - **Cover art** comes from the [Cover Art Archive](https://coverartarchive.org), after a
//!   [MusicBrainz](https://musicbrainz.org) search to find the release. A track with no album tag
//!   is searched for by song (recording) instead.
//!
//! Nothing here writes to an audio file; embedding is a separate, explicit step
//! (`write_online_at` in the crate root). The cache lives under the app data folder:
//!
//! - `lyrics/<key>.json`: an [`Entry`], keyed by the tag artist, title and album.
//! - `covers/<key>.jpg`: the image bytes (JPEG or PNG despite the extension), keyed by album
//!   artist and album, or by artist and title for a song with no album.
//! - `covers/<key>.none`: the unix time a cover look-up found nothing.
//!
//! A "not found" is remembered for [`MISS_TTL`] so the services are not asked again on every
//! play. Offline, the cache still answers, and a failed request is only an `Err` the caller
//! shows as "nothing found".
use std::{path::{Path, PathBuf}, sync::OnceLock, time::{Duration, SystemTime, UNIX_EPOCH}};
use base64::{engine::general_purpose::STANDARD, Engine};
use lofty::picture::MimeType;
use serde::{Deserialize, Serialize};

use crate::Track;

/// The User-Agent sent with every request; MusicBrainz rejects clients without a meaningful one.
const UA: &str = "Plinth/0.1.0 ( https://github.com/christufur/plinth )";
/// How long a request may take before it is given up.
const TIMEOUT: Duration = Duration::from_secs(10);
/// A "not found" is remembered for a week: no point asking on every play, but a lyric sheet or a
/// cover someone adds later should turn up without the user clearing anything.
const MISS_TTL: u64 = 7 * 24 * 60 * 60;

/// A track's lyrics, in either or both forms. Sent to the frontend as is.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Lyrics {
    /// Time-stamped lyrics in LRC format (`[mm:ss.xx] line`), for a scrolling display.
    pub synced: Option<String>,
    /// The lyrics as plain text.
    pub plain: Option<String>,
}

impl Lyrics {
    /// Whether there are any lyrics at all; the default value means "not found".
    fn found(&self) -> bool {
        self.synced.is_some() || self.plain.is_some()
    }
}

/// A lyrics cache file: what the lookup found, or when it found nothing.
#[derive(Serialize, Deserialize, Default)]
struct Entry {
    /// What was found; both fields `None` for a miss.
    #[serde(flatten)]
    lyrics: Lyrics,
    /// For a miss, the unix time the look-up found nothing.
    missing_since: Option<u64>,
}

/// Whether a miss recorded at `missing_since` is still trusted at `now`, i.e. younger than
/// [`MISS_TTL`]. Once it is not, the look-up is due again. A clock that went backwards counts as fresh,
/// so a timezone or NTP jump can't make the app hammer the service.
fn miss_fresh(missing_since: u64, now: u64) -> bool {
    now.saturating_sub(missing_since) < MISS_TTL
}

/// The current unix time in seconds, or `0` if the clock is before 1970.
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The 64-bit FNV-1a hash of `s`, used to name cache files.
///
/// It is written out rather than `DefaultHasher`: that one may change between Rust releases,
/// which would orphan every cache file on an upgrade.
fn hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The cache file stem for a set of tag values: a 16-digit hex hash.
///
/// Values are trimmed and lowercased first, so the same album filed as "The Band " and "the band"
/// shares one entry. Each part carries its length, so a value that reads like two joined parts
/// can't pass for that pair.
fn key(parts: &[&str]) -> String {
    let mut framed = String::new();
    for p in parts {
        let p = p.trim().to_lowercase();
        framed.push_str(&format!("{}:", p.len()));
        framed.push_str(&p);
    }
    format!("{:016x}", hash(&framed))
}

/// Percent-encodes `s` for use in a URL query, leaving only unreserved characters (letters,
/// digits, `-`, `_`, `.`, `~`) as they are.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Escapes backslashes and double quotes for a quoted Lucene field value (MusicBrainz's search
/// syntax), so a title with a quote in it cannot break out of the query.
fn lucene(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The `(artist, title)` to search by.
///
/// The frontend's cleaned-up names win when given and not blank, each on its own; otherwise the
/// tags are used (album artist before artist). This matters for downloads, whose tags are the
/// video's own title, which no lyric sheet or search would match. The artist is empty when there
/// is none anywhere.
fn names(t: &Track, artist: Option<&str>, title: Option<&str>) -> (String, String) {
    let own = |v: Option<&str>| v.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let artist = own(artist).or_else(|| t.album_artist.clone().or(t.artist.clone())).unwrap_or_default();
    (artist, own(title).unwrap_or_else(|| t.title.clone()))
}

/// The MusicBrainz query for an album by an artist. Quoting keeps "AC/DC" or "Greatest Hits: 2" from changing what
/// the query means.
fn release_query(artist: &str, album: &str) -> String {
    format!("release:\"{}\" AND artist:\"{}\"", lucene(album), lucene(artist))
}

/// The MusicBrainz query for a song by an artist, used for art when a track has no album tag.
fn recording_query(artist: &str, title: &str) -> String {
    format!("recording:\"{}\" AND artist:\"{}\"", lucene(title), lucene(artist))
}

/// The cover cache key for a song with no album, from its artist and title.
///
/// It is framed apart from album keys, so a song named like an album never shares that album's
/// cached art.
fn recording_key(artist: &str, title: &str) -> String {
    key(&["recording", artist, title])
}

/// The image type of `bytes`: PNG if they start with the PNG signature, otherwise JPEG.
///
/// The Cover Art Archive answers JPEG, but a tag's picture must state its real type.
pub fn image_mime(bytes: &[u8]) -> MimeType {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) { MimeType::Png } else { MimeType::Jpeg }
}

/// The image `bytes` as a base64 `data:` URL the webview can show directly.
pub fn data_url(bytes: &[u8]) -> String {
    let mime = if image_mime(bytes) == MimeType::Png { "image/png" } else { "image/jpeg" };
    format!("data:{mime};base64,{}", STANDARD.encode(bytes))
}

/// The shared HTTP client, built on first use with [`TIMEOUT`] and [`UA`].
///
/// # Errors
///
/// When the client could not be built; the error is remembered and returned on every call.
fn http() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(TIMEOUT)
                // MusicBrainz turns away callers without a real one
                .user_agent(UA)
                .build()
                .map_err(|e| format!("Could not start HTTP: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Sends a GET request and returns the successful response, or `None` for a 404, which the
/// services use to say they have nothing.
///
/// A 503 (MusicBrainz is busy) is retried up to twice, after the `Retry-After` delay it asks for
/// (2 seconds if it gives none, 5 at most).
///
/// # Errors
///
/// When the request fails or ends in any other non-success status.
async fn get(url: &str) -> Result<Option<reqwest::Response>, String> {
    let mut attempt = 0;
    loop {
        let r = http()?.get(url).send().await.map_err(|e| format!("{url}: {e}"))?;
        if r.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if r.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE && attempt < 2 {
            let wait = r
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(2);
            attempt += 1;
            tokio::time::sleep(Duration::from_secs(wait.min(5))).await;
            continue;
        }
        if !r.status().is_success() {
            return Err(format!("{url}: HTTP {}", r.status()));
        }
        return Ok(Some(r));
    }
}

/// Waits for a turn to call MusicBrainz or the Cover Art Archive, which allow one request a second.
///
/// Calls are serialized through a global lock, and each one waits until a second has passed since
/// the previous call's turn.
async fn slot() {
    static LAST: tokio::sync::Mutex<Option<tokio::time::Instant>> = tokio::sync::Mutex::const_new(None);
    let mut last = LAST.lock().await;
    if let Some(t) = *last {
        tokio::time::sleep(Duration::from_secs(1).saturating_sub(t.elapsed())).await;
    }
    *last = Some(tokio::time::Instant::now());
}

/// The lyrics cache file for key `k`: `<base>/lyrics/<k>.json`.
fn entry_file(base: &Path, k: &str) -> PathBuf {
    base.join("lyrics").join(format!("{k}.json"))
}

/// The cached lyrics [`Entry`] for key `k`, or `None` if there is none or it cannot be parsed.
fn read_entry(base: &Path, k: &str) -> Option<Entry> {
    serde_json::from_slice(&std::fs::read(entry_file(base, k)).ok()?).ok()
}

/// Caches `lyrics` under key `k`. Empty lyrics are saved as a miss, stamped with the current time.
fn write_entry(base: &Path, k: &str, lyrics: &Lyrics) -> Result<(), String> {
    let file = entry_file(base, k);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    }
    let entry = Entry { lyrics: lyrics.clone(), missing_since: (!lyrics.found()).then(now) };
    let bytes = serde_json::to_vec(&entry).map_err(|e| e.to_string())?;
    std::fs::write(&file, bytes).map_err(|e| format!("Could not cache lyrics: {e}"))
}

/// The cover cache file for an album: `<base>/covers/<key>.jpg`.
fn cover_file(base: &Path, artist: &str, album: &str) -> PathBuf {
    base.join("covers").join(format!("{}.jpg", key(&[artist, album])))
}

/// The cover cache file for a song with no album, keyed by [`recording_key`].
fn recording_file(base: &Path, artist: &str, title: &str) -> PathBuf {
    base.join("covers").join(format!("{}.jpg", recording_key(artist, title)))
}

/// Cached art for a track as a `data:` URL, without touching the network.
///
/// A track with an album reads the album's cache (it needs an artist tag too). One without reads
/// its song's cache, keyed by the same names [`fetch_cover`] searched with (see [`names`]).
pub fn cached_cover(base: &Path, t: &Track, artist: Option<&str>, title: Option<&str>) -> Option<String> {
    match t.album.as_ref().filter(|a| !a.trim().is_empty()) {
        Some(album) => {
            let artist = t.album_artist.as_ref().or(t.artist.as_ref())?;
            std::fs::read(cover_file(base, artist, album)).ok().map(|b| data_url(&b))
        }
        None => {
            let (artist, title) = names(t, artist, title);
            std::fs::read(recording_file(base, &artist, &title)).ok().map(|b| data_url(&b))
        }
    }
}

/// The fetched art bytes and lyrics the cache holds for a track, either or neither.
///
/// Art is only found for a track with an artist and album tag. Used to embed them into the file.
pub fn cached(base: &Path, t: &Track) -> (Option<Vec<u8>>, Option<Lyrics>) {
    let artist = t.album_artist.clone().or(t.artist.clone());
    let art = artist
        .clone()
        .zip(t.album.clone())
        .and_then(|(a, b)| std::fs::read(cover_file(base, &a, &b)).ok());
    (art, cached_lyrics(base, t))
}

/// Lyrics the cache holds for a track, without touching the network. A remembered miss, or a
/// track with no artist tag, gives `None`.
pub fn cached_lyrics(base: &Path, t: &Track) -> Option<Lyrics> {
    let artist = t.album_artist.clone().or(t.artist.clone())?;
    let k = key(&[&artist, &t.title, t.album.as_deref().unwrap_or("")]);
    read_entry(base, &k).map(|e| e.lyrics).filter(Lyrics::found)
}

/// Lyrics for a track: from the cache when it has them or a recent miss, otherwise from LRCLIB,
/// whose answer (found or not) is then cached.
///
/// `artist` and `title` override the tags for the search only (see [`names`]). The cache stays
/// keyed by the tags, so [`cached`] finds what this fetched. `Ok(None)` means no lyrics, including
/// when there is no artist or title to search by.
///
/// # Errors
///
/// When the request fails or the answer cannot be cached.
pub async fn fetch_lyrics(
    base: &Path,
    t: &Track,
    artist: Option<&str>,
    title: Option<&str>,
) -> Result<Option<Lyrics>, String> {
    let tags_artist = t.album_artist.clone().or(t.artist.clone()).unwrap_or_default();
    let (artist, title) = names(t, artist, title);
    if artist.trim().is_empty() || title.trim().is_empty() {
        // nothing to look it up by
        return Ok(None);
    }
    let k = key(&[&tags_artist, &t.title, t.album.as_deref().unwrap_or("")]);
    if let Some(e) = read_entry(base, &k) {
        if e.lyrics.found() {
            return Ok(Some(e.lyrics));
        }
        if e.missing_since.is_some_and(|s| miss_fresh(s, now())) {
            return Ok(None);
        }
    }
    let found = lrclib(&artist, &title, t.album.as_deref(), t.secs).await?;
    write_entry(base, &k, &found)?;
    Ok(found.found().then_some(found))
}
/// The [`Lyrics`] in one LRCLIB record, trimmed, with blank fields read as missing.
fn lyrics_of(r: Lrclib) -> Lyrics {
    let clean = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    Lyrics { synced: clean(r.synced), plain: clean(r.plain) }
}

/// One record in an LRCLIB answer, from `/api/get` or each hit of `/api/search`.
#[derive(Deserialize)]
struct Lrclib {
    /// LRC-format lyrics.
    #[serde(rename = "syncedLyrics")]
    synced: Option<String>,
    /// Plain-text lyrics.
    #[serde(rename = "plainLyrics")]
    plain: Option<String>,
    /// The recording's length in seconds.
    duration: Option<f64>,
}

/// Looks lyrics up on LRCLIB, returning empty [`Lyrics`] when there are none.
///
/// It first asks `/api/get` for an exact match on artist, title, album and length (`secs`). Failing
/// that it searches for `"<artist> <title>"` and takes the first hit within two seconds of
/// `secs`, so a cover or a different mix is not taken for this recording.
async fn lrclib(artist: &str, title: &str, album: Option<&str>, secs: f64) -> Result<Lyrics, String> {
    let url = format!(
        "https://lrclib.net/api/get?artist_name={}&track_name={}&album_name={}&duration={}",
        encode(artist),
        encode(title),
        encode(album.unwrap_or("")),
        secs.round() as i64
    );
    if let Some(r) = get(&url).await? {
        return Ok(lyrics_of(r.json().await.map_err(|e| format!("LRCLIB answer: {e}"))?));
    }
    // /get is exact: the search finds the same recording filed under a longer or shorter title
    let q = encode(&format!("{artist} {title}"));
    let Some(r) = get(&format!("https://lrclib.net/api/search?q={q}")).await? else {
        return Ok(Lyrics::default());
    };
    let hits: Vec<Lrclib> = r.json().await.map_err(|e| format!("LRCLIB answer: {e}"))?;
    // only a take the same length is this recording, not a cover or a different mix
    Ok(hits
        .into_iter()
        .find(|h| h.duration.is_some_and(|d| (d - secs).abs() <= 2.0))
        .map_or_else(Lyrics::default, lyrics_of))
}

/// A MusicBrainz release search answer; only the release IDs are used.
#[derive(Deserialize)]
struct ReleaseSearch {
    /// The matches, best first.
    releases: Vec<Release>,
}

/// A MusicBrainz release; its ID is what the Cover Art Archive is asked about.
#[derive(Deserialize)]
struct Release {
    /// The release's MusicBrainz ID (MBID).
    id: String,
}

/// A MusicBrainz recording search answer.
#[derive(Deserialize)]
struct RecordingSearch {
    /// The matches, best first.
    recordings: Vec<Recording>,
}

/// A MusicBrainz recording, with the releases it appears on.
#[derive(Deserialize)]
struct Recording {
    /// The releases it appears on; absent in the answer when there are none.
    #[serde(default)]
    releases: Vec<Release>,
}

/// Cover art for a track as a `data:` URL: from the cache, or from the Cover Art Archive after a
/// MusicBrainz release search by album artist (else artist) and album.
///
/// Found art is cached per album; a miss is remembered for [`MISS_TTL`]. A track with no album tag
/// is searched for by song instead (see [`recording_cover`]), with `artist` and `title`
/// overriding the tags as in [`names`]. `Ok(None)` means no art, including when an album has no
/// artist to search by.
///
/// # Errors
///
/// When a request fails or the cover folder cannot be created.
pub async fn fetch_cover(
    base: &Path,
    t: &Track,
    artist: Option<&str>,
    title: Option<&str>,
) -> Result<Option<String>, String> {
    let Some(album) = t.album.clone().filter(|a| !a.trim().is_empty()) else {
        let (artist, title) = names(t, artist, title);
        // a stray download has no album to look up
        return recording_cover(base, &artist, &title).await;
    };
    let tag_artist = t.album_artist.clone().or(t.artist.clone()).unwrap_or_default();
    if tag_artist.trim().is_empty() {
        return Ok(None);
    }
    if let Some(url) = cached_cover(base, t, artist, title) {
        return Ok(Some(url));
    }
    let miss = base.join("covers").join(format!("{}.none", key(&[&tag_artist, &album])));
    if let Ok(text) = std::fs::read_to_string(&miss) {
        if text.trim().parse().is_ok_and(|s| miss_fresh(s, now())) {
            return Ok(None);
        }
    }
    let Some(bytes) = coverart(&tag_artist, &album).await? else {
        // best effort: a cache that can't be written only means the next play asks again
        if let Some(dir) = miss.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&miss, now().to_string());
        return Ok(None);
    };
    let file = cover_file(base, &tag_artist, &album);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    }
    // still show it this time even if it can't be cached
    let _ = std::fs::write(&file, &bytes);
    Ok(Some(data_url(&bytes)))
}

/// Cover art for a song with no album tag: from the cache, or found through a MusicBrainz
/// recording search. Cached, with its own miss file, under [`recording_file`], apart from any
/// album's art.
async fn recording_cover(base: &Path, artist: &str, title: &str) -> Result<Option<String>, String> {
    if artist.trim().is_empty() || title.trim().is_empty() {
        return Ok(None);
    }
    let file = recording_file(base, artist, title);
    if let Ok(bytes) = std::fs::read(&file) {
        return Ok(Some(data_url(&bytes)));
    }
    let miss = file.with_extension("none");
    if let Ok(text) = std::fs::read_to_string(&miss) {
        if text.trim().parse().is_ok_and(|s| miss_fresh(s, now())) {
            return Ok(None);
        }
    }
    let Some(bytes) = recordingart(artist, title).await? else {
        if let Some(dir) = miss.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&miss, now().to_string());
        return Ok(None);
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    }
    let _ = std::fs::write(&file, &bytes);
    Ok(Some(data_url(&bytes)))
}

/// Searches MusicBrainz for an album and returns the front cover of the first of the top five
/// matches that has one.
async fn coverart(artist: &str, album: &str) -> Result<Option<Vec<u8>>, String> {
    slot().await;
    let url = format!("https://musicbrainz.org/ws/2/release/?query={}&fmt=json&limit=5", encode(&release_query(artist, album)));
    let Some(r) = get(&url).await? else {
        return Ok(None);
    };
    let found: ReleaseSearch = r.json().await.map_err(|e| format!("MusicBrainz answer: {e}"))?;
    let ids: Vec<&str> = found.releases.iter().map(|r| r.id.as_str()).collect();
    front_cover(&ids).await
}

/// Searches MusicBrainz for a song and returns a front cover from the releases it appears on;
/// often only one of them has art.
async fn recordingart(artist: &str, title: &str) -> Result<Option<Vec<u8>>, String> {
    slot().await;
    let url = format!("https://musicbrainz.org/ws/2/recording/?query={}&fmt=json&limit=5", encode(&recording_query(artist, title)));
    let Some(r) = get(&url).await? else {
        return Ok(None);
    };
    let found: RecordingSearch = r.json().await.map_err(|e| format!("MusicBrainz answer: {e}"))?;
    let ids: Vec<&str> = found
        .recordings
        .iter()
        .flat_map(|r| r.releases.iter())
        .map(|r| r.id.as_str())
        .collect();
    front_cover(&ids).await
}

/// Downloads the 500px front cover of the first release, among the first five given, that has one.
///
/// The best search match may have no art while the next one does, hence trying several.
async fn front_cover(releases: &[&str]) -> Result<Option<Vec<u8>>, String> {
    for id in releases.iter().take(5) {
        slot().await;
        let url = format!("https://coverartarchive.org/release/{}/front-500", encode(id));
        if let Some(r) = get(&url).await? {
            let bytes = r.bytes().await.map_err(|e| format!("Cover art answer: {e}"))?;
            if !bytes.is_empty() {
                return Ok(Some(bytes.to_vec()));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_stable_and_ignores_case_and_padding() {
        // pinned values: a change here would orphan every file already cached on disk
        assert_eq!(hash(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(hash("a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(key(&["The Band", "Record"]), key(&[" the band ", "RECORD"]));
        assert_ne!(key(&["The Band", "Record"]), key(&["The Band", "Record II"]));
        // one name that merely reads like two joined parts must not collide with the pair
        assert_ne!(key(&["a0:b"]), key(&["a", "b"]));
    }

    #[test]
    fn a_miss_is_retried_after_a_week() {
        let now = 1_800_000_000;
        assert!(miss_fresh(now, now));
        assert!(miss_fresh(now - MISS_TTL + 1, now));
        // exactly a week old: due again
        assert!(!miss_fresh(now - MISS_TTL, now));
        assert!(!miss_fresh(now - MISS_TTL - 60, now));
        // a clock that went backwards is not a stampede
        assert!(miss_fresh(now + 60, now));
    }

    #[test]
    fn a_miss_reads_back_as_a_miss() {
        let dir = std::env::temp_dir().join("plinth_lyrics_cache_test");
        let _ = std::fs::remove_dir_all(&dir);
        let k = key(&["Band", "Song", "Record"]);
        // nothing cached yet: a lookup is due
        assert!(read_entry(&dir, &k).is_none());
        write_entry(&dir, &k, &Lyrics::default()).unwrap();
        let e = read_entry(&dir, &k).unwrap();
        assert!(!e.lyrics.found());
        assert!(e.missing_since.is_some_and(|s| miss_fresh(s, now())));
        // a later hit replaces the miss, so it is served forever after
        let hit = Lyrics { synced: Some("[00:01.00]hi".into()), plain: None };
        write_entry(&dir, &k, &hit).unwrap();
        let e = read_entry(&dir, &k).unwrap();
        assert_eq!(e.lyrics, hit);
        assert!(e.missing_since.is_none());
        assert!(std::fs::read_to_string(entry_file(&dir, &k)).unwrap().contains("00:01.00"));
    }

    #[test]
    fn queries_are_escaped() {
        assert_eq!(encode("Guns N' Roses & Co"), "Guns%20N%27%20Roses%20%26%20Co");
        assert_eq!(encode("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(lucene("Say \"Hello\" \\ back"), "Say \\\"Hello\\\" \\\\ back");
    }

    fn track(artist: Option<&str>, title: &str, album: Option<&str>) -> Track {
        Track {
            path: "/music/song.mp3".into(),
            title: title.into(),
            artist: artist.map(Into::into),
            album_artist: None,
            album: album.map(Into::into),
            track_no: None,
            disc: None,
            year: None,
            secs: 0.0,
            added: 0,
        }
    }

    #[test]
    fn lookups_search_by_the_cleaned_names_when_given() {
        let t = track(Some("Band - Song (Official Video)"), "", None);
        // the frontend's pair wins over the tags, which are only the video's own words
        assert_eq!(names(&t, Some("Band"), Some("Song")), ("Band".into(), "Song".into()));
        // blank or missing overrides fall back to the tags, one part at a time
        assert_eq!(names(&t, None, Some("Song")), ("Band - Song (Official Video)".into(), "Song".into()));
        assert_eq!(names(&t, Some("  "), Some("")), ("Band - Song (Official Video)".into(), "".into()));
        // no artist anywhere is an empty credit, never a panic
        assert_eq!(names(&track(None, "Song", None), None, None).0, "");
    }

    #[test]
    fn search_queries_quote_what_the_user_named() {
        // the same fields the requests carry, escaping what would otherwise change the query
        assert_eq!(release_query("AC/DC", "Back in Black"), "release:\"Back in Black\" AND artist:\"AC/DC\"");
        assert_eq!(
            recording_query("Guns N' Roses", "Say \"Hello\""),
            "recording:\"Say \\\"Hello\\\"\" AND artist:\"Guns N' Roses\""
        );
    }

    #[test]
    fn a_recording_key_keeps_apart_from_an_album_of_that_name() {
        // a song cached by its own name must not read an album's art, or stand in for it
        assert_eq!(recording_key("Nirvana", "Come As You Are"), recording_key("nirvana", " come as you are "));
        assert_ne!(recording_key("Nirvana", "Nevermind"), key(&["Nirvana", "Nevermind"]));
        assert_ne!(recording_key("Nirvana", "Come As You Are"), recording_key("Nirvana", "Something Else"));
    }

    /// The real services, to prove the URLs, the parsing and the cache layout still line up:
    /// `cd src-tauri && cargo test -- --ignored`
    #[test]
    #[ignore = "network: MusicBrainz asks for one request a second"]
    fn live_sources_answer() {
        tauri::async_runtime::block_on(async {
            let l = lrclib("Nirvana", "Come As You Are", Some("Nevermind"), 219.0).await.unwrap();
            assert!(l.plain.as_ref().is_some_and(|s| s.contains("Come as you are")));
            assert!(l.synced.as_ref().is_some_and(|s| s.starts_with("[00:") || s.contains("[00:")));
            let art = coverart("Nirvana", "Nevermind").await.unwrap();
            assert!(art.is_some_and(|b| b.len() > 1000));

            // the whole command path: a track in a temp library, cached where the app would cache it
            let dir = std::env::temp_dir().join("plinth_live_test");
            let _ = std::fs::remove_dir_all(&dir);
            let t = Track {
                path: dir.join("come-as-you-are.wav").to_string_lossy().into_owned(),
                title: "Come As You Are".into(),
                artist: Some("Nirvana".into()),
                album_artist: None,
                album: Some("Nevermind".into()),
                track_no: Some(3),
                disc: None,
                year: Some(1991),
                secs: 219.0,
                added: 0,
            };
            let got = fetch_lyrics(&dir, &t, None, None).await.unwrap().expect("lyrics");
            assert!(got.plain.is_some() && got.synced.is_some());
            assert!(entry_file(&dir, &key(&["Nirvana", "Come As You Are", "Nevermind"])).is_file());
            // second call is the cache: no network, same answer
            assert_eq!(fetch_lyrics(&dir, &t, None, None).await.unwrap().unwrap(), got);
            let url = fetch_cover(&dir, &t, None, None).await.unwrap().expect("cover");
            assert!(url.starts_with("data:image/jpeg;base64,"));
            assert!(cover_file(&dir, "Nirvana", "Nevermind").is_file());
            assert_eq!(cached(&dir, &t).0.map(|b| data_url(&b)), Some(url));
            assert_eq!(cached(&dir, &t).1, Some(got));

            // a download with no album, searched by recording with the frontend's cleaned names,
            // cached apart from any album of the same name
            let loose = Track {
                album: None,
                title: "Nirvana - Come As You Are (Official Video)".into(),
                artist: None,
                ..t.clone()
            };
            let (artist, title) = names(&loose, Some("Nirvana"), Some("Come As You Are"));
            assert_eq!(recording_key(&artist, &title), recording_key("Nirvana", "Come As You Are"));
            let art = recordingart(&artist, &title).await.unwrap();
            assert!(art.is_some_and(|b| b.len() > 1000));
            // and the write path takes them, leaving the rest of the tags alone
            let art = cached(&dir, &t).0.unwrap();
            let lyr = cached(&dir, &t).1.unwrap();
            use lofty::{config::WriteOptions, prelude::*, tag::{ItemKey, Tag, TagType}};
            std::fs::write(&t.path, minimal_wav()).unwrap();
            let mut tag = Tag::new(TagType::Id3v2);
            tag.set_title("Come As You Are".into());
            tag.save_to_path(&t.path, WriteOptions::default()).unwrap();
            crate::write_online_at(Path::new(&t.path), Some(art), Some(lyr)).unwrap();
            let f = lofty::read_from_path(&t.path).unwrap();
            let tag = f.primary_tag().unwrap();
            assert_eq!(tag.pictures().first().and_then(|p| p.mime_type().cloned()), Some(MimeType::Jpeg));
            assert!(tag.get_string(ItemKey::UnsyncLyrics).is_some_and(|s| !s.is_empty()));
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    /// The smallest playable WAV the tag tests also build: enough for lofty to write a tag.
    #[cfg(test)]
    fn minimal_wav() -> Vec<u8> {
        let data = vec![128u8; 800];
        let mut wav = Vec::new();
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
        wav
    }
}

