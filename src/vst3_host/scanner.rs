use crate::model::plugin::{encode_cid_hex, PluginCategory, PluginDescriptor};
use libloading::Library;
use std::path::{Path, PathBuf};
use vst3::Steinberg::{
    kResultOk, IPluginFactory, IPluginFactory2, IPluginFactory2Trait, IPluginFactoryTrait,
    PClassInfo, PClassInfo2, PFactoryInfo,
};
use vst3::ComPtr;

type GetPluginFactoryFn = unsafe extern "system" fn() -> *mut IPluginFactory;
#[cfg(windows)]
type InitDllFn = unsafe extern "system" fn() -> bool;
#[cfg(windows)]
type ExitDllFn = unsafe extern "system" fn() -> bool;

/// Scan all given root directories for `.vst3` plugins.
pub fn scan_vst3_paths(roots: &[PathBuf]) -> Vec<PluginDescriptor> {
    scan_vst3_incremental(roots, &[])
}

/// Like `scan_vst3_paths`, but reuses `cached` entries whose bundle is still
/// on disk and only loads bundles the cache does not know yet. Bundles that
/// are gone drop out. This is what runs at startup, as Studio One does.
pub fn scan_vst3_incremental(roots: &[PathBuf], cached: &[PluginDescriptor]) -> Vec<PluginDescriptor> {
    let mut bundle_paths = Vec::new();
    for root in roots {
        if root.exists() {
            collect_vst3_entries(root, &mut bundle_paths);
        }
    }

    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    let mut results = Vec::new();
    for bundle in bundle_paths {
        let k = key(&bundle);
        let known: Vec<_> = cached
            .iter()
            .filter(|d| key(&d.path) == k && d.binary_path.exists())
            .cloned()
            .collect();
        if !known.is_empty() {
            results.extend(known);
            continue;
        }
        if let Some(binary) = resolve_vst3_binary(&bundle) {
            if let Ok(mut descs) = inspect_vst3_binary(&bundle, &binary) {
                results.append(&mut descs);
            }
        }
    }

    // Sort: Instruments, then Effects, alphabetically within each
    results.sort_by(|a, b| {
        let rank = |c: PluginCategory| match c {
            PluginCategory::Instrument => 1,
            PluginCategory::Effect => 2,
            PluginCategory::Unknown => 3,
        };
        rank(a.category)
            .cmp(&rank(b.category))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    results
}

fn collect_vst3_entries(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let is_vst3 = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("vst3"))
            .unwrap_or(false);
        if is_vst3 {
            out.push(path);
        } else if path.is_dir() {
            collect_vst3_entries(&path, out);
        }
    }
}

/// Resolve the actual loadable DLL inside a `.vst3` bundle (or the file itself if legacy flat `.vst3`).
pub fn resolve_vst3_binary(bundle: &Path) -> Option<PathBuf> {
    if bundle.is_file() {
        return Some(bundle.to_path_buf());
    }
    if !bundle.is_dir() {
        return None;
    }

    #[cfg(windows)]
    let arch_dir = bundle.join("Contents").join("x86_64-win");
    #[cfg(not(windows))]
    let arch_dir = bundle.join("Contents").join("x86_64-linux");

    // The binary is normally named after the bundle; the folder can also hold
    // helper libraries (e.g. onnxruntime.dll) that must not be picked instead.
    let files: Vec<PathBuf> = std::fs::read_dir(&arch_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    let ext_is = |p: &Path, want: &str| {
        p.extension()
            .and_then(|s| s.to_str())
            .map(|e| e.eq_ignore_ascii_case(want))
            .unwrap_or(false)
    };
    let stem = bundle.file_stem().map(|s| s.to_string_lossy().to_lowercase());
    let same_stem = |p: &&PathBuf| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()) == stem;
    files
        .iter()
        .find(|p| ext_is(p, "vst3") && same_stem(p))
        .or_else(|| files.iter().find(|p| ext_is(p, "vst3")))
        .or_else(|| files.iter().find(|p| same_stem(p) && (ext_is(p, "dll") || ext_is(p, "so"))))
        .cloned()
}

/// Load a plugin binary so that DLLs shipped next to it (in the bundle's
/// arch folder) resolve, as hosts like Studio One allow.
pub(crate) fn load_plugin_library(binary: &Path) -> Result<Library, libloading::Error> {
    #[cfg(windows)]
    unsafe {
        use libloading::os::windows::{Library as WinLibrary, LOAD_WITH_ALTERED_SEARCH_PATH};
        WinLibrary::load_with_flags(binary, LOAD_WITH_ALTERED_SEARCH_PATH).map(Into::into)
    }
    #[cfg(not(windows))]
    unsafe {
        Library::new(binary)
    }
}

fn cstr_from_i8_array(buf: &[i8]) -> String {
    let ptr = buf.as_ptr();
    unsafe {
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let slice = std::slice::from_raw_parts(ptr as *const u8, len);
        String::from_utf8_lossy(slice).trim().to_string()
    }
}

fn classify_plugin(subcats: &str) -> PluginCategory {
    let lower_sub = subcats.to_ascii_lowercase();
    if lower_sub.contains("instrument") || lower_sub.contains("synth") || lower_sub.contains("sampler") {
        PluginCategory::Instrument
    } else {
        PluginCategory::Effect
    }
}

fn inspect_vst3_binary(bundle: &Path, binary: &Path) -> Result<Vec<PluginDescriptor>, String> {
    unsafe {
        let lib = load_plugin_library(binary).map_err(|e| format!("Failed to load {:?}: {}", binary, e))?;

        #[cfg(windows)]
        let mut did_init = false;
        #[cfg(windows)]
        if let Ok(init_fn) = lib.get::<InitDllFn>(b"InitDll\0") {
            did_init = init_fn();
        }

        let mut descs = Vec::new();
        if let Ok(get_factory) = lib.get::<GetPluginFactoryFn>(b"GetPluginFactory\0") {
            let raw_factory = get_factory();
            if let Some(factory) = ComPtr::<IPluginFactory>::from_raw(raw_factory) {
                let mut f_info: PFactoryInfo = std::mem::zeroed();
                let vendor = if factory.getFactoryInfo(&mut f_info) == kResultOk {
                    cstr_from_i8_array(&f_info.vendor)
                } else {
                    String::new()
                };

                let count = factory.countClasses();
                let factory2 = factory.cast::<IPluginFactory2>();

                for idx in 0..count {
                    if let Some(ref f2) = factory2 {
                        let mut info2: PClassInfo2 = std::mem::zeroed();
                        if f2.getClassInfo2(idx, &mut info2) == kResultOk {
                            let cat_str = cstr_from_i8_array(&info2.category);
                            if cat_str == "Audio Module Class" {
                                let name = cstr_from_i8_array(&info2.name);
                                let subcats = cstr_from_i8_array(&info2.subCategories);
                                let item_vendor = cstr_from_i8_array(&info2.vendor);
                                let final_vendor = if item_vendor.is_empty() {
                                    vendor.clone()
                                } else {
                                    item_vendor
                                };
                                let category = classify_plugin(&subcats);
                                descs.push(PluginDescriptor {
                                    name,
                                    vendor: final_vendor,
                                    category,
                                    subcategories: subcats,
                                    cid_hex: encode_cid_hex(&info2.cid),
                                    path: bundle.to_path_buf(),
                                    binary_path: binary.to_path_buf(),
                                });
                            }
                            continue;
                        }
                    }

                    let mut info: PClassInfo = std::mem::zeroed();
                    if factory.getClassInfo(idx, &mut info) == kResultOk {
                        let cat_str = cstr_from_i8_array(&info.category);
                        if cat_str == "Audio Module Class" {
                            let name = cstr_from_i8_array(&info.name);
                            let category = classify_plugin("");
                            descs.push(PluginDescriptor {
                                name,
                                vendor: vendor.clone(),
                                category,
                                subcategories: String::new(),
                                cid_hex: encode_cid_hex(&info.cid),
                                path: bundle.to_path_buf(),
                                binary_path: binary.to_path_buf(),
                            });
                        }
                    }
                }
                drop(factory2);
                drop(factory);
            }
        }

        #[cfg(windows)]
        if did_init {
            if let Ok(exit_fn) = lib.get::<ExitDllFn>(b"ExitDll\0") {
                let _ = exit_fn();
            }
        }

        drop(lib);
        Ok(descs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_binary_skips_helper_dlls() {
        let root = std::env::temp_dir().join(format!("ld_scan_{}", std::process::id()));
        let arch = root.join("PitchNet.vst3").join("Contents").join(if cfg!(windows) {
            "x86_64-win"
        } else {
            "x86_64-linux"
        });
        std::fs::create_dir_all(&arch).unwrap();
        std::fs::write(arch.join("onnxruntime.dll"), b"").unwrap();
        std::fs::write(arch.join("PitchNet.vst3"), b"").unwrap();
        let found = resolve_vst3_binary(&root.join("PitchNet.vst3")).unwrap();
        assert_eq!(found.file_name().unwrap(), "PitchNet.vst3");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Real-machine check: the three plugins Studio One sees but the old
    /// scanner missed. Run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn scans_studio_one_only_plugins() {
        let base = PathBuf::from(r"C:\Program Files\Common Files\VST3");
        for rel in ["buspress.vst3", "vocalpress.vst3", r"Session Loops\PitchNet.vst3"] {
            let bundle = base.join(rel);
            let bin = resolve_vst3_binary(&bundle).unwrap();
            let descs = inspect_vst3_binary(&bundle, &bin).unwrap();
            assert!(!descs.is_empty(), "{rel}");
            eprintln!("{rel}: {}", descs[0].name);
        }
    }
}
