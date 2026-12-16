//! Artwork: downloaded once, kept on disk as Deezer's JPEG, decoded off the UI thread.
use crate::backend::RgbaImage;
use dz_core::Picture;
use dz_deezer::{Error, Session};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tokio::sync::Semaphore;

/// Size of the folder after which the oldest pictures go, at start.
const MAX_DISK_BYTES: u64 = 400 * 1024 * 1024;
/// Downloads at the same time: scrolling fast asks for many pictures at once.
const PARALLEL: usize = 12;

pub struct Pictures {
    dir: PathBuf,
    downloads: Semaphore,
}

impl Pictures {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            downloads: Semaphore::new(PARALLEL),
        }
    }

    fn path(&self, picture: &Picture, size: u32) -> Option<PathBuf> {
        file_name(picture, size).map(|name| self.dir.join(name))
    }

    /// The picture from the disk, if it has been fetched before.
    pub async fn cached(&self, picture: &Picture, size: u32) -> Option<RgbaImage> {
        let path = self.path(picture, size)?;
        // A damaged file is fetched again.
        blocking(move || decode(&std::fs::read(path)?)).await.ok()
    }

    /// The picture from Deezer, then kept on disk.
    pub async fn fetch(
        &self,
        session: &Session,
        picture: &Picture,
        size: u32,
    ) -> Result<RgbaImage, Error> {
        let path = self.path(picture, size);
        let _permit = self.downloads.acquire().await;
        let bytes = session.fetch_picture(picture, size).await?;
        Ok(blocking(move || {
            let image = decode(&bytes)?;
            if let Some(path) = path {
                if let Err(e) = write(&path, &bytes) {
                    tracing::debug!("picture not cached: {e}");
                }
            }
            Ok(image)
        })
        .await?)
    }

    /// Makes room on the disk when the folder has grown too large.
    pub fn prune(&self) {
        if let Err(e) = prune(&self.dir, MAX_DISK_BYTES) {
            tracing::debug!("picture cache not pruned: {e}");
        }
    }
}

pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(io::Error::other(e)))
}

/// `None` for names that are not safe as a file name (they are then not cached).
fn file_name(picture: &Picture, size: u32) -> Option<String> {
    let safe = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    };
    (safe(&picture.md5) && safe(&picture.kind))
        .then(|| format!("{}-{}-{size}.jpg", picture.kind, picture.md5))
}

fn decode(bytes: &[u8]) -> io::Result<RgbaImage> {
    let image = image::load_from_memory(bytes).map_err(io::Error::other)?;
    Ok(rgba(image))
}

/// Same, at most `size` pixels wide: the covers of downloads are kept in one large size.
pub fn decode_at(bytes: &[u8], size: u32) -> io::Result<RgbaImage> {
    let image = image::load_from_memory(bytes).map_err(io::Error::other)?;
    Ok(rgba(if image.width() > size {
        image.thumbnail(size, size)
    } else {
        image
    }))
}

fn rgba(image: image::DynamicImage) -> RgbaImage {
    let image = image.into_rgba8();
    RgbaImage {
        width: image.width(),
        height: image.height(),
        pixels: image.into_raw(),
    }
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)
}

/// Removes the oldest files until the folder holds at most three quarters of `max` bytes, when
/// it holds more than `max`.
fn prune(dir: &Path, max: u64) -> io::Result<()> {
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.is_file() {
            files.push((meta.modified()?, meta.len(), entry.path()));
        }
    }
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= max {
        return Ok(());
    }
    files.sort_by_key(|f| f.0);
    for (_, len, path) in files {
        if total <= max / 4 * 3 {
            break;
        }
        std::fs::remove_file(path)?;
        total -= len;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg() -> Vec<u8> {
        let mut out = io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(8, 8, image::Rgb([200, 30, 30]))
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn jpeg_becomes_rgba() {
        let image = decode(&jpeg()).unwrap();
        assert_eq!((image.width, image.height), (8, 8));
        assert_eq!(image.pixels.len(), 8 * 8 * 4);
        assert!(image.pixels[0] > 150 && image.pixels[3] == 255);
        assert!(decode(b"not a picture").is_err());
        let small = decode_at(&jpeg(), 4).unwrap();
        assert_eq!((small.width, small.pixels.len()), (4, 4 * 4 * 4));
        assert_eq!(decode_at(&jpeg(), 100).unwrap().width, 8);
    }

    #[test]
    fn only_plain_names_reach_the_disk() {
        let picture = |md5: &str| Picture {
            md5: md5.into(),
            kind: "cover".into(),
        };
        assert_eq!(
            file_name(&picture("2e018122"), 320).as_deref(),
            Some("cover-2e018122-320.jpg")
        );
        assert_eq!(file_name(&picture("../../evil"), 320), None);
        assert_eq!(file_name(&picture(""), 320), None);
    }

    #[test]
    fn pruning_removes_the_oldest_first() {
        let dir = tempfile::tempdir().unwrap();
        for (i, name) in ["old", "middle", "new"].iter().enumerate() {
            let path = dir.path().join(name);
            write(&path, &[0; 100]).unwrap();
            let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(i as u64 * 100);
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(time).unwrap();
        }
        prune(dir.path(), 300).unwrap();
        assert!(dir.path().join("old").exists(), "within the limit");
        prune(dir.path(), 280).unwrap();
        assert!(!dir.path().join("old").exists());
        assert!(dir.path().join("new").exists());
        prune(&dir.path().join("missing"), 1).unwrap();
    }
}
