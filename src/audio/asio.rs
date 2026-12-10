//! ASIO playback and input, talking to the driver's COM object directly, so
//! the build needs no SDK. Callbacks carry no context, so one stream at a time.

use crossbeam_channel::Sender;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::Arc;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Com::{
    CLSIDFromString, CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    RRF_RT_REG_SZ,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

type Long = i32;
const ASE_OK: Long = 0;
const ASE_SUCCESS: Long = 0x3f48_47a0;

pub type Render = Box<dyn FnMut(usize, &mut [f32], &mut [f32]) + Send>;

#[repr(C)]
struct Iasio {
    vtbl: *const Vtbl,
}

type This = *mut Iasio;

#[repr(C)]
struct Vtbl {
    _query_interface: usize,
    _add_ref: usize,
    release: unsafe extern "system" fn(This) -> u32,
    init: unsafe extern "system" fn(This, *mut c_void) -> Long,
    _get_driver_name: usize,
    _get_driver_version: usize,
    get_error_message: unsafe extern "system" fn(This, *mut u8),
    start: unsafe extern "system" fn(This) -> Long,
    stop: unsafe extern "system" fn(This) -> Long,
    get_channels: unsafe extern "system" fn(This, *mut Long, *mut Long) -> Long,
    _get_latencies: usize,
    get_buffer_size:
        unsafe extern "system" fn(This, *mut Long, *mut Long, *mut Long, *mut Long) -> Long,
    can_sample_rate: unsafe extern "system" fn(This, f64) -> Long,
    get_sample_rate: unsafe extern "system" fn(This, *mut f64) -> Long,
    set_sample_rate: unsafe extern "system" fn(This, f64) -> Long,
    _get_clock_sources: usize,
    _set_clock_source: usize,
    _get_sample_position: usize,
    get_channel_info: unsafe extern "system" fn(This, *mut ChannelInfo) -> Long,
    create_buffers:
        unsafe extern "system" fn(This, *mut BufferInfo, Long, Long, *const Callbacks) -> Long,
    dispose_buffers: unsafe extern "system" fn(This) -> Long,
    control_panel: unsafe extern "system" fn(This) -> Long,
    _future: usize,
    output_ready: unsafe extern "system" fn(This) -> Long,
}

#[repr(C)]
struct ChannelInfo {
    channel: Long,
    is_input: Long,
    is_active: Long,
    channel_group: Long,
    sample_type: Long,
    name: [u8; 32],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BufferInfo {
    is_input: Long,
    channel: Long,
    buffers: [*mut c_void; 2],
}

#[repr(C)]
struct Callbacks {
    buffer_switch: extern "C" fn(Long, Long),
    sample_rate_did_change: extern "C" fn(f64),
    asio_message: extern "C" fn(Long, Long, *mut c_void, *mut f64) -> Long,
    buffer_switch_time_info: extern "C" fn(*mut c_void, Long, Long) -> *mut c_void,
}

static CALLBACKS: Callbacks = Callbacks {
    buffer_switch,
    sample_rate_did_change,
    asio_message,
    buffer_switch_time_info,
};

/// What the driver's thread works on; set while the stream runs.
static RT: AtomicPtr<Rt> = AtomicPtr::new(std::ptr::null_mut());

struct Chan {
    buffers: [*mut c_void; 2],
    format: Format,
}

struct Rt {
    ins: Vec<Chan>,
    outs: Vec<Chan>,
    frames: usize,
    render: Render,
    in_tx: Sender<Vec<f32>>,
    tmp_l: Vec<f32>,
    tmp_r: Vec<f32>,
    beat: Arc<AtomicU64>,
    fault: Arc<AtomicBool>,
    driver: This,
    output_ready: bool,
}

impl Rt {
    fn process(&mut self, half: usize) {
        self.beat.fetch_add(1, Ordering::Relaxed);
        let n = self.frames;
        if let Some(first) = self.ins.first() {
            let second = self.ins.get(1).unwrap_or(first);
            let mut stereo = Vec::with_capacity(n * 2);
            for i in 0..n {
                stereo.push(first.format.read(first.buffers[half], i));
                stereo.push(second.format.read(second.buffers[half], i));
            }
            let _ = self.in_tx.try_send(stereo);
        }
        (self.render)(n, &mut self.tmp_l[..], &mut self.tmp_r[..]);
        for (c, ch) in self.outs.iter().enumerate() {
            let src = if c == 0 { &self.tmp_l } else { &self.tmp_r };
            for (i, &v) in src.iter().enumerate() {
                ch.format.write(ch.buffers[half], i, v);
            }
        }
        if self.output_ready {
            // SAFETY: the driver outlives the running stream
            unsafe { ((*(*self.driver).vtbl).output_ready)(self.driver) };
        }
    }
}

extern "C" fn buffer_switch(index: Long, _direct: Long) {
    let rt = RT.load(Ordering::Acquire);
    if !rt.is_null() {
        // SAFETY: only the driver's thread runs this, and only between start and stop
        unsafe { (*rt).process(index as usize & 1) };
    }
}

extern "C" fn buffer_switch_time_info(
    params: *mut c_void,
    index: Long,
    direct: Long,
) -> *mut c_void {
    buffer_switch(index, direct);
    params
}

fn mark_fault() {
    let rt = RT.load(Ordering::Acquire);
    if !rt.is_null() {
        // SAFETY: as in buffer_switch; only the flag is touched
        unsafe { (*rt).fault.store(true, Ordering::Relaxed) };
    }
}

extern "C" fn sample_rate_did_change(_rate: f64) {
    mark_fault();
}

extern "C" fn asio_message(selector: Long, value: Long, _msg: *mut c_void, _opt: *mut f64) -> Long {
    match selector {
        // Which messages are understood
        1 => (2..=6).contains(&value) as Long,
        // Host engine version
        2 => 2,
        // Reset request, buffer size change: open again
        3 | 4 => {
            mark_fault();
            1
        }
        // Resync, latencies changed
        5 | 6 => 1,
        _ => 0,
    }
}

#[derive(Clone, Copy)]
enum Format {
    I16,
    I24,
    /// 32-bit container whose top bit sits at bit 31, 23, 19, 17 or 15
    I32(f32),
    F32,
    F64,
}

impl Format {
    fn from_asio(t: Long) -> Option<Self> {
        Some(match t {
            16 => Self::I16,
            17 => Self::I24,
            18 => Self::I32(2_147_483_648.0),
            19 => Self::F32,
            20 => Self::F64,
            24 => Self::I32(32_768.0),
            25 => Self::I32(131_072.0),
            26 => Self::I32(524_288.0),
            27 => Self::I32(8_388_608.0),
            _ => return None,
        })
    }

    fn read(self, buf: *mut c_void, i: usize) -> f32 {
        // SAFETY: i is below the buffer length the driver allocated
        unsafe {
            match self {
                Self::I16 => *(buf as *const i16).add(i) as f32 / 32_768.0,
                Self::I24 => {
                    let p = (buf as *const u8).add(i * 3);
                    let v = i32::from_le_bytes([0, *p, *p.add(1), *p.add(2)]);
                    v as f32 / 2_147_483_648.0
                }
                Self::I32(full) => *(buf as *const i32).add(i) as f32 / full,
                Self::F32 => *(buf as *const f32).add(i),
                Self::F64 => *(buf as *const f64).add(i) as f32,
            }
        }
    }

    fn write(self, buf: *mut c_void, i: usize, v: f32) {
        let v = v.clamp(-1.0, 1.0);
        // SAFETY: as in read
        unsafe {
            match self {
                Self::I16 => *(buf as *mut i16).add(i) = (v * 32_767.0) as i16,
                Self::I24 => {
                    let b = ((v * 8_388_607.0) as i32).to_le_bytes();
                    let p = (buf as *mut u8).add(i * 3);
                    *p = b[0];
                    *p.add(1) = b[1];
                    *p.add(2) = b[2];
                }
                Self::I32(full) => {
                    *(buf as *mut i32).add(i) = (v as f64 * (full as f64 - 1.0)) as i32
                }
                Self::F32 => *(buf as *mut f32).add(i) = v,
                Self::F64 => *(buf as *mut f64).add(i) = v as f64,
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Installed ASIO drivers: name and class id, from the registry.
fn installed() -> Vec<(String, GUID)> {
    let mut out = Vec::new();
    // SAFETY: plain registry reads into buffers we own
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        let path = wide("SOFTWARE\\ASIO");
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            let r = RegEnumKeyExW(
                key,
                i,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if r != 0 {
                break;
            }
            let mut clsid = [0u16; 64];
            let mut size = (clsid.len() * 2) as u32;
            let value = wide("CLSID");
            if RegGetValueW(
                key,
                name.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                clsid.as_mut_ptr().cast(),
                &mut size,
            ) != 0
            {
                continue;
            }
            let mut guid: GUID = std::mem::zeroed();
            if CLSIDFromString(clsid.as_ptr(), &mut guid) == 0 {
                out.push((String::from_utf16_lossy(&name[..len as usize]), guid));
            }
        }
        RegCloseKey(key);
    }
    out
}

pub fn driver_names() -> Vec<String> {
    installed().into_iter().map(|(n, _)| n).collect()
}

/// A loaded driver, released on drop.
struct Driver(This);

impl Driver {
    fn vt(&self) -> &Vtbl {
        // SAFETY: a live COM object starts with its vtable
        unsafe { &*(*self.0).vtbl }
    }

    fn error_text(&self) -> String {
        let mut buf = [0u8; 128];
        // SAFETY: the driver writes at most 124 bytes plus a terminator
        unsafe { (self.vt().get_error_message)(self.0, buf.as_mut_ptr()) };
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).trim().to_string()
    }

    fn fail(&self, what: &str) -> String {
        match self.error_text() {
            t if t.is_empty() => what.to_string(),
            t => format!("{} ({})", what, t),
        }
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        // SAFETY: we hold one reference from CoCreateInstance
        unsafe { (self.vt().release)(self.0) };
    }
}

pub struct AsioStream {
    driver: Driver,
    rt: *mut Rt,
    started: bool,
    pub name: String,
    pub sample_rate: u32,
    pub buffer_size: u32,
    pub has_input: bool,
}

impl AsioStream {
    /// Loads `name` and starts it at the rate it is set to; `make` builds
    /// the renderer for that rate.
    pub fn open(
        name: &str,
        make: impl FnOnce(u32) -> Render,
        in_tx: Sender<Vec<f32>>,
        beat: Arc<AtomicU64>,
        fault: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        if !RT.load(Ordering::Acquire).is_null() {
            return Err("ASIO はすでに使用中です".into());
        }
        let (_, clsid) = installed()
            .into_iter()
            .find(|(n, _)| n == name)
            .ok_or("ドライバが見つかりません")?;
        // SAFETY: COM calls on the UI thread with pointers we own
        unsafe {
            CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let mut ptr: *mut c_void = std::ptr::null_mut();
            // ASIO drivers use their class id as the interface id
            let hr = CoCreateInstance(
                &clsid,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &clsid,
                &mut ptr,
            );
            if hr != 0 || ptr.is_null() {
                return Err(format!("ドライバを読み込めません (0x{:08X})", hr as u32));
            }
            let driver = Driver(ptr.cast());
            let vt = driver.vt();
            let mut hwnd = GetActiveWindow();
            if hwnd.is_null() {
                hwnd = GetDesktopWindow();
            }
            if (vt.init)(driver.0, hwnd) == 0 {
                return Err(driver.fail("デバイスを開けません"));
            }

            let (mut n_in, mut n_out) = (0, 0);
            if (vt.get_channels)(driver.0, &mut n_in, &mut n_out) != ASE_OK || n_out < 1 {
                return Err(driver.fail("出力チャンネルがありません"));
            }
            let mut rate = 0.0;
            if (vt.get_sample_rate)(driver.0, &mut rate) != ASE_OK || rate < 8000.0 {
                rate = 48_000.0;
                if (vt.can_sample_rate)(driver.0, rate) != ASE_OK
                    || (vt.set_sample_rate)(driver.0, rate) != ASE_OK
                {
                    return Err(driver.fail("サンプルレートを決められません"));
                }
            }
            let (mut min, mut max, mut pref, mut gran) = (0, 0, 0, 0);
            if (vt.get_buffer_size)(driver.0, &mut min, &mut max, &mut pref, &mut gran) != ASE_OK
                || pref < 1
            {
                return Err(driver.fail("バッファサイズを取得できません"));
            }

            let mut infos: Vec<BufferInfo> = Vec::new();
            for c in 0..n_in.min(2) {
                infos.push(BufferInfo {
                    is_input: 1,
                    channel: c,
                    buffers: [std::ptr::null_mut(); 2],
                });
            }
            for c in 0..n_out.min(2) {
                infos.push(BufferInfo {
                    is_input: 0,
                    channel: c,
                    buffers: [std::ptr::null_mut(); 2],
                });
            }
            let mut formats = Vec::with_capacity(infos.len());
            for b in &infos {
                let mut ci = ChannelInfo {
                    channel: b.channel,
                    is_input: b.is_input,
                    is_active: 0,
                    channel_group: 0,
                    sample_type: 0,
                    name: [0; 32],
                };
                if (vt.get_channel_info)(driver.0, &mut ci) != ASE_OK {
                    return Err(driver.fail("チャンネル情報を取得できません"));
                }
                formats.push(
                    Format::from_asio(ci.sample_type)
                        .ok_or_else(|| format!("未対応のサンプル形式です ({})", ci.sample_type))?,
                );
            }
            if (vt.create_buffers)(
                driver.0,
                infos.as_mut_ptr(),
                infos.len() as Long,
                pref,
                &CALLBACKS,
            ) != ASE_OK
            {
                return Err(driver.fail("バッファを確保できません"));
            }
            let output_ready = (vt.output_ready)(driver.0) == ASE_OK;

            let (mut ins, mut outs) = (Vec::new(), Vec::new());
            for (b, format) in infos.iter().zip(formats) {
                let ch = Chan {
                    buffers: b.buffers,
                    format,
                };
                if b.is_input != 0 {
                    ins.push(ch)
                } else {
                    outs.push(ch)
                }
            }
            let frames = pref as usize;
            let sample_rate = rate.round() as u32;
            let has_input = !ins.is_empty();
            let rt = Box::into_raw(Box::new(Rt {
                ins,
                outs,
                frames,
                render: make(sample_rate),
                in_tx,
                tmp_l: vec![0.0; frames],
                tmp_r: vec![0.0; frames],
                beat,
                fault,
                driver: driver.0,
                output_ready,
            }));
            let mut stream = Self {
                driver,
                rt,
                started: false,
                name: name.to_string(),
                sample_rate,
                buffer_size: frames as u32,
                has_input,
            };
            RT.store(rt, Ordering::Release);
            let r = (stream.driver.vt().start)(stream.driver.0);
            if r != ASE_OK && r != ASE_SUCCESS {
                return Err(stream.driver.fail("再生を開始できません"));
            }
            stream.started = true;
            Ok(stream)
        }
    }

    /// The driver's own settings window (buffer size and so on).
    pub fn control_panel(&self) {
        // SAFETY: the driver is loaded and initialised
        unsafe { (self.driver.vt().control_panel)(self.driver.0) };
    }
}

impl Drop for AsioStream {
    fn drop(&mut self) {
        let vt = self.driver.vt();
        // SAFETY: after stop the driver calls back no more, so the state can go
        unsafe {
            if self.started {
                (vt.stop)(self.driver.0);
            }
            (vt.dispose_buffers)(self.driver.0);
            RT.store(std::ptr::null_mut(), Ordering::Release);
            drop(Box::from_raw(self.rt));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_formats_round_trip() {
        for t in [16, 17, 18, 19, 20, 24, 25, 26, 27] {
            let f = Format::from_asio(t).unwrap();
            let mut buf = [0u64; 4];
            let p = buf.as_mut_ptr().cast::<c_void>();
            f.write(p, 1, 0.5);
            f.write(p, 2, -0.25);
            assert!((f.read(p, 1) - 0.5).abs() < 1e-3, "type {t}");
            assert!((f.read(p, 2) + 0.25).abs() < 1e-3, "type {t}");
            assert_eq!(f.read(p, 0), 0.0, "type {t}");
        }
    }

    /// Plays silence through the first installed driver for half a second.
    #[test]
    #[ignore = "needs an ASIO device"]
    fn first_driver_calls_back() {
        let name = driver_names().into_iter().next().expect("no ASIO driver");
        let beat = Arc::new(AtomicU64::new(0));
        let (tx, rx) = crossbeam_channel::bounded(64);
        let stream = AsioStream::open(
            &name,
            |_| {
                Box::new(|_, l: &mut [f32], r: &mut [f32]| {
                    l.fill(0.0);
                    r.fill(0.0);
                })
            },
            tx,
            Arc::clone(&beat),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let beats = beat.load(Ordering::Relaxed);
        println!(
            "{name}: {} Hz, {} frames, input {}, {beats} callbacks, {} input blocks",
            stream.sample_rate,
            stream.buffer_size,
            stream.has_input,
            rx.len()
        );
        drop(stream);
        assert!(beats > 10);
    }
}
