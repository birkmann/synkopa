//! User-selected VST3 search roots. They are ordinary third-party directories:
//! only an explicit rescan may probe new modules in them.
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Serialize)]
pub struct Folders {
    supported: bool,
    standard: Vec<PathBuf>,
    custom: Vec<PathBuf>,
}

fn read(file: &Path) -> io::Result<Vec<PathBuf>> {
    match std::fs::read(file) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn file() -> io::Result<PathBuf> {
    wave_plugin_scan::data_file("vst3-folders.json").ok_or_else(|| io::Error::other("Plugin data directory unavailable"))
}

pub fn custom() -> io::Result<Vec<PathBuf>> {
    read(&file()?)
}

pub fn folders(path: Option<PathBuf>, remove: bool) -> Result<Folders, String> {
    let supported = cfg!(any(windows, target_os = "linux"));
    if !supported {
        return Ok(Folders { supported, standard: Vec::new(), custom: Vec::new() });
    }
    let standard = wave_vst3::search_folders();
    let file = file().map_err(|e| e.to_string())?;
    let custom = update(&file, &standard, path, remove).map_err(|e| e.to_string())?;
    Ok(Folders { supported, standard, custom })
}

fn update(file: &Path, standard: &[PathBuf], path: Option<PathBuf>, remove: bool) -> io::Result<Vec<PathBuf>> {
    let Some(path) = path else { return read(file) };
    let dir = file.parent().ok_or_else(|| io::Error::other("Missing settings directory"))?;
    std::fs::create_dir_all(dir)?;
    // Two running instances can edit different folders. Lock a stable sidecar because persist replaces the data file.
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(file.with_extension("lock"))?;
    lock.lock()?;
    let mut roots = read(file)?;
    if remove {
        roots.retain(|p| p != &path);
    } else {
        if !path.is_absolute() || !path.is_dir() {
            return Err(io::Error::other("Choose an existing folder"));
        }
        let target = path.canonicalize()?;
        if standard.iter().chain(&roots).any(|p| p == &path || p.canonicalize().ok().as_ref() == Some(&target)) {
            return Ok(roots);
        }
        roots.push(path);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(tmp.as_file_mut(), &roots)?;
    tmp.persist(file)?;
    Ok(roots)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folders_survive_reopening_and_removing_a_missing_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let folder = dir.path().join("custom");
        std::fs::create_dir(&folder).unwrap();
        assert!(update(&file, std::slice::from_ref(&folder), Some(folder.clone()), false).unwrap().is_empty());
        for _ in 0..2 {
            assert_eq!(update(&file, &[], Some(folder.clone()), false).unwrap(), std::slice::from_ref(&folder));
        }
        assert_eq!(read(&file).unwrap(), std::slice::from_ref(&folder));
        std::fs::remove_dir(&folder).unwrap();
        assert!(update(&file, &[], Some(folder.clone()), false).is_err());
        assert!(update(&file, &[], Some(folder), true).unwrap().is_empty());
        assert!(read(&file).unwrap().is_empty());
    }
}
