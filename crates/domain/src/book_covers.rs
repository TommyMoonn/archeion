//! Cover thumbnails generated from each book's declared cover image, cached
//! in the archive's derived cache with one file per book.
//!
//! The file starts with the source revision it was generated from. A cached
//! cover is used only while the EPUB keeps that size, last write time and
//! change time, and only after it decodes as a thumbnail. Otherwise the cover
//! is generated again and replaces the file. The change time also moves when
//! the EPUB is renamed or moved, so a moved book's cover is generated once
//! more. Generating never changes the EPUB.

use std::{
    io::{self, Cursor},
    os::windows::fs::MetadataExt,
    path::Path,
};

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

pub use crate::cover_thumbnail::{COVER_HEIGHT, COVER_WIDTH};
use crate::cover_thumbnail::{decode_cached, encode_cached, png_bytes};

use crate::{
    archive_scan::read_failure,
    book_catalog::BookId,
    derived_cache,
    operation_targets::{ArchiveTargets, change_time},
};

/// Hard limits on decoding the declared image. The EPUB layer bounds its bytes.
/// `image` charges only the decoded output to `MAX_DECODE_ALLOC`, and some
/// decoders, such as lossless WebP, hold a working copy as large again. The
/// pixel limit keeps both 4-byte-per-pixel buffers within the allocation limit.
const MAX_DIMENSION: u32 = 12_000;
const MAX_DECODE_ALLOC: u64 = 128 * 1024 * 1024;
const MAX_PIXELS: u64 = MAX_DECODE_ALLOC / 8;
/// Well above the maximum encoded size of any thumbnail.
const MAX_CACHED_BYTES: usize = 4 * 1024 * 1024;
/// The thumbnail geometry algorithm. Change it to regenerate every
/// cover. The cache payload identifies its codec separately. A change of
/// `epub::INSPECTION_VERSION` also regenerates them.
const VERSION: u32 = 1;
const NO_COVER: &[u8] = b"none";
const UNUSABLE: &[u8] = b"unusable";

#[derive(Debug, Eq, PartialEq)]
pub enum Cover<T = Vec<u8>> {
    /// A thumbnail within [`COVER_WIDTH`] by [`COVER_HEIGHT`]. The default
    /// representation is PNG bytes.
    Image(T),
    /// The EPUB declares no cover image.
    None,
    /// The declared cover cannot be shown: it is missing or too large, or it
    /// is not a supported JPEG, PNG, GIF or WebP image.
    Unusable,
}

#[derive(Debug)]
pub struct CoverResult<T = Vec<u8>> {
    pub cover: Cover<T>,
    /// The cover was generated from the EPUB, not read from the cache.
    pub generated: bool,
    /// The generated cover could not be cached. The cover itself is valid.
    pub cache_warning: Option<io::Error>,
}

impl CoverResult<DynamicImage> {
    fn map<T>(
        self,
        image: impl FnOnce(DynamicImage) -> io::Result<T>,
    ) -> io::Result<CoverResult<T>> {
        Ok(CoverResult {
            cover: match self.cover {
                Cover::Image(thumbnail) => Cover::Image(image(thumbnail)?),
                Cover::None => Cover::None,
                Cover::Unusable => Cover::Unusable,
            },
            generated: self.generated,
            cache_warning: self.cache_warning,
        })
    }
}

pub(crate) fn cover(
    archive: &ArchiveTargets,
    book: &BookId,
    path: &Path,
) -> io::Result<CoverResult> {
    load(archive, book, path)?.map(|thumbnail| png_bytes(&thumbnail))
}

/// Returns the already decoded thumbnail for native rendering. Both cached
/// and generated covers reuse the pixels validated or produced by this layer.
pub(crate) fn decoded_cover(
    archive: &ArchiveTargets,
    book: &BookId,
    path: &Path,
) -> io::Result<CoverResult<image::RgbaImage>> {
    load(archive, book, path)?.map(|thumbnail| Ok(thumbnail.into_rgba8()))
}

/// The cover of `book`, whose EPUB is at `path`. Fails only when the EPUB
/// cannot be opened or read, and then caches nothing.
fn load(
    archive: &ArchiveTargets,
    book: &BookId,
    path: &Path,
) -> io::Result<CoverResult<DynamicImage>> {
    // Writers, renames and deletion are excluded while this handle is open,
    // so the revision below describes the bytes that are read.
    let source = archive.inspect_epub(path)?;
    let metadata = source.file().metadata()?;
    let name = format!("{book}.cover");
    let revision = format!(
        "archeion-cover {VERSION} {} {} {} {}\n",
        epub::INSPECTION_VERSION,
        metadata.len(),
        metadata.last_write_time(),
        change_time(source.file())?
    );
    // An unreadable cache is treated as a miss.
    if let Ok(root) = archive.open_root()
        && let Ok(Some(directory)) = derived_cache::open(&root, false)
        && let Ok(Some(bytes)) = derived_cache::read(&directory, &name, MAX_CACHED_BYTES)
        && let Some((cover, legacy)) = cached(&bytes, &revision)
    {
        drop(source);
        // Existing PNG thumbnails remain valid and migrate lazily without
        // reopening or decoding the EPUB. A failed migration is nonfatal.
        let cache_warning = if legacy {
            store(archive, &name, &revision, &cover).err()
        } else {
            None
        };
        return Ok(CoverResult {
            cover,
            generated: false,
            cache_warning,
        });
    }
    let cover = generate(source.file().try_clone()?)?;
    drop(source);
    let cache_warning = store(archive, &name, &revision, &cover).err();
    Ok(CoverResult {
        cover,
        generated: true,
        cache_warning,
    })
}

/// The cover stored in `bytes` if it was generated from `revision`. A stale or
/// damaged file gives `None` and is regenerated.
fn cached(bytes: &[u8], revision: &str) -> Option<(Cover<DynamicImage>, bool)> {
    let payload = bytes.strip_prefix(revision.as_bytes())?;
    match payload {
        NO_COVER => Some((Cover::None, false)),
        UNUSABLE => Some((Cover::Unusable, false)),
        encoded => decode_cached(encoded).map(|(image, legacy)| (Cover::Image(image), legacy)),
    }
}

fn generate(file: std::fs::File) -> io::Result<Cover<DynamicImage>> {
    match epub::read_open_cover(file) {
        Ok(None) => Ok(Cover::None),
        Ok(Some(bytes)) => Ok(thumbnail(&bytes).map_or(Cover::Unusable, Cover::Image)),
        Err(error) => match read_failure(error.as_ref()) {
            Some(failure) => Err(failure),
            None => Ok(Cover::Unusable),
        },
    }
}

/// A thumbnail of a supported image, or `None` if it cannot be decoded
/// within the limits.
fn thumbnail(bytes: &[u8]) -> Option<DynamicImage> {
    let format = image::guess_format(bytes).ok().filter(|format| {
        matches!(
            format,
            ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Gif | ImageFormat::WebP
        )
    })?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits.clone());
    // Inspect and decode with the same decoder. Previously into_dimensions
    // constructed one decoder and decode constructed another, repeating
    // format initialization for every cold cover.
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return None;
    }
    // Preserve ImageReader::decode's allocation accounting when taking
    // ownership of its decoder directly.
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    if width > COVER_WIDTH || height > COVER_HEIGHT {
        image = image.thumbnail(COVER_WIDTH, COVER_HEIGHT);
    }
    Some(if image.color().has_alpha() {
        DynamicImage::ImageRgba8(image.into_rgba8())
    } else {
        DynamicImage::ImageRgb8(image.into_rgb8())
    })
}

/// Cache `cover`, replacing the book's cover for any earlier revision.
fn store(
    archive: &ArchiveTargets,
    name: &str,
    revision: &str,
    cover: &Cover<DynamicImage>,
) -> io::Result<()> {
    let directory = derived_cache::open(&archive.open_root()?, true)?
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let encoded;
    let payload = match cover {
        Cover::Image(thumbnail) => {
            encoded = encode_cached(thumbnail)?;
            encoded.as_slice()
        }
        Cover::None => NO_COVER,
        Cover::Unusable => UNUSABLE,
    };
    derived_cache::write(&directory, name, &[revision.as_bytes(), payload].concat())
}
