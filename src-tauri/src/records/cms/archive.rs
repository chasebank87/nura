//! Opens a zip the user picked, or a folder with the same files already unzipped, and reads one file in
//! it at a time. Everything is checked before the first byte of any file is read.

use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
};

use serde::Serialize;

/// Why a zip or folder is refused as a whole.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    Unreadable,
    TooLarge,
    UnzipsTooLarge,
    UnsafePath,
    TooManyFiles,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The zip file itself.
    pub zip: u64,
    /// Every file in it together, unzipped.
    pub unzipped: u64,
    pub entries: usize,
}

pub const LIMITS: Limits = Limits { zip: 200 * 1024 * 1024, unzipped: 1536 * 1024 * 1024, entries: 5000 };

/// How deep a picked folder is searched.
const DEPTH: usize = 3;

enum Place {
    Zip(usize),
    File(PathBuf),
}

struct Entry {
    /// The path inside the zip or folder, with `/` between parts.
    path: String,
    size: u64,
    place: Place,
}

pub struct Archive {
    name: String,
    size: u64,
    zip: Option<zip::ZipArchive<File>>,
    entries: Vec<Entry>,
    limits: Limits,
    /// What a folder has given out so far. A zip is checked as a whole when it opens.
    used: u64,
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// True for a path that stays inside its folder when unzipped.
fn safe(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['/', '\\'])
        && !name.contains('\\')
        && !name.contains(':')
        && Path::new(name).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Central directory bytes allowed for each permitted entry: room for a long name and its extras.
const DIRECTORY_PER_ENTRY: u64 = 1024;

fn u16_at(b: &[u8], at: usize) -> u64 {
    u64::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn u32_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32::from_le_bytes(b[at..at + 4].try_into().unwrap_or_default()))
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap_or_default())
}

/// The entry count and central directory size a zip declares in its end record, read before the zip
/// library parses (and keeps) every entry. None when the end record isn't found.
fn declared(file: &mut File, len: u64) -> Option<(u64, u64)> {
    const END: &[u8] = b"PK\x05\x06";
    let tail = len.min(22 + 65_535);
    file.seek(SeekFrom::Start(len - tail)).ok()?;
    let mut buf = vec![0; usize::try_from(tail).ok()?];
    file.read_exact(&mut buf).ok()?;
    let at = buf.windows(4).rposition(|w| w == END).filter(|at| at + 22 <= buf.len())?;
    let (entries, size) = (u16_at(&buf, at + 10), u32_at(&buf, at + 12));
    if entries != 0xFFFF && size != 0xFFFF_FFFF {
        return Some((entries, size));
    }
    // A zip64 end record, found through the locator just before the end record.
    let locator = at.checked_sub(20)?;
    if &buf[locator..locator + 4] != b"PK\x06\x07" {
        return Some((entries, size));
    }
    let offset = u64_at(&buf, locator + 8);
    let mut record = [0; 56];
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut record).ok()?;
    (&record[..4] == b"PK\x06\x06").then(|| (u64_at(&record, 32), u64_at(&record, 40)))
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self, Refusal> {
        Self::open_with(path, LIMITS)
    }

    pub fn open_with(path: &Path, limits: Limits) -> Result<Self, Refusal> {
        let meta = fs::metadata(path).map_err(|_| Refusal::Unreadable)?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if meta.is_dir() {
            let mut entries = vec![];
            walk(path, "", 0, &mut entries, limits)?;
            let size = entries.iter().map(|e| e.size).sum();
            return Ok(Self { name, size, zip: None, entries, limits, used: 0 });
        }
        let mut file = File::open(path).map_err(|_| Refusal::Unreadable)?;
        let mut magic = [0; 4];
        let is_zip = file.read_exact(&mut magic).is_ok() && magic == *b"PK\x03\x04";
        if !is_zip {
            // A single file the user picked, such as the Landscape CSV itself.
            let entry = Entry { path: name.clone(), size: meta.len(), place: Place::File(path.to_owned()) };
            return Ok(Self { name, size: meta.len(), zip: None, entries: vec![entry], limits, used: 0 });
        }
        if meta.len() > limits.zip {
            return Err(Refusal::TooLarge);
        }
        let entries = limits.entries as u64;
        if let Some((count, directory)) = declared(&mut file, meta.len())
            && (count > entries || directory > entries.saturating_mul(DIRECTORY_PER_ENTRY))
        {
            return Err(Refusal::TooManyFiles);
        }
        file.seek(SeekFrom::Start(0)).map_err(|_| Refusal::Unreadable)?;
        let mut zip = zip::ZipArchive::new(file).map_err(|_| Refusal::Unreadable)?;
        if zip.len() > limits.entries {
            return Err(Refusal::TooManyFiles);
        }
        let mut entries = vec![];
        let mut total: u64 = 0;
        for index in 0..zip.len() {
            let entry = zip.by_index_raw(index).map_err(|_| Refusal::Unreadable)?;
            let raw = entry.name().map_err(|_| Refusal::Unreadable)?.into_owned();
            if !safe(&raw) || entry.enclosed_name().is_none() {
                return Err(Refusal::UnsafePath);
            }
            total = total.saturating_add(entry.size());
            if total > limits.unzipped {
                return Err(Refusal::UnzipsTooLarge);
            }
            // A zip made on a Mac can hold a copy of each file's Finder data, such as
            // `__MACOSX/._Landscape.csv`, which would be taken for the file itself.
            let apple = raw.starts_with("__MACOSX/") || base(&raw).starts_with("._");
            if entry.is_file() && !apple {
                entries.push(Entry { path: raw, size: entry.size(), place: Place::Zip(index) });
            }
        }
        Ok(Self { name, size: meta.len(), zip: Some(zip), entries, limits, used: 0 })
    }

    /// The zip or folder name, without its path.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    /// File names inside, without folders.
    pub fn file_names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| base(&e.path))
    }

    /// The first file whose name, in lower case and without folders, passes `test`.
    pub fn find(&self, test: impl Fn(&str) -> bool) -> Option<String> {
        self.entries.iter().map(|e| base(&e.path)).find(|n| test(&n.to_ascii_lowercase())).map(str::to_owned)
    }

    /// The file with this name, ignoring case and folders.
    pub fn named(&self, name: &str) -> Option<String> {
        let name = name.to_ascii_lowercase();
        self.find(|n| n == name)
    }

    /// Reads one file. The reader stops at the size the zip or folder declared.
    pub fn read<T>(&mut self, name: &str, each: impl FnOnce(&mut dyn Read) -> T) -> io::Result<T> {
        let entry = self
            .entries
            .iter()
            .find(|e| base(&e.path) == name)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let size = entry.size;
        match &entry.place {
            Place::Zip(index) => {
                let zip = self.zip.as_mut().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
                let file = zip.by_index(*index).map_err(io::Error::other)?;
                Ok(each(&mut file.take(size)))
            }
            Place::File(path) => {
                self.used = self.used.saturating_add(size);
                if self.used > self.limits.unzipped {
                    return Err(io::Error::from(io::ErrorKind::FileTooLarge));
                }
                let file = File::open(path)?;
                Ok(each(&mut io::BufReader::new(file).take(size)))
            }
        }
    }
}

fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<Entry>, limits: Limits) -> Result<(), Refusal> {
    let mut found: Vec<_> = fs::read_dir(dir).map_err(|_| Refusal::Unreadable)?.flatten().collect();
    found.sort_by_key(fs::DirEntry::file_name);
    for item in found {
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        // Links are not followed, so nothing outside the folder is read.
        let Ok(meta) = fs::symlink_metadata(item.path()) else { continue };
        let path = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        if meta.is_dir() && depth < DEPTH {
            walk(&item.path(), &path, depth + 1, out, limits)?;
        } else if meta.is_file() {
            out.push(Entry { path, size: meta.len(), place: Place::File(item.path()) });
            if out.len() > limits.entries {
                return Err(Refusal::TooManyFiles);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;

    use super::*;

    /// Writes a zip with these files, compressed with deflate.
    pub fn zip_of(path: &Path, files: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, body) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();
    }

    fn text(archive: &mut Archive, name: &str) -> String {
        archive
            .read(name, |r| {
                let mut out = String::new();
                r.read_to_string(&mut out).unwrap();
                out
            })
            .unwrap()
    }

    #[test]
    fn a_zip_is_read_one_file_at_a_time_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example.zip");
        zip_of(&path, &[("Example/Data.csv", b"a,b\n1,2\n"), ("readme.txt", b"hello")]);
        let mut archive = Archive::open(&path).unwrap();
        assert_eq!(archive.name(), "example.zip");
        assert_eq!(archive.file_names().collect::<Vec<_>>(), ["Data.csv", "readme.txt"]);
        assert_eq!(archive.named("DATA.CSV").as_deref(), Some("Data.csv"));
        assert_eq!(archive.find(|n| n.ends_with(".txt")).as_deref(), Some("readme.txt"));
        assert_eq!(text(&mut archive, "Data.csv"), "a,b\n1,2\n");
        assert!(archive.read("missing.csv", |_| ()).is_err());
    }

    #[test]
    fn oversized_zips_are_refused_before_anything_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.zip");
        let zeros = vec![0u8; 10_000];
        zip_of(&path, &[("a.txt", &zeros), ("b.txt", &zeros)]);
        let size = fs::metadata(&path).unwrap().len();
        let limits = |zip, unzipped| Limits { zip, unzipped, entries: 10 };
        assert!(Archive::open_with(&path, limits(size, 20_000)).is_ok());
        assert_eq!(Archive::open_with(&path, limits(size - 1, 20_000)).err(), Some(Refusal::TooLarge));
        assert_eq!(Archive::open_with(&path, limits(size, 19_999)).err(), Some(Refusal::UnzipsTooLarge));
        let few = Limits { zip: size, unzipped: 20_000, entries: 1 };
        assert_eq!(Archive::open_with(&path, few).err(), Some(Refusal::TooManyFiles));
    }

    #[test]
    fn mac_finder_copies_in_a_zip_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rezipped.zip");
        zip_of(
            &path,
            &[
                ("__MACOSX/CY2027_Landscape/._CY2027_Landscape.csv", b"\x00\x05\x16\x07"),
                ("CY2027_Landscape/._CY2027_Landscape.csv", b"\x00\x05\x16\x07"),
                ("CY2027_Landscape/CY2027_Landscape.csv", b"a,b\n"),
            ],
        );
        let archive = Archive::open(&path).unwrap();
        assert_eq!(archive.file_names().collect::<Vec<_>>(), ["CY2027_Landscape.csv"]);
    }

    #[test]
    fn the_entry_count_is_checked_from_the_end_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("many.zip");
        let files: Vec<(String, &[u8])> = (0..20).map(|n| (format!("{n}.txt"), b"x".as_slice())).collect();
        let list: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), *b)).collect();
        zip_of(&path, &list);
        let mut file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        let (count, directory) = declared(&mut file, len).unwrap();
        assert_eq!(count, 20);
        assert!(directory > 20 * 46);
        let limits = Limits { zip: len, unzipped: 1000, entries: 19 };
        assert_eq!(Archive::open_with(&path, limits).err(), Some(Refusal::TooManyFiles));
        assert!(Archive::open_with(&path, Limits { entries: 20, ..limits }).is_ok());
    }

    #[test]
    fn an_entry_that_would_unzip_outside_its_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["../escape.txt", "folder/../../escape.txt", "/etc/escape.txt", "folder\\..\\escape.txt"] {
            let path = dir.path().join("bad.zip");
            zip_of(&path, &[("fine.txt", b"x"), (bad, b"x")]);
            assert_eq!(Archive::open(&path).err(), Some(Refusal::UnsafePath), "{bad}");
        }
        assert!(safe("folder/./file.txt"));
    }

    #[test]
    fn a_folder_or_a_single_file_works_like_a_zip() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("unzipped/inner");
        fs::create_dir_all(&inner).unwrap();
        fs::write(inner.join("pbp_Section_A.txt"), "a\tb\n").unwrap();
        fs::write(dir.path().join("unzipped/.hidden"), "x").unwrap();
        let mut folder = Archive::open(&dir.path().join("unzipped")).unwrap();
        assert_eq!(folder.file_names().collect::<Vec<_>>(), ["pbp_Section_A.txt"]);
        assert_eq!(text(&mut folder, "pbp_Section_A.txt"), "a\tb\n");
        let csv = dir.path().join("plans.csv");
        fs::write(&csv, "a,b\n").unwrap();
        let mut single = Archive::open(&csv).unwrap();
        assert_eq!(text(&mut single, "plans.csv"), "a,b\n");
        assert_eq!(Archive::open(&dir.path().join("nothing")).err(), Some(Refusal::Unreadable));
        let small = Limits { zip: 10, unzipped: 3, entries: 10 };
        let mut limited = Archive::open_with(&dir.path().join("unzipped"), small).unwrap();
        assert!(limited.read("pbp_Section_A.txt", |_| ()).is_err());
    }

    #[test]
    fn a_damaged_zip_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.zip");
        fs::write(&path, b"PK\x03\x04 not really a zip").unwrap();
        assert_eq!(Archive::open(&path).err(), Some(Refusal::Unreadable));
    }
}
