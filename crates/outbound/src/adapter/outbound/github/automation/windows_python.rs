//! GitHub helper only. Never add the interpreter directory to the subprocess PATH.
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{FOLDERID_Profile, SHGetKnownFolderPath};

use crate::trusted_executable::{
    validate_absolute, validate_native_executable, windows_process_argument_path,
};

fn installed_path() -> Result<PathBuf> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: the current user's profile comes from the OS, not USERPROFILE or the workspace.
    let status =
        unsafe { SHGetKnownFolderPath(&FOLDERID_Profile, 0, std::ptr::null_mut(), &mut raw) };
    // SAFETY: a successful call returns a NUL-terminated UTF-16 path. Free the allocation even on failure.
    let profile = unsafe {
        let value = (status >= 0 && !raw.is_null()).then(|| {
            let mut length = 0;
            while *raw.add(length) != 0 {
                length += 1;
            }
            OsString::from_wide(std::slice::from_raw_parts(raw, length))
        });
        CoTaskMemFree(raw.cast());
        value
    };
    Ok(
        PathBuf::from(profile.context("Windows profile unavailable")?)
            .join(r".akra\tools\python\python.exe"),
    )
}

pub(super) fn resolve(repo: &Path) -> Result<Option<PathBuf>> {
    #[cfg(test)]
    if super::TEST_GITHUB_UNAVAILABLE_EXECUTABLE.with(|tool| *tool.borrow() == Some("python3")) {
        return Ok(None);
    }
    checked_path(&installed_path()?, repo)
}

fn checked_path(path: &Path, repo: &Path) -> Result<Option<PathBuf>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let canonical = validate_absolute(path, repo)?;
    validate_native_executable(&canonical)?;
    let executable = PathBuf::from(windows_process_argument_path(&canonical)?);
    ensure!(executable == path, "Akra Python path must not redirect");
    Ok(Some(executable))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_installation_falls_back_but_checkout_python_is_rejected() {
        let repo = std::env::temp_dir().join(format!("akra-python-{}", std::process::id()));
        std::fs::create_dir(&repo).unwrap();
        let path = repo.join("python.exe");
        assert_eq!(checked_path(&path, &repo).unwrap(), None);
        std::fs::write(&path, b"not an interpreter").unwrap();
        assert!(checked_path(&path, &repo).is_err());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(repo).unwrap();
    }
}
