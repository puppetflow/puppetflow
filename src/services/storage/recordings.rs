// The replay recording storage in this file implements paid Puppetflow features and is licensed under
// the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::{Value, json};

use crate::models::FlowRun;
use crate::services::storage::filesystem::{self, constant_time_eq, random_hex, sha256_file};
use crate::services::storage::paths::RunPaths;

const MINIMUM_RECORDING_BYTES: u64 = 1024;

pub async fn workspace_recording_exists(paths: &RunPaths) -> laravel::Result<bool> {
    let recording_path = paths.recording_path();
    if !has_minimum_size(&recording_path, MINIMUM_RECORDING_BYTES + 1).await
        || !has_mp4_file_signature(&recording_path).await
    {
        return Ok(false);
    }

    let marker_path = paths.recording_completion_marker_path();

    Ok(filesystem::workspace()?.exists(&marker_path).await? && validate_marker(&recording_path, &marker_path).await)
}

pub async fn cleanup_incomplete_recording(paths: &RunPaths) -> laravel::Result<()> {
    let disk = filesystem::workspace()?;
    disk.delete(&format!("{}.part", paths.recording_path())).await?;
    if !workspace_recording_exists(paths).await? {
        disk.delete(&paths.recording_path()).await?;
        disk.delete(&paths.recording_lastshot_path()).await?;
        disk.delete(&paths.recording_completion_marker_path()).await?;
    }

    Ok(())
}

/// Writes the completion marker of a finished run's recording when it is a complete MP4.
pub async fn create_marker_for_existing_run(run: &FlowRun, paths: &RunPaths) -> laravel::Result<bool> {
    let recording_path = paths.recording_path();
    let marker_path = paths.recording_completion_marker_path();
    let disk = filesystem::workspace()?;
    if disk.exists(&marker_path).await? && validate_marker(&recording_path, &marker_path).await {
        return Ok(true);
    }
    if !matches!(run.status.as_str(), "success" | "error" | "cancelled")
        || !has_minimum_size(&recording_path, MINIMUM_RECORDING_BYTES + 1).await
        || !has_mp4_file_signature(&recording_path).await
    {
        return Ok(false);
    }

    disk.delete(&marker_path).await?;

    Ok(write_marker(&recording_path, &marker_path).await)
}

pub async fn has_minimum_size(path: &str, minimum_bytes: u64) -> bool {
    async {
        let path = filesystem::normalize_path(path)?;
        let disk = filesystem::workspace()?;

        Ok::<_, laravel::Error>(disk.exists(&path).await? && disk.size(&path).await? >= minimum_bytes)
    }
    .await
    .unwrap_or(false)
}

async fn validate_marker(recording_path: &str, marker_path: &str) -> bool {
    async {
        let disk = filesystem::workspace()?;
        let marker: Value = serde_json::from_slice(&disk.get(marker_path).await?)?;
        let Value::Object(marker) = marker else {
            return Ok(false);
        };

        let actual_size = disk.size(recording_path).await?;
        let (Some(marked_size), Some(marked_hash)) = (
            marker.get("size").and_then(Value::as_u64),
            marker.get("sha256").and_then(Value::as_str),
        ) else {
            return Ok(false);
        };
        if marked_size != actual_size
            || marked_hash.len() != 64
            || !marked_hash
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Ok(false);
        }

        let absolute = disk.local_path(recording_path)?;
        let actual_hash = tokio::task::spawn_blocking(move || sha256_file(&absolute)).await??;

        Ok::<_, laravel::Error>(constant_time_eq(marked_hash, &actual_hash))
    }
    .await
    .unwrap_or(false)
}

async fn write_marker(recording_path: &str, marker_path: &str) -> bool {
    let temporary_marker_path = format!("{marker_path}.part-{}", random_hex(8));
    let Ok(disk) = filesystem::workspace() else {
        return false;
    };

    let written = async {
        let absolute = disk.local_path(recording_path)?;
        let hash = tokio::task::spawn_blocking(move || sha256_file(&absolute)).await??;
        let contents = json!({
            "size": disk.size(recording_path).await?,
            "sha256": hash,
            "completed_at": crate::support::json::format(&laravel::now().timestamp()),
        });
        disk.put(&temporary_marker_path, contents.to_string()).await?;

        Ok::<_, laravel::Error>(
            std::fs::rename(disk.local_path(&temporary_marker_path)?, disk.local_path(marker_path)?).is_ok(),
        )
    }
    .await
    .unwrap_or(false);

    let _ = disk.delete(&temporary_marker_path).await;

    written
}

async fn has_mp4_file_signature(path: &str) -> bool {
    async {
        let path = filesystem::normalize_path(path)?;
        let disk = filesystem::workspace()?;
        if !disk.exists(&path).await? {
            return Ok(false);
        }
        let absolute = disk.local_path(&path)?;

        Ok::<_, laravel::Error>(tokio::task::spawn_blocking(move || is_mp4(&absolute).unwrap_or(false)).await?)
    }
    .await
    .unwrap_or(false)
}

/// Walks the top-level boxes: a complete MP4 starts with `ftyp`, holds `moov` and `mdat`, and ends on a box boundary.
fn is_mp4(path: &Path) -> std::io::Result<bool> {
    let mut file = std::fs::File::open(path)?;
    let file_size = file.metadata()?.len();
    if file_size <= MINIMUM_RECORDING_BYTES {
        return Ok(false);
    }

    let (mut ftyp, mut moov, mut mdat) = (false, false, false);
    let mut offset: u64 = 0;
    let mut boxes = 0;
    while offset + 8 <= file_size && boxes < 10_000 {
        file.seek(SeekFrom::Start(offset))?;
        let mut header = [0u8; 8];
        file.read_exact(&mut header)?;
        let mut box_size = u64::from(u32::from_be_bytes([header[0], header[1], header[2], header[3]]));
        let kind = [header[4], header[5], header[6], header[7]];
        let mut header_size = 8;

        if box_size == 1 {
            let mut extended = [0u8; 8];
            file.read_exact(&mut extended)?;
            let high = u32::from_be_bytes([extended[0], extended[1], extended[2], extended[3]]);
            if u64::from(high) > (i64::MAX as u64 >> 32) {
                return Ok(false);
            }
            box_size = u64::from_be_bytes(extended);
            header_size = 16;
        } else if box_size == 0 {
            box_size = file_size - offset;
        }
        if box_size < header_size || offset + box_size > file_size {
            return Ok(false);
        }
        if offset == 0 && &kind != b"ftyp" {
            return Ok(false);
        }

        match &kind {
            b"ftyp" => ftyp = true,
            b"moov" => moov = true,
            b"mdat" => mdat = true,
            _ => {}
        }
        offset += box_size;
        boxes += 1;
    }

    Ok(offset == file_size && ftyp && moov && mdat)
}
