use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::PathBuf;

use super::Places;

fn places(pairs: &[(&str, &str)]) -> io::Result<Places> {
    Places::from_lookup(&|name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| OsString::from(value))
    })
}

fn path(text: &str) -> Option<PathBuf> {
    Some(PathBuf::from(text))
}

#[cfg(unix)]
#[test]
fn configuration_and_data_follow_the_override_then_the_platform_directories() {
    let profile = ("HOME", "/srv/profile");
    let moved = places(&[("AXIO_DIR", "/srv/axio"), profile]).unwrap();
    assert_eq!(moved.config, path("/srv/axio"));
    assert_eq!(moved.data, path("/srv/axio"));
    assert_eq!(moved.home, path("/srv/profile"));

    let platform = places(&[
        ("XDG_CONFIG_HOME", "/srv/config"),
        ("XDG_DATA_HOME", "/srv/data"),
        profile,
    ])
    .unwrap();
    assert_eq!(platform.config, path("/srv/config/axio"));
    assert_eq!(platform.data, path("/srv/data/axio"));

    // Relative platform variables, an empty override and an earlier
    // release's variable are ignored.
    let defaults = places(&[
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("AXIO_DIR", ""),
        ("AXIO_HOME", "/srv/earlier"),
        profile,
    ])
    .unwrap();
    assert_eq!(defaults.config, path("/srv/profile/.config/axio"));
    assert_eq!(defaults.data, path("/srv/profile/.local/share/axio"));

    // A relative override is refused rather than read from somewhere the
    // user did not mean.
    let relative = places(&[("AXIO_DIR", "axio"), profile]).unwrap_err();
    assert_eq!(relative.kind(), io::ErrorKind::InvalidInput);
    assert!(relative.to_string().contains("AXIO_DIR"));

    assert_eq!(places(&[]).unwrap(), Places::default());
    assert_eq!(places(&[("HOME", "profile")]).unwrap().home, None);
}

#[cfg(windows)]
#[test]
fn configuration_and_data_follow_the_override_then_the_platform_directories() {
    let roaming = ("APPDATA", r"D:\profile\AppData\Roaming");
    let local = ("LOCALAPPDATA", r"D:\profile\AppData\Local");
    let moved = places(&[("AXIO_DIR", r"D:\axio"), roaming, local]).unwrap();
    assert_eq!(moved.config, path(r"D:\axio"));
    assert_eq!(moved.data, path(r"D:\axio"));
    let platform = places(&[roaming, local, ("USERPROFILE", r"D:\profile")]).unwrap();
    assert_eq!(platform.config, path(r"D:\profile\AppData\Roaming\axio"));
    assert_eq!(platform.data, path(r"D:\profile\AppData\Local\axio"));
    assert_eq!(platform.home, path(r"D:\profile"));
    let relative = places(&[("AXIO_DIR", "axio"), roaming]).unwrap_err();
    assert_eq!(relative.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(places(&[]).unwrap(), Places::default());
}

/// A private folder removed on drop, with a canonical path.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let path = std::env::temp_dir().join(format!("axio-places-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Scratch(fs::canonicalize(path).unwrap())
    }

    fn folder(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(&path).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_project_is_the_repository_root_or_the_folder_but_never_home() {
    let scratch = Scratch::new("project");
    let home = scratch.folder("home");
    let places = Places {
        home: Some(home.clone()),
        ..Places::default()
    };
    // Outside a repository, the working directory is the project.
    let loose = scratch.folder("home/loose/deeper");
    assert_eq!(places.project(&loose), Some(loose.clone()));
    // Inside one, the repository root is, whatever the marker.
    for marker in [".git", ".hg", ".jj"] {
        let root = scratch.folder(&format!("home/repo{marker}"));
        fs::create_dir(root.join(marker)).unwrap();
        let work = scratch.folder(&format!("home/repo{marker}/src/inner"));
        assert_eq!(places.project(&work), Some(root));
    }
    // The home folder is never a project: neither as the working
    // directory, nor as the root of a repository that holds it.
    assert_eq!(places.project(&home), None);
    fs::create_dir(home.join(".git")).unwrap();
    assert_eq!(places.project(&loose), None);
    // Without a home folder, nothing is excluded.
    assert_eq!(Places::default().project(&home), Some(home.clone()));
}
