use crate::model::plugin::{encode_cid_hex, PluginCategory, PluginDescriptor, PluginFormat};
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

/// Scan the given folders for `.vst3` plugins, in this process (used for
/// a single vendor folder, as for Melodyne).
pub fn scan_vst3_paths(roots: &[PathBuf]) -> Vec<PluginDescriptor> {
    let mut found = Vec::new();
    for root in roots {
        collect_entries(root, &mut found);
    }
    let mut results: Vec<_> = found
        .iter()
        .filter(|p| is_vst3(p))
        .filter_map(|p| inspect_path(p).ok())
        .flatten()
        .collect();
    sort_plugins(&mut results);
    results
}

pub struct ScanResult {
    pub plugins: Vec<PluginDescriptor>,
    /// Plugins that crashed, hung or refused to load
    pub failed: Vec<PathBuf>,
}

/// Finds the VST3 and VST2 plugins in `roots`, as Studio One does. Entries of
/// `cached` whose file is still there are kept without loading them again;
/// paths in `skip` (earlier failures) are not tried again. The rest are
/// loaded one by one in a child process, so a plugin that crashes or hangs
/// only costs itself.
pub fn scan_plugins(roots: &[PathBuf], cached: &[PluginDescriptor], skip: &[PathBuf]) -> ScanResult {
    let mut entries = Vec::new();
    for root in roots {
        collect_entries(root, &mut entries);
    }
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    let skip: std::collections::HashSet<String> = skip.iter().map(|p| key(p)).collect();

    let mut plugins = Vec::new();
    let mut failed = Vec::new();
    let mut to_scan = Vec::new();
    for entry in entries {
        let k = key(&entry);
        let known: Vec<_> = cached
            .iter()
            .filter(|d| key(&d.path) == k && d.binary_path.exists())
            .cloned()
            .collect();
        if !known.is_empty() {
            plugins.extend(known);
        } else if skip.contains(&k) {
            failed.push(entry);
        } else if is_vst3(&entry) || super::vst2::is_vst2_dll(&entry) {
            to_scan.push(entry);
        }
    }
    let (mut found, mut broken) = scan_out_of_process(&to_scan);
    plugins.append(&mut found);
    failed.append(&mut broken);

    drop_shadowed_vst2(&mut plugins);
    sort_plugins(&mut plugins);
    ScanResult { plugins, failed }
}

fn is_vst3(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("vst3"))
}

fn is_dll(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
}

/// Loads one plugin file and lists the plugins in it.
pub fn inspect_path(path: &Path) -> Result<Vec<PluginDescriptor>, String> {
    if is_vst3(path) {
        let binary = resolve_vst3_binary(path).ok_or("no binary in the bundle")?;
        inspect_vst3_binary(path, &binary)
    } else {
        super::vst2::inspect(path)
    }
}

/// A plugin that exists as VST3 too is listed once, as VST3 (Studio One
/// hides such VST2 versions the same way).
fn drop_shadowed_vst2(plugins: &mut Vec<PluginDescriptor>) {
    let norm = |name: &str| -> String {
        name.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let vst3: std::collections::HashSet<String> = plugins
        .iter()
        .filter(|d| d.format == PluginFormat::Vst3)
        .map(|d| norm(&d.name))
        .collect();
    let mut seen = std::collections::HashSet::new();
    plugins.retain(|d| {
        d.format == PluginFormat::Vst3 || (!vst3.contains(&norm(&d.name)) && seen.insert(norm(&d.name)))
    });
}

fn sort_plugins(results: &mut [PluginDescriptor]) {
    // Instruments, then Effects, alphabetically within each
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
}

/// `.vst3` bundles and `.dll` files under `dir`; bundles are not entered.
fn collect_entries(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        if is_vst3(&path) || is_dll(&path) {
            out.push(path);
        } else if path.is_dir() {
            collect_entries(&path, out);
        }
    }
}

// ---- Scanning in a child process ------------------------------------------

/// The flag that starts the app as a scanner.
pub const SCAN_CHILD_FLAG: &str = "--scan-plugins";
const RESULT_MARK: &str = "\u{1}LDSCAN ";
/// The longest one plugin may take to load before it counts as hung.
const PLUGIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(serde::Serialize, serde::Deserialize)]
enum ChildResult {
    Ok(Vec<PluginDescriptor>),
    Err(String),
}

/// The scanner process: reads plugin paths from stdin, one per line, and
/// writes one marked result line per path to stdout.
pub fn run_scan_child() {
    use std::io::{BufRead, Write};
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        use windows_sys::Win32::System::Diagnostics::Debug::{
            SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
        };
        // A crash ends the process quietly; the parent notices and goes on
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
    }
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let path = PathBuf::from(line.trim());
        let result = match inspect_path(&path) {
            Ok(descs) => ChildResult::Ok(descs),
            Err(e) => ChildResult::Err(e),
        };
        let json = serde_json::to_string(&result).unwrap_or_default();
        let _ = writeln!(stdout, "\n{RESULT_MARK}{json}");
        let _ = stdout.flush();
    }
}

fn scan_out_of_process(paths: &[PathBuf]) -> (Vec<PluginDescriptor>, Vec<PathBuf>) {
    let mut found = Vec::new();
    let mut failed = Vec::new();
    let mut next = 0;
    while next < paths.len() {
        let Some((mut child, lines)) = spawn_scanner(&paths[next..]) else {
            // No child process: scan here instead
            for p in &paths[next..] {
                match inspect_path(p) {
                    Ok(mut d) => found.append(&mut d),
                    Err(_) => failed.push(p.clone()),
                }
            }
            break;
        };
        while next < paths.len() {
            match lines.recv_timeout(PLUGIN_TIMEOUT) {
                Ok(json) => {
                    match serde_json::from_str::<ChildResult>(&json) {
                        Ok(ChildResult::Ok(mut d)) if !d.is_empty() => found.append(&mut d),
                        _ => failed.push(paths[next].clone()),
                    }
                    next += 1;
                }
                Err(_) => {
                    // Crashed or hung on this plugin: skip it, go on with the rest
                    failed.push(paths[next].clone());
                    next += 1;
                    break;
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    (found, failed)
}

fn spawn_scanner(
    paths: &[PathBuf],
) -> Option<(std::process::Child, crossbeam_channel::Receiver<String>)> {
    use std::io::{BufRead, Write};
    use std::process::{Command, Stdio};
    let exe = std::env::current_exe().ok()?;
    let mut cmd = Command::new(exe);
    cmd.arg(SCAN_CHILD_FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let list: String = paths.iter().map(|p| format!("{}\n", p.display())).collect();
    std::thread::spawn(move || {
        let _ = stdin.write_all(list.as_bytes());
    });
    let (tx, rx) = crossbeam_channel::unbounded();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            // Plugins may print to stdout too; only marked lines are results
            if let Some(at) = line.find(RESULT_MARK) {
                if tx.send(line[at + RESULT_MARK.len()..].to_string()).is_err() {
                    break;
                }
            }
        }
    });
    Some((child, rx))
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
                                    format: PluginFormat::Vst3,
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
                                format: PluginFormat::Vst3,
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

    #[test]
    fn vst2_hidden_when_vst3_exists() {
        let d = |name: &str, format| PluginDescriptor {
            name: name.into(),
            vendor: String::new(),
            category: PluginCategory::Effect,
            subcategories: String::new(),
            cid_hex: String::new(),
            path: PathBuf::from(name),
            binary_path: PathBuf::from(name),
            format,
        };
        let mut list = vec![
            d("Addictive Drums 2", PluginFormat::Vst3),
            d("Addictive Drums 2", PluginFormat::Vst2),
            d("ValhallaPlate", PluginFormat::Vst2),
            d("Valhalla Plate", PluginFormat::Vst2),
        ];
        drop_shadowed_vst2(&mut list);
        let names: Vec<_> = list.iter().map(|p| (p.name.as_str(), p.format)).collect();
        assert_eq!(
            names,
            [("Addictive Drums 2", PluginFormat::Vst3), ("ValhallaPlate", PluginFormat::Vst2)]
        );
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
