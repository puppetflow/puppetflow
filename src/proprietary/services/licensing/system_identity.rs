// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::BTreeMap;
use std::process::Command;

use laravel::cache;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const CACHE_KEY: &str = "license.system_identity";

/// The machine identity reported to the license server, with the hardware and network ids hashed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SystemIdentity {
    pub system_name: String,
    pub system_id: Option<String>,
    pub network_id: Option<String>,
}

pub async fn get() -> laravel::Result<SystemIdentity> {
    cache::remember(CACHE_KEY, 3600.seconds(), async || {
        Ok(tokio::task::spawn_blocking(|| SystemIdentity {
            system_name: system_name().to_owned(),
            system_id: system_id(),
            network_id: network_id(),
        })
        .await?)
    })
    .await
}

pub fn system_name() -> &'static str {
    if is_docker() {
        return "docker";
    }

    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "unknown"
    }
}

pub fn system_id() -> Option<String> {
    let uuid = match system_name() {
        "docker" => docker_container_id(),
        "darwin" => exec("ioreg -rd1 -c IOPlatformExpertDevice | grep IOPlatformUUID | awk '{print $3}' | tr -d '\"'"),
        "linux" => linux_uuid(),
        "windows" => windows_uuid(),
        _ => None,
    }?;
    let uuid = uuid.trim().to_lowercase();

    (!uuid.is_empty()).then(|| sha256(&uuid))
}

pub fn network_id() -> Option<String> {
    let interfaces = network_interfaces();
    if interfaces.is_empty() {
        return None;
    }

    let parts: Vec<String> = interfaces.iter().map(|(name, mac)| format!("{name}{mac}")).collect();

    Some(sha256(&parts.join(";")))
}

fn sha256(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn is_docker() -> bool {
    std::path::Path::new("/.dockerenv").exists()
        || std::fs::read_to_string("/proc/1/cgroup").is_ok_and(|cgroup| cgroup.contains("docker"))
}

fn docker_container_id() -> Option<String> {
    if let Ok(mountinfo) = std::fs::read_to_string("/proc/self/mountinfo")
        && let Some((_, rest)) = mountinfo.split_once("/docker/containers/")
    {
        let id = rest.split('/').next().unwrap_or_default();
        if !id.is_empty() {
            return Some(format!("mountinfo:{id}"));
        }
    }

    if let Ok(cgroup) = std::fs::read_to_string("/proc/self/cgroup") {
        for line in cgroup.split('\n').filter(|line| line.contains("docker")) {
            let line = line.trim();
            let id = line.rsplit('/').next().unwrap_or(line);
            if !id.is_empty() {
                return Some(format!("cgroup:{id}"));
            }
        }
    }

    let hostname = hostname::get().ok()?.to_string_lossy().into_owned();

    (!hostname.is_empty()).then(|| format!("hostname:{hostname}"))
}

fn linux_uuid() -> Option<String> {
    if let Some(uuid) = exec("lsblk -no UUID $(df / | tail -1 | awk '{print $1}') 2>/dev/null") {
        return Some(uuid);
    }

    ["/etc/machine-id", "/var/lib/dbus/machine-id"].iter().find_map(|path| {
        let machine_id = std::fs::read_to_string(path).ok()?;
        let machine_id = machine_id.trim();

        (!machine_id.is_empty()).then(|| machine_id.to_owned())
    })
}

fn windows_uuid() -> Option<String> {
    let output = exec("wmic csproduct get uuid")?;

    output
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .nth(1)
        .map(str::to_owned)
}

/// Interface name => MAC address, sorted by name.
fn network_interfaces() -> BTreeMap<String, String> {
    if cfg!(target_os = "windows") {
        windows_interfaces()
    } else if cfg!(target_os = "macos") {
        ifconfig_interfaces()
    } else {
        sysfs_interfaces()
    }
}

fn sysfs_interfaces() -> BTreeMap<String, String> {
    let Ok(entries) = std::fs::read_dir("/sys/class/net") else {
        return BTreeMap::new();
    };

    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "lo" {
                return None;
            }
            let mac = std::fs::read_to_string(entry.path().join("address")).unwrap_or_default();
            let mac = mac.trim();

            (!mac.is_empty() && mac != "00:00:00:00:00:00").then(|| (name, mac.to_lowercase()))
        })
        .collect()
}

fn ifconfig_interfaces() -> BTreeMap<String, String> {
    let Some(output) = exec("ifconfig -a") else {
        return BTreeMap::new();
    };
    let mut interfaces = BTreeMap::new();
    let mut current: Option<String> = None;

    for line in output.split('\n') {
        if let Some(name) = interface_header(line) {
            current = Some(name.to_owned());
            continue;
        }
        if let Some(current) = current.as_deref().filter(|current| *current != "lo0")
            && let Some(mac) = ether_address(line)
        {
            interfaces.insert(current.to_owned(), mac.to_lowercase());
        }
    }

    interfaces
}

fn interface_header(line: &str) -> Option<&str> {
    let (name, _) = line.split_once(':')?;

    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric())).then_some(name)
}

fn ether_address(line: &str) -> Option<&str> {
    let lowercase = line.to_ascii_lowercase();
    let index = lowercase.find("ether")?;
    let rest = &line[index + "ether".len()..];
    let trimmed = rest.trim_start();
    if trimmed.len() == rest.len() {
        return None;
    }
    let candidate = trimmed.get(..17)?;

    candidate
        .chars()
        .all(|c| c.is_ascii_hexdigit() || c == ':')
        .then_some(candidate)
}

fn windows_interfaces() -> BTreeMap<String, String> {
    let Some(output) = exec("getmac /v /fo csv /nh") else {
        return BTreeMap::new();
    };

    output
        .trim()
        .split('\n')
        .filter_map(|line| {
            let columns: Vec<String> = line
                .split(',')
                .map(|column| column.trim().trim_matches('"').to_owned())
                .collect();
            let name = columns.first()?.trim().to_owned();
            let mac = columns.get(2)?.trim().replace('-', ":").to_lowercase();
            let valid = mac.len() == 17 && mac.chars().all(|c| c.is_ascii_hexdigit() || c == ':');

            (!name.is_empty() && valid).then_some((name, mac))
        })
        .collect()
}

fn exec(command: &str) -> Option<String> {
    let output = if cfg!(target_os = "windows") {
        Command::new("cmd").args(["/C", command]).output()
    } else {
        Command::new("sh").args(["-c", command]).output()
    }
    .ok()?;
    let output = String::from_utf8_lossy(&output.stdout).trim().to_owned();

    (!output.is_empty()).then_some(output)
}
