use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use laravel::db;
use laravel::model::create;

use crate::models::{Flow, FlowUserCookieJar};
use crate::services::storage::{deletions, paths};
use crate::support::assoc;
use crate::support::crypt::SafeEncrypted;

/// Cookie jars by filename (`<profile>.json`), as compact JSON.
pub type CookieJars = BTreeMap<String, String>;

pub async fn generation(flow_id: &str) -> laravel::Result<i64> {
    Flow::query()
        .filter(Flow::id.eq(flow_id))
        .value(Flow::cookie_generation)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

/// Writes the user's stored jars into a fresh local directory for the runtime, and returns them.
pub async fn hydrate(flow: &Flow, user_id: Option<&str>, local_directory: &Path) -> laravel::Result<CookieJars> {
    clear_local_directory(local_directory);
    ensure_local_directory(local_directory)?;

    let Some(user_id) = user_id else {
        return Ok(CookieJars::new());
    };

    let mut jars = stored_jars(flow, user_id).await?;
    if jars.is_empty() {
        jars = import_legacy_jars(flow, user_id).await?;
    }

    for (filename, jar) in &jars {
        let path = local_directory.join(filename);
        std::fs::write(&path, jar)
            .map_err(|_| laravel::Error::msg(format!("Unable to hydrate cookie jar {filename}.")))?;
        set_private_permissions(&path);
    }

    Ok(jars)
}

/// Stores the jars the run changed, unless the flow's jars were cleared while it ran.
pub async fn persist(
    flow: &Flow,
    user_id: Option<&str>,
    local_directory: &Path,
    original_jars: &CookieJars,
    cookie_generation: i64,
) -> laravel::Result<()> {
    let Some(user_id) = user_id else {
        clear_local_directory(local_directory);
        return Ok(());
    };

    let local_jars = read_local_jars(local_directory)?;
    if local_jars == *original_jars {
        clear_local_directory(local_directory);
        return Ok(());
    }

    with_locked_generation(flow, async |current_generation| {
        if current_generation != cookie_generation {
            return Ok(());
        }

        let filenames: BTreeSet<&String> = original_jars.keys().chain(local_jars.keys()).collect();
        for filename in filenames {
            let original = original_jars.get(filename);
            let current = local_jars.get(filename);
            if current == original {
                continue;
            }

            let profile_name = profile_name_from_filename(filename)?;
            match current {
                None => {
                    FlowUserCookieJar::query()
                        .filter(
                            FlowUserCookieJar::flow_id.eq(&flow.id)
                                & FlowUserCookieJar::user_id.eq(user_id)
                                & FlowUserCookieJar::jar_name.eq(profile_name),
                        )
                        .delete()
                        .await?;
                }
                Some(current) => write_profile(flow, user_id, profile_name, current).await?,
            }
        }

        Ok(())
    })
    .await?;

    clear_local_directory(local_directory);

    Ok(())
}

pub async fn clear(flow: &Flow) -> laravel::Result<()> {
    deletions::delete_flow_directory(flow, "cookies").await?;
    db::transaction(async |_| {
        Flow::query()
            .filter(Flow::id.eq(&flow.id))
            .increment(Flow::cookie_generation, 1)
            .await?;
        FlowUserCookieJar::query()
            .filter(FlowUserCookieJar::flow_id.eq(&flow.id))
            .delete()
            .await?;

        Ok(())
    })
    .await
}

/// Serializes a flow's jar writers through its row lock; `callback` receives the current generation.
async fn with_locked_generation(
    flow: &Flow,
    callback: impl AsyncFnOnce(i64) -> laravel::Result<()>,
) -> laravel::Result<()> {
    db::transaction(async |_| {
        let generation = Flow::query()
            .filter(Flow::id.eq(&flow.id))
            .lock_for_update()
            .value(Flow::cookie_generation)
            .await?
            .ok_or_else(|| laravel::abort(404))?;

        callback(generation).await
    })
    .await
}

async fn stored_jars(flow: &Flow, user_id: &str) -> laravel::Result<CookieJars> {
    let stored = FlowUserCookieJar::query()
        .filter(FlowUserCookieJar::flow_id.eq(&flow.id) & FlowUserCookieJar::user_id.eq(user_id))
        .order_by(FlowUserCookieJar::jar_name.asc())
        .get()
        .await?;

    let mut jars = CookieJars::new();
    for jar in stored {
        let filename = format!(
            "{}.json",
            profile_name_from_filename(&format!("{}.json", jar.jar_name))?
        );
        jars.insert(filename, serde_json::to_string(&*jar.cookies)?);
    }

    Ok(jars)
}

/// Jars left in the flow's shared directory by older versions belong to the flow owner.
async fn import_legacy_jars(flow: &Flow, user_id: &str) -> laravel::Result<CookieJars> {
    if flow.owner_id != user_id {
        return Ok(CookieJars::new());
    }

    let legacy_directory = paths::absolute_flow_path(flow, false).await?.join("cookies");
    let jars = read_local_jars(&legacy_directory)?;
    if jars.is_empty() {
        return Ok(jars);
    }

    with_locked_generation(flow, async |_| {
        for (filename, cookies) in &jars {
            let profile_name = profile_name_from_filename(filename)?;
            let exists = FlowUserCookieJar::query()
                .filter(
                    FlowUserCookieJar::flow_id.eq(&flow.id)
                        & FlowUserCookieJar::user_id.eq(user_id)
                        & FlowUserCookieJar::jar_name.eq(profile_name),
                )
                .exists()
                .await?;
            if !exists {
                write_profile(flow, user_id, profile_name, cookies).await?;
            }
        }

        Ok(())
    })
    .await?;
    clear_local_directory(&legacy_directory);

    Ok(jars)
}

fn read_local_jars(directory: &Path) -> laravel::Result<CookieJars> {
    let mut jars = CookieJars::new();
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Ok(jars);
    };

    for entry in entries.flatten() {
        let Some(filename) = json_filename(&entry) else {
            continue;
        };
        profile_name_from_filename(&filename)?;
        let contents = std::fs::read(entry.path())
            .map_err(|_| laravel::Error::msg(format!("Unable to read cookie jar {filename}.")))?;
        let decoded: serde_json::Value = serde_json::from_slice(&contents)?;
        if !decoded.is_array() && !decoded.is_object() {
            return Err(laravel::Error::msg(format!(
                "Cookie jar {filename} must contain a JSON array."
            )));
        }
        jars.insert(filename, serde_json::to_string(&assoc::php_roundtrip(decoded))?);
    }

    Ok(jars)
}

/// The name of a regular, non-hidden `*.json` file.
fn json_filename(entry: &std::fs::DirEntry) -> Option<String> {
    let filename = entry.file_name().into_string().ok()?;
    let is_regular = entry.file_type().is_ok_and(|file_type| file_type.is_file());

    (is_regular && !filename.starts_with('.') && filename.ends_with(".json")).then_some(filename)
}

fn profile_name_from_filename(filename: &str) -> laravel::Result<&str> {
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\0')
        || matches!(filename, "." | "..")
        || !filename.to_lowercase().ends_with(".json")
    {
        return Err(laravel::Error::msg("Stored flow cookie profile filename is invalid."));
    }

    let profile_name = filename.get(..filename.len() - 5).unwrap_or_default();
    if profile_name.is_empty() {
        return Err(laravel::Error::msg("Stored flow cookie profile name is invalid."));
    }

    Ok(profile_name)
}

fn clear_local_directory(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        if json_filename(&entry).is_some() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = std::fs::remove_dir(directory);
}

fn ensure_local_directory(directory: &Path) -> laravel::Result<()> {
    if directory.is_dir() {
        return Ok(());
    }

    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o770);
    if builder.create(directory).is_err() && !directory.is_dir() {
        return Err(laravel::Error::msg("Unable to create the flow cookie workspace."));
    }

    Ok(())
}

fn set_private_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
}

async fn write_profile(flow: &Flow, user_id: &str, profile_name: &str, cookies: &str) -> laravel::Result<()> {
    let decoded: serde_json::Value = serde_json::from_str(cookies)?;
    if !decoded.is_array() && !decoded.is_object() {
        return Err(laravel::Error::msg(format!(
            "Cookie profile {profile_name} must contain a JSON array."
        )));
    }

    FlowUserCookieJar::update_or_create(
        FlowUserCookieJar::flow_id.eq(&flow.id)
            & FlowUserCookieJar::user_id.eq(user_id)
            & FlowUserCookieJar::jar_name.eq(profile_name),
        create!(FlowUserCookieJar {
            cookies: SafeEncrypted::new(assoc::php_roundtrip(decoded))?,
            ..
        }),
    )
    .await?;

    Ok(())
}
