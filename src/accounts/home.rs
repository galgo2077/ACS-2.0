use std::path::{Path, PathBuf};

use crate::contracts::error::AcsResult;

#[cfg(unix)]
use std::{fs, os::unix::fs::MetadataExt};

#[cfg(unix)]
use crate::contracts::error::ErrorKind;

pub(super) struct PrivateDirectory {
    path: PathBuf,
    owner_uid: u32,
    file_id: (u64, u64),
}

impl PrivateDirectory {
    pub(super) fn open(path: &Path, owner_uid: u32) -> AcsResult<Self> {
        let file_id = directory_id(path, owner_uid)?;
        Ok(Self {
            path: path.to_owned(),
            owner_uid,
            file_id,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn same_directory(&self, other: &Self) -> bool {
        self.path == other.path || self.file_id == other.file_id
    }

    pub(super) fn recheck(&self) -> AcsResult<()> {
        if directory_id(&self.path, self.owner_uid)? != self.file_id {
            return Err(super::error(
                crate::contracts::error::ErrorKind::Environment,
                "Private account directory changed",
            ));
        }
        Ok(())
    }
}

#[cfg(unix)]
fn directory_id(path: &Path, owner_uid: u32) -> AcsResult<(u64, u64)> {
    let invalid = || {
        super::error(
            ErrorKind::Environment,
            "Private account directory unavailable or unsafe",
        )
    };
    if !path.is_absolute() {
        return Err(invalid());
    }
    let metadata = fs::symlink_metadata(path).map_err(|_| invalid())?;
    if !metadata.is_dir() || metadata.uid() != owner_uid || metadata.mode() & 0o077 != 0 {
        return Err(invalid());
    }
    let canonical = fs::canonicalize(path).map_err(|_| invalid())?;
    if canonical.as_os_str() != path.as_os_str() {
        return Err(invalid());
    }
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn directory_id(_: &Path, _: u32) -> AcsResult<(u64, u64)> {
    Err(super::unsupported())
}
