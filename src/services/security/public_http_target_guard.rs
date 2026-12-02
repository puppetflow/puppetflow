use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use indexmap::IndexSet;
use laravel::http::client::reqwest::{ClientBuilder, Url, redirect};

#[derive(Debug, thiserror::Error)]
pub enum InvalidTarget {
    #[error("Target URL is invalid.")]
    Invalid,
    #[error("Target URL must use HTTPS.")]
    NotHttps,
    #[error("Target URL must not contain credentials.")]
    Credentials,
    #[error("Target URL hostname is invalid.")]
    Hostname,
    #[error("Target URL must resolve only to public IP addresses.")]
    NotPublic,
}

/// A checked target whose connections must go to the addresses that were checked, without proxy
/// or redirects, so the host can't be re-resolved to an internal address.
#[derive(Clone, Debug)]
pub struct PinnedTarget {
    host: String,
    addresses: Vec<SocketAddr>,
    is_ip: bool,
}

impl PinnedTarget {
    pub fn configure(&self, transport: ClientBuilder) -> ClientBuilder {
        let transport = transport.redirect(redirect::Policy::none()).no_proxy();
        if self.is_ip {
            return transport;
        }

        transport.resolve_to_addrs(&self.host, &self.addresses)
    }

    pub fn addresses(&self) -> &[SocketAddr] {
        &self.addresses
    }
}

pub async fn request_options(
    url: &str,
    allow_private_addresses: bool,
    allow_http: bool,
) -> Result<PinnedTarget, InvalidTarget> {
    let parsed = Url::parse(url).map_err(|_| {
        if url.contains("://") {
            InvalidTarget::Invalid
        } else {
            InvalidTarget::NotHttps
        }
    })?;

    let scheme = parsed.scheme().to_lowercase();
    let host = parsed
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_lowercase();
    if (scheme != "https" && !(allow_http && scheme == "http")) || host.is_empty() {
        return Err(InvalidTarget::NotHttps);
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(InvalidTarget::Credentials);
    }
    let ip = host.parse::<IpAddr>().ok();
    if ip.is_none()
        && !host
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-'))
    {
        return Err(InvalidTarget::Hostname);
    }

    let port = parsed.port().unwrap_or(if scheme == "http" { 80 } else { 443 });
    let addresses = match ip {
        Some(ip) => vec![ip],
        None => resolve(&host, port).await,
    };
    if addresses.is_empty() || (!allow_private_addresses && !addresses.iter().all(|address| is_public(*address))) {
        return Err(InvalidTarget::NotPublic);
    }

    Ok(PinnedTarget {
        addresses: addresses
            .into_iter()
            .map(|address| SocketAddr::new(address, port))
            .collect(),
        host,
        is_ip: ip.is_some(),
    })
}

async fn resolve(host: &str, port: u16) -> Vec<IpAddr> {
    let Ok(addresses) = tokio::net::lookup_host((host, port)).await else {
        return Vec::new();
    };

    addresses
        .map(|address| address.ip())
        .collect::<IndexSet<_>>()
        .into_iter()
        .collect()
}

fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => {
            if is_private_or_reserved_v6(address) {
                return false;
            }
            let octets = address.octets();

            !octets.starts_with(&[0x00, 0x64, 0xff, 0x9b])
                && !octets.starts_with(&[0x20, 0x01, 0x00, 0x00])
                && !octets.starts_with(&[0x20, 0x02])
        }
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();

    !(first == 10
        || (first == 172 && (16..=31).contains(&second))
        || (first == 192 && second == 168)
        || first == 0
        || first == 127
        || (first == 169 && second == 254)
        || first >= 240)
}

fn is_private_or_reserved_v6(address: Ipv6Addr) -> bool {
    let segments = address.segments();

    address.is_loopback()
        || address.is_unspecified()
        || address.to_ipv4_mapped().is_some()
        || (segments[0] & 0xffc0) == 0xfe80
        || (segments[0] & 0xfe00) == 0xfc00
}
