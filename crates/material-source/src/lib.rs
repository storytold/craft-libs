//! A read-only ambientCG v3 material catalog client.
//!
//! <https://docs.ambientcg.com/api/v3/assets/> describes the catalog, and
//! <https://docs.ambientcg.com/license/> licenses its materials and preview images under CC0.
//! Apps decide when to contact the service, how to display its credit and where to install assets.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::sync::atomic::{AtomicBool, Ordering};

use craft_http_url::Url;
use serde::Deserialize;

#[cfg(feature = "net")]
mod net;
#[cfg(feature = "net")]
pub use net::Https;

const API: &str = "ambientcg.com";
const PREVIEWS: &str = "acg-media.struffelproductions.com";
const DOWNLOADS: &str = "acg-download.struffelproductions.com";
const MAX_CATALOG: usize = 2 << 20;
const MAX_PREVIEW: usize = 2 << 20;
pub const MAX_DOWNLOAD: usize = 128 << 20;
const PAGE: usize = 24;
const MAX_REDIRECTS: usize = 3;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("Material source request cancelled")]
    Cancelled,
    #[error("Material source URL is outside the allowed HTTPS endpoints")]
    Destination,
    #[error("Material source response exceeded its size limit")]
    Limit,
    #[error("Material source response is invalid")]
    Invalid,
    #[error("Material source request failed with HTTP {0}")]
    Status(u16),
    #[error("Could not contact the material source")]
    Network,
}

/// One fully bounded GET, with redirects disabled. The client validates each redirect before
/// making the next request. A custom transport must honor the explicit byte and cancel limits.
///
/// Once `cancel` is set, [`Client`] returns [`Error::Cancelled`] when the current `get` returns,
/// even if that `get` failed for another reason. Setting the flag does not interrupt a blocked
/// wait or read: the call ends when the data arrives or the transport's own timeout passes. The
/// `Https` transport gives each request 120 seconds in total, and 15 of them to connect.
pub trait Transport {
    fn get(&self, url: &str, max: usize, cancel: &AtomicBool) -> Result<Response, Error>;
}

pub struct Response {
    pub status: u16,
    pub location: Option<String>,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    OneK,
    TwoK,
    FourK,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Jpeg,
    Png,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    resolution: Resolution,
    encoding: Encoding,
    size: usize,
    url: Url,
}

impl Download {
    pub fn resolution(&self) -> Resolution {
        self.resolution
    }
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }
    pub fn size(&self) -> usize {
        self.size
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Material {
    id: String,
    title: String,
    preview: Option<Url>,
    downloads: Vec<Download>,
}

impl Material {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn credit_url(&self) -> String {
        format!("https://{API}/a/{}", self.id)
    }
    pub fn downloads(&self) -> &[Download] {
        &self.downloads
    }
    pub fn has_preview(&self) -> bool {
        self.preview.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub materials: Vec<Material>,
    pub next_offset: Option<usize>,
}

#[derive(Clone, Copy)]
enum Purpose {
    Catalog,
    Preview,
    Download,
}

fn allowed(url: &Url, purpose: Purpose) -> bool {
    if !url.tls || url.port != 443 {
        return false;
    }
    let path = url.path.split('?').next().unwrap_or_default();
    match purpose {
        Purpose::Catalog => url.host == API && path == "/api/v3/assets",
        Purpose::Preview => url.host == PREVIEWS && path.starts_with("/file/ambientCG-Web/media/thumbnail/"),
        Purpose::Download => (url.host == API && path == "/get") || (url.host == DOWNLOADS && path.starts_with("/file/ambientCG-Web/download/")),
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), Error> {
    if cancel.load(Ordering::Relaxed) { Err(Error::Cancelled) } else { Ok(()) }
}

pub struct Client<T> {
    transport: T,
}

impl<T: Transport> Client<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }

    fn fetch(&self, mut url: Url, purpose: Purpose, max: usize, cancel: &AtomicBool) -> Result<Vec<u8>, Error> {
        for step in 0..=MAX_REDIRECTS {
            check_cancel(cancel)?;
            if !allowed(&url, purpose) {
                return Err(Error::Destination);
            }
            let address = format!("https://{}{}", url.host, url.path);
            let result = self.transport.get(&address, max, cancel);
            check_cancel(cancel)?;
            let response = result?;
            if response.data.len() > max {
                return Err(Error::Limit);
            }
            match response.status {
                200 => return Ok(response.data),
                301 | 302 | 303 | 307 | 308 if step < MAX_REDIRECTS => {
                    url = url.join(response.location.as_deref().ok_or(Error::Invalid)?).map_err(|_| Error::Destination)?;
                }
                status => return Err(Error::Status(status)),
            }
        }
        Err(Error::Destination)
    }

    /// The search text is used only as a query parameter. Each page is independently bounded.
    pub fn search(&self, query: &str, offset: usize, cancel: &AtomicBool) -> Result<Page, Error> {
        if query.len() > 512 || offset > 100_000 {
            return Err(Error::Limit);
        }
        let params = form_urlencoded::Serializer::new(String::new())
            .append_pair("type", "material")
            .append_pair("q", query)
            .append_pair("sort", "popular")
            .append_pair("limit", &PAGE.to_string())
            .append_pair("offset", &offset.to_string())
            .append_pair("include", "title,type,thumbnails,downloads")
            .finish();
        let url = Url::parse(&format!("https://{API}/api/v3/assets?{params}")).map_err(|_| Error::Invalid)?;
        let data = self.fetch(url, Purpose::Catalog, MAX_CATALOG, cancel)?;
        catalog(&data, offset)
    }

    /// Resolve an exact asset ID for automation clients that do not hold a search result.
    pub fn lookup(&self, id: &str, cancel: &AtomicBool) -> Result<Material, Error> {
        if !valid_id(id) {
            return Err(Error::Invalid);
        }
        let url = Url::parse(&format!("https://{API}/api/v3/assets?type=material&id={id}&limit=1&include=title,type,thumbnails,downloads"))
            .map_err(|_| Error::Invalid)?;
        let data = self.fetch(url, Purpose::Catalog, MAX_CATALOG, cancel)?;
        catalog(&data, 0)?.materials.into_iter().find(|material| material.id == id).ok_or(Error::Invalid)
    }

    pub fn preview(&self, material: &Material, cancel: &AtomicBool) -> Result<Option<Vec<u8>>, Error> {
        material.preview.as_ref().map(|url| self.fetch(url.clone(), Purpose::Preview, MAX_PREVIEW, cancel)).transpose()
    }

    /// Download a selected archive. The advertised size is checked before and after the GET.
    /// The archive is returned to the caller's existing image/material ZIP importer.
    pub fn download(&self, selected: &Download, cancel: &AtomicBool) -> Result<Vec<u8>, Error> {
        if selected.size == 0 || selected.size > MAX_DOWNLOAD {
            return Err(Error::Limit);
        }
        let data = self.fetch(selected.url.clone(), Purpose::Download, selected.size, cancel)?;
        if data.len() != selected.size || !data.starts_with(b"PK\x03\x04") {
            return Err(Error::Invalid);
        }
        Ok(data)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    total_results: usize,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: String,
    title: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    thumbnails: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    downloads: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    attributes: String,
    extension: String,
    url: String,
    size: usize,
}

fn variant(attributes: &str) -> Option<(Resolution, Encoding)> {
    let (size, encoding) = attributes.split_once('-')?;
    let resolution = match size {
        "1K" => Resolution::OneK,
        "2K" => Resolution::TwoK,
        "4K" => Resolution::FourK,
        _ => return None,
    };
    let encoding = match encoding {
        "JPG" => Encoding::Jpeg,
        "PNG" => Encoding::Png,
        _ => return None,
    };
    Some((resolution, encoding))
}

fn archive(id: &str, file: File) -> Option<Download> {
    let (resolution, encoding) = variant(&file.attributes)?;
    if file.extension != "zip" || file.size == 0 || file.size > MAX_DOWNLOAD {
        return None;
    }
    let url = Url::parse(&file.url).ok()?;
    let expected = format!("/get?file={id}_{}.zip", file.attributes);
    if !allowed(&url, Purpose::Download) || url.host != API || url.path != expected {
        return None;
    }
    Some(Download { resolution, encoding, size: file.size, url })
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn material(asset: Asset) -> Option<Material> {
    if asset.kind != "material" || !valid_id(&asset.id) {
        return None;
    }
    let downloads: Vec<_> = asset.downloads.into_iter().filter_map(|file| archive(&asset.id, file)).take(6).collect();
    if downloads.is_empty() {
        return None;
    }
    let preview = asset
        .thumbnails
        .get("256-PNG")
        .and_then(|value| Url::parse(value).ok())
        .filter(|url| allowed(url, Purpose::Preview) && url.path == format!("/file/ambientCG-Web/media/thumbnail/256-PNG/{}.png", asset.id));
    let title =
        if asset.title.is_empty() || asset.title.len() > 256 || asset.title.chars().any(char::is_control) { asset.id.clone() } else { asset.title };
    Some(Material { id: asset.id, title, preview, downloads })
}

fn catalog(data: &[u8], offset: usize) -> Result<Page, Error> {
    let catalog: Catalog = serde_json::from_slice(data).map_err(|_| Error::Invalid)?;
    if catalog.assets.len() > PAGE {
        return Err(Error::Limit);
    }
    let count = catalog.assets.len();
    let next = offset.saturating_add(count);
    let next_offset = (count > 0 && next < catalog.total_results && next <= 100_000).then_some(next);
    let materials = catalog.assets.into_iter().filter_map(material).collect();
    Ok(Page { materials, next_offset })
}

#[cfg(test)]
mod tests;
