use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use std::collections::HashMap;
use std::ffi::{c_char, CStr, CString};
use vst3::Steinberg::Vst::{
    Event, IAttributeList, IAttributeListTrait, IAttributeList_::AttrID, IComponentHandler,
    IComponentHandlerTrait, IEventList, IEventListTrait, IHostApplication, IHostApplicationTrait,
    IMessage, IMessageTrait, IParamValueQueue, IParamValueQueueTrait, IParameterChanges,
    IParameterChangesTrait, ParamID, ParamValue, String128, TChar,
};
use vst3::Steinberg::{
    int32, int64, kInvalidArgument, kNotImplemented, kResultFalse, kResultOk, tresult, uint32,
    FIDString, IBStream, IBStreamTrait, IBStream_::IStreamSeekMode_, IPlugFrame, IPlugFrameTrait,
    IPlugView, IPlugViewTrait, ViewRect, TUID,
};
use vst3::{Class, ComRef, ComWrapper, Interface};

const MAX_MEMORY_STREAM_BYTES: usize = 64 * 1024 * 1024; // 64 MB safety cap

/// Host application COM object passed to VST3 `initialize()`.
pub struct HostApplication;

impl Class for HostApplication {
    type Interfaces = (IHostApplication,);
}

impl IHostApplicationTrait for HostApplication {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        if name.is_null() {
            return kInvalidArgument;
        }
        let dst = &mut *name;
        dst.fill(0);
        for (i, ch) in "Lightning DAW".encode_utf16().enumerate() {
            if i + 1 < dst.len() {
                dst[i] = ch;
            }
        }
        kResultOk
    }

    /// Plugins ask the host for message and attribute objects to talk between
    /// their halves (some use them without checking that they got one).
    unsafe fn createInstance(
        &self,
        cid: *mut TUID,
        _iid: *mut TUID,
        obj: *mut *mut c_void,
    ) -> tresult {
        if obj.is_null() {
            return kInvalidArgument;
        }
        *obj = std::ptr::null_mut();
        if cid.is_null() {
            return kInvalidArgument;
        }
        let cid: [u8; 16] = std::mem::transmute(*cid);
        let made = if cid == IMessage::IID {
            ComWrapper::new(HostMessage::default())
                .to_com_ptr::<IMessage>()
                .map(|p| p.into_raw() as *mut c_void)
        } else if cid == IAttributeList::IID {
            ComWrapper::new(HostAttributeList::default())
                .to_com_ptr::<IAttributeList>()
                .map(|p| p.into_raw() as *mut c_void)
        } else {
            None
        };
        match made {
            Some(ptr) => {
                *obj = ptr;
                kResultOk
            }
            None => kNotImplemented,
        }
    }
}

/// `IMessage`: an id and a list of attributes.
pub struct HostMessage {
    id: Mutex<Option<CString>>,
    attributes: ComWrapper<HostAttributeList>,
}

impl Default for HostMessage {
    fn default() -> Self {
        Self {
            id: Mutex::new(None),
            attributes: ComWrapper::new(HostAttributeList::default()),
        }
    }
}

impl Class for HostMessage {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for HostMessage {
    unsafe fn getMessageID(&self) -> FIDString {
        // The text lives as long as the message keeps this id
        self.id
            .lock()
            .as_ref()
            .map_or(std::ptr::null(), |id| id.as_ptr() as FIDString)
    }

    unsafe fn setMessageID(&self, id: FIDString) {
        *self.id.lock() = (!id.is_null()).then(|| CStr::from_ptr(id as *const c_char).to_owned());
    }

    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        self.attributes
            .as_com_ref::<IAttributeList>()
            .map_or(std::ptr::null_mut(), |a| a.as_ptr())
    }
}

enum Attribute {
    Int(i64),
    Float(f64),
    /// UTF-16 without the terminating zero
    Text(Vec<u16>),
    Binary(Vec<u8>),
}

/// `IAttributeList`: values by name.
#[derive(Default)]
pub struct HostAttributeList {
    values: Mutex<HashMap<Vec<u8>, Attribute>>,
}

impl Class for HostAttributeList {
    type Interfaces = (IAttributeList,);
}

unsafe fn attr_key(id: AttrID) -> Option<Vec<u8>> {
    (!id.is_null()).then(|| CStr::from_ptr(id).to_bytes().to_vec())
}

impl HostAttributeList {
    unsafe fn set(&self, id: AttrID, value: Attribute) -> tresult {
        match attr_key(id) {
            Some(key) => {
                self.values.lock().insert(key, value);
                kResultOk
            }
            None => kInvalidArgument,
        }
    }
}

impl IAttributeListTrait for HostAttributeList {
    unsafe fn setInt(&self, id: AttrID, value: int64) -> tresult {
        self.set(id, Attribute::Int(value))
    }

    unsafe fn getInt(&self, id: AttrID, value: *mut int64) -> tresult {
        let values = self.values.lock();
        match (attr_key(id).and_then(|k| values.get(&k)), value.is_null()) {
            (Some(Attribute::Int(v)), false) => {
                *value = *v;
                kResultOk
            }
            _ => kResultFalse,
        }
    }

    unsafe fn setFloat(&self, id: AttrID, value: f64) -> tresult {
        self.set(id, Attribute::Float(value))
    }

    unsafe fn getFloat(&self, id: AttrID, value: *mut f64) -> tresult {
        let values = self.values.lock();
        match (attr_key(id).and_then(|k| values.get(&k)), value.is_null()) {
            (Some(Attribute::Float(v)), false) => {
                *value = *v;
                kResultOk
            }
            _ => kResultFalse,
        }
    }

    unsafe fn setString(&self, id: AttrID, string: *const TChar) -> tresult {
        if string.is_null() {
            return kInvalidArgument;
        }
        let mut text = Vec::new();
        while *string.add(text.len()) != 0 {
            text.push(*string.add(text.len()));
        }
        self.set(id, Attribute::Text(text))
    }

    #[allow(non_snake_case)]
    unsafe fn getString(&self, id: AttrID, string: *mut TChar, sizeInBytes: uint32) -> tresult {
        let values = self.values.lock();
        let Some(Attribute::Text(text)) = attr_key(id).and_then(|k| values.get(&k)) else {
            return kResultFalse;
        };
        let room = sizeInBytes as usize / 2;
        if string.is_null() || room == 0 {
            return kInvalidArgument;
        }
        let n = text.len().min(room - 1);
        for (i, ch) in text[..n].iter().enumerate() {
            *string.add(i) = *ch;
        }
        *string.add(n) = 0;
        kResultOk
    }

    #[allow(non_snake_case)]
    unsafe fn setBinary(&self, id: AttrID, data: *const c_void, sizeInBytes: uint32) -> tresult {
        let bytes = if data.is_null() || sizeInBytes == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(data as *const u8, sizeInBytes as usize).to_vec()
        };
        self.set(id, Attribute::Binary(bytes))
    }

    #[allow(non_snake_case)]
    unsafe fn getBinary(
        &self,
        id: AttrID,
        data: *mut *const c_void,
        sizeInBytes: *mut uint32,
    ) -> tresult {
        let values = self.values.lock();
        let Some(Attribute::Binary(bytes)) = attr_key(id).and_then(|k| values.get(&k)) else {
            return kResultFalse;
        };
        if data.is_null() || sizeInBytes.is_null() {
            return kInvalidArgument;
        }
        // Stays valid while the value is not replaced
        *data = bytes.as_ptr() as *const c_void;
        *sizeInBytes = bytes.len() as uint32;
        kResultOk
    }
}

/// A parameter the user is changing in a plugin's own window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamTouch {
    Begin(u32),
    Change(u32, f32),
    End(u32),
}

/// Receives parameter edit events from a plugin's GUI (`IEditController`).
pub struct ComponentHandler {
    pub param_tx: Sender<(ParamID, ParamValue)>,
    /// The same edits for automation
    pub touch_tx: Sender<ParamTouch>,
    /// Set when the plugin reports a new latency; the host asks for it again.
    pub latency_changed: Arc<AtomicBool>,
}

impl Class for ComponentHandler {
    type Interfaces = (IComponentHandler,);
}

impl IComponentHandlerTrait for ComponentHandler {
    unsafe fn beginEdit(&self, id: ParamID) -> tresult {
        let _ = self.touch_tx.try_send(ParamTouch::Begin(id));
        kResultOk
    }

    #[allow(non_snake_case)]
    unsafe fn performEdit(&self, id: ParamID, valueNormalized: ParamValue) -> tresult {
        let _ = self.param_tx.try_send((id, valueNormalized));
        let _ = self
            .touch_tx
            .try_send(ParamTouch::Change(id, valueNormalized as f32));
        kResultOk
    }

    unsafe fn endEdit(&self, id: ParamID) -> tresult {
        let _ = self.touch_tx.try_send(ParamTouch::End(id));
        kResultOk
    }

    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        if flags & vst3::Steinberg::Vst::RestartFlags_::kLatencyChanged as int32 != 0 {
            self.latency_changed.store(true, Ordering::Release);
        }
        kResultOk
    }
}

/// Handles `IPlugView` resize requests by updating the host Win32 HWND and calling back `onSize`.
pub struct PlugFrame {
    pub hwnd: AtomicIsize,
}

impl PlugFrame {
    pub fn new(hwnd: isize) -> Self {
        Self {
            hwnd: AtomicIsize::new(hwnd),
        }
    }
}

impl Class for PlugFrame {
    type Interfaces = (IPlugFrame,);
}

impl IPlugFrameTrait for PlugFrame {
    #[allow(non_snake_case)]
    unsafe fn resizeView(&self, view: *mut IPlugView, newSize: *mut ViewRect) -> tresult {
        if newSize.is_null() {
            return kInvalidArgument;
        }
        #[cfg(windows)]
        {
            let rect = &*newSize;
            let req_w = rect.right - rect.left;
            let req_h = rect.bottom - rect.top;
            let hwnd = self.hwnd.load(Ordering::Relaxed);
            if hwnd != 0 {
                let (w, h) = crate::vst3_host::editor_window::resize_editor_hwnd(hwnd, req_w, req_h);
                if let Some(view_ref) = ComRef::<IPlugView>::from_raw(view) {
                    let mut final_rect = ViewRect {
                        left: 0,
                        top: 0,
                        right: w,
                        bottom: h,
                    };
                    let _ = view_ref.onSize(&mut final_rect);
                }
            }
        }
        #[cfg(not(windows))]
        let _ = view;
        kResultOk
    }
}

/// In-memory `IBStream` for saving/restoring VST3 preset/component states.
pub struct MemoryStream {
    inner: Mutex<MemoryStreamInner>,
}

struct MemoryStreamInner {
    data: Vec<u8>,
    pos: usize,
}

impl MemoryStream {
    pub fn new(initial: Vec<u8>) -> Self {
        Self {
            inner: Mutex::new(MemoryStreamInner {
                data: initial,
                pos: 0,
            }),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.inner.lock().data.clone()
    }
}

impl Class for MemoryStream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for MemoryStream {
    #[allow(non_snake_case)]
    unsafe fn read(
        &self,
        buffer: *mut c_void,
        numBytes: int32,
        numBytesRead: *mut int32,
    ) -> tresult {
        if buffer.is_null() || numBytes < 0 {
            return kInvalidArgument;
        }
        let mut inner = self.inner.lock();
        let avail = inner.data.len().saturating_sub(inner.pos);
        let to_read = (numBytes as usize).min(avail);
        if to_read > 0 {
            std::ptr::copy_nonoverlapping(
                inner.data.as_ptr().add(inner.pos),
                buffer as *mut u8,
                to_read,
            );
            inner.pos += to_read;
        }
        if !numBytesRead.is_null() {
            *numBytesRead = to_read as int32;
        }
        kResultOk
    }

    #[allow(non_snake_case)]
    unsafe fn write(
        &self,
        buffer: *mut c_void,
        numBytes: int32,
        numBytesWritten: *mut int32,
    ) -> tresult {
        if buffer.is_null() || numBytes < 0 {
            return kInvalidArgument;
        }
        let mut inner = self.inner.lock();
        let n = numBytes as usize;
        let Some(end) = inner.pos.checked_add(n) else {
            return kInvalidArgument;
        };
        if end > MAX_MEMORY_STREAM_BYTES {
            return kInvalidArgument;
        }
        if end > inner.data.len() {
            inner.data.resize(end, 0);
        }
        if n > 0 {
            std::ptr::copy_nonoverlapping(
                buffer as *const u8,
                inner.data.as_mut_ptr().add(inner.pos),
                n,
            );
            inner.pos = end;
        }
        if !numBytesWritten.is_null() {
            *numBytesWritten = n as int32;
        }
        kResultOk
    }

    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        let mut inner = self.inner.lock();
        let new_pos: i64 = match mode {
            m if m == IStreamSeekMode_::kIBSeekSet => pos,
            m if m == IStreamSeekMode_::kIBSeekCur => inner.pos as i64 + pos,
            m if m == IStreamSeekMode_::kIBSeekEnd => inner.data.len() as i64 + pos,
            _ => return kInvalidArgument,
        };
        if new_pos < 0 || (new_pos as usize) > MAX_MEMORY_STREAM_BYTES {
            return kInvalidArgument;
        }
        inner.pos = new_pos as usize;
        if !result.is_null() {
            *result = new_pos;
        }
        kResultOk
    }

    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        if pos.is_null() {
            return kInvalidArgument;
        }
        *pos = self.inner.lock().pos as int64;
        kResultOk
    }
}

/// Real-time reusable `IEventList` for sending MIDI events to VST3 instruments.
pub struct HostEventList {
    events: Mutex<Vec<Event>>,
}

impl HostEventList {
    pub fn new() -> Self {
        Self {
            events: Mutex::new(Vec::with_capacity(64)),
        }
    }

    pub fn clear(&self) {
        self.events.lock().clear();
    }

    pub fn push(&self, ev: Event) {
        self.events.lock().push(ev);
    }
}

impl Class for HostEventList {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for HostEventList {
    unsafe fn getEventCount(&self) -> int32 {
        self.events.lock().len() as int32
    }

    unsafe fn getEvent(&self, index: int32, e: *mut Event) -> tresult {
        if e.is_null() || index < 0 {
            return kInvalidArgument;
        }
        let guard = self.events.lock();
        if let Some(ev) = guard.get(index as usize) {
            *e = *ev;
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn addEvent(&self, e: *mut Event) -> tresult {
        if e.is_null() {
            return kInvalidArgument;
        }
        self.events.lock().push(*e);
        kResultOk
    }
}

/// Single parameter value queue for `IParameterChanges`.
pub struct HostParamQueue {
    id: ParamID,
    points: Mutex<Vec<(int32, ParamValue)>>,
}

impl HostParamQueue {
    pub fn new(id: ParamID, sample_offset: int32, value: ParamValue) -> Self {
        Self {
            id,
            points: Mutex::new(vec![(sample_offset, value)]),
        }
    }
}

impl Class for HostParamQueue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for HostParamQueue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id
    }

    unsafe fn getPointCount(&self) -> int32 {
        self.points.lock().len() as int32
    }

    #[allow(non_snake_case)]
    unsafe fn getPoint(
        &self,
        index: int32,
        sampleOffset: *mut int32,
        value: *mut ParamValue,
    ) -> tresult {
        if index < 0 {
            return kInvalidArgument;
        }
        let guard = self.points.lock();
        if let Some(&(off, val)) = guard.get(index as usize) {
            if !sampleOffset.is_null() {
                *sampleOffset = off;
            }
            if !value.is_null() {
                *value = val;
            }
            kResultOk
        } else {
            kResultFalse
        }
    }

    #[allow(non_snake_case)]
    unsafe fn addPoint(
        &self,
        sampleOffset: int32,
        value: ParamValue,
        index: *mut int32,
    ) -> tresult {
        let mut guard = self.points.lock();
        let idx = guard.len() as int32;
        guard.push((sampleOffset, value));
        if !index.is_null() {
            *index = idx;
        }
        kResultOk
    }
}

/// Parameter changes container passed into `ProcessData::inputParameterChanges`.
pub struct HostParamChanges {
    queues: Mutex<Vec<ComWrapper<HostParamQueue>>>,
}

impl HostParamChanges {
    pub fn new() -> Self {
        Self {
            queues: Mutex::new(Vec::with_capacity(16)),
        }
    }

    pub fn clear(&self) {
        self.queues.lock().clear();
    }

    pub fn push_change(&self, id: ParamID, value: ParamValue) {
        let mut guard = self.queues.lock();
        for q in guard.iter() {
            if q.id == id {
                q.points.lock().push((0, value));
                return;
            }
        }
        guard.push(ComWrapper::new(HostParamQueue::new(id, 0, value)));
    }
}

impl Class for HostParamChanges {
    type Interfaces = (IParameterChanges,);
}

impl IParameterChangesTrait for HostParamChanges {
    unsafe fn getParameterCount(&self) -> int32 {
        self.queues.lock().len() as int32
    }

    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        if index < 0 {
            return std::ptr::null_mut();
        }
        let guard = self.queues.lock();
        if let Some(q) = guard.get(index as usize) {
            q.as_com_ref::<IParamValueQueue>()
                .map(|r| r.as_ptr())
                .unwrap_or(std::ptr::null_mut())
        } else {
            std::ptr::null_mut()
        }
    }

    unsafe fn addParameterData(
        &self,
        id: *const ParamID,
        index: *mut int32,
    ) -> *mut IParamValueQueue {
        if id.is_null() {
            return std::ptr::null_mut();
        }
        let param_id = *id;
        let mut guard = self.queues.lock();
        for (i, q) in guard.iter().enumerate() {
            if q.id == param_id {
                if !index.is_null() {
                    *index = i as int32;
                }
                return q
                    .as_com_ref::<IParamValueQueue>()
                    .map(|r| r.as_ptr())
                    .unwrap_or(std::ptr::null_mut());
            }
        }
        let idx = guard.len() as int32;
        guard.push(ComWrapper::new(HostParamQueue {
            id: param_id,
            points: Mutex::new(Vec::new()),
        }));
        if !index.is_null() {
            *index = idx;
        }
        guard
            .last()
            .and_then(|q| q.as_com_ref::<IParamValueQueue>())
            .map(|r| r.as_ptr())
            .unwrap_or(std::ptr::null_mut())
    }
}
