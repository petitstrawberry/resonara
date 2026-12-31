//! Audio Units presented as CLAP plug-ins, so that one host loads, runs, saves
//! and shows both.
//!
//! A unit is named by its type, subtype and manufacturer. The registry of macOS
//! resolves that name; a project never carries a path. The threads, the states
//! and the lifetime follow the host: everything but `process` and `reset` runs on
//! the owner's thread.
mod gui;
mod sys;
use super::*;
use clap_sys::ext::{gui::CLAP_EXT_GUI, timer_support::CLAP_EXT_TIMER_SUPPORT};
use sys::*;

/// Parameters that are described. A unit keeps the others in its state.
const PARAMETERS: usize = 1024;

/// An installed effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioUnit {
    pub id: String,
    pub name: String,
    pub vendor: String,
}

thread_local! {
    /// Why the last unit could not be prepared.
    static STATUS: Cell<Status> = const { Cell::new(0) };
}
fn check(status: Status) -> bool {
    if status != 0 {
        STATUS.set(status);
    }
    status == 0
}

/// The effects that are installed. No code of a plug-in runs for this.
pub fn discover() -> Vec<AudioUnit> {
    let mut units = Vec::new();
    for kind in [EFFECT, MUSIC_EFFECT] {
        let wanted = Description {
            kind,
            ..Default::default()
        };
        let mut component = ptr::null_mut();
        loop {
            component = unsafe { AudioComponentFindNext(component, &wanted) };
            if component.is_null() || units.len() >= MAX_PLUGINS as usize {
                break;
            }
            if let Some((unit, description)) = describe(component)
                && description.flags & REQUIRES_ASYNC == 0
            {
                units.push(unit);
            }
        }
    }
    units
}
fn describe(component: Component) -> Option<(AudioUnit, Description)> {
    let mut description = Description::default();
    let mut name = ptr::null();
    unsafe {
        if AudioComponentGetDescription(component, &mut description) != 0
            || AudioComponentCopyName(component, &mut name) != 0
        {
            return None;
        }
    }
    // Registered as "Vendor: Name".
    let full = Owned::new(name)?.text().replace('\0', "");
    let (vendor, name) = match full.split_once(':') {
        Some((vendor, name)) => (vendor.trim(), name.trim()),
        None => ("", full.trim()),
    };
    let id = identity(&description);
    Some((
        AudioUnit {
            name: if name.is_empty() { &id } else { name }.to_owned(),
            vendor: vendor.to_owned(),
            id,
        },
        description,
    ))
}
/// Three codes of four characters. What is not a letter or a digit is escaped.
fn identity(description: &Description) -> String {
    let codes = [
        description.kind,
        description.subtype,
        description.manufacturer,
    ];
    let codes = codes.map(|code| {
        let mut text = String::new();
        for byte in code.to_be_bytes() {
            if byte.is_ascii_alphanumeric() {
                text.push(byte as char);
            } else {
                text.push_str(&format!("%{byte:02X}"));
            }
        }
        text
    });
    codes.join(".")
}
fn parse(id: &str) -> Option<Description> {
    let mut codes = id.split('.').map(|part| {
        let mut bytes = Vec::new();
        let mut rest = part.as_bytes();
        while let Some((&byte, after)) = rest.split_first() {
            if byte == b'%' {
                let digits = std::str::from_utf8(after.get(..2)?).ok()?;
                bytes.push(u8::from_str_radix(digits, 16).ok()?);
                rest = &after[2..];
            } else {
                bytes.push(byte.is_ascii_alphanumeric().then_some(byte)?);
                rest = after;
            }
        }
        Some(u32::from_be_bytes(bytes.try_into().ok()?))
    });
    let description = Description {
        kind: codes.next()??,
        subtype: codes.next()??,
        manufacturer: codes.next()??,
        ..Default::default()
    };
    (codes.next().is_none() && [EFFECT, MUSIC_EFFECT].contains(&description.kind))
        .then_some(description)
}
fn find(id: &str) -> Option<Component> {
    let description = parse(id)?;
    let component = unsafe { AudioComponentFindNext(ptr::null_mut(), &description) };
    (!component.is_null()).then_some(component)
}
/// Whether the unit is installed.
pub fn is_installed(id: &str) -> bool {
    find(id).is_some()
}

impl HostPlugin {
    /// Create an Audio Unit by its identity.
    pub fn load_audio_unit(id: &str) -> Result<Self> {
        let component = find(id).ok_or_else(|| Error::new("Audio Unit is not installed"))?;
        let (unit, _) =
            describe(component).ok_or_else(|| Error::new("Audio Unit has no description"))?;
        let descriptor = PluginDescriptor {
            id: unit.id,
            name: unit.name,
            vendor: unit.vendor,
            version: String::new(),
            description: String::new(),
            features: vec!["audio-effect".into()],
        };
        STATUS.set(0);
        Self::create(LibraryLease::built_in(&FACTORY), descriptor).map_err(|error| {
            match STATUS.take() {
                0 => error,
                BAD_FORMAT => Error::new("Audio Unit does not take stereo in and out"),
                status => Error::new(format!("Audio Unit could not be prepared ({status})")),
            }
        })
    }
}

/// One stereo block on its way through the unit.
#[derive(Clone, Copy)]
struct Block {
    input: [*const f32; 2],
    sidechain: [*const f32; 2],
    start: f64,
    frames: u32,
}

struct Adapter {
    plugin: clap_plugin,
    descriptor: clap_plugin_descriptor,
    _texts: [CString; 3],
    _features: [*const c_char; 2],
    host: *const clap_host,
    component: Component,
    unit: Cell<Unit>,
    initialized: Cell<bool>,
    /// Whether there is a second input, and whether it carries a signal.
    sidechain: Cell<bool>,
    connected: Cell<bool>,
    parameters: UnsafeCell<Vec<Described>>,
    listener: Cell<*mut c_void>,
    /// Of the last activation.
    rate: Cell<f64>,
    // Only the audio thread uses these two, and `activate` before it exists.
    block: Cell<Option<Block>>,
    time: Cell<f64>,
    /// The thread that applies values of the host at the moment, or 0.
    applying: AtomicUsize,
    gui: gui::Gui,
}
#[derive(Clone)]
struct Described {
    id: u32,
    name: String,
    min: f64,
    max: f64,
    default: f64,
    unit: u32,
    flags: u32,
}

static FACTORY: clap_plugin_factory = clap_plugin_factory {
    get_plugin_count: Some(no_plugins),
    get_plugin_descriptor: Some(no_descriptor),
    create_plugin: Some(create),
};
unsafe extern "C" fn no_plugins(_: *const clap_plugin_factory) -> u32 {
    0
}
unsafe extern "C" fn no_descriptor(
    _: *const clap_plugin_factory,
    _: u32,
) -> *const clap_plugin_descriptor {
    ptr::null()
}
unsafe extern "C" fn create(
    _: *const clap_plugin_factory,
    host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    let id = unsafe { CStr::from_ptr(id) }.to_string_lossy();
    let Some((component, (unit, _))) =
        find(&id).and_then(|component| Some((component, describe(component)?)))
    else {
        return ptr::null();
    };
    let texts = [unit.id, unit.name, unit.vendor].map(|t| CString::new(t).unwrap_or_default());
    let mut adapter = Box::new(Adapter {
        plugin: clap_plugin {
            desc: ptr::null(),
            plugin_data: ptr::null_mut(),
            init: Some(init),
            destroy: Some(destroy),
            activate: Some(activate),
            deactivate: Some(deactivate),
            start_processing: Some(start_processing),
            stop_processing: Some(stop_processing),
            reset: Some(reset),
            process: Some(process),
            get_extension: Some(get_extension),
            on_main_thread: Some(on_main_thread),
        },
        descriptor: clap_plugin_descriptor {
            clap_version: CLAP_VERSION,
            id: texts[0].as_ptr(),
            name: texts[1].as_ptr(),
            vendor: texts[2].as_ptr(),
            url: c"".as_ptr(),
            manual_url: c"".as_ptr(),
            support_url: c"".as_ptr(),
            version: c"".as_ptr(),
            description: c"".as_ptr(),
            features: ptr::null(),
        },
        _texts: texts,
        _features: [c"audio-effect".as_ptr(), ptr::null()],
        host,
        component,
        unit: Cell::new(ptr::null_mut()),
        initialized: Cell::new(false),
        sidechain: Cell::new(false),
        connected: Cell::new(false),
        parameters: UnsafeCell::new(Vec::new()),
        listener: Cell::new(ptr::null_mut()),
        rate: Cell::new(48000.),
        block: Cell::new(None),
        time: Cell::new(0.),
        applying: AtomicUsize::new(0),
        gui: gui::Gui::default(),
    });
    adapter.descriptor.features = adapter._features.as_ptr();
    adapter.plugin.desc = &adapter.descriptor;
    let adapter = Box::into_raw(adapter);
    unsafe {
        (*adapter).plugin.plugin_data = adapter.cast();
        &(*adapter).plugin
    }
}
/// The adapter behind a plug-in that `create` returned.
unsafe fn adapter<'a>(plugin: *const clap_plugin) -> &'a Adapter {
    unsafe { &*(*plugin).plugin_data.cast::<Adapter>() }
}

impl Adapter {
    fn get<T>(&self, id: u32, scope: u32, element: u32, to: &mut T) -> Status {
        let mut size = size_of::<T>() as u32;
        unsafe {
            AudioUnitGetProperty(
                self.unit.get(),
                id,
                scope,
                element,
                (to as *mut T).cast(),
                &mut size,
            )
        }
    }
    fn set<T>(&self, id: u32, scope: u32, from: &T) -> Status {
        self.set_at(id, scope, 0, from)
    }
    fn set_at<T>(&self, id: u32, scope: u32, element: u32, from: &T) -> Status {
        unsafe {
            AudioUnitSetProperty(
                self.unit.get(),
                id,
                scope,
                element,
                (from as *const T).cast(),
                size_of::<T>() as u32,
            )
        }
    }
    fn set_format(&self, rate: f64) -> bool {
        let format = StreamFormat::stereo(rate);
        check(self.set(STREAM_FORMAT, INPUT, &format))
            && check(self.set(STREAM_FORMAT, OUTPUT, &format))
            && (!self.connected.get() || check(self.set_at(STREAM_FORMAT, INPUT, 1, &format)))
    }
    fn parameters(&self) -> &[Described] {
        // Written by `init` alone, before anything reads it.
        unsafe { &*self.parameters.get() }
    }
    fn read_parameters(&self) {
        let mut size = 0;
        let mut writable = 0;
        let mut ids = vec![];
        unsafe {
            let unit = self.unit.get();
            if AudioUnitGetPropertyInfo(unit, PARAMETER_LIST, GLOBAL, 0, &mut size, &mut writable)
                == 0
            {
                ids = vec![0u32; size as usize / size_of::<u32>()];
                size = (ids.len() * size_of::<u32>()) as u32;
                let to = ids.as_mut_ptr().cast();
                if AudioUnitGetProperty(unit, PARAMETER_LIST, GLOBAL, 0, to, &mut size) != 0 {
                    ids.clear();
                }
                ids.truncate(size as usize / size_of::<u32>());
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        let described = ids
            .into_iter()
            .filter(|id| *id != CLAP_INVALID_ID && seen.insert(*id))
            .filter_map(|id| self.describe_parameter(id))
            .take(PARAMETERS)
            .collect();
        unsafe { *self.parameters.get() = described };
    }
    fn describe_parameter(&self, id: u32) -> Option<Described> {
        let mut info: UnitParameterInfo = unsafe { std::mem::zeroed() };
        let mut size = size_of::<UnitParameterInfo>() as u32;
        let to = (&mut info as *mut UnitParameterInfo).cast();
        if unsafe {
            AudioUnitGetProperty(self.unit.get(), PARAMETER_INFO, GLOBAL, id, to, &mut size)
        } != 0
        {
            return None;
        }
        let ours = info.flags & FLAG_NAME_RELEASE != 0;
        let mut name = String::new();
        if info.flags & FLAG_CF_NAME != 0 {
            name = unsafe { cf_text(info.cf_name) };
            if ours {
                drop(Owned::new(info.cf_name));
            }
        }
        if ours && info.unit == UNIT_CUSTOM {
            drop(Owned::new(info.unit_name));
        }
        if name.is_empty() {
            let bytes = info.name.map(|c| c as u8);
            let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
            name = String::from_utf8_lossy(&bytes[..end]).into_owned();
        }
        let [min, max, default] = [info.min, info.max, info.default].map(f64::from);
        if !min.is_finite() || !max.is_finite() || min > max {
            return None;
        }
        Some(Described {
            id,
            name,
            min,
            max,
            default: if default.is_finite() {
                default.clamp(min, max)
            } else {
                min
            },
            unit: info.unit,
            flags: info.flags,
        })
    }
    fn write_parameter(&self, id: u32, value: f64, offset: u32) {
        unsafe { AudioUnitSetParameter(self.unit.get(), id, GLOBAL, 0, value as f32, offset) };
    }
    /// Apply the parameter values among the events of the host.
    unsafe fn apply(&self, events: *const clap_input_events) {
        let Some(events) = (unsafe { events.as_ref() }) else {
            return;
        };
        let (Some(size), Some(get)) = (events.size, events.get) else {
            return;
        };
        self.applying
            .store(loader::thread_token(), Ordering::Relaxed);
        for index in 0..unsafe { size(events) } {
            let Some(header) = (unsafe { get(events, index).as_ref() }) else {
                continue;
            };
            if header.space_id == CLAP_CORE_EVENT_SPACE_ID && header.type_ == CLAP_EVENT_PARAM_VALUE
            {
                let event = unsafe {
                    &*(header as *const clap_event_header).cast::<clap_event_param_value>()
                };
                self.write_parameter(event.param_id, event.value, event.header.time);
            }
        }
        self.applying.store(0, Ordering::Relaxed);
    }
    unsafe fn host_extension<T>(&self, id: &CStr) -> Option<&T> {
        unsafe {
            (*self.host).get_extension.unwrap()(self.host, id.as_ptr())
                .cast::<T>()
                .as_ref()
        }
    }
    fn latency(&self) -> u32 {
        let mut seconds = 0f64;
        if self.get(LATENCY, GLOBAL, 0, &mut seconds) != 0 || !seconds.is_finite() {
            return 0;
        }
        (seconds * self.rate.get())
            .round()
            .clamp(0., f64::from(u32::MAX)) as u32
    }
    /// Notice the changes that the unit's own view makes.
    fn listen(&self) {
        let context = (self as *const Self).cast_mut().cast();
        let mut listener = ptr::null_mut();
        unsafe {
            AudioUnitAddPropertyListener(self.unit.get(), LATENCY, latency_listener, context);
            // Without an interval the callback comes at once, on the thread of
            // the change. It only sets a flag of the host.
            if AUListenerCreate(
                parameter_listener,
                context,
                ptr::null(),
                ptr::null(),
                0.,
                &mut listener,
            ) != 0
            {
                return;
            }
            for described in self.parameters() {
                if described.flags & FLAG_METER == 0 {
                    let parameter = Parameter {
                        unit: self.unit.get(),
                        id: described.id,
                        scope: GLOBAL,
                        element: 0,
                    };
                    AUListenerAddParameter(listener, context, &parameter);
                }
            }
        }
        self.listener.set(listener);
    }
}
unsafe extern "C" fn latency_listener(context: *mut c_void, _: Unit, _: u32, _: u32, _: u32) {
    unsafe {
        let this = &*context.cast::<Adapter>();
        if let Some(latency) = this.host_extension::<clap_host_latency>(CLAP_EXT_LATENCY)
            && let Some(changed) = latency.changed
        {
            changed(this.host);
        }
    }
}
unsafe extern "C" fn parameter_listener(
    context: *mut c_void,
    _: *mut c_void,
    _: *const Parameter,
    _: f32,
) {
    unsafe {
        let this = &*context.cast::<Adapter>();
        // The host knows the values that it sets itself.
        if this.applying.load(Ordering::Relaxed) == loader::thread_token() {
            return;
        }
        if let Some(state) = this.host_extension::<clap_host_state>(CLAP_EXT_STATE)
            && let Some(mark) = state.mark_dirty
        {
            mark(this.host);
        }
    }
}

unsafe extern "C" fn init(plugin: *const clap_plugin) -> bool {
    let this = unsafe { adapter(plugin) };
    let mut unit = ptr::null_mut();
    if !check(unsafe { AudioComponentInstanceNew(this.component, &mut unit) }) || unit.is_null() {
        return false;
    }
    this.unit.set(unit);
    if !this.set_format(48000.) {
        return false;
    }
    let mut inputs = 0u32;
    let format = StreamFormat::stereo(48000.);
    this.sidechain.set(
        this.get(ELEMENT_COUNT, INPUT, 0, &mut inputs) == 0
            && inputs > 1
            && this.set_at(STREAM_FORMAT, INPUT, 1, &format) == 0,
    );
    this.read_parameters();
    this.listen();
    true
}
unsafe extern "C" fn destroy(plugin: *const clap_plugin) {
    let this = unsafe { Box::from_raw((*plugin).plugin_data.cast::<Adapter>()) };
    let unit = this.unit.get();
    if unit.is_null() {
        return;
    }
    unsafe {
        if !this.listener.get().is_null() {
            AUListenerDispose(this.listener.get());
        }
        AudioUnitRemovePropertyListenerWithUserData(
            unit,
            LATENCY,
            latency_listener,
            (&*this as *const Adapter).cast_mut().cast(),
        );
        if this.initialized.get() {
            AudioUnitUninitialize(unit);
        }
        AudioComponentInstanceDispose(unit);
    }
}
unsafe extern "C" fn activate(plugin: *const clap_plugin, rate: f64, _: u32, frames: u32) -> bool {
    let this = unsafe { adapter(plugin) };
    let callback = RenderCallbackStruct {
        callback: supply_input,
        context: unsafe { (*plugin).plugin_data },
    };
    if !this.set_format(rate)
        || !check(this.set(MAXIMUM_FRAMES, GLOBAL, &frames))
        || !check(this.set(RENDER_CALLBACK, INPUT, &callback))
        || (this.connected.get() && !check(this.set_at(RENDER_CALLBACK, INPUT, 1, &callback)))
        || !check(unsafe { AudioUnitInitialize(this.unit.get()) })
    {
        return false;
    }
    this.initialized.set(true);
    this.rate.set(rate);
    this.time.set(0.);
    true
}
unsafe extern "C" fn deactivate(plugin: *const clap_plugin) {
    let this = unsafe { adapter(plugin) };
    if this.initialized.replace(false) {
        unsafe { AudioUnitUninitialize(this.unit.get()) };
    }
}
unsafe extern "C" fn start_processing(_: *const clap_plugin) -> bool {
    true
}
unsafe extern "C" fn stop_processing(_: *const clap_plugin) {}
unsafe extern "C" fn on_main_thread(_: *const clap_plugin) {}
unsafe extern "C" fn reset(plugin: *const clap_plugin) {
    let this = unsafe { adapter(plugin) };
    unsafe { AudioUnitReset(this.unit.get(), GLOBAL, 0) };
}
/// The unit asks for its input while it renders.
unsafe extern "C" fn supply_input(
    context: *mut c_void,
    _: *mut u32,
    time: *const TimeStamp,
    bus: u32,
    frames: u32,
    buffers: *mut StereoBuffers,
) -> Status {
    let this = unsafe { &*context.cast::<Adapter>() };
    let Some(block) = this.block.get() else {
        return NO_CONNECTION;
    };
    let input = match bus {
        0 => block.input,
        1 if this.connected.get() => block.sidechain,
        _ => return NO_CONNECTION,
    };
    // A unit may ask for a block in parts.
    let offset = match unsafe { time.as_ref() } {
        Some(time) if time.flags & TimeStamp::SAMPLE_TIME != 0 => {
            (time.sample_time - block.start).clamp(0., f64::from(block.frames)) as u32
        }
        _ => 0,
    };
    let ready = frames.min(block.frames - offset) as usize;
    unsafe {
        let count = ((*buffers).count as usize).min(2);
        let list = (&raw mut (*buffers).buffers).cast::<Buffer>();
        for (channel, input) in input.iter().enumerate().take(count) {
            let buffer = &mut *list.add(channel);
            let from = input.add(offset as usize);
            if buffer.data.is_null() {
                if ready < frames as usize {
                    return NO_CONNECTION;
                }
                buffer.data = from.cast_mut().cast();
                buffer.bytes = frames * 4;
            } else {
                let to = buffer.data.cast::<f32>();
                ptr::copy(from, to, ready);
                ptr::write_bytes(to.add(ready), 0, frames as usize - ready);
            }
        }
    }
    0
}
unsafe extern "C" fn process(
    plugin: *const clap_plugin,
    process: *const clap_process,
) -> clap_process_status {
    let this = unsafe { adapter(plugin) };
    let process = unsafe { &*process };
    unsafe { this.apply(process.in_events) };
    let frames = process.frames_count;
    let (input, sidechain, output) = unsafe {
        let input = (*process.audio_inputs).data32;
        let sidechain = if process.audio_inputs_count > 1 {
            (*process.audio_inputs.add(1)).data32
        } else {
            input
        };
        let output = (*process.audio_outputs).data32;
        (
            [(*input).cast_const(), (*input.add(1)).cast_const()],
            [(*sidechain).cast_const(), (*sidechain.add(1)).cast_const()],
            [*output, *output.add(1)],
        )
    };
    let start = this.time.get();
    this.block.set(Some(Block {
        input,
        sidechain,
        start,
        frames,
    }));
    let time = TimeStamp {
        sample_time: start,
        host_time: 0,
        rate_scalar: 1.,
        word_clock: 0,
        smpte: [0; 6],
        flags: TimeStamp::SAMPLE_TIME,
        reserved: 0,
    };
    let mut buffers = StereoBuffers {
        count: 2,
        buffers: output.map(|data| Buffer {
            channels: 1,
            bytes: frames * 4,
            data: data.cast(),
        }),
    };
    let mut flags = 0;
    let status =
        unsafe { AudioUnitRender(this.unit.get(), &mut flags, &time, 0, frames, &mut buffers) };
    this.block.set(None);
    this.time.set(start + f64::from(frames));
    if status != 0 {
        return CLAP_PROCESS_ERROR;
    }
    // A unit may answer with memory of its own.
    for (buffer, to) in buffers.buffers.iter().zip(output) {
        let from = buffer.data.cast::<f32>();
        if from != to && !from.is_null() {
            unsafe { ptr::copy(from, to, frames as usize) };
        }
    }
    CLAP_PROCESS_CONTINUE
}

unsafe extern "C" fn get_extension(_: *const clap_plugin, id: *const c_char) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_AUDIO_PORTS {
        (&PORTS as *const clap_plugin_audio_ports).cast()
    } else if id == CLAP_EXT_PARAMS {
        (&PARAMS as *const clap_plugin_params).cast()
    } else if id == CLAP_EXT_STATE {
        (&STATE as *const clap_plugin_state).cast()
    } else if id == CLAP_EXT_LATENCY {
        (&LATENCIES as *const clap_plugin_latency).cast()
    } else if id == EXT_SIDECHAIN {
        (&SIDECHAIN as *const Sidechain).cast()
    } else if id == CLAP_EXT_GUI {
        gui::extension()
    } else if id == CLAP_EXT_TIMER_SUPPORT {
        gui::timer()
    } else {
        ptr::null()
    }
}

/// A unit distinguishes an unconnected input from a silent one.
pub(super) const EXT_SIDECHAIN: &CStr = c"org.resonara.sidechain";
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Sidechain {
    /// Before the activation.
    pub connect: unsafe extern "C" fn(*const clap_plugin, bool),
}
static SIDECHAIN: Sidechain = Sidechain { connect };
unsafe extern "C" fn connect(plugin: *const clap_plugin, connected: bool) {
    let this = unsafe { adapter(plugin) };
    this.connected.set(connected && this.sidechain.get());
}

static PORTS: clap_plugin_audio_ports = clap_plugin_audio_ports {
    count: Some(port_count),
    get: Some(port),
};
unsafe extern "C" fn port_count(plugin: *const clap_plugin, input: bool) -> u32 {
    1 + u32::from(input && unsafe { adapter(plugin) }.sidechain.get())
}
unsafe extern "C" fn port(
    plugin: *const clap_plugin,
    index: u32,
    input: bool,
    info: *mut clap_audio_port_info,
) -> bool {
    if index >= unsafe { port_count(plugin, input) } {
        return false;
    }
    let info = unsafe { &mut *info };
    info.id = index;
    if index == 0 {
        write_text(&mut info.name, "Main");
        info.flags = CLAP_AUDIO_PORT_IS_MAIN;
    } else {
        write_text(&mut info.name, "Side chain");
        info.flags = 0;
    }
    info.channel_count = 2;
    info.port_type = CLAP_PORT_STEREO.as_ptr();
    info.in_place_pair = CLAP_INVALID_ID;
    true
}
/// Copy as much as fits, with its end mark, and only whole characters.
fn write_text(to: &mut [c_char], text: &str) {
    let mut end = text.len().min(to.len() - 1);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let text = text.as_bytes()[..end].iter().take_while(|byte| **byte != 0);
    let mut length = 0;
    for (to, byte) in to.iter_mut().zip(text) {
        *to = *byte as c_char;
        length += 1;
    }
    to[length] = 0;
}

static PARAMS: clap_plugin_params = clap_plugin_params {
    count: Some(parameter_count),
    get_info: Some(parameter_info),
    get_value: Some(parameter_value),
    value_to_text: Some(value_to_text),
    text_to_value: Some(text_to_value),
    flush: Some(flush),
};
unsafe extern "C" fn parameter_count(plugin: *const clap_plugin) -> u32 {
    unsafe { adapter(plugin) }.parameters().len() as u32
}
unsafe extern "C" fn parameter_info(
    plugin: *const clap_plugin,
    index: u32,
    info: *mut clap_param_info,
) -> bool {
    let this = unsafe { adapter(plugin) };
    let Some(parameter) = this.parameters().get(index as usize) else {
        return false;
    };
    let info = unsafe { &mut *info };
    info.id = parameter.id;
    info.flags = 0;
    if matches!(parameter.unit, UNIT_INDEXED | UNIT_BOOLEAN) {
        info.flags |= CLAP_PARAM_IS_STEPPED;
    }
    if parameter.flags & FLAG_METER != 0 || parameter.flags & FLAG_WRITABLE == 0 {
        info.flags |= CLAP_PARAM_IS_READONLY;
    }
    if parameter.flags & FLAG_EXPERT != 0 {
        info.flags |= CLAP_PARAM_IS_HIDDEN;
    }
    info.cookie = ptr::null_mut();
    write_text(&mut info.name, &parameter.name);
    write_text(&mut info.module, "");
    info.min_value = parameter.min;
    info.max_value = parameter.max;
    info.default_value = parameter.default;
    true
}
unsafe extern "C" fn parameter_value(plugin: *const clap_plugin, id: u32, to: *mut f64) -> bool {
    let this = unsafe { adapter(plugin) };
    let Some(parameter) = this.parameters().iter().find(|p| p.id == id) else {
        return false;
    };
    let mut value = 0f32;
    let read = unsafe { AudioUnitGetParameter(this.unit.get(), id, GLOBAL, 0, &mut value) } == 0;
    unsafe {
        *to = if read && value.is_finite() {
            f64::from(value).clamp(parameter.min, parameter.max)
        } else {
            parameter.default
        };
    }
    true
}
unsafe extern "C" fn value_to_text(
    plugin: *const clap_plugin,
    id: u32,
    value: f64,
    to: *mut c_char,
    size: u32,
) -> bool {
    let this = unsafe { adapter(plugin) };
    let Some(parameter) = this.parameters().iter().find(|p| p.id == id) else {
        return false;
    };
    if to.is_null() || size == 0 {
        return false;
    }
    let mut shown = String::new();
    if parameter.flags & FLAG_STRINGS != 0 {
        let value = value as f32;
        let mut request = StringFromValue {
            id,
            value: &value,
            text: ptr::null(),
        };
        if this.get(STRING_FROM_VALUE, GLOBAL, 0, &mut request) == 0
            && let Some(text) = Owned::new(request.text)
        {
            shown = text.text();
        }
    }
    if shown.is_empty() {
        shown = match parameter.unit {
            UNIT_BOOLEAN if value >= 0.5 => "On".into(),
            UNIT_BOOLEAN => "Off".into(),
            UNIT_INDEXED => format!("{value:.0}"),
            _ => format!("{value:.3}"),
        };
    }
    write_text(
        unsafe { std::slice::from_raw_parts_mut(to, size as usize) },
        &shown,
    );
    true
}
unsafe extern "C" fn text_to_value(
    plugin: *const clap_plugin,
    id: u32,
    text: *const c_char,
    to: *mut f64,
) -> bool {
    let this = unsafe { adapter(plugin) };
    let (Some(parameter), false) = (
        this.parameters().iter().find(|p| p.id == id),
        text.is_null(),
    ) else {
        return false;
    };
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    match text.trim().parse::<f64>() {
        Ok(value) if value.is_finite() => {
            unsafe { *to = value.clamp(parameter.min, parameter.max) };
            true
        }
        _ => false,
    }
}
unsafe extern "C" fn flush(
    plugin: *const clap_plugin,
    events: *const clap_input_events,
    _: *const clap_output_events,
) {
    unsafe { adapter(plugin).apply(events) };
}

static STATE: clap_plugin_state = clap_plugin_state {
    save: Some(save),
    load: Some(load),
};
unsafe extern "C" fn save(plugin: *const clap_plugin, stream: *const clap_ostream) -> bool {
    let this = unsafe { adapter(plugin) };
    let mut list = ptr::null();
    if !check(this.get(CLASS_INFO, GLOBAL, 0, &mut list)) {
        return false;
    }
    let Some(list) = Owned::new(list) else {
        return false;
    };
    let data =
        unsafe { CFPropertyListCreateData(ptr::null(), list.0, BINARY_PLIST, 0, ptr::null_mut()) };
    let Some(data) = Owned::new(data) else {
        return false;
    };
    let mut bytes = unsafe {
        std::slice::from_raw_parts(CFDataGetBytePtr(data.0), CFDataGetLength(data.0) as usize)
    };
    while !bytes.is_empty() {
        let written =
            unsafe { (*stream).write.unwrap()(stream, bytes.as_ptr().cast(), bytes.len() as u64) };
        if written <= 0 {
            return false;
        }
        bytes = &bytes[(written as usize).min(bytes.len())..];
    }
    true
}
unsafe extern "C" fn load(plugin: *const clap_plugin, stream: *const clap_istream) -> bool {
    let this = unsafe { adapter(plugin) };
    let mut bytes = Vec::new();
    let mut part = [0u8; 4096];
    loop {
        let read =
            unsafe { (*stream).read.unwrap()(stream, part.as_mut_ptr().cast(), part.len() as u64) };
        match read {
            0 => break,
            1.. => bytes.extend_from_slice(&part[..read as usize]),
            _ => return false,
        }
    }
    let list = unsafe {
        Owned::new(CFDataCreate(
            ptr::null(),
            bytes.as_ptr(),
            bytes.len() as isize,
        ))
        .and_then(|data| {
            Owned::new(CFPropertyListCreateWithData(
                ptr::null(),
                data.0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
            ))
        })
    };
    // Plain text is a property list too, but a unit relies on a dictionary.
    let Some(list) = list.filter(|l| unsafe { CFGetTypeID(l.0) == CFDictionaryGetTypeID() }) else {
        return false;
    };
    check(this.set(CLASS_INFO, GLOBAL, &list.0))
}

static LATENCIES: clap_plugin_latency = clap_plugin_latency { get: Some(latency) };
unsafe extern "C" fn latency(plugin: *const clap_plugin) -> u32 {
    unsafe { adapter(plugin) }.latency()
}

#[cfg(test)]
mod tests;
