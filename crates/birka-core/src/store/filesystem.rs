use std::{
    fs, io,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

use crate::{Error, ErrorCode, Result};

const LOCAL_STORE_HINT: &str = "Set BIRKA_DATA_DIR to a directory on a local filesystem.";

/// A read-only WAL Store may have no sidecars after its last connection closes.
/// Copy the main file only while it is unchanged and has no journal to replay.
pub(super) fn copy_closed_store(path: &Path) -> Result<tempfile::TempDir> {
    let path = path.canonicalize()?;
    let before = closed_revision(&path)?;
    let snapshot = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    fs::copy(&path, snapshot.path().join("birka.db"))?;
    if closed_revision(&path)? != before {
        return Err(Error::new(
            ErrorCode::Busy,
            "The Store changed while reading its snapshot.",
        )
        .with_hint("Retry whoami."));
    }
    Ok(snapshot)
}

#[derive(PartialEq, Eq)]
struct FileRevision {
    device: u64,
    inode: u64,
    length: u64,
    changed_at: (i64, i64),
}

fn closed_revision(path: &Path) -> Result<FileRevision> {
    for suffix in ["-wal", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        if crate::binding::metadata_if_present(Path::new(&sidecar))?.is_some() {
            return Err(Error::new(ErrorCode::Busy, "Cannot read the Store with an outstanding journal.")
                .with_hint("Close active Store connections or give SQLite access to its journal files, then retry whoami."));
        }
    }
    let file = path.metadata()?;
    Ok(FileRevision {
        device: file.dev(),
        inode: file.ino(),
        length: file.len(),
        changed_at: (file.ctime(), file.ctime_nsec()),
    })
}

/// Where a path lives, as far as the Store's safety is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Filesystem {
    Local,
    Network,
    /// A FUSE mount whose driver does not reveal whether its data is local.
    Unverified,
}

fn filesystem_error(cause: io::Error) -> Error {
    Error::library(
        ErrorCode::Internal,
        "Cannot access the Store filesystem.",
        cause,
    )
    .with_hint(LOCAL_STORE_HINT)
}

pub(super) fn check_local(
    path: &Path,
    classify: impl Fn(&Path) -> io::Result<Filesystem>,
) -> Result<()> {
    let message = match classify(path).map_err(filesystem_error)? {
        Filesystem::Local => return Ok(()),
        Filesystem::Network => "The Store is on a network filesystem.",
        Filesystem::Unverified => "Cannot verify that the Store filesystem is local.",
    };
    Err(Error::new(ErrorCode::Invalid, message).with_hint(LOCAL_STORE_HINT))
}

pub(super) fn prepare_store_path(
    dir: &Path,
    classify: impl Fn(&Path) -> io::Result<Filesystem>,
) -> Result<PathBuf> {
    // Check the nearest existing ancestor before creating directories on it.
    let dir = std::path::absolute(dir).map_err(filesystem_error)?;
    #[expect(
        clippy::disallowed_methods,
        reason = "an unreadable ancestor counts as existing and is checked; create_dir_all fails on a dangling one"
    )]
    let existing = dir
        .ancestors()
        .find(|path| path.try_exists().unwrap_or(true))
        .unwrap_or(&dir);
    check_local(existing, &classify)?;
    if existing != dir {
        fs::create_dir_all(&dir).map_err(filesystem_error)?;
        check_local(&dir, &classify)?;
    }

    // An existing database may be a symlink or a file mount on another filesystem.
    let path = dir.join("birka.db");
    match path.symlink_metadata() {
        Ok(_) => check_local(&path, classify)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(filesystem_error(e)),
    }
    Ok(path)
}

#[cfg(target_os = "macos")]
pub(super) fn classify(path: &Path) -> io::Result<Filesystem> {
    let fs = rustix::fs::statfs(path)?;
    if fs.f_flags & libc::MNT_LOCAL.cast_unsigned() == 0 {
        return Ok(Filesystem::Network);
    }
    let name = fs.f_fstypename.map(i8::cast_unsigned);
    let name = std::ffi::CStr::from_bytes_until_nul(&name).map_err(io::Error::other)?;
    let source = fs.f_mntfromname.map(i8::cast_unsigned);
    let source = std::ffi::CStr::from_bytes_until_nul(&source).map_err(io::Error::other)?;
    Ok(classify_mount(name.to_bytes(), source.to_bytes()))
}

#[cfg(target_os = "linux")]
pub(super) fn classify(path: &Path) -> io::Result<Filesystem> {
    use linux_raw_sys::general as magic;
    use rustix::fs::{major, minor, statfs};
    use std::os::unix::fs::MetadataExt;

    let fs_type = u32::try_from(statfs(path)?.f_type).map_err(io::Error::other)?;
    match fs_type {
        magic::NFS_SUPER_MAGIC
        | magic::CIFS_SUPER_MAGIC
        | magic::SMB_SUPER_MAGIC
        | magic::SMB2_SUPER_MAGIC
        | magic::AFS_SUPER_MAGIC
        | magic::AFS_FS_MAGIC
        | magic::CEPH_SUPER_MAGIC
        | magic::CODA_SUPER_MAGIC
        | magic::NCP_SUPER_MAGIC
        | magic::V9FS_MAGIC => Ok(Filesystem::Network),
        magic::EXT4_SUPER_MAGIC
        | magic::BTRFS_SUPER_MAGIC
        | magic::XFS_SUPER_MAGIC
        | magic::TMPFS_MAGIC
        | magic::F2FS_SUPER_MAGIC
        | magic::OVERLAYFS_SUPER_MAGIC => Ok(Filesystem::Local),
        _ => {
            // FUSE drivers share a magic number. Out-of-tree drivers such as
            // Lustre also identify themselves by name in the mount table.
            let dev = path.metadata()?.dev();
            let device = format!("{}:{}", major(dev), minor(dev));
            classify_linux_mount(&fs::read("/proc/self/mountinfo")?, device.as_bytes())
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn classify_linux_mount(mounts: &[u8], device: &[u8]) -> io::Result<Filesystem> {
    let (name, source) = mounts
        .split(|&b| b == b'\n')
        .find_map(|line| {
            let mut fields = line.split(|&b| b == b' ');
            if fields.nth(2)? != device {
                return None;
            }
            fields.find(|&field| field == b"-")?;
            Some((fields.next()?, fields.next()?))
        })
        .ok_or_else(|| io::Error::other("Cannot identify the Store mount."))?;
    Ok(classify_mount(name, source))
}

fn classify_mount(name: &[u8], source: &[u8]) -> Filesystem {
    const NETWORK_DRIVERS: &[&[u8]] = &[
        b"afpfs",
        b"afpfs-ng",
        b"beegfs",
        b"ceph",
        b"ceph-fuse",
        b"cifs",
        b"curlftpfs",
        b"davfs",
        b"gcsfuse",
        b"glusterfs",
        b"gpfs",
        b"gvfsd-fuse",
        b"juicefs",
        b"lustre",
        b"nfs",
        b"nfs4",
        b"orangefs",
        b"rclone",
        b"s3fs",
        b"smbfs",
        b"smbnetfs",
        b"sshfs",
        b"webdav",
    ];
    const LOCAL_FUSE_DRIVERS: &[&[u8]] = &[
        b"apfs-fuse",
        b"cryfs",
        b"encfs",
        b"exfat",
        b"fuse-overlayfs",
        b"gocryptfs",
        b"ntfs-3g",
        b"squashfuse",
    ];

    let driver = name.strip_prefix(b"fuse.").unwrap_or(name);
    // macFUSE can advertise MNT_LOCAL even for SSHFS. Its source can identify
    // the driver (sshfs#host:/path) or directly name the remote (host:/path).
    let source_driver = source.split(|&b| b == b'#').next().unwrap_or_default();
    let remote_source = source.starts_with(b"//")
        || source
            .split(|&b| b == b'/')
            .next()
            .is_some_and(|host| host.len() > 1 && host.ends_with(b":"));
    if remote_source
        || NETWORK_DRIVERS.contains(&driver)
        || NETWORK_DRIVERS.contains(&source_driver)
    {
        return Filesystem::Network;
    }
    let fuse =
        name.starts_with(b"fuse.") || matches!(name, b"fuse" | b"macfuse" | b"osxfuse" | b"fusefs");
    let device_backed = source.starts_with(b"/dev/") && source != b"/dev/fuse";
    let known_local =
        LOCAL_FUSE_DRIVERS.contains(&driver) || LOCAL_FUSE_DRIVERS.contains(&source_driver);
    if fuse && !device_backed && !known_local {
        Filesystem::Unverified
    } else {
        Filesystem::Local
    }
}

#[cfg(test)]
mod tests {
    use super::{Filesystem::*, *};

    #[test]
    fn linux_mountinfo_distinguishes_remote_and_local_fuse_on_the_same_host() -> io::Result<()> {
        let mounts = b"21 1 0:47 / /secret rw - fuse.gocryptfs cipher rw\n\
                       22 1 0:48 / /work\\040files rw shared:2 - fuse.sshfs host:/work rw\n\
                       23 1 0:49 / /archive rw - fuse.afpfs server rw\n\
                       24 1 0:50 / /unknown rw - fuse source rw\n";
        assert_eq!(classify_linux_mount(mounts, b"0:48")?, Network);
        assert_eq!(classify_linux_mount(mounts, b"0:49")?, Network);
        assert_eq!(classify_linux_mount(mounts, b"0:47")?, Local);
        assert_eq!(classify_linux_mount(mounts, b"0:50")?, Unverified);
        assert!(classify_linux_mount(mounts, b"0:99").is_err());
        Ok(())
    }

    #[test]
    fn remote_drivers_and_sources_are_recognized_in_mount_records() -> io::Result<()> {
        let mounts = b"21 1 0:47 / /ceph rw - fuse.ceph-fuse ceph-fuse rw\n\
                       22 1 0:48 / /shares rw - fuse.gvfsd-fuse gvfsd-fuse rw\n\
                       23 1 0:49 / /data rw - lustre server:/data rw\n\
                       24 1 0:50 / /remote rw - fuse.juicefs storage rw\n";
        for device in [b"0:47", b"0:48", b"0:49", b"0:50"] {
            assert_eq!(classify_linux_mount(mounts, device)?, Network);
        }
        for name in [b"nfs4".as_slice(), b"smbfs", b"afpfs", b"fuse.sshfs"] {
            assert_eq!(classify_mount(name, b"store"), Network);
        }
        assert_eq!(
            classify_mount(b"macfuse", b"sshfs#user@host:/home"),
            Network
        );
        assert_eq!(classify_mount(b"macfuse", b"user@host:/home"), Network);
        assert_eq!(classify_mount(b"fuse.unknown", b"opaque"), Unverified);
        assert_eq!(classify_mount(b"apfs", b"/dev/disk1s1"), Local);
        Ok(())
    }
}
