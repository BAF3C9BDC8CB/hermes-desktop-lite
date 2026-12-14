//! The games the brain made live on the gateway next to the pet's sheet, in
//! `pets/<slug>/games/<id>/` (`game.json`, `index.html` and whatever else the
//! page loads). Every device lists that folder now and then, fetches the
//! folders that changed (a new version, or any file added, removed or
//! rewritten) into a local cache and drops what was deleted (`"gone": true`,
//! so other devices hear of it).

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::Context;
use serde_json::Value;

use crate::{
    gateway::Gateway,
    pet::PET_PROFILE,
    pet_game_files::{self, DEPTH_MAX, FILES_MAX, FOLDER_MAX, LIB_PREFIX},
    pet_games::{self, Game},
};

use super::Desktop;

const SYNC_EVERY: Duration = Duration::from_secs(120);

#[derive(Default)]
pub(super) struct GameSync {
    busy: bool,
    again: bool,
    at: Option<Instant>,
    /// The slug the cache was loaded for.
    loaded: Option<String>,
}

impl GameSync {
    /// Look at the gateway on the next beat.
    pub(super) fn soon(&mut self) {
        self.at = None;
    }
}

fn load_cache(dir: &Path) -> Vec<Game> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut games: Vec<Game> = entries
        .flatten()
        .filter_map(|entry| {
            let folder = entry.file_name().to_string_lossy().into_owned();
            if folder.contains(".part-") {
                return None;
            }
            let manifest = std::fs::read_to_string(entry.path().join("game.json")).ok()?;
            let page = std::fs::read_to_string(entry.path().join("index.html")).ok()?;
            let mut game = Game::parse(&manifest, Arc::from(page), &folder, false)?;
            game.stamp = std::fs::read_to_string(entry.path().join(STAMP_FILE)).unwrap_or_default();
            game.folder = Some(entry.path());
            Some(game)
        })
        .collect();
    games.sort_by(|a, b| a.id.cmp(&b.id));
    games
}

/// What changed on the gateway.
struct Fetched {
    /// Every game folder the gateway has (ids), when it could be listed.
    present: Vec<String>,
    /// New or changed games: (folder, manifest, page, its other files, stamp).
    changed: Vec<(String, String, String, Vec<(String, Vec<u8>)>, String)>,
    gone: Vec<String>,
}

/// Every file of a game folder on the gateway (paths relative to the folder,
/// `game.json` included), within the count and depth limits. Hidden files
/// and a stray `_lib/` are left out.
async fn list_folder(gateway: &Gateway, root: &str) -> anyhow::Result<Vec<String>> {
    let mut queue = vec![(String::new(), 0usize)];
    let mut paths = Vec::new();
    while let Some((relative, depth)) = queue.pop() {
        let path = if relative.is_empty() { root.to_owned() } else { format!("{root}/{relative}") };
        let listing = gateway.api(reqwest::Method::GET, "api/fs/list", &[("path", path), ("profile", PET_PROFILE.to_owned())], None).await?;
        for entry in listing["entries"].as_array().into_iter().flatten() {
            let Some(name) = entry["name"].as_str() else { continue };
            let child = if relative.is_empty() { name.to_owned() } else { format!("{relative}/{name}") };
            if pet_game_files::clean_path(&child).as_deref() != Some(child.as_str()) || format!("{child}/").starts_with(LIB_PREFIX) {
                continue;
            }
            if entry["isDirectory"] == true {
                if depth + 1 < DEPTH_MAX {
                    queue.push((child, depth + 1));
                }
            } else {
                paths.push(child);
            }
        }
        anyhow::ensure!(paths.len() <= FILES_MAX + 1, "more than {FILES_MAX} files");
    }
    paths.sort();
    Ok(paths)
}

/// What a game folder looks like right now: a digest of every file's path,
/// size and change stamp. It changes whenever a file is added, removed or
/// rewritten, even while `version` stays the same (the brain may still be
/// writing the game when a device first copies it). A gateway without a
/// stat route still gives the file list.
async fn folder_stamp(gateway: &Gateway, root: &str, paths: &[String]) -> String {
    use futures_util::{StreamExt as _, stream};
    let lines: Vec<String> = stream::iter(paths.iter().cloned())
        .map(|path| async move {
            let query = [("path", format!("{root}/{path}")), ("profile", PET_PROFILE.to_owned())];
            match gateway.api(reqwest::Method::GET, "api/fs/stat", &query, None).await {
                Ok(stat) => format!("{path}\t{}\t{}\t{}", stat["size"], stat["stamp"], stat["mtimeMs"]),
                Err(_) => format!("{path}\t?"),
            }
        })
        .buffered(8)
        .collect()
        .await;
    digest(&lines)
}

fn digest(lines: &[String]) -> String {
    use sha2::{Digest as _, Sha256};
    let mut hash = Sha256::new();
    for line in lines {
        hash.update(line.as_bytes());
        hash.update(b"\n");
    }
    hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// This device already has the gateway's copy of the game.
fn up_to_date(known: &[(String, u32, String)], id: &str, version: u32, stamp: &str) -> bool {
    known.iter().any(|(known_id, known_version, known_stamp)| known_id == id && *known_version == version && known_stamp == stamp)
}

/// A game folder's page and every other file (but `game.json`), within the
/// size limit.
async fn fetch_folder(gateway: &Gateway, root: &str, paths: &[String]) -> anyhow::Result<(String, Vec<(String, Vec<u8>)>)> {
    anyhow::ensure!(paths.iter().any(|path| path == "index.html"), "no index.html");
    let mut total = 0u64;
    let mut page = String::new();
    let mut files = Vec::new();
    for path in paths.iter().filter(|path| *path != "game.json") {
        let left = FOLDER_MAX.saturating_sub(total) as usize;
        let bytes = gateway.workspace_preview_bytes(&format!("{root}/{path}"), "", PET_PROFILE, left, |_, _| {}).await?;
        total += bytes.len() as u64;
        if path == "index.html" {
            page = String::from_utf8(bytes)?;
        } else {
            files.push((path.clone(), bytes));
        }
    }
    anyhow::ensure!(!page.trim().is_empty(), "empty index.html");
    Ok((page, files))
}

/// Where a cached copy keeps its stamp (hidden: games can't load it).
const STAMP_FILE: &str = ".stamp";

/// Replace this device's copy of a game folder in one step.
fn store_folder(target: &Path, manifest: &str, page: &str, files: &[(String, Vec<u8>)], stamp: &str) -> std::io::Result<()> {
    let parent = target.parent().ok_or(std::io::ErrorKind::NotFound)?;
    let name = target.file_name().ok_or(std::io::ErrorKind::NotFound)?.to_string_lossy();
    let staging = parent.join(format!("{name}.part-{}", uuid::Uuid::new_v4().simple()));
    let written = (|| {
        std::fs::create_dir_all(&staging)?;
        std::fs::write(staging.join("game.json"), manifest)?;
        std::fs::write(staging.join("index.html"), page)?;
        std::fs::write(staging.join(STAMP_FILE), stamp)?;
        for (path, bytes) in files {
            let file = staging.join(path);
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder)?;
            }
            std::fs::write(file, bytes)?;
        }
        if target.exists() {
            std::fs::remove_dir_all(target)?;
        }
        std::fs::rename(&staging, target)
    })();
    if written.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    written
}

impl Desktop {
    fn pet_games_root(&self) -> String {
        format!("{}/{}/games", self.pet_pets_root(), self.pet_slug())
    }

    /// The pet changed (or Lite started): show its cached games right away.
    fn pet_games_load(&mut self) {
        let slug = self.pet_slug();
        if self.pet.games.sync.loaded.as_deref() == Some(slug.as_str()) {
            return;
        }
        self.pet.games.sync.loaded = Some(slug.clone());
        self.pet.games.sync.at = None;
        self.pet.games.remote = self.pet_cache_dir("pet-games")
            .map(|dir| load_cache(&dir.join(&slug)))
            .unwrap_or_default();
        self.pet_games_rebuild();
    }

    pub(super) fn pet_games_sync_tick(&mut self, cx: &mut Context<Self>) {
        if !self.pet_share_ready() {
            return;
        }
        self.pet_games_load();
        if self.pet.games.sync.at.is_none_or(|at| at.elapsed() >= SYNC_EVERY) {
            self.pet_games_sync(cx);
        }
    }

    fn pet_games_sync(&mut self, cx: &mut Context<Self>) {
        if self.pet.games.sync.busy {
            self.pet.games.sync.again = true;
            return;
        }
        let Some(gateway) = self.gateway.clone() else { return };
        if self.settings.display.pet.souls.get(&self.pet_slug()).is_none_or(|soul| soul.persona.is_none()) {
            return;
        }
        self.pet.games.sync.busy = true;
        self.pet.games.sync.at = Some(Instant::now());
        let root = self.pet_games_root();
        let slug = self.pet_slug();
        let epoch = self.pet.connection_epoch;
        let known: Vec<(String, u32, String)> =
            self.pet.games.remote.iter().map(|game| (game.id.clone(), game.version, game.stamp.clone())).collect();
        let job = self.runtime.spawn(async move {
            let listing = gateway
                .api(reqwest::Method::GET, "api/fs/list", &[("path", root.clone()), ("profile", PET_PROFILE.to_owned())], None)
                .await;
            // A gateway that can't list the folder (it doesn't exist yet) has no games.
            let folders: Vec<String> = match listing {
                Ok(value) if value["error"].as_str().is_none_or(str::is_empty) => value["entries"]
                    .as_array()
                    .map(|entries| {
                        entries
                            .iter()
                            .filter(|entry| entry["isDirectory"] == true)
                            .filter_map(|entry| entry["name"].as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                Ok(_) => Vec::new(),
                Err(error) if crate::gateway::is_not_found(&error) => Vec::new(),
                Err(error) => return Err(error),
            };
            let mut fetched = Fetched { present: Vec::new(), changed: Vec::new(), gone: Vec::new() };
            for folder in folders {
                let Ok(Some(manifest)) = gateway.read_text(&format!("{root}/{folder}/game.json"), PET_PROFILE).await else { continue };
                let Some(stub) = pet_games::stub(&manifest, &folder) else { continue };
                if stub.gone {
                    fetched.gone.push(stub.id);
                    continue;
                }
                fetched.present.push(stub.id.clone());
                let dir = format!("{root}/{folder}");
                let paths = match list_folder(&gateway, &dir).await {
                    Ok(paths) => paths,
                    Err(error) => {
                        eprintln!("pet game {folder} not listed: {error:#}");
                        continue;
                    }
                };
                let stamp = folder_stamp(&gateway, &dir, &paths).await;
                if up_to_date(&known, &stub.id, stub.version, &stamp) {
                    continue;
                }
                match fetch_folder(&gateway, &dir, &paths).await {
                    Ok((page, files)) => fetched.changed.push((folder, manifest, page, files, stamp)),
                    Err(error) => eprintln!("pet game {folder} not fetched: {error:#}"),
                }
            }
            anyhow::Ok((slug, fetched))
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |this, cx| {
                if this.pet.connection_epoch != epoch {
                    return;
                }
                this.pet.games.sync.busy = false;
                if let Ok(Ok((slug, fetched))) = result
                    && slug == this.pet_slug()
                {
                    this.pet_games_apply(&slug, fetched);
                    cx.notify();
                }
                if std::mem::take(&mut this.pet.games.sync.again) {
                    this.pet_games_sync(cx);
                }
            });
        })
        .detach();
    }

    fn pet_games_apply(&mut self, slug: &str, fetched: Fetched) {
        let dir = self.pet_cache_dir("pet-games").map(|dir| dir.join(slug));
        let mut remote = std::mem::take(&mut self.pet.games.remote);
        remote.retain(|game| fetched.present.contains(&game.id) && !fetched.gone.contains(&game.id));
        for (folder, manifest, page, files, stamp) in fetched.changed {
            let Some(mut game) = Game::parse(&manifest, Arc::from(page.as_str()), &folder, false) else { continue };
            if self.pet_game_build().is_some_and(|job| job.id == game.id || job.id == folder)
                && (game.id != folder || !pet_games::valid_delivery(&manifest, &page, &folder)) {
                continue;
            }
            game.stamp = stamp;
            if let Some(dir) = &dir {
                let target = dir.join(&game.id);
                match store_folder(&target, &manifest, &page, &files, &game.stamp) {
                    Ok(()) => game.folder = Some(target),
                    Err(error) => {
                        eprintln!("pet game {} not cached: {error:#}", game.id);
                        continue;
                    }
                }
            }
            remote.retain(|known| known.id != game.id);
            remote.push(game);
        }
        remote.sort_by(|a, b| a.id.cmp(&b.id));
        if let Some(dir) = &dir
            && let Ok(entries) = std::fs::read_dir(dir)
        {
            for entry in entries.flatten() {
                let id = entry.file_name().to_string_lossy().into_owned();
                if !remote.iter().any(|game| game.id == id) {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
        self.pet.games.remote = remote;
        self.pet_games_rebuild();
    }

    /// Delete a game she made, on every device.
    pub(super) fn pet_game_delete(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(game) = self.pet.games.remote.iter().find(|game| game.id == id).cloned() else { return };
        if self.pet.games.session.as_ref().is_some_and(|session| session.game.id == id) {
            self.pet_game_close(cx);
        }
        let slug = self.pet_slug();
        let path = format!("{}/{}/game.json", self.pet_games_root(), game.id);
        let cached = self.pet_cache_dir("pet-games").map(|dir| dir.join(&slug).join(&game.id));
        let manifest = cached
            .as_ref()
            .and_then(|dir| std::fs::read_to_string(dir.join("game.json")).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or_else(|| serde_json::json!({"id": game.id}));
        let mut manifest = manifest;
        manifest["gone"] = Value::Bool(true);
        manifest["version"] = Value::from(game.version + 1);
        if let Some(dir) = cached {
            let _ = std::fs::remove_dir_all(dir);
        }
        self.pet.games.remote.retain(|known| known.id != id);
        self.pet_games_rebuild();
        if let Some(gateway) = self.gateway.clone() {
            let content = serde_json::to_string_pretty(&manifest).unwrap_or_default();
            self.runtime.spawn(async move { gateway.write_text(&path, &content, PET_PROFILE).await });
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"{"id":"fishguard","name":"小鱼干保卫战","version":1}"#;

    #[test]
    fn same_version_with_other_files_is_not_up_to_date() {
        let half = digest(&["game.json\t597".into(), "index.html\t396".into()]);
        let whole = digest(&["game.json\t597".into(), "index.html\t396".into(), "main.js\t10145".into()]);
        assert_ne!(half, whole);
        let known = vec![("fishguard".to_owned(), 1, half.clone())];
        assert!(up_to_date(&known, "fishguard", 1, &half));
        assert!(!up_to_date(&known, "fishguard", 1, &whole));
        assert!(!up_to_date(&known, "fishguard", 2, &half));
        // A copy cached before stamps existed is fetched again once.
        assert!(!up_to_date(&[("fishguard".to_owned(), 1, String::new())], "fishguard", 1, &half));
    }

    #[test]
    fn cached_copy_keeps_its_stamp() {
        let dir = std::env::temp_dir().join(format!("pet-game-sync-{}", uuid::Uuid::new_v4().simple()));
        let target = dir.join("fishguard");
        store_folder(&target, MANIFEST, "<p>half</p>", &[], "one").unwrap();
        store_folder(&target, MANIFEST, "<p>whole</p>", &[("main.js".into(), b"1".to_vec())], "two").unwrap();
        let games = load_cache(&dir);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].stamp, "two");
        assert_eq!(&*games[0].page, "<p>whole</p>");
        assert!(target.join("main.js").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
