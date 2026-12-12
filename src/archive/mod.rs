//! Archives in the Explorer (F50, Q109): `.zip`, `.tar` and `.tar.gz` extracted «here» or into
//! a folder of their own, and a choice of files (or the whole project) compressed into a `.zip`.
//! No Ratatui; the app runs these on a thread and reads `Progress`.
//!
//! An archive is untrusted input. Nothing it names leaves the destination: no absolute path, no
//! `..`, no name Windows reserves, no link that points up or out, no hard link or device; never
//! over a file that exists; and limits on the entries, on each entry and on the whole, so a
//! *zip bomb* stops. Whatever was written before a refusal or a cancel is taken away again.

use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};

use anyhow::{Context, Result, anyhow, bail};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Zip,
    Tar,
    TarGz,
}

/// The format by the name: `.zip`, `.tar`, `.tar.gz` or `.tgz`, in any case.
pub fn format(path: &Path) -> Option<Format> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    if name.ends_with(".zip") {
        Some(Format::Zip)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Some(Format::TarGz)
    } else if name.ends_with(".tar") {
        Some(Format::Tar)
    } else {
        None
    }
}

/// The folder «Extract to» makes: the archive's name without its extension.
pub fn folder_name(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    for extension in [".tar.gz", ".tgz", ".tar", ".zip"] {
        if lower.ends_with(extension) && lower.len() > extension.len() {
            return name[..name.len() - extension.len()].to_owned();
        }
    }
    format!("{name} contents")
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub entries: usize,
    pub entry_bytes: u64,
    pub total_bytes: u64,
}

/// What one archive may hold once extracted.
pub const LIMITS: Limits = Limits {
    entries: 100_000,
    entry_bytes: 4 << 30,
    total_bytes: 8 << 30,
};

/// What a thread has done so far, and the flag that asks it to stop.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicUsize,
    pub bytes: AtomicU64,
    pub cancel: AtomicBool,
}

impl Progress {
    fn cancelled(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Into the archive's own folder; a name that exists there gets a free one.
    Here,
    /// Into a new folder named after the archive, beside it.
    Folder,
}

#[derive(Debug)]
pub struct Extracted {
    /// Where it went: the archive's folder, or the new one.
    pub folder: PathBuf,
    pub files: usize,
    /// Links that would point up or out, hard links and devices: never created.
    pub left_out: usize,
}

/// Extracts `archive` beside itself, after every guard of this module.
pub fn extract(
    archive: &Path,
    destination: Destination,
    limits: Limits,
    progress: &Progress,
) -> Result<Extracted> {
    let kind = format(archive).context("Not an archive SozoIDE opens (.zip, .tar, .tar.gz)")?;
    let parent = archive
        .parent()
        .context("The archive has no folder")?
        .to_path_buf();
    let folder = match destination {
        Destination::Here => parent,
        Destination::Folder => {
            let folder = free_name(&parent, &folder_name(archive));
            fs::create_dir(&folder)
                .with_context(|| format!("Could not create {}", folder.display()))?;
            folder
        }
    };
    let mut writer = Writer {
        root: folder.clone(),
        here: destination == Destination::Here,
        top: HashMap::new(),
        created: Vec::new(),
        limits,
        progress,
        total: 0,
        entries: 0,
        files: 0,
        left_out: 0,
    };
    let file = File::open(archive).with_context(|| format!("Could not open {}", archive.display()));
    let result = file.and_then(|file| match kind {
        Format::Zip => read_zip(file, &mut writer),
        Format::Tar => read_tar(file, &mut writer),
        Format::TarGz => read_tar(flate2::read::GzDecoder::new(file), &mut writer),
    });
    if let Err(error) = result {
        writer.undo(destination);
        return Err(error);
    }
    Ok(Extracted {
        folder,
        files: writer.files,
        left_out: writer.left_out,
    })
}

fn read_zip(file: File, writer: &mut Writer) -> Result<()> {
    let mut zip = zip::ZipArchive::new(io::BufReader::new(file)).context("Not a valid .zip")?;
    if zip.len() > writer.limits.entries {
        bail!(
            "The archive has more than {} entries",
            writer.limits.entries
        );
    }
    for index in 0..zip.len() {
        writer.progress.cancelled()?;
        let mut entry = zip
            .by_index(index)
            .with_context(|| format!("Could not read entry {index} (encrypted or damaged)"))?;
        let name = entry
            .name()
            .context("An entry has no readable name")?
            .into_owned();
        // The zip crate's own check first, ours on top (`relative`).
        if entry.enclosed_name().is_none() {
            bail!("{name:?} would be written outside the folder");
        }
        if entry.is_dir() {
            writer.folder(&name)?;
        } else if entry.is_symlink() {
            let mut target = String::new();
            entry
                .by_ref()
                .take(4096)
                .read_to_string(&mut target)
                .context("A link's target is not text")?;
            writer.link(&name, &target)?;
        } else {
            let mode = entry.unix_mode();
            writer.file(&name, &mut entry, mode)?;
        }
    }
    Ok(())
}

fn read_tar(reader: impl Read, writer: &mut Writer) -> Result<()> {
    let mut archive = tar::Archive::new(reader);
    for entry in archive.entries().context("Not a valid tar archive")? {
        writer.progress.cancelled()?;
        let mut entry = entry.context("A damaged entry in the archive")?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            writer.folder(&name)?;
        } else if kind.is_symlink() {
            let target = entry
                .link_name_bytes()
                .map(|target| String::from_utf8_lossy(&target).into_owned())
                .unwrap_or_default();
            writer.link(&name, &target)?;
        } else if kind.is_file() || kind.is_contiguous() {
            let mode = entry.header().mode().ok();
            writer.file(&name, &mut entry, mode)?;
        } else if kind.is_pax_global_extensions() || kind.is_pax_local_extensions() {
            continue;
        } else {
            // Hard links (they can name any file of the machine), devices and pipes.
            writer.count_entry()?;
            writer.left_out += 1;
        }
    }
    Ok(())
}

/// Names Windows keeps for devices, with or without an extension.
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// The parts of a name inside an archive, or why it cannot be written: never absolute, never
/// `..`, never a name Windows reserves or that ends in a dot or a space, never a control
/// character. `\` counts as a separator too, as archives from Windows write it. Empty: nothing.
fn relative(name: &str) -> Result<Vec<String>> {
    if name.starts_with(['/', '\\']) || name.as_bytes().get(1) == Some(&b':') {
        bail!("{name:?} is an absolute path");
    }
    let mut parts = Vec::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => bail!("{name:?} would be written outside the folder"),
            _ => {
                let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
                if RESERVED.contains(&stem.trim_end()) {
                    bail!("{name:?} uses a name Windows keeps for devices");
                }
                if part.ends_with(['.', ' ']) {
                    bail!("{name:?} ends in a dot or a space");
                }
                if part.chars().any(char::is_control)
                    || (cfg!(windows) && part.contains(['<', '>', ':', '"', '|', '?', '*']))
                {
                    bail!("{name:?} has characters a file name cannot have");
                }
                parts.push(part.to_owned());
            }
        }
    }
    Ok(parts)
}

/// `name` in `folder`, or the first of `name (1)`, `name (2)`… that is free; the extension
/// stays at the end.
pub fn free_name(folder: &Path, name: &str) -> PathBuf {
    let path = folder.join(name);
    if path.symlink_metadata().is_err() {
        return path;
    }
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    (1..)
        .map(|number| folder.join(format!("{stem} ({number}){extension}")))
        .find(|path| path.symlink_metadata().is_err())
        .unwrap_or(path)
}

struct Writer<'a> {
    root: PathBuf,
    here: bool,
    /// «Here»: what each first part of the archive is called in the folder (a free name when
    /// one with its name is already there).
    top: HashMap<OsString, String>,
    /// Everything written, in order, to take it away again.
    created: Vec<PathBuf>,
    limits: Limits,
    progress: &'a Progress,
    total: u64,
    entries: usize,
    files: usize,
    left_out: usize,
}

impl Writer<'_> {
    fn count_entry(&mut self) -> Result<()> {
        self.entries += 1;
        if self.entries > self.limits.entries {
            bail!("The archive has more than {} entries", self.limits.entries);
        }
        Ok(())
    }

    /// Where `name` goes, its folders made; none for an empty name.
    fn place(&mut self, name: &str) -> Result<Option<PathBuf>> {
        self.count_entry()?;
        let mut parts = relative(name)?;
        if parts.is_empty() {
            return Ok(None);
        }
        if self.here {
            let first = OsString::from(&parts[0]);
            let given = match self.top.get(&first) {
                Some(given) => given.clone(),
                None => {
                    let free = free_name(&self.root, &parts[0]);
                    let given = free
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| parts[0].clone());
                    self.top.insert(first, given.clone());
                    given
                }
            };
            parts[0] = given;
        }
        let mut path = self.root.clone();
        let last = parts.len() - 1;
        for (index, part) in parts.iter().enumerate() {
            path.push(part);
            if index < last {
                self.make_folder(&path)?;
            }
        }
        Ok(Some(path))
    }

    fn make_folder(&mut self, path: &Path) -> Result<()> {
        match path.symlink_metadata() {
            Ok(data) if data.is_dir() => Ok(()),
            Ok(_) => bail!("{} is not a folder", path.display()),
            Err(_) => {
                fs::create_dir(path)
                    .with_context(|| format!("Could not create {}", path.display()))?;
                self.created.push(path.to_path_buf());
                Ok(())
            }
        }
    }

    fn folder(&mut self, name: &str) -> Result<()> {
        if let Some(path) = self.place(name)? {
            self.make_folder(&path)?;
        }
        Ok(())
    }

    fn file(&mut self, name: &str, data: &mut dyn Read, mode: Option<u32>) -> Result<()> {
        let Some(mut path) = self.place(name)? else {
            return Ok(());
        };
        // Two entries with one name: the second gets a free one, never over the first.
        if path.symlink_metadata().is_ok() {
            let file_name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            path = free_name(path.parent().unwrap_or(&self.root), &file_name);
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .with_context(|| format!("Could not create {}", path.display()))?;
        self.created.push(path.clone());
        let mut written = 0_u64;
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            self.progress.cancelled()?;
            let count = data
                .read(&mut buffer)
                .with_context(|| format!("Could not read {name:?} from the archive"))?;
            if count == 0 {
                break;
            }
            written += count as u64;
            self.total += count as u64;
            if written > self.limits.entry_bytes || self.total > self.limits.total_bytes {
                let limit = if written > self.limits.entry_bytes {
                    self.limits.entry_bytes
                } else {
                    self.limits.total_bytes
                };
                bail!("The archive unpacks to more than {limit} bytes (a zip bomb?): stopped");
            }
            file.write_all(&buffer[..count])
                .with_context(|| format!("Could not write {}", path.display()))?;
            self.progress
                .bytes
                .fetch_add(count as u64, Ordering::Relaxed);
        }
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            // Only read, write and run: never set-user-id, and the owner can always read it.
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode((mode & 0o755) | 0o600));
        }
        #[cfg(not(unix))]
        let _ = mode;
        self.files += 1;
        self.progress.files.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// A link is made only on Unix, only relative, and only down from where it is: no `..`,
    /// nothing absolute. Anything else is left out, and said.
    fn link(&mut self, name: &str, target: &str) -> Result<()> {
        let down = !target.is_empty()
            && !target.starts_with(['/', '\\'])
            && target.as_bytes().get(1) != Some(&b':')
            && target
                .split(['/', '\\'])
                .all(|part| part != ".." && !part.chars().any(char::is_control));
        let Some(path) = self.place(name)? else {
            return Ok(());
        };
        if !down || !cfg!(unix) || path.symlink_metadata().is_ok() {
            self.left_out += 1;
            return Ok(());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, &path)
                .with_context(|| format!("Could not create the link {}", path.display()))?;
            self.created.push(path);
        }
        Ok(())
    }

    /// After a refusal or a cancel: what this run wrote goes; nothing else is touched.
    fn undo(&self, destination: Destination) {
        if destination == Destination::Folder {
            let _ = fs::remove_dir_all(&self.root);
            return;
        }
        for path in self.created.iter().rev() {
            let _ = match path.symlink_metadata() {
                Ok(data) if data.is_dir() => fs::remove_dir(path),
                Ok(_) => fs::remove_file(path),
                Err(_) => Ok(()),
            };
        }
    }
}

/// What «Compress» makes (F50).
#[derive(Default)]
pub struct Compress {
    pub root: PathBuf,
    /// Files and folders of the project; the whole project when `whole`.
    pub chosen: Vec<PathBuf>,
    pub whole: bool,
    /// The files `.gitignore` leaves out (`target/`, `node_modules/`) go in too.
    pub include_ignored: bool,
    /// The `.zip` to write, in the folder the person chose.
    pub target: PathBuf,
    /// The person was asked and said yes to writing over a `.zip` that exists.
    pub replace: bool,
}

#[derive(Debug)]
pub struct Compressed {
    pub files: usize,
    /// Gone while it was read, unreadable, or a name an archive cannot hold.
    pub left_out: usize,
}

/// Writes the `.zip` next to its place under a temporary name, then renames it: a failure or a
/// cancel never leaves half an archive. Links are kept as links (on Unix), never followed.
pub fn compress(job: &Compress, progress: &Progress) -> Result<Compressed> {
    if job.target.symlink_metadata().is_ok() && !job.replace {
        bail!("{} already exists", job.target.display());
    }
    let folder = job
        .target
        .parent()
        .context("No folder to write the archive in")?;
    let name = job
        .target
        .file_name()
        .context("The archive needs a name")?
        .to_string_lossy();
    let part = folder.join(format!(".{name}.{}.part", std::process::id()));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)
        .with_context(|| format!("Could not write in {}", folder.display()))?;
    let result = write_zip(job, file, &part, progress).and_then(|done| {
        fs::rename(&part, &job.target)
            .with_context(|| format!("Could not write {}", job.target.display()))?;
        Ok(done)
    });
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn write_zip(job: &Compress, file: File, part: &Path, progress: &Progress) -> Result<Compressed> {
    use zip::{CompressionMethod, write::SimpleFileOptions};
    let base = if job.whole {
        job.root.parent().unwrap_or(&job.root).to_path_buf()
    } else {
        job.root.clone()
    };
    let starts = if job.whole {
        vec![job.root.clone()]
    } else {
        job.chosen.clone()
    };
    let mut zip = zip::ZipWriter::new(io::BufWriter::new(file));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut names = HashSet::new();
    let mut done = Compressed {
        files: 0,
        left_out: 0,
    };
    for start in starts {
        if !start.starts_with(&job.root) {
            bail!("{} is not in the project", start.display());
        }
        let walk = ignore::WalkBuilder::new(&start)
            .hidden(false)
            .follow_links(false)
            .require_git(false)
            .git_ignore(!job.include_ignored)
            .git_exclude(!job.include_ignored)
            .git_global(false)
            .ignore(!job.include_ignored)
            .parents(true)
            .filter_entry(|entry| entry.file_name() != ".git")
            .build();
        for entry in walk {
            progress.cancelled()?;
            let Ok(entry) = entry else {
                done.left_out += 1;
                continue;
            };
            let path = entry.path();
            if path == part || path == job.target {
                continue;
            }
            let Some(name) = zip_name(path, &base) else {
                done.left_out += 1;
                continue;
            };
            if name.is_empty() || !names.insert(name.clone()) {
                continue;
            }
            let Ok(data) = path.symlink_metadata() else {
                done.left_out += 1;
                continue;
            };
            let mut options = options.large_file(data.len() >= u32::MAX as u64);
            if let Some(time) = data.modified().ok().and_then(zip_time) {
                options = options.last_modified_time(time);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                options = options.unix_permissions(data.permissions().mode() & 0o777);
            }
            if data.is_symlink() {
                match fs::read_link(path) {
                    Ok(target) if cfg!(unix) => {
                        zip.add_symlink(&name, target.to_string_lossy(), options)?;
                    }
                    _ => done.left_out += 1,
                }
            } else if data.is_dir() {
                zip.add_directory(format!("{name}/"), options)?;
            } else {
                // A file that went away since the walk saw it is left out, not an error.
                let Ok(mut source) = File::open(path) else {
                    done.left_out += 1;
                    continue;
                };
                zip.start_file(&name, options)?;
                let copied = io::copy(&mut source, &mut zip)
                    .with_context(|| format!("Could not read {}", path.display()))?;
                progress.bytes.fetch_add(copied, Ordering::Relaxed);
                progress.files.fetch_add(1, Ordering::Relaxed);
                done.files += 1;
            }
        }
    }
    zip.finish()
        .context("Could not finish the archive")?
        .into_inner()
        .map_err(|error| anyhow!("Could not write the archive: {}", error.error()))?
        .sync_all()
        .context("Could not write the archive")?;
    Ok(done)
}

/// A file's time as a `.zip` keeps it (local time, 1980 to 2107); none outside that.
fn zip_time(time: std::time::SystemTime) -> Option<zip::DateTime> {
    use chrono::{Datelike, Timelike};
    let local = chrono::DateTime::<chrono::Local>::from(time);
    zip::DateTime::from_date_and_time(
        u16::try_from(local.year()).ok()?,
        local.month() as u8,
        local.day() as u8,
        local.hour() as u8,
        local.minute() as u8,
        local.second() as u8,
    )
    .ok()
}

/// The name of `path` in the archive: its parts from `base`, joined by `/`. None for a part
/// that is not text or holds a `\`, which an archive reads as a separator.
fn zip_name(path: &Path, base: &Path) -> Option<String> {
    let parts = path
        .strip_prefix(base)
        .ok()?
        .iter()
        .map(|part| part.to_str().filter(|part| !part.contains('\\')))
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests;
