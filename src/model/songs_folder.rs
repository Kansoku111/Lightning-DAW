//! The folder songs are saved in: one folder per song, like Studio One's Songs
//! folder ("song-file/My Song/My Song.ldaw"), so its recordings, bounces, exports
//! and versions stay together with it.

use crate::model::session::{ClipContent, Session};
use crate::model::song::free_path;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// `song-file` in the project folder. `LIGHTNING_DAW_SONGS` points UI checks at
/// their own folder.
pub fn songs_folder() -> PathBuf {
    if let Some(dir) = std::env::var_os("LIGHTNING_DAW_SONGS") {
        return dir.into();
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("song-file")
}

/// Where audio of a song not saved yet goes (Documents\Lightning DAW).
pub fn unsaved_folder() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|u| u.document_dir().map(|d| d.to_path_buf()))
        .unwrap_or_else(std::env::temp_dir)
        .join("Lightning DAW")
}

/// Copies the audio the song recorded or bounced before it had a folder
/// (`unsaved`) into the song's folder ("Recordings", "Bounces" as there) and
/// points the song at the copies. The files in `unsaved` stay, other songs may
/// play them. Returns how many files were copied.
pub fn gather_media(song: &mut Session, unsaved: &Path, song_dir: &Path) -> Result<usize, String> {
    let mut moved: HashMap<PathBuf, PathBuf> = HashMap::new();
    for (file, _) in song.pool() {
        let Ok(inside) = file.strip_prefix(unsaved) else {
            continue;
        };
        let (Some(name), true) = (file.file_stem(), file.is_file()) else {
            continue;
        };
        let dir = match inside.parent() {
            Some(sub) if !sub.as_os_str().is_empty() => song_dir.join(sub),
            _ => song_dir.to_path_buf(),
        };
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("wav");
        let copy = free_path(&dir, &name.to_string_lossy(), ext, "Audio");
        std::fs::copy(&file, &copy).map_err(|e| e.to_string())?;
        moved.insert(file, copy);
    }
    let relink = |path: &mut PathBuf| {
        if let Some(copy) = moved.get(path) {
            *path = copy.clone();
        }
    };
    for track in &mut song.tracks {
        let clips = track.clips.iter_mut().chain(track.layers.iter_mut().flat_map(|l| &mut l.clips));
        for clip in clips {
            if let ClipContent::Audio { path, .. } = &mut clip.content {
                relink(path);
            }
        }
    }
    song.bends.iter_mut().for_each(|b| relink(&mut b.path));
    song.melodyne.iter_mut().for_each(|m| relink(&mut m.path));
    Ok(moved.len())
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

    #[test]
    fn audio_recorded_before_saving_goes_into_the_song_folder() {
        use crate::model::bend::Bend;
        use crate::model::session::{Clip, TrackKind};
        let root = std::env::temp_dir().join(format!("ldaw_gather_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let unsaved = root.join("Unsaved");
        let song_dir = root.join("Songs").join("My Song");
        let take = unsaved.join("Recordings").join("Vocal.wav");
        let elsewhere = root.join("Loops").join("Beat.wav");
        for f in [&take, &elsewhere] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "RIFF").unwrap();
        }
        // A file of that name is already in the song's Recordings
        std::fs::create_dir_all(song_dir.join("Recordings")).unwrap();
        std::fs::write(song_dir.join("Recordings").join("Vocal.wav"), "old").unwrap();

        let mut song = Session::new_song();
        let mut t = song.create_track("Vocal", TrackKind::Audio);
        let audio = |path: &Path| ClipContent::Audio { path: path.to_path_buf(), offset_sec: 0.0 };
        t.clips.push(Clip::new(1, "Vocal", audio(&take)));
        t.clips.push(Clip::new(2, "Vocal", audio(&take)));
        t.clips.push(Clip::new(3, "Beat", audio(&elsewhere)));
        song.tracks.push(t);
        song.bends.push(Bend { path: take.clone(), markers: Vec::new() });

        assert_eq!(gather_media(&mut song, &unsaved, &song_dir), Ok(1));
        let copy = song_dir.join("Recordings").join("Vocal (2).wav");
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "RIFF");
        assert!(take.exists(), "the original stays for other songs");
        let paths: Vec<PathBuf> = song.pool().into_iter().map(|(p, _)| p).collect();
        assert!(paths.contains(&copy) && paths.contains(&elsewhere) && !paths.contains(&take));
        assert_eq!(song.bends[0].path, copy);
        let _ = std::fs::remove_dir_all(&root);
    }
}
