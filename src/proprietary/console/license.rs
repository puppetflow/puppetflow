// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::time::Instant;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use laravel::cache;
use laravel::config::Section;
use laravel::console::{Console, command, escape_markup};
use laravel::prelude::*;
use serde_json::Value;

use crate::config::license::License;
use crate::proprietary::dto::licensing::LicenseTokenPayload;
use crate::proprietary::services::licensing::manager::{self, LicenseStatus};
use crate::proprietary::services::licensing::{checksum, file_store, importer};

/// The license an orchestrator provides as the base64 encoding of its file.
#[derive(Debug, Clone, Section)]
pub struct EnvironmentLicense {
    #[env("LICENSE_MANAGED")]
    pub encoded: Option<String>,
}

/// Activate this instance against the license server using the imported license file
#[command("license:activate")]
pub async fn activate(console: &mut Console) -> laravel::Result<u8> {
    match manager::activate().await {
        Ok(payload) => {
            console.info("License activated.");
            plan_and_expiry(console, &payload);

            Ok(0)
        }
        Err(error) => {
            console.error(error.to_string());
            console.line("Import a license file first with license:import-file.");

            Ok(1)
        }
    }
}

/// Import and activate the license provided through the environment
#[command("license:bootstrap-env")]
pub async fn bootstrap_environment(
    environment: Section<EnvironmentLicense>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(encoded) = environment
        .encoded
        .as_deref()
        .map(str::trim)
        .filter(|encoded| !encoded.is_empty())
    else {
        return Ok(0);
    };

    let Some(content) = STANDARD
        .decode(encoded)
        .ok()
        .filter(|content| !content.trim_ascii().is_empty())
    else {
        console.error("LICENSE_MANAGED must contain the valid base64 encoding of a license file.");

        return Ok(1);
    };

    let mut kept_stored = false;
    let bootstrapped = async {
        cache::lock("license:bootstrap-env", 300.seconds())?
            .block(120.seconds())
            .get(async || bootstrap(&content, &mut kept_stored).await)
            .await
    }
    .await;
    if kept_stored {
        console.info("Stored license is newer than the environment license; keeping stored license.");
    }
    match bootstrapped {
        Ok(None) => {
            console.info("Environment license is already imported and active.");

            Ok(0)
        }
        Ok(Some(payload)) => {
            console.info("License activated.");
            plan_and_expiry(console, &payload);

            Ok(0)
        }
        Err(error) => {
            console.error(format!("Unable to bootstrap the environment license: {error}"));

            Ok(1)
        }
    }
}

/// Imports the environment license unless it is already stored and active, then activates it.
/// `None` when it was already active.
async fn bootstrap(content: &[u8], kept_stored: &mut bool) -> laravel::Result<Option<LicenseTokenPayload>> {
    let stored = file_store::get().await?;
    let same_license = stored
        .as_deref()
        .is_some_and(|stored| stored.as_bytes().trim_ascii() == content.trim_ascii());
    if same_license && manager::applicable_feature_flags().await?.is_some() {
        return Ok(None);
    }

    if stored.is_none() {
        importer::import(content).await?;
    } else if !same_license {
        *kept_stored = importer::deploy(&String::from_utf8_lossy(content)).await?.is_none();
    }

    Ok(Some(manager::activate().await?))
}

/// Import a signed license file and activate this instance
#[command("license:import-file")]
pub async fn import_file(
    /// License file to import
    path: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    if !std::path::Path::new(&path).is_file() {
        console.error(format!("No license file found at {path}."));

        return Ok(1);
    }

    let imported = async {
        importer::import(&std::fs::read(&path).unwrap_or_default()).await?;
        manager::activate().await
    }
    .await;
    match imported {
        Ok(payload) => {
            console.info(format!("License imported from {path} and activated."));
            plan_and_expiry(console, &payload);

            Ok(0)
        }
        Err(error) => {
            console.error(error.to_string());

            Ok(1)
        }
    }
}

/// Refresh the signed license entitlements
#[command("license:ping")]
pub async fn ping(
    /// Ping even when the cached token is still fresh
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    if !force && !manager::should_ping().await? {
        console.line("License token is still fresh.");

        return Ok(0);
    }

    let payload = match manager::ping().await {
        Ok(payload) => payload,
        Err(error) => {
            console.error(error.to_string());

            return Ok(1);
        }
    };

    // The ping locks the instance and removes the license when the static file checksum check
    // fails on the fresh token.
    if let Some(lock) = manager::static_file_checksum_lock().await?
        && manager::payload().await?.is_none()
    {
        console.error(
            lock.get("message")
                .and_then(Value::as_str)
                .unwrap_or("The application files failed the integrity check."),
        );

        return Ok(1);
    }

    console.info("License refreshed.");
    console.line(format!(
        "Next check at: {}",
        payload.next_check_at.as_deref().unwrap_or("unknown")
    ));

    Ok(0)
}

/// Compute the static file checksum (SFC) of this release
#[command("license:sfc")]
pub async fn static_file_checksum(
    /// Write the checksum to a file instead of stdout
    #[arg(short, long)]
    output: Option<String>,
    /// Print only the checksum, for piping or scripting
    #[arg(short, long)]
    raw: bool,
    license: Section<License>,
    console: &mut Console,
) -> laravel::Result<()> {
    let started_at = Instant::now();
    let checksum = checksum::compute().await?;
    let duration_ms = started_at.elapsed().as_millis();
    let version = license
        .app_version
        .clone()
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());

    if raw {
        console.line(&checksum);

        return Ok(());
    }

    let file_count = checksum::file_count().await?;
    console.new_line();
    console.markup("  <options=bold>Static file checksum</>");
    console.new_line();
    two_column_detail(
        console,
        "Version",
        &format!("<options=bold>{}</>", escape_markup(&version)),
        version.chars().count(),
    );
    let files = thousands(file_count);
    two_column_detail(console, "Files hashed", &files, files.len());
    let duration = format!("{duration_ms} ms");
    two_column_detail(console, "Duration", &duration, duration.len());
    two_column_detail(
        console,
        "Checksum (SFC)",
        &format!("<options=bold;fg=green>{checksum}</>"),
        checksum.len(),
    );
    console.new_line();

    match output.filter(|output| !output.is_empty()) {
        Some(output) => {
            std::fs::write(&output, &checksum)?;
            console.info(format!("Checksum written to {output}"));
        }
        None => console.info(format!(
            "Checksum computed for version {version}. Use --output to write it to a file, or --raw for scripting."
        )),
    }

    Ok(())
}

/// Display the current cached license status
#[command("license:status")]
pub async fn status(console: &mut Console) -> laravel::Result<u8> {
    let unknown = || "unknown".to_owned();
    let (active, status, plan, expires_at, grace_expires_at, next_check_at) = match manager::status().await? {
        LicenseStatus::Inactive { active, status, .. } => (active, status, unknown(), unknown(), unknown(), unknown()),
        LicenseStatus::Token {
            active,
            status,
            plan,
            expires_at,
            grace_expires_at,
            next_check_at,
            ..
        } => (
            active,
            status,
            plan,
            expires_at.unwrap_or_else(unknown),
            grace_expires_at.unwrap_or_else(unknown),
            next_check_at.unwrap_or_else(unknown),
        ),
    };

    console.line(format!("Active: {}", if active { "yes" } else { "no" }));
    console.line(format!("Status: {status}"));
    console.line(format!("Plan: {plan}"));
    console.line(format!("Expires at: {expires_at}"));
    console.line(format!("Grace expires at: {grace_expires_at}"));
    console.line(format!("Next check at: {next_check_at}"));

    Ok(u8::from(!active))
}

fn plan_and_expiry(console: &mut Console, payload: &LicenseTokenPayload) {
    console.line(format!("Plan: {}", payload.plan.as_deref().unwrap_or("unknown")));
    console.line(format!(
        "Expires at: {}",
        payload.expires_at.as_deref().unwrap_or("unknown")
    ));
}

/// A label and its value on one line, joined by a dotted leader that spans the terminal.
fn two_column_detail(console: &mut Console, label: &str, value: &str, value_width: usize) {
    let width = usize::from(::console::Term::stdout().size().1)
        .min(150)
        .saturating_sub(4);
    let dots = width.saturating_sub(label.chars().count() + value_width + 2);
    console.markup(format!(
        "  <fg=gray>{label}</> <fg=gray>{}</> {value}",
        ".".repeat(dots)
    ));
}

fn thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }

    grouped
}
