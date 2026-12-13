//! What a game page loads besides its `index.html`: the other files of its
//! folder (from the local cache of the gateway's `games/<id>/`), and pinned
//! npm libraries under `_lib/<name>@<version>/<path>`. A library comes from
//! this device's cache, then the copy the gateway keeps for every device,
//! then public CDNs (and is cached in both places once fetched).

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::{gateway::Gateway, pet::PET_PROFILE};

/// Pages ask for libraries under this folder of their own address.
pub const LIB_PREFIX: &str = "_lib/";
/// A game folder (every file together) is at most this big.
pub const FOLDER_MAX: u64 = 20 * 1024 * 1024;
/// And has at most this many files.
pub const FILES_MAX: usize = 400;
/// Folders deeper than this are left out.
pub const DEPTH_MAX: usize = 6;
/// One library file.
const LIB_FILE_MAX: usize = 32 * 1024 * 1024;
const CDN_TIMEOUT: Duration = Duration::from_secs(60);
/// A CDN that hasn't delivered by then gets company: the next one starts
/// too, and whichever finishes first wins (one may be slow or blocked where
/// the owner lives).
const CDN_HEDGE: Duration = Duration::from_millis(2500);

/// Bytes received and the size when known, as a download goes.
pub type OnBytes = Arc<dyn Fn(u64, Option<u64>) + Send + Sync>;

/// A relative path inside a game folder, or None when it could leave it.
/// Accepts a URL path (percent-encoded, maybe with a query).
pub fn clean_path(path: &str) -> Option<String> {
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let path = percent_encoding::percent_decode_str(path).decode_utf8().ok()?;
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => continue,
            ".." => return None,
            part if part.starts_with('.') || part.contains(['\\', '\0', ':']) => return None,
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Content type by extension.
pub fn mime(path: &str) -> &'static str {
    let extension = path.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "txt" | "md" | "csv" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "wasm" => "application/wasm",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        _ => "application/octet-stream",
    }
}

/// `name@version/path` (or `@scope/name@version/path`) with an exact version.
#[derive(Debug, PartialEq)]
pub struct LibFile {
    pub name: String,
    pub version: String,
    pub path: String,
}

impl LibFile {
    pub fn parse(spec: &str) -> Option<Self> {
        let spec = clean_path(spec)?;
        let (name, rest) = match spec.strip_prefix('@') {
            Some(scoped) => {
                let (scope, rest) = scoped.split_once('/')?;
                let (name, rest) = rest.split_once('@')?;
                (format!("@{scope}/{name}"), rest)
            }
            None => {
                let (name, rest) = spec.split_once('@')?;
                (name.to_owned(), rest)
            }
        };
        let (version, path) = rest.split_once('/')?;
        let name_ok = name
            .trim_start_matches('@')
            .split('/')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_')));
        let (core, pre) = version.split_once('-').unwrap_or((version, ""));
        let core_ok = core.split('.').count() == 3 && core.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
        let pre_ok = pre.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
        (name_ok && core_ok && pre_ok && !path.is_empty()).then(|| Self { name, version: version.to_owned(), path: path.to_owned() })
    }

    /// Where it lives under a cache root (this device's or the gateway's).
    pub fn key(&self) -> String {
        format!("{}@{}/{}", self.name, self.version, self.path)
    }

    fn urls(&self) -> [String; 3] {
        let Self { name, version, path } = self;
        [
            format!("https://cdn.jsdelivr.net/npm/{name}@{version}/{path}"),
            format!("https://registry.npmmirror.com/{name}/{version}/files/{path}"),
            format!("https://unpkg.com/{name}@{version}/{path}"),
        ]
    }
}

/// Fetches pinned libraries: this device's cache, the gateway's, then CDNs.
pub struct Libs {
    local: Option<PathBuf>,
    gateway: Option<(Gateway, tokio::runtime::Handle, String)>,
}

impl Libs {
    /// `local`: this device's cache folder. `gateway`: the gateway, a runtime
    /// to reach it and the folder on its host that keeps the shared copy.
    pub fn new(local: Option<PathBuf>, gateway: Option<(Gateway, tokio::runtime::Handle, String)>) -> Self {
        Self { local, gateway }
    }

    /// This device already keeps the file.
    pub fn cached(&self, file: &LibFile) -> bool {
        self.local.as_ref().is_some_and(|dir| dir.join(file.key()).is_file())
    }

    /// Blocking: call off the UI thread.
    pub fn get(&self, file: &LibFile) -> Option<Vec<u8>> {
        self.get_with(file, Arc::new(|_, _| {}))
    }

    /// Like `get`, telling `on_bytes` how a download goes.
    pub fn get_with(&self, file: &LibFile, on_bytes: OnBytes) -> Option<Vec<u8>> {
        let key = file.key();
        let local = self.local.as_ref().map(|dir| dir.join(&key));
        if let Some(bytes) = local.as_ref().and_then(|path| std::fs::read(path).ok()) {
            return Some(bytes);
        }
        let keep_local = |bytes: &[u8]| {
            if let Some(path) = &local
                && let Some(parent) = path.parent()
                && std::fs::create_dir_all(parent).is_ok()
            {
                let partial = path.with_extension(format!("part-{}", uuid::Uuid::new_v4().simple()));
                if std::fs::write(&partial, bytes).is_ok() && std::fs::rename(&partial, path).is_err() {
                    let _ = std::fs::remove_file(&partial);
                }
            }
        };
        if let Some((gateway, runtime, root)) = &self.gateway {
            let path = format!("{root}/{key}");
            let report = on_bytes.clone();
            let shared = runtime.block_on(gateway.workspace_preview_bytes(&path, "", PET_PROFILE, LIB_FILE_MAX, move |received, total| {
                report(received as u64, total)
            }));
            if let Ok(bytes) = shared {
                keep_local(&bytes);
                return Some(bytes);
            }
        }
        let bytes = self.from_cdn(file, on_bytes)?;
        keep_local(&bytes);
        if let Some((gateway, runtime, root)) = &self.gateway {
            let gateway = gateway.clone();
            let path = format!("{root}/{key}");
            let shared = bytes.clone();
            runtime.spawn(async move {
                if let Err(error) = gateway.write_file(&path, &shared, PET_PROFILE).await {
                    eprintln!("pet game library not shared to the gateway: {error:#}");
                }
            });
        }
        Some(bytes)
    }

    /// The CDNs one after another, the next one joining in when the one
    /// before is slow; the first complete copy wins.
    fn from_cdn(&self, file: &LibFile, on_bytes: OnBytes) -> Option<Vec<u8>> {
        let runtime = match &self.gateway {
            Some((_, runtime, _)) => runtime.clone(),
            None => tokio::runtime::Handle::try_current().ok()?,
        };
        let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).timeout(CDN_TIMEOUT).build().ok()?;
        let fetched = runtime.block_on(hedged(file.urls().to_vec(), CDN_HEDGE, move |url| {
            let (client, on_bytes) = (client.clone(), on_bytes.clone());
            async move { download(&client, &url, &on_bytes).await }
        }));
        if fetched.is_none() {
            eprintln!("pet game library unavailable: {}", file.key());
        }
        fetched
    }
}

async fn download(client: &reqwest::Client, url: &str, on_bytes: &OnBytes) -> Option<Vec<u8>> {
    let mut response = client.get(url).send().await.ok()?;
    let total = response.content_length();
    if !response.status().is_success() || total.is_some_and(|size| size > LIB_FILE_MAX as u64) {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > LIB_FILE_MAX {
            return None;
        }
        bytes.extend_from_slice(&chunk);
        on_bytes(bytes.len() as u64, total);
    }
    Some(bytes)
}

/// Run `fetch` on the sources in order: the next starts when the ones
/// running fail, or after `hedge` without an answer. The first `Some` wins
/// and the others are dropped.
async fn hedged<T, F, Fut>(sources: Vec<String>, hedge: Duration, fetch: F) -> Option<T>
where
    T: Send + 'static,
    F: Fn(String) -> Fut,
    Fut: std::future::Future<Output = Option<T>> + Send + 'static,
{
    let mut waiting = sources.into_iter();
    let mut running = tokio::task::JoinSet::new();
    running.spawn(fetch(waiting.next()?));
    loop {
        tokio::select! {
            joined = running.join_next() => match joined {
                Some(Ok(Some(found))) => return Some(found),
                Some(_) => {
                    if let Some(next) = waiting.next() {
                        running.spawn(fetch(next));
                    } else if running.is_empty() {
                        return None;
                    }
                }
                None => return None,
            },
            _ = tokio::time::sleep(hedge), if waiting.len() > 0 => {
                if let Some(next) = waiting.next() {
                    running.spawn(fetch(next));
                }
            }
        }
    }
}

/// Everything one open game serves: its page (bridge already in it where
/// needed), its folder and the libraries.
pub struct Assets {
    pub page: Arc<str>,
    pub folder: Option<PathBuf>,
    pub libs: Arc<Libs>,
    /// Files the page asked for that could not be served, for the brain.
    pub missing: Missing,
    /// How loading the page goes, for the loading screen.
    pub progress: Progress,
}

/// What an opening game is loading right now, shared with its session.
#[derive(Default)]
pub struct LoadState {
    /// Requests being answered.
    pub inflight: u32,
    /// Requests answered (found or not).
    pub done: u32,
    /// When the last request started or finished.
    pub changed: Option<std::time::Instant>,
    /// Libraries coming over the network: (name, bytes so far, size).
    pub downloads: Vec<(String, u64, Option<u64>)>,
    /// Libraries that couldn't be fetched (`name@version`).
    pub failed: Vec<String>,
}

pub type Progress = Arc<Mutex<LoadState>>;

/// Paths a game asked for and didn't get, shared with its session.
pub type Missing = Arc<Mutex<Vec<String>>>;

/// At most this many missing paths are kept per session.
pub const MISSING_MAX: usize = 5;

impl Assets {
    /// The response body and content type for a request path (from the
    /// game's root). Blocking: call off the UI thread.
    pub fn get(&self, path: &str) -> Option<(Cow<'static, [u8]>, &'static str)> {
        self.update(|state| state.inflight += 1);
        let found = self.find(path);
        if found.is_none() {
            self.note_missing(path);
        }
        self.update(|state| {
            state.inflight = state.inflight.saturating_sub(1);
            state.done += 1;
        });
        found
    }

    fn update(&self, change: impl FnOnce(&mut LoadState)) {
        if let Ok(mut state) = self.progress.lock() {
            change(&mut state);
            state.changed = Some(std::time::Instant::now());
        }
    }

    /// A library, with the loading screen told when it has to be downloaded.
    fn library(&self, file: &LibFile) -> Option<Vec<u8>> {
        if self.libs.cached(file) {
            return self.libs.get(file);
        }
        let name = file.name.clone();
        self.update(|state| state.downloads.push((name.clone(), 0, None)));
        let (progress, shown) = (self.progress.clone(), name.clone());
        let bytes = self.libs.get_with(
            file,
            Arc::new(move |received, total| {
                if let Ok(mut state) = progress.lock()
                    && let Some(entry) = state.downloads.iter_mut().find(|entry| entry.0 == shown)
                {
                    entry.1 = received;
                    entry.2 = total;
                }
            }),
        );
        let spec = format!("{}@{}", file.name, file.version);
        self.update(|state| {
            if let Some(at) = state.downloads.iter().position(|entry| entry.0 == name) {
                state.downloads.remove(at);
            }
            if bytes.is_none() && !state.failed.contains(&spec) {
                state.failed.push(spec);
            }
        });
        bytes
    }

    fn note_missing(&self, path: &str) {
        let raw = path.split(['?', '#']).next().unwrap_or_default().trim_start_matches('/');
        // Browsers ask for an icon on their own.
        if raw.is_empty() || raw == "favicon.ico" {
            return;
        }
        let shown: String = raw.chars().take(120).collect();
        let Ok(mut missing) = self.missing.lock() else { return };
        if missing.len() < MISSING_MAX && !missing.contains(&shown) {
            missing.push(shown);
        }
    }

    fn find(&self, path: &str) -> Option<(Cow<'static, [u8]>, &'static str)> {
        let raw = path.split(['?', '#']).next().unwrap_or_default().trim_start_matches('/');
        if raw.is_empty() || raw == "index.html" {
            return Some((Cow::Owned(self.page.as_bytes().to_vec()), mime("index.html")));
        }
        if let Some(spec) = raw.strip_prefix(LIB_PREFIX) {
            let file = LibFile::parse(spec)?;
            let bytes = self.library(&file)?;
            return Some((Cow::Owned(bytes), mime(&file.path)));
        }
        let relative = clean_path(raw)?;
        let bytes = read_inside(self.folder.as_deref()?, &relative)?;
        Some((Cow::Owned(bytes), mime(&relative)))
    }
}

fn read_inside(folder: &Path, relative: &str) -> Option<Vec<u8>> {
    let path = folder.join(relative);
    let real = path.canonicalize().ok()?;
    real.starts_with(folder.canonicalize().ok()?).then_some(())?;
    std::fs::read(real).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside() {
        assert_eq!(clean_path("/assets/star.png?v=2").as_deref(), Some("assets/star.png"));
        assert_eq!(clean_path("a%20b/c.js").as_deref(), Some("a b/c.js"));
        assert_eq!(clean_path("./main.js").as_deref(), Some("main.js"));
        assert_eq!(clean_path("../secret"), None);
        assert_eq!(clean_path("a/%2e%2e/b"), None);
        assert_eq!(clean_path(".git/config"), None);
        assert_eq!(clean_path("a\\b"), None);
        assert_eq!(clean_path("C:/x"), None);
        assert_eq!(clean_path(""), None);
    }

    #[test]
    fn library_specs() {
        let three = LibFile::parse("three@0.187.0/build/three.module.js").unwrap();
        assert_eq!((three.name.as_str(), three.version.as_str(), three.path.as_str()), ("three", "0.187.0", "build/three.module.js"));
        let scoped = LibFile::parse("@dimforge/rapier2d-compat@0.14.0/rapier.mjs").unwrap();
        assert_eq!(scoped.name, "@dimforge/rapier2d-compat");
        assert_eq!(LibFile::parse("phaser@4.2.1-beta.1/dist/phaser.min.js").unwrap().version, "4.2.1-beta.1");
        assert!(LibFile::parse("three@latest/build/three.module.js").is_none());
        assert!(LibFile::parse("three@^0.187.0/x.js").is_none());
        assert!(LibFile::parse("three@0.187/x.js").is_none());
        assert!(LibFile::parse("three@0.187.0/").is_none());
        assert!(LibFile::parse("three@0.187.0/../../etc/passwd").is_none());
        assert!(LibFile::parse("Three@0.187.0/x.js").is_none());
    }

    #[test]
    fn serves_folder_files_and_page() {
        let dir = std::env::temp_dir().join(format!("pet-game-files-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("assets/a.json"), b"{}").unwrap();
        std::fs::write(dir.join("main.js"), b"1").unwrap();
        let assets = Assets { page: Arc::from("<p>hi</p>"), folder: Some(dir.clone()), libs: Arc::new(Libs::new(None, None)), missing: Missing::default(), progress: Progress::default() };
        assert_eq!(assets.get("/").unwrap().1, "text/html; charset=utf-8");
        assert_eq!(&*assets.get("/index.html?x=1").unwrap().0, b"<p>hi</p>");
        let (body, kind) = assets.get("/assets/a.json").unwrap();
        assert_eq!((&*body, kind), (&b"{}"[..], "application/json; charset=utf-8"));
        assert_eq!(assets.get("main.js").unwrap().1, "text/javascript; charset=utf-8");
        assert!(assets.get("/missing.js").is_none());
        assert!(assets.get("/../main.js").is_none());
        assert!(assets.get("/favicon.ico").is_none());
        assert!(assets.get("/missing.js?v=2").is_none());
        assert_eq!(*assets.missing.lock().unwrap(), ["missing.js", "../main.js"]);
        for index in 0..10 {
            let _ = assets.get(&format!("gone{index}.png"));
        }
        assert_eq!(assets.missing.lock().unwrap().len(), MISSING_MAX);
        let state = assets.progress.lock().unwrap();
        assert_eq!((state.inflight, state.done), (0, 18));
        drop(state);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn slow_sources_get_company() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        let fetch = |source: String| async move {
            match source.as_str() {
                // Slow: would take far longer than the test waits.
                "slow" => {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    Some("slow")
                }
                "broken" => None,
                _ => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    Some("fast")
                }
            }
        };
        let started = std::time::Instant::now();
        let sources = |list: &[&str]| list.iter().map(|source| source.to_string()).collect::<Vec<_>>();
        assert_eq!(runtime.block_on(hedged(sources(&["slow", "fast"]), Duration::from_millis(100), fetch)), Some("fast"));
        assert_eq!(runtime.block_on(hedged(sources(&["broken", "fast"]), Duration::from_secs(20), fetch)), Some("fast"));
        assert_eq!(runtime.block_on(hedged(sources(&["broken", "broken"]), Duration::from_secs(20), fetch)), None);
        assert_eq!(runtime.block_on(hedged(Vec::new(), Duration::from_secs(20), fetch)), None);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
