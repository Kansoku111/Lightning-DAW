//! `.vstpreset` files: where plugins and hosts keep them, and what is in them.

use std::path::{Path, PathBuf};

pub struct Preset {
    /// Class of the plugin that wrote it (32 hex digits)
    pub class_id: String,
    pub component: Vec<u8>,
    pub controller: Option<Vec<u8>>,
}

/// Reads the header and the chunk list of a `.vstpreset`.
pub fn parse(bytes: &[u8]) -> Option<Preset> {
    let at = |from: usize, len: usize| bytes.get(from..from.checked_add(len)?);
    let int = |from: usize| -> Option<usize> {
        usize::try_from(i64::from_le_bytes(at(from, 8)?.try_into().ok()?)).ok()
    };
    if at(0, 4)? != b"VST3" {
        return None;
    }
    let class_id = std::str::from_utf8(at(8, 32)?).ok()?.to_ascii_uppercase();
    let list = int(40)?;
    if at(list, 4)? != b"List" {
        return None;
    }
    let count = u32::from_le_bytes(at(list + 4, 4)?.try_into().ok()?) as usize;
    let (mut component, mut controller) = (None, None);
    for entry in 0..count.min(128) {
        let from = list + 8 + entry * 20;
        let chunk = at(int(from + 4)?, int(from + 12)?)?.to_vec();
        match at(from, 4)? {
            b"Comp" => component = Some(chunk),
            b"Cont" => controller = Some(chunk),
            _ => {}
        }
    }
    Some(Preset {
        class_id,
        component: component?,
        controller,
    })
}

/// Whether a preset's class is this plugin's (`cid_hex`: the bytes of its id in
/// order; files written on Windows store the first three groups swapped).
pub fn same_class(class_id: &str, cid_hex: &str) -> bool {
    let cid = cid_hex.to_ascii_uppercase();
    if class_id == cid {
        return true;
    }
    if cid.len() != 32 || !cid.is_ascii() {
        return false;
    }
    let pairs: Vec<&str> = (0..16).map(|i| &cid[i * 2..i * 2 + 2]).collect();
    let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
    class_id == order.iter().map(|&i| pairs[i]).collect::<String>()
}

/// The standard preset folders of Windows.
fn roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(docs) = directories::UserDirs::new().and_then(|d| d.document_dir().map(PathBuf::from))
    {
        out.push(docs);
    }
    for var in ["APPDATA", "ProgramData", "CommonProgramFiles"] {
        if let Some(dir) = std::env::var_os(var) {
            out.push(PathBuf::from(dir));
        }
    }
    out.into_iter().map(|d| d.join("VST3 Presets")).collect()
}

fn collect(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            if depth < 4 {
                collect(&path, depth + 1, out);
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("vstpreset"))
        {
            out.push(path);
        }
    }
}

/// The preset files of a plugin, by name.
pub fn files(vendor: &str, plugin: &str) -> Vec<PathBuf> {
    let safe = |s: &str| -> String {
        s.chars()
            .map(|c| if "<>:\"/\\|?*".contains(c) { '_' } else { c })
            .collect()
    };
    let mut out = Vec::new();
    for root in roots() {
        collect(&root.join(safe(vendor)).join(safe(plugin)), 0, &mut out);
    }
    out.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut out = b"VST3".to_vec();
        out.extend(1_i32.to_le_bytes());
        out.extend(b"0123456789ABCDEF0123456789ABCDEF");
        let data: usize = chunks.iter().map(|c| c.1.len()).sum();
        out.extend((48 + data as i64).to_le_bytes());
        let mut offsets = Vec::new();
        for (_, bytes) in chunks {
            offsets.push(out.len() as i64);
            out.extend_from_slice(bytes);
        }
        out.extend(b"List");
        out.extend((chunks.len() as i32).to_le_bytes());
        for ((id, bytes), offset) in chunks.iter().zip(offsets) {
            out.extend_from_slice(*id);
            out.extend(offset.to_le_bytes());
            out.extend((bytes.len() as i64).to_le_bytes());
        }
        out
    }

    #[test]
    fn reads_the_state_chunks() {
        let bytes = file(&[(b"Comp", b"abc"), (b"Cont", b"de"), (b"Info", b"<x/>")]);
        let p = parse(&bytes).unwrap();
        assert_eq!(p.class_id, "0123456789ABCDEF0123456789ABCDEF");
        assert_eq!(p.component, b"abc");
        assert_eq!(p.controller.as_deref(), Some(b"de".as_slice()));
        assert!(parse(&bytes[..bytes.len() - 4]).is_none());
        assert!(parse(b"nothing").is_none());
    }

    #[test]
    fn class_ids_match_either_byte_order() {
        let cid = "00112233445566778899aabbccddeeff";
        assert!(same_class("00112233445566778899AABBCCDDEEFF", cid));
        assert!(same_class("33221100554477668899AABBCCDDEEFF", cid));
        assert!(!same_class("FFFFFFFF554477668899AABBCCDDEEFF", cid));
    }
}
