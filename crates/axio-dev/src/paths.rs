//! Where ax-dev keeps its clone, builds and the dev home.
//!
//! The cache is `~/.local/share/axio-dev` on Unix and `%LOCALAPPDATA%\axio-dev`
//! on Windows. `AXIO_DEV_CACHE` points at another directory; tests and a
//! manual run use it so nothing is written under the real home.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// `AXIO_DEV_CACHE`, resolved to an absolute path. A relative value is anchored
/// at the current directory when ax-dev starts, so a later working-directory
/// change does not point the cache somewhere else.
pub fn cache_dir() -> PathBuf {
    absolute_dir(cache_dir_raw())
}

fn cache_dir_raw() -> PathBuf {
    if let Some(dir) = std::env::var_os("AXIO_DEV_CACHE") {
        return PathBuf::from(dir);
    }
    if cfg!(windows) {
        let base = std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into());
        return Path::new(&base).join("axio-dev");
    }
    let home = std::env::var_os("HOME").unwrap_or_else(|| ".".into());
    Path::new(&home)
        .join(".local")
        .join("share")
        .join("axio-dev")
}

pub fn absolute_dir(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

/// One cache path component: `[0-9a-z.+#-]`, never empty, `.`, or `..`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && !id.contains("..")
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'z' | b'.' | b'+' | b'#' | b'-'))
}

fn is_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    reparse_point(meta)
}

#[cfg(windows)]
fn reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn reparse_point(_: &std::fs::Metadata) -> bool {
    false
}

/// `cache/<kind>/<id>` after rejecting a bad id, a `..` component, and any
/// symlink or reparse point on the managed directory or an ancestor inside
/// the cache. `kind` is `trees` or `bin`.
pub fn managed(cache: &Path, kind: &str, id: &str) -> Result<PathBuf, String> {
    if kind != "trees" && kind != "bin" {
        return Err(format!("refusing to use cache directory {kind}"));
    }
    if !valid_id(id) {
        return Err(format!("refusing build id {id}"));
    }
    let cache = absolute_dir(cache.to_path_buf());
    let target = cache.join(kind).join(id);
    if target
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(format!(
            "refusing to touch {} outside the cache",
            target.display()
        ));
    }
    let resolved = absolute_dir(target.clone());
    if !resolved.starts_with(&cache) {
        return Err(format!(
            "refusing to touch {} outside the cache",
            target.display()
        ));
    }
    refuse_reparse(&cache, &target)?;
    Ok(target)
}

/// Walks from the cache down to `target`. An intermediate symlink would make
/// a later check follow it, so each existing component is examined first.
/// The cache root itself is included: a symlinked root would make every
/// later path look like it stayed inside the cache.
fn refuse_reparse(cache: &Path, target: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(cache) {
        Ok(meta) if is_reparse(&meta) => {
            return Err(format!(
                "refusing to use {}: it is a symlink",
                cache.display()
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", cache.display())),
    }
    let rest = target
        .strip_prefix(cache)
        .map_err(|_| format!("refusing to touch {} outside the cache", target.display()))?;
    let mut prefix = cache.to_path_buf();
    for component in rest.components() {
        prefix.push(component);
        match std::fs::symlink_metadata(&prefix) {
            Ok(meta) if is_reparse(&meta) => {
                return Err(format!(
                    "refusing to use {}: it is a symlink",
                    prefix.display()
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(format!("{}: {e}", prefix.display())),
        }
    }
    Ok(())
}

/// The same link check as `managed`, repeated immediately before a delete.
pub fn recheck(cache: &Path, target: &Path) -> Result<(), String> {
    let cache = absolute_dir(cache.to_path_buf());
    refuse_reparse(&cache, target)
}

pub fn metadata_is_link(meta: &std::fs::Metadata) -> bool {
    is_reparse(meta)
}

/// A name that does not exist yet, in `dir`, for `create_new` followed by rename.
pub fn unique_temp(dir: &Path, label: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    dir.join(format!(".{label}.{}.{nanos}.{n}.tmp", std::process::id()))
}

/// Moves `tmp` onto `dest`. On Unix, rename replaces a symlink without
/// following it. On Windows, rename will not replace an existing file, so
/// that file (or symlink) is unlinked first and the rename is retried.
pub fn replace_file(tmp: &Path, dest: &Path) -> Result<(), String> {
    match std::fs::rename(tmp, dest) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::remove_file(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            std::fs::rename(tmp, dest).map_err(|e| format!("{}: {e}", dest.display()))
        }
        Err(err) => Err(format!("{}: {err}", dest.display())),
    }
}

/// Shown when a Windows `AXIO_DEV_CACHE` is not the per-user default.
/// ax-dev does not change that folder's ACL.
pub fn custom_cache_warning(windows: bool, custom: bool) -> Option<&'static str> {
    if windows && custom {
        Some("AXIO_DEV_CACHE is a custom folder; ax-dev relies on that folder's permissions")
    } else {
        None
    }
}

/// Creates the cache root, or checks an existing one.
///
/// A new directory is mode 0700 on Unix. An existing directory is refused
/// when it is a symlink, or on Unix when it is not owned by this user or
/// not mode 0700. It is not chmodded: the message says how to fix it.
/// On Windows the default folder inherits a per-user ACL and is accepted.
/// A custom `AXIO_DEV_CACHE` there returns a warning instead of a DACL change.
pub fn prepare_cache(path: &Path) -> Result<Option<String>, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if is_reparse(&meta) => Err(format!(
            "refusing to use cache directory {}: it is a symlink",
            path.display()
        )),
        Ok(meta) if !meta.is_dir() => Err(format!(
            "refusing to use cache directory {}: it is not a directory",
            path.display()
        )),
        Ok(meta) => check_existing(path, &meta),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            create_private(path)?;
            Ok(cache_warning())
        }
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn cache_warning() -> Option<String> {
    custom_cache_warning(cfg!(windows), std::env::var_os("AXIO_DEV_CACHE").is_some())
        .map(str::to_string)
}

fn create_private(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    create_private_dir(path)
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let mut builder = std::fs::DirBuilder::new();
    builder.mode(0o700);
    match builder.create(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return check_existing_path(path);
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    }
    // DirBuilder applies the umask. This directory was just created here,
    // so forcing 0700 does not chmod a folder the user pointed at.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(windows)]
fn create_private_dir(path: &Path) -> Result<(), String> {
    match std::fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => check_existing_path(path),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn check_existing_path(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if is_reparse(&meta) {
        return Err(format!(
            "refusing to use cache directory {}: it is a symlink",
            path.display()
        ));
    }
    if !meta.is_dir() {
        return Err(format!(
            "refusing to use cache directory {}: it is not a directory",
            path.display()
        ));
    }
    check_existing(path, &meta).map(|_| ())
}

#[cfg(unix)]
fn check_existing(path: &Path, meta: &std::fs::Metadata) -> Result<Option<String>, String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mode = meta.permissions().mode() & 0o777;
    let uid = meta.uid();
    let ours = current_uid()?;
    if uid != ours {
        return Err(format!(
            "cache directory {} is owned by uid {uid}, not you. Fix it with: sudo chown \"$(id -un)\" '{}' && chmod 700 '{}'",
            path.display(),
            path.display(),
            path.display()
        ));
    }
    if mode != 0o700 {
        return Err(format!(
            "cache directory {} is mode {mode:o}; it must be 0700 so other users cannot write to it. Fix it with: chmod 700 '{}'",
            path.display(),
            path.display()
        ));
    }
    Ok(None)
}

#[cfg(windows)]
fn check_existing(_path: &Path, _meta: &std::fs::Metadata) -> Result<Option<String>, String> {
    Ok(cache_warning())
}

#[cfg(unix)]
fn current_uid() -> Result<u32, String> {
    use std::os::unix::fs::MetadataExt;
    use std::sync::OnceLock;
    static UID: OnceLock<u32> = OnceLock::new();
    if let Some(uid) = UID.get() {
        return Ok(*uid);
    }
    let probe = unique_temp(std::env::temp_dir().as_path(), "uid");
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .map_err(|e| format!("could not check the current user: {e}"))?;
    let uid = file
        .metadata()
        .map(|meta| meta.uid())
        .map_err(|e| format!("could not check the current user: {e}"));
    drop(file);
    let _ = std::fs::remove_file(&probe);
    let uid = uid?;
    Ok(*UID.get_or_init(|| uid))
}

/// The agent directory the dev build gets as `AXIO_HOME`.
pub fn dev_home(cache: &Path) -> PathBuf {
    cache.join("home")
}

/// The release's agent directory: `AXIO_HOME` when the user set it, otherwise
/// `<user home>/.axio/agent`. Same rule as `axio_core::context::agent_dir`.
pub fn release_agent(axio_home: Option<&Path>, user_home: &Path) -> PathBuf {
    match axio_home {
        Some(dir) => dir.to_path_buf(),
        None => user_home.join(".axio").join("agent"),
    }
}

pub fn release_agent_dir() -> PathBuf {
    let user = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .unwrap_or_else(|| ".".into());
    release_agent(
        std::env::var_os("AXIO_HOME").map(PathBuf::from).as_deref(),
        Path::new(&user),
    )
}

pub fn repo_dir(cache: &Path) -> PathBuf {
    cache.join("src")
}

pub fn tree_dir(cache: &Path, id: &str) -> PathBuf {
    cache.join("trees").join(id)
}

pub fn bin_dir(cache: &Path, id: &str) -> PathBuf {
    cache.join("bin").join(id)
}

/// `axio`, never `ax-dev` or `axio-<profile>`: the file name is what axio
/// reads as a profile command (`axio-full`, `ax-min`).
pub fn axio_bin_name() -> &'static str {
    if cfg!(windows) { "axio.exe" } else { "axio" }
}

pub fn binary(cache: &Path, id: &str) -> PathBuf {
    bin_dir(cache, id).join(axio_bin_name())
}

/// `axio` on `PATH`, then `ax`. Skips a copy inside the cache.
pub fn find_release(path: impl AsRef<OsStr>, cache: &Path) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["axio.exe", "ax.exe"]
    } else {
        &["axio", "ax"]
    };
    for dir in std::env::split_paths(path.as_ref()) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() && !candidate.starts_with(cache) {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_home_is_not_the_release_home() {
        let user = Path::new("/Users/ada");
        let cache = Path::new("/tmp/axio-dev-cache");
        assert_eq!(dev_home(cache), cache.join("home"));
        assert_eq!(release_agent(None, user), user.join(".axio").join("agent"));
        assert_ne!(dev_home(cache), release_agent(None, user));
        assert_eq!(
            release_agent(Some(Path::new("/custom/agent")), user),
            PathBuf::from("/custom/agent")
        );
    }

    #[test]
    fn finds_axio_on_path_and_skips_the_cache() {
        let root = std::env::temp_dir().join(format!("ax-dev-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("bin");
        let cache = root.join("cache");
        std::fs::create_dir_all(cache.join("bin")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let name = if cfg!(windows) { "axio.exe" } else { "axio" };
        std::fs::write(bin.join(name), b"#!/bin/sh\n").unwrap();
        std::fs::write(cache.join("bin").join(name), b"#!/bin/sh\n").unwrap();
        let path = std::env::join_paths([cache.join("bin"), bin.clone()]).unwrap();
        let found = find_release(&path, &cache).unwrap();
        assert_eq!(found, bin.join(name));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_relative_cache_path_is_absolute() {
        let abs = absolute_dir(PathBuf::from("rel-axio-dev"));
        assert!(abs.is_absolute());
        assert!(abs.ends_with("rel-axio-dev"));
    }

    #[test]
    fn build_ids_are_a_single_safe_path_component() {
        assert!(valid_id("0123456789abcdef0123456789abcdef01234567"));
        assert!(valid_id("0.13.2-dev.4"));
        assert!(valid_id("0.13.2-dev.4+ff5c632"));
        assert!(valid_id("#173"));
        assert!(!valid_id(""));
        assert!(!valid_id("."));
        assert!(!valid_id(".."));
        assert!(!valid_id("../../victim"));
        assert!(!valid_id(r"..\victim"));
        assert!(!valid_id("ABC1234"));
        assert!(!valid_id("nested/id"));
    }

    #[test]
    fn a_custom_windows_cache_warns_that_its_permissions_are_outside_ax_dev() {
        let msg = custom_cache_warning(true, true).unwrap();
        assert!(msg.contains("AXIO_DEV_CACHE"), "{msg}");
        assert!(msg.contains("permissions"), "{msg}");
        assert!(custom_cache_warning(true, false).is_none());
        assert!(custom_cache_warning(false, true).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn the_cache_root_is_created_private_and_an_open_one_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!(
            "ax-dev-private-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let cache = root.join("cache");
        assert!(prepare_cache(&cache).unwrap().is_none());
        let mode = std::fs::metadata(&cache).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert!(prepare_cache(&cache).unwrap().is_none());
        assert_eq!(
            std::fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o700
        );

        let open = root.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err = prepare_cache(&open).unwrap_err();
        assert!(err.contains("chmod 700"), "{err}");
        assert_eq!(
            std::fs::metadata(&open).unwrap().permissions().mode() & 0o777,
            0o755,
            "an existing directory was chmodded"
        );

        let real = root.join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(real.join("keep"), b"keep").unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let err = prepare_cache(&link).unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        assert_eq!(std::fs::read(real.join("keep")).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn managed_paths_reject_a_traversal_id() {
        let root = std::env::temp_dir().join(format!("ax-dev-managed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache = root.join("cache");
        std::fs::create_dir_all(cache.join("bin")).unwrap();
        let err = managed(&cache, "bin", "../../victim").unwrap_err();
        assert!(err.contains("refusing"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
