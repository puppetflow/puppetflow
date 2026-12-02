use laravel::config::filesystems::{Filesystems, LocalDisk, S3Disk};
use laravel::config::{self, Env, Section};

pub const LOCAL_DISK: &str = "puppetflow-local";
pub const S3_DISK: &str = "puppetflow-s3";
pub const R2_DISK: &str = "puppetflow-r2";
pub const WORKSPACE_DISK: &str = "run-artifacts-workspace";

#[config::section]
fn filesystems(env: &Env) -> Filesystems {
    let mut filesystems = Filesystems::from_env(env);
    let execution_dir = env
        .get::<String>("FLOW_EXECUTION_DIR")
        .unwrap_or_else(|| "data/execution".to_owned());
    let local_root = env
        .get::<String>("APP_STORAGE_LOCAL_ROOT")
        .unwrap_or_else(|| "data/storage".to_owned());

    filesystems
        .add_disk(WORKSPACE_DISK, LocalDisk::new(execution_dir))
        .add_disk(LOCAL_DISK, LocalDisk::new(local_root))
        .add_disk(S3_DISK, S3Disk::from_env(env))
        .add_disk(R2_DISK, r2_disk(env));

    filesystems
}

fn r2_disk(env: &Env) -> S3Disk {
    let mut disk = S3Disk::new(
        env.get::<String>("R2_BUCKET").unwrap_or_default(),
        env.get::<String>("R2_REGION").unwrap_or_else(|| "auto".to_owned()),
    );
    disk.endpoint = env.get("R2_ENDPOINT");
    disk.public_url = env.get("R2_URL");
    disk.path_style = env.get("R2_USE_PATH_STYLE_ENDPOINT").unwrap_or(false);
    if let (Some(access_key), Some(secret_key)) = (
        env.get::<String>("R2_ACCESS_KEY_ID"),
        env.get::<String>("R2_SECRET_ACCESS_KEY"),
    ) {
        disk = disk.credentials(access_key, secret_key);
        if let Some(credentials) = disk.credentials.as_mut() {
            credentials.session_token = env.get("R2_SESSION_TOKEN");
        }
    }

    disk
}

/// Where uploads and run artifacts are kept, and the key prefix of each bucket disk.
#[derive(Debug, Clone, Section)]
pub struct AppStorage {
    #[env("APP_STORAGE_DISK", default = "puppetflow-local")]
    pub disk: String,
    #[env("APP_STORAGE_S3_PREFIX", default = "")]
    pub s3_prefix: String,
    #[env("APP_STORAGE_R2_PREFIX", default = "")]
    pub r2_prefix: String,
}

impl AppStorage {
    /// The prefix that every key of the disk starts with, without a trailing slash.
    pub fn prefix(&self, disk: &str) -> &str {
        let prefix = match disk {
            S3_DISK => &self.s3_prefix,
            R2_DISK => &self.r2_prefix,
            _ => "",
        };

        prefix.trim_matches('/')
    }
}
