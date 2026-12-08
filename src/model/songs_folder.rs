//! The folder songs are saved in: one folder per song, like Studio One's Songs
//! folder ("song-file/My Song/My Song.ldaw"), so its recordings, bounces, exports
//! and versions stay together with it.

use std::path::{Path, PathBuf};

/// `song-file` in the project folder. `LIGHTNING_DAW_SONGS` points UI checks at
/// their own folder.
pub fn songs_folder() -> PathBuf {
    if let Some(dir) = std::env::var_os("LIGHTNING_DAW_SONGS") {
        return dir.into();
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("song-file")
}

/// Where a song picked in the save window goes: saved straight into the songs
/// folder it gets a folder of its own; anywhere else it stays where it was put.
pub fn song_path(folder: &Path, picked: &Path) -> PathBuf {
    let in_root = picked.parent().is_some_and(|dir| same_dir(dir, folder));
    match picked.file_stem() {
        Some(stem) if in_root => folder.join(stem).join(picked.file_name().unwrap_or(stem)),
        _ => picked.to_path_buf(),
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.as_os_str().eq_ignore_ascii_case(b.as_os_str()),
    }
}

/// The songs in the folder and in its song folders, the latest saved first.
pub fn list_songs(folder: &Path) -> Vec<PathBuf> {
    let is_song = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ldaw"));
    let entries = |dir: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    };
    let mut songs: Vec<PathBuf> = Vec::new();
    for path in entries(folder) {
        if path.is_dir() {
            songs.extend(entries(&path).into_iter().filter(|p| p.is_file() && is_song(p)));
        } else if is_song(&path) {
            songs.push(path);
        }
    }
    let modified = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    songs.sort_by_key(|p| std::cmp::Reverse(modified(p)));
    songs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_saved_in_the_folder_get_their_own_folder() {
        let root = std::env::temp_dir().join(format!("ldaw_songs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Old Song").join("History")).unwrap();

        assert_eq!(
            song_path(&root, &root.join("My Song.ldaw")),
            root.join("My Song").join("My Song.ldaw")
        );
        // Picked inside a song folder or elsewhere: kept as picked
        let inside = root.join("Old Song").join("Take 2.ldaw");
        assert_eq!(song_path(&root, &inside), inside);
        let elsewhere = std::env::temp_dir().join("Elsewhere.ldaw");
        assert_eq!(song_path(&root, &elsewhere), elsewhere);

        // Listed: songs in song folders and loose ones, not versions or other files
        std::fs::write(root.join("Old Song").join("Old Song.ldaw"), "{}").unwrap();
        std::fs::write(root.join("Old Song").join("History").join("Old Song v1.ldaw"), "{}")
            .unwrap();
        std::fs::write(root.join("Loose.ldaw"), "{}").unwrap();
        std::fs::write(root.join("notes.txt"), "").unwrap();
        let mut names: Vec<String> = list_songs(&root)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["Loose.ldaw", "Old Song.ldaw"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
