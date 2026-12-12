use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

use zip::write::SimpleFileOptions;

use super::*;

/// A `.zip` at `path` with these entries: a name ending in `/` is a folder, `Some(target)` a
/// link, anything else a file with that text.
fn zip_with(path: &Path, entries: &[(&str, &str)], links: &[(&str, &str)]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let options = SimpleFileOptions::default();
    for (name, text) in entries {
        if name.ends_with('/') {
            zip.add_directory(*name, options).unwrap();
        } else {
            zip.start_file(*name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
    }
    for (name, target) in links {
        zip.add_symlink(*name, *target, options).unwrap();
    }
    zip.finish().unwrap();
}

/// A tar header written by hand, so names the `tar` builder refuses (`..`) can be tested.
fn tar_entry(out: &mut Vec<u8>, name: &str, kind: tar::EntryType, link: &str, data: &[u8]) {
    let mut header = tar::Header::new_ustar();
    {
        let old = header.as_old_mut();
        old.name[..name.len()].copy_from_slice(name.as_bytes());
        old.linkname[..link.len()].copy_from_slice(link.as_bytes());
    }
    header.set_entry_type(kind);
    header.set_mode(0o644);
    header.set_size(data.len() as u64);
    header.set_cksum();
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(data);
    out.resize(out.len().div_ceil(512) * 512, 0);
}

fn tar_end(mut out: Vec<u8>) -> Vec<u8> {
    out.extend_from_slice(&[0; 1024]);
    out
}

fn extract_all(path: &Path, destination: Destination) -> Result<Extracted> {
    extract(path, destination, LIMITS, &Progress::default())
}

/// Every path under `folder`, from it, sorted.
fn listing(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    fn walk(folder: &Path, base: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            // `/` on every system, the way an archive names its entries.
            let name = path.strip_prefix(base).unwrap().components();
            let name: Vec<String> = name
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            found.push(name.join("/"));
            if path.symlink_metadata().unwrap().is_dir() {
                walk(&path, base, found);
            }
        }
    }
    walk(folder, folder, &mut found);
    found.sort();
    found
}

#[test]
fn an_archive_extracts_here_or_into_its_folder_and_nothing_leaves_it() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("place");
    fs::create_dir(&place).unwrap();
    let archive = place.join("pack.zip");
    zip_with(
        &archive,
        &[
            ("docs/", ""),
            ("docs/a.txt", "A"),
            ("b.txt", "B"),
            ("empty/", ""),
            ("./c.txt", "C"),
            ("ação ü.txt", "unicode"),
        ],
        &[],
    );

    // Into its own folder, and again into a free one.
    let done = extract_all(&archive, Destination::Folder).unwrap();
    assert_eq!(done.folder, place.join("pack"));
    assert_eq!(done.files, 4);
    assert_eq!(
        listing(&done.folder),
        [
            "ação ü.txt",
            "b.txt",
            "c.txt",
            "docs",
            "docs/a.txt",
            "empty"
        ]
    );
    assert_eq!(fs::read_to_string(done.folder.join("b.txt")).unwrap(), "B");
    let again = extract_all(&archive, Destination::Folder).unwrap();
    assert_eq!(again.folder, place.join("pack (1)"));

    // Here, beside a b.txt and a docs/ of the person's: theirs stay as they were.
    fs::write(place.join("b.txt"), "MINE").unwrap();
    fs::create_dir(place.join("docs")).unwrap();
    fs::write(place.join("docs/a.txt"), "MINE TOO").unwrap();
    let here = extract_all(&archive, Destination::Here).unwrap();
    assert_eq!(here.folder, place);
    assert_eq!(fs::read_to_string(place.join("b.txt")).unwrap(), "MINE");
    assert_eq!(
        fs::read_to_string(place.join("docs/a.txt")).unwrap(),
        "MINE TOO"
    );
    assert_eq!(fs::read_to_string(place.join("b (1).txt")).unwrap(), "B");
    assert_eq!(
        fs::read_to_string(place.join("docs (1)/a.txt")).unwrap(),
        "A"
    );
    assert!(place.join("c.txt").is_file() && place.join("empty").is_dir());

    // The same in a .tar and a .tar.gz.
    let mut tar = Vec::new();
    tar_entry(&mut tar, "t/", tar::EntryType::Directory, "", b"");
    tar_entry(&mut tar, "t/one.txt", tar::EntryType::Regular, "", b"ONE");
    tar_entry(
        &mut tar,
        "t/one.txt",
        tar::EntryType::Regular,
        "",
        b"SECOND",
    );
    let tar = tar_end(tar);
    fs::write(place.join("t.tar"), &tar).unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&tar).unwrap();
    fs::write(place.join("t.TGZ"), gz.finish().unwrap()).unwrap();
    let plain = extract_all(&place.join("t.tar"), Destination::Folder).unwrap();
    assert_eq!(
        fs::read_to_string(plain.folder.join("t/one.txt")).unwrap(),
        "ONE"
    );
    assert_eq!(
        fs::read_to_string(plain.folder.join("t/one (1).txt")).unwrap(),
        "SECOND",
        "a second entry with one name never goes over the first"
    );
    let zipped = extract_all(&place.join("t.TGZ"), Destination::Folder).unwrap();
    assert_eq!(zipped.folder, place.join("t (1)"));
    assert_eq!(
        fs::read_to_string(zipped.folder.join("t/one.txt")).unwrap(),
        "ONE"
    );

    // Nothing went above the archive's folder.
    assert_eq!(listing(directory.path())[0], "place");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[test]
fn a_zip_slip_an_absolute_path_and_a_link_out_are_refused() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("place");
    fs::create_dir(&place).unwrap();
    for hostile in [
        "../evil.txt",
        "docs/../../evil.txt",
        "/abs.txt",
        "..\\evil.txt",
        "C:\\evil.txt",
        "CON.txt",
        "docs/nul",
        "dot.",
        "space ",
        "bell\u{7}.txt",
    ] {
        let archive = place.join("bad.zip");
        zip_with(
            &archive,
            &[("first.txt", "written first"), (hostile, "X")],
            &[],
        );
        for destination in [Destination::Here, Destination::Folder] {
            let error = extract_all(&archive, destination).unwrap_err();
            assert!(!error.to_string().is_empty(), "{hostile:?}");
            // What was written before the refusal is gone again.
            assert_eq!(listing(&place), ["bad.zip"], "{hostile:?} {destination:?}");
        }
        assert_eq!(
            fs::read_dir(directory.path()).unwrap().count(),
            1,
            "{hostile:?}"
        );
    }

    // A link up or out is left out; one down inside is made (Unix).
    let archive = place.join("links.zip");
    zip_with(
        &archive,
        &[("sub/file.txt", "F")],
        &[
            ("up", "../outside"),
            ("abs", "/etc"),
            ("down", "sub/file.txt"),
        ],
    );
    let done = extract_all(&archive, Destination::Folder).unwrap();
    assert!(done.folder.join("up").symlink_metadata().is_err());
    assert!(done.folder.join("abs").symlink_metadata().is_err());
    if cfg!(unix) {
        assert_eq!(done.left_out, 2);
        assert_eq!(fs::read_to_string(done.folder.join("down")).unwrap(), "F");
    } else {
        assert_eq!(done.left_out, 3, "no links on Windows");
    }

    // A tar with `..`, a hard link to a file of the machine and an absolute link.
    let mut tar = Vec::new();
    tar_entry(&mut tar, "hard", tar::EntryType::Link, "/etc/passwd", b"");
    tar_entry(
        &mut tar,
        "soft",
        tar::EntryType::Symlink,
        "/etc/passwd",
        b"",
    );
    let tar_ok = tar_end(tar.clone());
    fs::write(place.join("links.tar"), &tar_ok).unwrap();
    let done = extract_all(&place.join("links.tar"), Destination::Folder).unwrap();
    assert_eq!((done.files, done.left_out), (0, 2));
    assert_eq!(listing(&done.folder), Vec::<String>::new());
    tar_entry(&mut tar, "../evil", tar::EntryType::Regular, "", b"X");
    fs::write(place.join("slip.tar"), tar_end(tar)).unwrap();
    assert!(extract_all(&place.join("slip.tar"), Destination::Here).is_err());
    assert!(!directory.path().join("evil").exists());
}

#[test]
fn a_zip_bomb_stops_at_the_limit() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("bomb.zip");
    let zeros = "0".repeat(1 << 20);
    zip_with(
        &archive,
        &[
            ("one.txt", "small"),
            ("big.txt", &zeros),
            ("two.txt", "small"),
        ],
        &[],
    );
    assert!(
        fs::metadata(&archive).unwrap().len() < 20_000,
        "it packs small"
    );
    let tight = Limits {
        entries: 100,
        entry_bytes: 1000,
        total_bytes: 1 << 30,
    };
    let progress = Progress::default();
    let error = extract(&archive, Destination::Folder, tight, &progress).unwrap_err();
    assert!(error.to_string().contains("zip bomb"), "{error}");
    assert!(!directory.path().join("bomb").exists(), "nothing is left");

    // The whole of it, and the number of entries.
    let total = Limits {
        entries: 100,
        entry_bytes: 1 << 30,
        total_bytes: 100_000,
    };
    assert!(extract(&archive, Destination::Here, total, &progress).is_err());
    assert_eq!(listing(directory.path()), ["bomb.zip"]);
    let few = Limits {
        entries: 2,
        entry_bytes: 1 << 30,
        total_bytes: 1 << 30,
    };
    let error = extract(&archive, Destination::Here, few, &progress).unwrap_err();
    assert!(error.to_string().contains("more than 2 entries"), "{error}");
    let mut tar = Vec::new();
    for name in ["a", "b", "c"] {
        tar_entry(&mut tar, name, tar::EntryType::Regular, "", b"x");
    }
    fs::write(directory.path().join("many.tar"), tar_end(tar)).unwrap();
    let error = extract(
        &directory.path().join("many.tar"),
        Destination::Folder,
        few,
        &progress,
    )
    .unwrap_err();
    assert!(error.to_string().contains("more than 2 entries"), "{error}");
    fs::remove_file(directory.path().join("many.tar")).unwrap();

    // Stopped by the person: the same.
    progress.cancel.store(true, Ordering::Relaxed);
    let error = extract(&archive, Destination::Folder, LIMITS, &progress).unwrap_err();
    assert_eq!(error.to_string(), "Cancelled");
    assert_eq!(listing(directory.path()), ["bomb.zip"]);

    // Not an archive at all, or one cut short.
    fs::write(directory.path().join("fake.zip"), "not a zip").unwrap();
    assert!(extract_all(&directory.path().join("fake.zip"), Destination::Folder).is_err());
    let whole = fs::read(&archive).unwrap();
    fs::write(directory.path().join("cut.zip"), &whole[..whole.len() / 2]).unwrap();
    assert!(extract_all(&directory.path().join("cut.zip"), Destination::Folder).is_err());
    fs::write(directory.path().join("empty.tar.gz"), "").unwrap();
    assert!(extract_all(&directory.path().join("empty.tar.gz"), Destination::Folder).is_err());
    assert!(format(Path::new("notes.txt")).is_none());
    assert_eq!(
        listing(directory.path()),
        ["bomb.zip", "cut.zip", "empty.tar.gz", "fake.zip"]
    );
}

/// The names in a `.zip`, sorted.
fn names(path: &Path) -> Vec<String> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut names: Vec<String> = (0..zip.len())
        .map(|index| zip.by_index(index).unwrap().name().unwrap().into_owned())
        .collect();
    names.sort();
    names
}

fn job(root: &Path, chosen: &[PathBuf], whole: bool, target: &Path) -> Compress {
    Compress {
        root: root.to_path_buf(),
        chosen: chosen.to_vec(),
        whole,
        include_ignored: false,
        target: target.to_path_buf(),
        replace: false,
    }
}

#[test]
fn a_selection_or_the_whole_project_becomes_a_zip_without_ignored_files() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("proj");
    let out = directory.path().join("out");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("target/debug")).unwrap();
    fs::create_dir_all(root.join("empty")).unwrap();
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::create_dir(&out).unwrap();
    fs::write(root.join(".gitignore"), "target/\n").unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(root.join("src/ação.rs"), "").unwrap();
    fs::write(root.join("target/debug/sozo"), "binary").unwrap();
    fs::write(root.join(".git/HEAD"), "ref").unwrap();
    let progress = Progress::default();

    let whole = out.join("proj.zip");
    let done = compress(&job(&root, &[], true, &whole), &progress).unwrap();
    assert_eq!(
        names(&whole),
        [
            "proj/",
            "proj/.gitignore",
            "proj/empty/",
            "proj/src/",
            "proj/src/ação.rs",
            "proj/src/main.rs"
        ]
    );
    assert_eq!(done.files, 3);
    // The files keep their time, not the 1980 of an empty date.
    let mut zip = zip::ZipArchive::new(fs::File::open(&whole).unwrap()).unwrap();
    let year = zip
        .by_name("proj/src/main.rs")
        .unwrap()
        .last_modified()
        .unwrap()
        .year();
    assert!(year >= 2026, "{year}");

    // Never over one that is there without asking; with the answer yes, over it.
    fs::write(&whole, "MINE").unwrap();
    let error = compress(&job(&root, &[], true, &whole), &progress).unwrap_err();
    assert!(error.to_string().contains("already exists"));
    assert_eq!(fs::read_to_string(&whole).unwrap(), "MINE");
    let mut again = job(&root, &[], true, &whole);
    again.replace = true;
    again.include_ignored = true;
    compress(&again, &progress).unwrap();
    assert!(names(&whole).contains(&"proj/target/debug/sozo".to_owned()));
    assert!(!names(&whole).iter().any(|name| name.contains(".git/")));

    // A choice: names from the project; and back out the same.
    let some = out.join("some.zip");
    compress(&job(&root, &[root.join("src")], false, &some), &progress).unwrap();
    assert_eq!(names(&some), ["src/", "src/ação.rs", "src/main.rs"]);
    let back = extract_all(&some, Destination::Folder).unwrap();
    assert_eq!(
        fs::read_to_string(back.folder.join("src/main.rs")).unwrap(),
        "fn main() {}\n"
    );
    // Something outside the project is refused.
    let outside = job(&root, std::slice::from_ref(&out), false, &out.join("x.zip"));
    assert!(compress(&outside, &progress).is_err());
    assert!(!out.join("x.zip").exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // A link stays a link; a name with `\` and an unreadable file are left out.
        std::os::unix::fs::symlink("main.rs", root.join("src/link")).unwrap();
        fs::write(root.join("src/back\\slash.rs"), "").unwrap();
        fs::write(root.join("src/secret.rs"), "").unwrap();
        fs::set_permissions(
            root.join("src/secret.rs"),
            fs::Permissions::from_mode(0o000),
        )
        .unwrap();
        let linked = out.join("linked.zip");
        let done = compress(&job(&root, &[root.join("src")], false, &linked), &progress).unwrap();
        let mut zip = zip::ZipArchive::new(fs::File::open(&linked).unwrap()).unwrap();
        assert!(zip.by_name("src/link").unwrap().is_symlink());
        assert!(!names(&linked).iter().any(|name| name.contains("slash")));
        assert_eq!(done.left_out, 2);
        fs::set_permissions(
            root.join("src/secret.rs"),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();

        // A folder it cannot write in: an error, and no half archive.
        let locked = directory.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        assert!(compress(&job(&root, &[], true, &locked.join("p.zip")), &progress).is_err());
        assert_eq!(fs::read_dir(&locked).unwrap().count(), 0);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    }

    // Stopped: no archive and no part file.
    progress.cancel.store(true, Ordering::Relaxed);
    let stopped = out.join("stopped.zip");
    assert!(compress(&job(&root, &[], true, &stopped), &progress).is_err());
    assert!(
        !fs::read_dir(&out)
            .unwrap()
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().contains("stopped"))
    );
}

#[test]
fn names_in_an_archive_are_checked_part_by_part() {
    assert_eq!(relative("a/./b//c").unwrap(), ["a", "b", "c"]);
    assert_eq!(relative("dir\\file").unwrap(), ["dir", "file"]);
    assert_eq!(relative("ação/日本.txt").unwrap(), ["ação", "日本.txt"]);
    assert!(relative("").unwrap().is_empty() && relative("./").unwrap().is_empty());
    assert!(relative(&"long".repeat(10_000)).is_ok());
    assert!(
        relative("a/../b")
            .unwrap_err()
            .to_string()
            .contains("outside")
    );
    for hostile in [
        "..", "a/../..", "/etc", "\\x", "D:x", "aux.c", "LPT9", "a/b.", "x\u{0}y",
    ] {
        assert!(relative(hostile).is_err(), "{hostile:?}");
    }
    assert_eq!(folder_name(Path::new("a/Pack.TAR.GZ")), "Pack");
    assert_eq!(folder_name(Path::new(".zip")), ".zip contents");
    assert_eq!(format(Path::new("x.tgz")), Some(Format::TarGz));
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("a.txt"), "").unwrap();
    fs::write(directory.path().join("a (1).txt"), "").unwrap();
    assert_eq!(
        free_name(directory.path(), "a.txt"),
        directory.path().join("a (2).txt")
    );
    assert_eq!(
        free_name(directory.path(), "new"),
        directory.path().join("new")
    );
}
