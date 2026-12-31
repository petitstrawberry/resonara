//! The part of the Audio Unit and Core Foundation interfaces that the adapter
//! uses, as declared by the headers of macOS.
use std::ffi::{c_char, c_void};

pub type Status = i32;
pub type Unit = *mut c_void;
pub type Component = *mut c_void;
pub type Ref = *const c_void;

pub const EFFECT: u32 = u32::from_be_bytes(*b"aufx");
pub const MUSIC_EFFECT: u32 = u32::from_be_bytes(*b"aumf");
/// Such a unit cannot be created while the caller waits.
pub const REQUIRES_ASYNC: u32 = 1 << 3;

pub const GLOBAL: u32 = 0;
pub const INPUT: u32 = 1;
pub const OUTPUT: u32 = 2;

pub const CLASS_INFO: u32 = 0;
pub const PARAMETER_LIST: u32 = 3;
pub const PARAMETER_INFO: u32 = 4;
pub const STREAM_FORMAT: u32 = 8;
pub const ELEMENT_COUNT: u32 = 11;
pub const LATENCY: u32 = 12;
pub const MAXIMUM_FRAMES: u32 = 14;
pub const RENDER_CALLBACK: u32 = 23;
pub const COCOA_UI: u32 = 31;
pub const STRING_FROM_VALUE: u32 = 33;

pub const UNIT_INDEXED: u32 = 1;
pub const UNIT_BOOLEAN: u32 = 2;
pub const UNIT_CUSTOM: u32 = 26;
pub const FLAG_NAME_RELEASE: u32 = 1 << 4;
pub const FLAG_METER: u32 = 1 << 15;
pub const FLAG_STRINGS: u32 = 1 << 21;
pub const FLAG_EXPERT: u32 = 1 << 26;
pub const FLAG_CF_NAME: u32 = 1 << 27;
pub const FLAG_WRITABLE: u32 = 1 << 31;

pub const NO_CONNECTION: Status = -10876;
pub const BAD_FORMAT: Status = -10868;
pub const UTF8: u32 = 0x0800_0100;
pub const BINARY_PLIST: isize = 200;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Description {
    pub kind: u32,
    pub subtype: u32,
    pub manufacturer: u32,
    pub flags: u32,
    pub flags_mask: u32,
}
#[repr(C)]
pub struct StreamFormat {
    pub rate: f64,
    pub format: u32,
    pub flags: u32,
    pub bytes_per_packet: u32,
    pub frames_per_packet: u32,
    pub bytes_per_frame: u32,
    pub channels: u32,
    pub bits: u32,
    pub reserved: u32,
}
impl StreamFormat {
    /// Planar 32-bit float stereo.
    pub fn stereo(rate: f64) -> Self {
        const FLOAT: u32 = 1;
        const PACKED: u32 = 1 << 3;
        const PLANAR: u32 = 1 << 5;
        Self {
            rate,
            format: u32::from_be_bytes(*b"lpcm"),
            flags: FLOAT | PACKED | PLANAR,
            bytes_per_packet: 4,
            frames_per_packet: 1,
            bytes_per_frame: 4,
            channels: 2,
            bits: 32,
            reserved: 0,
        }
    }
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Buffer {
    pub channels: u32,
    pub bytes: u32,
    pub data: *mut c_void,
}
/// A list with room for the two planes of a stereo bus.
#[repr(C)]
pub struct StereoBuffers {
    pub count: u32,
    pub buffers: [Buffer; 2],
}
#[repr(C)]
pub struct TimeStamp {
    pub sample_time: f64,
    pub host_time: u64,
    pub rate_scalar: f64,
    pub word_clock: u64,
    pub smpte: [u32; 6],
    pub flags: u32,
    pub reserved: u32,
}
impl TimeStamp {
    pub const SAMPLE_TIME: u32 = 1;
}
pub type RenderCallback = unsafe extern "C" fn(
    *mut c_void,
    *mut u32,
    *const TimeStamp,
    u32,
    u32,
    *mut StereoBuffers,
) -> Status;
#[repr(C)]
pub struct RenderCallbackStruct {
    pub callback: RenderCallback,
    pub context: *mut c_void,
}
#[repr(C)]
pub struct UnitParameterInfo {
    pub name: [c_char; 52],
    pub unit_name: Ref,
    pub clump: u32,
    pub cf_name: Ref,
    pub unit: u32,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub flags: u32,
}
#[repr(C)]
pub struct StringFromValue {
    pub id: u32,
    pub value: *const f32,
    pub text: Ref,
}
#[repr(C)]
pub struct CocoaView {
    pub bundle: Ref,
    pub class: Ref,
}
/// A parameter of one unit, for a listener.
#[repr(C)]
pub struct Parameter {
    pub unit: Unit,
    pub id: u32,
    pub scope: u32,
    pub element: u32,
}
pub type PropertyListener = unsafe extern "C" fn(*mut c_void, Unit, u32, u32, u32);
pub type ParameterListener = unsafe extern "C" fn(*mut c_void, *mut c_void, *const Parameter, f32);

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    pub fn AudioComponentFindNext(after: Component, description: *const Description) -> Component;
    pub fn AudioComponentCopyName(component: Component, name: *mut Ref) -> Status;
    pub fn AudioComponentGetDescription(component: Component, to: *mut Description) -> Status;
    pub fn AudioComponentInstanceNew(component: Component, unit: *mut Unit) -> Status;
    pub fn AudioComponentInstanceDispose(unit: Unit) -> Status;
    pub fn AudioUnitInitialize(unit: Unit) -> Status;
    pub fn AudioUnitUninitialize(unit: Unit) -> Status;
    pub fn AudioUnitReset(unit: Unit, scope: u32, element: u32) -> Status;
    pub fn AudioUnitGetPropertyInfo(
        unit: Unit,
        id: u32,
        scope: u32,
        element: u32,
        size: *mut u32,
        writable: *mut u8,
    ) -> Status;
    pub fn AudioUnitGetProperty(
        unit: Unit,
        id: u32,
        scope: u32,
        element: u32,
        to: *mut c_void,
        size: *mut u32,
    ) -> Status;
    pub fn AudioUnitSetProperty(
        unit: Unit,
        id: u32,
        scope: u32,
        element: u32,
        from: *const c_void,
        size: u32,
    ) -> Status;
    pub fn AudioUnitAddPropertyListener(
        unit: Unit,
        id: u32,
        listener: PropertyListener,
        context: *mut c_void,
    ) -> Status;
    pub fn AudioUnitRemovePropertyListenerWithUserData(
        unit: Unit,
        id: u32,
        listener: PropertyListener,
        context: *mut c_void,
    ) -> Status;
    pub fn AudioUnitGetParameter(
        unit: Unit,
        id: u32,
        scope: u32,
        element: u32,
        to: *mut f32,
    ) -> Status;
    pub fn AudioUnitSetParameter(
        unit: Unit,
        id: u32,
        scope: u32,
        element: u32,
        value: f32,
        offset: u32,
    ) -> Status;
    pub fn AudioUnitRender(
        unit: Unit,
        flags: *mut u32,
        time: *const TimeStamp,
        bus: u32,
        frames: u32,
        buffers: *mut StereoBuffers,
    ) -> Status;
    pub fn AUListenerCreate(
        callback: ParameterListener,
        context: *mut c_void,
        run_loop: Ref,
        mode: Ref,
        interval: f32,
        listener: *mut *mut c_void,
    ) -> Status;
    pub fn AUListenerAddParameter(
        listener: *mut c_void,
        object: *mut c_void,
        parameter: *const Parameter,
    ) -> Status;
    pub fn AUListenerDispose(listener: *mut c_void) -> Status;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFRelease(object: Ref);
    pub fn CFGetTypeID(object: Ref) -> usize;
    pub fn CFDictionaryGetTypeID() -> usize;
    pub fn CFStringGetLength(text: Ref) -> isize;
    pub fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    pub fn CFStringGetCString(text: Ref, to: *mut c_char, size: isize, encoding: u32) -> u8;
    pub fn CFPropertyListCreateData(
        allocator: Ref,
        list: Ref,
        format: isize,
        options: usize,
        error: *mut Ref,
    ) -> Ref;
    pub fn CFPropertyListCreateWithData(
        allocator: Ref,
        data: Ref,
        options: usize,
        format: *mut isize,
        error: *mut Ref,
    ) -> Ref;
    pub fn CFDataCreate(allocator: Ref, bytes: *const u8, length: isize) -> Ref;
    pub fn CFDataGetBytePtr(data: Ref) -> *const u8;
    pub fn CFDataGetLength(data: Ref) -> isize;
}

/// An object that this side owns.
pub struct Owned(pub Ref);
impl Owned {
    pub fn new(object: Ref) -> Option<Self> {
        (!object.is_null()).then(|| Self(object))
    }
    /// The text of a string.
    pub fn text(&self) -> String {
        unsafe { cf_text(self.0) }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}
/// The text of a CFString, empty for null.
pub unsafe fn cf_text(string: Ref) -> String {
    if string.is_null() {
        return String::new();
    }
    unsafe {
        let size = CFStringGetMaximumSizeForEncoding(CFStringGetLength(string), UTF8) + 1;
        let mut bytes = vec![0u8; size.max(1) as usize];
        if CFStringGetCString(
            string,
            bytes.as_mut_ptr().cast(),
            bytes.len() as isize,
            UTF8,
        ) == 0
        {
            return String::new();
        }
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(0);
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }
}
const _: () = {
    assert!(size_of::<TimeStamp>() == 64);
    assert!(size_of::<StreamFormat>() == 40);
    assert!(size_of::<StereoBuffers>() == 40);
    assert!(size_of::<UnitParameterInfo>() == 104);
};
