use laravel::config::filesystems::DiskConfig;

use crate::config::filesystems::{AppStorage, R2_DISK};

pub const PROXY: &str = "proxy";
pub const PRESIGNED: &str = "presigned";
pub const CHECKSUM_MD5: &str = "md5";
pub const CHECKSUM_SHA256: &str = "sha256";

/// How browsers upload media: through the application, or straight to the bucket with a
/// presigned URL.
pub fn current() -> &'static str {
    let config = laravel::config();

    match config.filesystems.disks.get(&disk()) {
        Some(DiskConfig::S3(_)) => PRESIGNED,
        _ => PROXY,
    }
}

pub fn checksum_algorithm() -> &'static str {
    if disk() == R2_DISK {
        CHECKSUM_MD5
    } else {
        CHECKSUM_SHA256
    }
}

fn disk() -> String {
    laravel::config().section::<AppStorage>().disk.clone()
}
