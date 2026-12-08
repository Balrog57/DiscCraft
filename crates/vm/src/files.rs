//! Where a built disc's files are read from (M6.631): its folder, or a disc image read in place through its UDF
//! file system (an ISO; a DDP image's `MAIN.DAT`, or its layers' one after another), so the preview plays a built
//! image without the folder it was made from.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use disccraft_udf::browse::{DiscFile, ImageSource, list_files};

use crate::VmError;

/// A disc's files, from a folder (`VIDEO_TS`, or the one that holds `BDMV`) or from inside an image. Names are
/// relative, `/` between folders (`PLAYLIST/00000.mpls`); in an image, upper and lower case are the same.
#[derive(Clone, Debug)]
pub struct DiscFiles {
    source: Source,
    /// The folder of the image the names start from (empty: its root).
    base: String,
}

#[derive(Clone, Debug)]
enum Source {
    Folder(PathBuf),
    Image {
        image: ImageSource,
        files: Arc<Vec<DiscFile>>,
        name: String,
    },
}

impl DiscFiles {
    /// The files of the folder `dir`.
    #[must_use]
    pub fn folder(dir: &Path) -> Self {
        Self {
            source: Source::Folder(dir.to_path_buf()),
            base: String::new(),
        }
    }

    /// The files of the disc image made of `parts` (one file, or a DDP image's layers in order).
    ///
    /// # Errors
    ///
    /// When the image cannot be read or holds no UDF file system.
    pub fn image(parts: &[PathBuf]) -> Result<Self, VmError> {
        let name = parts
            .first()
            .map(|part| part.display().to_string())
            .unwrap_or_default();
        let image =
            ImageSource::open(parts).map_err(|error| VmError::Invalid(error.to_string()))?;
        let files =
            list_files(&image).map_err(|error| VmError::Invalid(format!("{name}: {error}")))?;
        Ok(Self {
            source: Source::Image {
                image,
                files: Arc::new(files),
                name,
            },
            base: String::new(),
        })
    }

    /// A built disc at `path`: a disc image (a file), a DDP image (a folder holding `MAIN.DAT`, or its layers'
    /// folders, read as the one image they were cut from), or a folder (`VIDEO_TS`, `BDMV` or the folder holding one).
    ///
    /// # Errors
    ///
    /// When an image cannot be read.
    pub fn open(path: &Path) -> Result<Self, VmError> {
        if path.is_file() {
            return Self::image(&[path.to_path_buf()]);
        }
        let main = path.join(disccraft_ddp::MAIN_FILE);
        if main.is_file() {
            return Self::image(&[main]);
        }
        let layers: Vec<PathBuf> = disccraft_ddp::LAYER_FOLDERS
            .iter()
            .map(|folder| path.join(folder).join(disccraft_ddp::MAIN_FILE))
            .collect();
        if layers.iter().all(|layer| layer.is_file()) {
            return Self::image(&layers);
        }
        Ok(Self::folder(path))
    }

    /// The files of the folder `folder` of these.
    #[must_use]
    pub fn sub(&self, folder: &str) -> Self {
        let base = if self.base.is_empty() {
            folder.to_string()
        } else {
            format!("{}/{folder}", self.base)
        };
        match &self.source {
            Source::Folder(dir) => Self {
                source: Source::Folder(join(dir, folder)),
                base: String::new(),
            },
            Source::Image { .. } => Self {
                source: self.source.clone(),
                base,
            },
        }
    }

    /// The full name of `name` in the image.
    fn full(&self, name: &str) -> String {
        if self.base.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", self.base)
        }
    }

    /// The image's file `name`.
    fn image_file<'a>(files: &'a [DiscFile], full: &str) -> Option<&'a DiscFile> {
        files
            .iter()
            .find(|file| file.path.eq_ignore_ascii_case(full))
    }

    /// Whether the file `name` is there.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        match &self.source {
            Source::Folder(dir) => join(dir, name).is_file(),
            Source::Image { files, .. } => Self::image_file(files, &self.full(name)).is_some(),
        }
    }

    /// The size in bytes of the file `name`, when it is there (M6.710).
    #[must_use]
    pub fn size(&self, name: &str) -> Option<u64> {
        match &self.source {
            Source::Folder(dir) => std::fs::metadata(join(dir, name))
                .ok()
                .filter(std::fs::Metadata::is_file)
                .map(|metadata| metadata.len()),
            Source::Image { files, .. } => {
                Self::image_file(files, &self.full(name)).map(|file| file.size)
            }
        }
    }

    /// The image sector where the file `name`'s data starts (M6.710); `None` in a folder, whose files have no place
    /// on a disc yet, or when it is not there.
    #[must_use]
    pub fn first_sector(&self, name: &str) -> Option<u64> {
        match &self.source {
            Source::Folder(_) => None,
            Source::Image { files, .. } => {
                Self::image_file(files, &self.full(name)).map(DiscFile::first_sector)
            }
        }
    }

    /// Where `name` is, for a message.
    #[must_use]
    pub fn describe(&self, name: &str) -> String {
        match &self.source {
            Source::Folder(dir) => join(dir, name).display().to_string(),
            Source::Image { name: image, .. } => format!("{image}: {}", self.full(name)),
        }
    }

    /// The whole file `name`, when it has at most `limit` bytes.
    ///
    /// # Errors
    ///
    /// When it is not there, is larger, or cannot be read.
    pub fn read(&self, name: &str, limit: u64) -> Result<Vec<u8>, VmError> {
        match &self.source {
            Source::Folder(dir) => {
                let path = join(dir, name);
                if std::fs::metadata(&path)?.len() > limit {
                    return Err(VmError::Invalid(format!(
                        "{}: larger than {limit} bytes",
                        path.display()
                    )));
                }
                Ok(std::fs::read(path)?)
            }
            Source::Image { image, files, .. } => {
                let file = self.found(files, name)?;
                file.read_all(image, limit)
                    .map_err(|error| VmError::Invalid(error.to_string()))
            }
        }
    }

    /// `len` bytes of the file `name` from its byte `offset` on (fewer at its end).
    ///
    /// # Errors
    ///
    /// When it is not there or cannot be read.
    pub fn read_at(&self, name: &str, offset: u64, len: usize) -> Result<Vec<u8>, VmError> {
        match &self.source {
            Source::Folder(dir) => {
                use std::io::{Read, Seek, SeekFrom};
                let mut file = std::fs::File::open(join(dir, name))?;
                let _ = file.seek(SeekFrom::Start(offset))?;
                let mut out = Vec::new();
                let _ = file
                    .take(u64::try_from(len).unwrap_or(u64::MAX))
                    .read_to_end(&mut out)?;
                Ok(out)
            }
            Source::Image { image, files, .. } => {
                let file = self.found(files, name)?;
                file.read(image, offset, len)
                    .map_err(|error| VmError::Invalid(error.to_string()))
            }
        }
    }

    /// The files right in the folder `folder` (their names); with `folder` empty, those right in these files' own.
    #[must_use]
    pub fn names(&self, folder: &str) -> Vec<String> {
        match &self.source {
            Source::Folder(dir) => std::fs::read_dir(join(dir, folder))
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .filter(|entry| entry.path().is_file())
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default(),
            Source::Image { files, .. } => {
                // `folder` empty: the files right in these files' own folder (M6.710).
                let full = if folder.is_empty() {
                    self.base.clone()
                } else {
                    self.full(folder)
                };
                let prefix = if full.is_empty() {
                    String::new()
                } else {
                    format!("{full}/")
                };
                files
                    .iter()
                    .filter_map(|file| {
                        let head = file.path.get(..prefix.len())?;
                        let rest = file.path.get(prefix.len()..)?;
                        (head.eq_ignore_ascii_case(&prefix) && !rest.contains('/'))
                            .then(|| rest.to_string())
                    })
                    .collect()
            }
        }
    }

    fn found<'a>(&self, files: &'a [DiscFile], name: &str) -> Result<&'a DiscFile, VmError> {
        Self::image_file(files, &self.full(name)).ok_or_else(|| {
            VmError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("{}: not in the image", self.describe(name)),
            ))
        })
    }
}

/// `dir` and the relative `name` (`/` between folders).
fn join(dir: &Path, name: &str) -> PathBuf {
    name.split('/')
        .filter(|part| !part.is_empty())
        .fold(dir.to_path_buf(), |path, part| path.join(part))
}

#[cfg(test)]
mod tests {
    use super::DiscFiles;
    use disccraft_udf::tree::{TreeFile, write_udf250_iso};
    use std::error::Error;
    use std::path::PathBuf;

    fn folder(name: &str) -> Result<PathBuf, Box<dyn Error>> {
        let dir =
            std::env::temp_dir().join(format!("disccraft-vm-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// The same disc reads the same from its folder, from its image, and from that image cut in two layers' folders
    /// (a DDP image): whole files, parts, the names in a folder, any case in the image.
    #[test]
    fn a_disc_reads_the_same_from_its_folder_and_its_image() -> Result<(), Box<dyn Error>> {
        let dir = folder("same")?;
        let disc = dir.join("disc");
        let contents = [
            ("BDMV/index.bdmv", vec![1_u8; 120]),
            ("BDMV/PLAYLIST/00000.mpls", vec![2_u8; 300]),
            ("BDMV/PLAYLIST/00001.mpls", vec![3_u8; 200]),
            (
                "BDMV/STREAM/00000.m2ts",
                (0..20_000_u32).map(|n| (n % 253) as u8).collect(),
            ),
        ];
        let mut tree = Vec::new();
        for (name, data) in &contents {
            let path = name
                .split('/')
                .fold(disc.clone(), |path, part| path.join(part));
            std::fs::create_dir_all(path.parent().ok_or("no parent")?)?;
            std::fs::write(&path, data)?;
            tree.push(TreeFile {
                path: (*name).to_string(),
                source: path,
            });
        }
        let iso = dir.join("disc.iso");
        write_udf250_iso(&tree, "DISC", &iso, 0)?;
        let whole = std::fs::read(&iso)?;
        let ddp = dir.join("ddp");
        let half = whole.len() / 2 / 2048 * 2048;
        for (layer, bytes) in disccraft_ddp::LAYER_FOLDERS
            .iter()
            .zip([&whole[..half], &whole[half..]])
        {
            std::fs::create_dir_all(ddp.join(layer))?;
            std::fs::write(ddp.join(layer).join(disccraft_ddp::MAIN_FILE), bytes)?;
        }
        for files in [
            DiscFiles::open(&disc)?,
            DiscFiles::open(&iso)?,
            DiscFiles::open(&ddp)?,
        ] {
            let bdmv = files.sub("BDMV");
            assert!(bdmv.has("index.bdmv") && !bdmv.has("missing.bdmv"));
            assert_eq!(bdmv.read("index.bdmv", 1000)?, contents[0].1);
            assert!(bdmv.read("index.bdmv", 100).is_err(), "over the limit");
            let mut names = bdmv.names("PLAYLIST");
            names.sort();
            assert_eq!(names, ["00000.mpls", "00001.mpls"]);
            let mut own = bdmv.sub("PLAYLIST").names("");
            own.sort();
            assert_eq!(own, names, "a folder's own files");
            assert_eq!(bdmv.names(""), ["index.bdmv"]);
            assert_eq!(bdmv.size("PLAYLIST/00001.mpls"), Some(200));
            assert_eq!(bdmv.size("PLAYLIST/00009.mpls"), None);
            assert_eq!(
                bdmv.read_at("STREAM/00000.m2ts", 1000, 10)?,
                contents[3].1[1000..1010].to_vec()
            );
            assert_eq!(bdmv.read_at("STREAM/00000.m2ts", 19_995, 10)?.len(), 5);
            assert!(bdmv.read("STREAM/missing.m2ts", 10).is_err());
        }
        assert!(
            DiscFiles::open(&iso)?.sub("bdmv").has("INDEX.BDMV"),
            "any case in an image"
        );
        // Where a file is on the disc: in an image only, in the order the image has them.
        let image = DiscFiles::open(&iso)?.sub("BDMV");
        let (index, stream) = (
            image.first_sector("index.bdmv").ok_or("no sector")?,
            image.first_sector("STREAM/00000.m2ts").ok_or("no sector")?,
        );
        assert!(index > 0 && stream > index, "{index} {stream}");
        assert_eq!(
            DiscFiles::open(&disc)?.first_sector("BDMV/index.bdmv"),
            None
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
