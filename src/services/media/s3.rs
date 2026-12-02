use std::time::Duration;

use aws_sdk_s3::Client;
use aws_sdk_s3::config::{Credentials, Region, RequestChecksumCalculation};
use aws_sdk_s3::presigning::PresigningConfig;
use aws_sdk_s3::types::ChecksumMode;
use aws_smithy_http_client::tls::{Provider, rustls_provider::CryptoMode};
use laravel::config::filesystems::{DiskConfig, S3Disk};

use crate::config::filesystems::AppStorage;

/// The checksum a direct upload must carry, base64 encoded.
pub enum UploadChecksum {
    Md5(String),
    Sha256(String),
}

pub struct SignedUpload {
    pub url: String,
    pub headers: Vec<(String, String)>,
}

pub struct ObjectHead {
    pub size: Option<i64>,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub checksum_sha256: Option<String>,
}

/// A bucket disk, with the key prefix of the disk's `root`.
pub struct Bucket {
    config: S3Disk,
    prefix: String,
    client: Client,
}

impl Bucket {
    /// The bucket behind a disk, or `None` when the disk isn't S3-compatible.
    pub async fn open(disk: &str) -> Option<Self> {
        let config = laravel::config();
        let Some(DiskConfig::S3(s3)) = config.filesystems.disks.get(disk) else {
            return None;
        };

        Some(Self {
            config: s3.clone(),
            prefix: config.section::<AppStorage>().prefix(disk).to_owned(),
            client: client(s3).await,
        })
    }

    pub fn bucket(&self) -> &str {
        &self.config.bucket
    }

    pub fn key(&self, storage_path: &str) -> String {
        if self.prefix.is_empty() {
            storage_path.to_owned()
        } else {
            format!("{}/{storage_path}", self.prefix)
        }
    }

    /// A presigned `PUT` of the object, with the content type and checksum the browser must send.
    pub async fn presign_upload(
        &self,
        storage_path: &str,
        expires_in: Duration,
        content_type: &str,
        checksum: &UploadChecksum,
    ) -> laravel::Result<SignedUpload> {
        let config =
            PresigningConfig::expires_in(expires_in).map_err(|error| laravel::Error::msg(error.to_string()))?;
        let request = self
            .client
            .put_object()
            .bucket(&self.config.bucket)
            .key(self.key(storage_path))
            .content_type(content_type);
        let request = match checksum {
            UploadChecksum::Md5(md5) => request.content_md5(md5),
            UploadChecksum::Sha256(sha256) => request.checksum_sha256(sha256),
        };
        let signed = request
            .presigned(config)
            .await
            .map_err(|error| laravel::Error::msg(error.to_string()))?;

        Ok(SignedUpload {
            url: signed.uri().to_owned(),
            headers: signed
                .headers()
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect(),
        })
    }

    pub async fn head(&self, storage_path: &str, with_checksum: bool) -> laravel::Result<ObjectHead> {
        let mut request = self
            .client
            .head_object()
            .bucket(&self.config.bucket)
            .key(self.key(storage_path));
        if with_checksum {
            request = request.checksum_mode(ChecksumMode::Enabled);
        }
        let output = request
            .send()
            .await
            .map_err(|error| laravel::Error::msg(error.to_string()))?;

        Ok(ObjectHead {
            size: output.content_length(),
            content_type: output.content_type().map(str::to_owned),
            etag: output.e_tag().map(str::to_owned),
            checksum_sha256: output.checksum_sha256().map(str::to_owned),
        })
    }
}

async fn client(disk: &S3Disk) -> Client {
    let mut config = aws_config::defaults(aws_config::BehaviorVersion::latest())
        .http_client(
            aws_smithy_http_client::Builder::new()
                .tls_provider(Provider::Rustls(CryptoMode::Ring))
                .build_https(),
        )
        .region(Region::new(disk.region.clone()));
    if let Some(credentials) = &disk.credentials {
        config = config.credentials_provider(Credentials::new(
            &credentials.access_key,
            &credentials.secret_key,
            credentials.session_token.clone(),
            None,
            "storage-config",
        ));
    }
    let config = config.load().await;
    let mut config = aws_sdk_s3::config::Builder::from(&config)
        .force_path_style(disk.path_style)
        .request_checksum_calculation(RequestChecksumCalculation::WhenRequired);
    if let Some(endpoint) = &disk.endpoint {
        config = config.endpoint_url(endpoint);
    }

    Client::from_conf(config.build())
}
