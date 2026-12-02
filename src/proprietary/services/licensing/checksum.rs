// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use laravel::cache;
use laravel::prelude::*;
use sha2::{Digest, Sha256};

const CACHE_KEY: &str = "license.sfc";

// Generated files (caches, storage, uploads, dependencies) stay out so the checksum only varies with the shipped source.
const INCLUDE_DIRECTORIES: [&str; 9] = [
    "app",
    "bin",
    "bootstrap",
    "config",
    "database",
    "proprietary",
    "resources",
    "routes",
    "src",
];

const INCLUDE_FILES: [&str; 6] = [
    "artisan",
    "composer.json",
    "LICENSE.md",
    "LICENSE_PROPRIETARY.md",
    "main.js",
    "version.txt",
];

const EXCLUDE_PATH_PARTS: [&str; 4] = ["/bootstrap/cache/", "/node_modules/", "/storage/", "/vendor/"];

const EXCLUDE_FILENAME_PARTS: [&str; 2] = [".DS_Store", ".sqlite"];

/// The static file checksum, cached for five minutes.
pub async fn cached() -> laravel::Result<String> {
    cache::remember(CACHE_KEY, 300.seconds(), compute).await
}

/// Recomputes the checksum ignoring the cache, for decisions that must not rely on a stale value.
pub async fn fresh() -> laravel::Result<String> {
    let checksum = compute().await?;
    cache::put(CACHE_KEY, &checksum, 300.seconds()).await?;

    Ok(checksum)
}

pub async fn file_count() -> laravel::Result<usize> {
    let base = base_path();

    Ok(tokio::task::spawn_blocking(move || files(&base).len()).await?)
}

pub async fn compute() -> laravel::Result<String> {
    let base = base_path();

    Ok(tokio::task::spawn_blocking(move || compute_blocking(&base)).await?)
}

fn base_path() -> PathBuf {
    laravel::config().app.base_path.clone()
}

fn compute_blocking(base: &Path) -> String {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 65_536];

    for (relative, absolute) in files(base) {
        // The relative path is hashed so renames and moves are detected even with identical contents.
        hasher.update(relative.as_bytes());
        hasher.update(b"\0");

        let Ok(mut file) = std::fs::File::open(&absolute) else {
            continue;
        };
        while let Ok(read) = file.read(&mut buffer) {
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
    }

    hex::encode(hasher.finalize())
}

/// Relative path => absolute path, sorted by relative path.
fn files(base: &Path) -> BTreeMap<String, PathBuf> {
    let mut files = BTreeMap::new();

    for file in INCLUDE_FILES {
        let absolute = base.join(file);
        if absolute.is_file() {
            files.insert(file.to_owned(), absolute);
        }
    }

    for directory in INCLUDE_DIRECTORIES {
        let absolute = base.join(directory);
        if absolute.is_dir() {
            collect(base, &absolute, &mut files);
        }
    }

    files
}

fn collect(base: &Path, directory: &Path, files: &mut BTreeMap<String, PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
            collect(base, &path, files);
            continue;
        }
        if !path.is_file() {
            continue;
        }

        let absolute = path.to_string_lossy().replace('\\', "/");
        let base = base.to_string_lossy();
        let relative = absolute
            .strip_prefix(base.trim_end_matches('/'))
            .unwrap_or(&absolute)
            .trim_start_matches('/')
            .to_owned();
        let filename = entry.file_name().to_string_lossy().into_owned();

        if EXCLUDE_PATH_PARTS
            .iter()
            .any(|part| format!("/{relative}").contains(part))
            || EXCLUDE_FILENAME_PARTS.iter().any(|part| filename.contains(part))
        {
            continue;
        }

        files.insert(relative, path);
    }
}
