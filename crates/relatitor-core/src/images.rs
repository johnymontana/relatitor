//! Opt-in HTTPS previews for image links (#99, ADR-0029).
//!
//! Granting a new database access invalidates the previous grant. No parsing,
//! cache read, DNS lookup or connection occurs without a current grant.
//! The UI submits one request per visible URL to background workers.

mod disk;
#[cfg(test)]
mod tests;

use std::io::{self, Cursor};
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use reqwest::{Client, Url, redirect::Policy};
use sha2::{Digest, Sha256};

use crate::result::{LinkKind, as_link};
use crate::settings::StoreIdentity;

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const TIMEOUT: Duration = Duration::from_secs(8);

/// Per-window controller. The generation separates pending work from the
/// next database, a revoked permission or a cleared cache.
#[derive(Clone)]
pub struct ImageCache {
    disk: Arc<Mutex<disk::Cache>>,
    generation: Arc<AtomicU64>,
    #[cfg(test)]
    test_root: Option<reqwest::Certificate>,
}

impl ImageCache {
    pub fn new(settings_root: &Path) -> Self {
        Self {
            disk: Arc::new(Mutex::new(disk::Cache::new(settings_root, MAX_CACHE_BYTES))),
            generation: Arc::default(),
            #[cfg(test)]
            test_root: None,
        }
    }

    /// Revoke old loads immediately, even if the next database also opted in.
    pub fn revoke(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn permission(&self, database: &StoreIdentity, enabled: bool) -> Option<Permission> {
        self.revoke();
        enabled.then(|| Permission {
            cache: self.clone(),
            database: database.key(),
            generation: self.generation.load(Ordering::SeqCst),
        })
    }

    /// Run on a worker. No pending response can put its file back.
    pub fn clear(&self) -> io::Result<()> {
        self.revoke();
        self.disk
            .lock()
            .map_err(|_| io::Error::other("Image cache unavailable"))?
            .clear()
    }
}

#[derive(Clone)]
pub struct Permission {
    cache: ImageCache,
    database: String,
    generation: u64,
}

impl Permission {
    pub fn current(&self) -> bool {
        self.cache.generation.load(Ordering::SeqCst) == self.generation
    }

    /// A raster decoded on the worker. An unsupported, unavailable, oversized
    /// or corrupt response leaves the original link visible. Raw URLs and
    /// request errors must never reach settings, filenames or diagnostics.
    pub fn load(&self, target: &str, large: bool) -> Option<RgbaImage> {
        if !self.current() {
            return None;
        }
        let url = address(target)?;
        let digest = Sha256::new()
            .chain_update(&self.database)
            .chain_update([0])
            .chain_update(url.as_str())
            .finalize();
        let mut name = String::with_capacity(69);
        for byte in digest {
            use std::fmt::Write;
            write!(name, "{byte:02x}").ok()?;
        }
        name.push_str(".rimg");
        let stored = self.cache.disk.lock().ok()?.read(&name);
        if let Some(bytes) = stored
            && let Some(raster) = decode(&bytes, large)
        {
            return self.current().then_some(raster);
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        let bytes = runtime.block_on(async {
            tokio::time::timeout(TIMEOUT, self.fetch(url))
                .await
                .ok()
                .flatten()
        });
        // A stalled system DNS resolver must not extend the HTTP deadline.
        runtime.shutdown_background();
        let bytes = bytes?;
        let raster = decode(&bytes, large)?;
        let mut disk = self.cache.disk.lock().ok()?;
        if !self.current() {
            return None;
        }
        // A read-only or full cache is no reason to lose the current preview.
        let _ = disk.write(&name, &bytes);
        Some(raster)
    }

    async fn fetch(&self, url: Url) -> Option<Vec<u8>> {
        if !self.current() {
            return None;
        }
        let host = url.host_str()?.trim_matches(['[', ']']);
        let port = url.port_or_known_default()?;
        let addresses: Vec<SocketAddr> =
            tokio::net::lookup_host((host, port)).await.ok()?.collect();
        if addresses.is_empty() {
            return None;
        }
        let client = Client::builder()
            .https_only(true)
            .redirect(Policy::none())
            .no_proxy()
            .referer(false)
            .timeout(TIMEOUT);
        // Test certificates and loopback are only available in the local TLS test.
        #[cfg(test)]
        let client = if let Some(cert) = &self.cache.test_root {
            if !addresses.iter().all(|addr| addr.ip().is_loopback()) {
                return None;
            }
            client.add_root_certificate(cert.clone())
        } else {
            client
        };
        #[cfg(test)]
        let test_server = self.cache.test_root.is_some();
        #[cfg(not(test))]
        let test_server = false;
        if !test_server && !addresses.iter().all(|addr| public(addr.ip())) {
            return None;
        }
        // Pin the addresses just checked, including any alternate addresses.
        let client = client.resolve_to_addrs(host, &addresses).build().ok()?;
        if !self.current() {
            return None;
        }
        let mut response = client.get(url).send().await.ok()?;
        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|n| n > MAX_BYTES as u64)
        {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if !self.current() || chunk.len() > MAX_BYTES - bytes.len() {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        Some(bytes)
    }
}

fn address(text: &str) -> Option<Url> {
    if as_link(text)?.kind != LinkKind::Image {
        return None;
    }
    let mut url = Url::parse(text).ok()?;
    let (_, ext) = url.path().rsplit_once('.')?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || !["png", "jpg", "jpeg", "webp", "gif"]
            .iter()
            .any(|fmt| ext.eq_ignore_ascii_case(fmt))
    {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

// Images embedded in a third-party graph cannot target local services.
fn public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            a != 0
                && a < 224
                && !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 198 && (18..=19).contains(&b))
                && !(a == 192 && b == 0 && c == 0)
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && a != 0x2002
                && !(a == 0x2001 && (b == 0xdb8 || b < 0x200))
        }
    }
}

fn decode(bytes: &[u8], large: bool) -> Option<RgbaImage> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format()?,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let raster = reader.decode().ok()?;
    let size = if large { 1024 } else { 96 };
    Some(if raster.width() > size || raster.height() > size {
        raster.thumbnail(size, size).into_rgba8()
    } else {
        raster.into_rgba8()
    })
}
