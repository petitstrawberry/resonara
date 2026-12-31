//! The Cocoa view of an Audio Unit as the embedded window of a CLAP plug-in.
use super::*;
use clap_sys::ext::{gui::*, timer_support::*};
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::{AnyClass, AnyObject, Sel},
    sel,
};
use objc2_app_kit::NSView;
use objc2_foundation::{MainThreadMarker, NSPoint, NSSize};

/// How often the size of the view is compared, in milliseconds.
const PERIOD: u32 = 60;

#[derive(Default)]
pub(super) struct Gui {
    // Only the owner's thread, which is the main thread here, uses these.
    view: UnsafeCell<Option<Retained<NSView>>>,
    size: Cell<(u32, u32)>,
    timer: Cell<Option<u32>>,
}
impl Gui {
    fn view(&self) -> Option<&NSView> {
        unsafe { &*self.view.get() }.as_deref()
    }
}

static GUI: clap_plugin_gui = clap_plugin_gui {
    is_api_supported: Some(is_api_supported),
    get_preferred_api: None,
    create: Some(create),
    destroy: Some(destroy),
    set_scale: None,
    get_size: Some(get_size),
    can_resize: None,
    get_resize_hints: None,
    adjust_size: None,
    set_size: None,
    set_parent: Some(set_parent),
    set_transient: None,
    suggest_title: None,
    show: Some(show),
    hide: Some(hide),
};
static TIMER: clap_plugin_timer_support = clap_plugin_timer_support {
    on_timer: Some(on_timer),
};
pub(super) fn extension() -> *const c_void {
    (&GUI as *const clap_plugin_gui).cast()
}
pub(super) fn timer() -> *const c_void {
    (&TIMER as *const clap_plugin_timer_support).cast()
}

/// The bundle and the class of the view that the unit names.
fn cocoa_view(this: &Adapter) -> Option<(Owned, Owned)> {
    let mut size = 0;
    let mut writable = 0;
    let unit = this.unit.get();
    unsafe {
        if AudioUnitGetPropertyInfo(unit, COCOA_UI, GLOBAL, 0, &mut size, &mut writable) != 0
            || (size as usize) < size_of::<CocoaView>()
        {
            return None;
        }
        // It may offer several classes, of which the first is its own choice.
        let mut words = vec![ptr::null::<c_void>(); (size as usize).div_ceil(size_of::<Ref>())];
        let to = words.as_mut_ptr().cast();
        if AudioUnitGetProperty(unit, COCOA_UI, GLOBAL, 0, to, &mut size) != 0 {
            return None;
        }
        let mut objects = words.into_iter().map(Owned::new);
        Some((objects.next()??, objects.next()??))
    }
}

unsafe extern "C" fn is_api_supported(
    plugin: *const clap_plugin,
    api: *const c_char,
    floating: bool,
) -> bool {
    !floating
        && unsafe { CStr::from_ptr(api) } == c"cocoa"
        && cocoa_view(unsafe { adapter(plugin) }).is_some()
}
unsafe extern "C" fn create(plugin: *const clap_plugin, _: *const c_char, _: bool) -> bool {
    let this = unsafe { adapter(plugin) };
    if MainThreadMarker::new().is_none() {
        return false;
    }
    let Some(view) = autoreleasepool(|_| unsafe { make_view(this) }) else {
        return false;
    };
    unsafe { *this.gui.view.get() = Some(view) };
    this.gui.size.set(measure(this));
    unsafe {
        if let Some(timers) = this.host_extension::<clap_host_timer_support>(CLAP_EXT_TIMER_SUPPORT)
            && let Some(register) = timers.register_timer
        {
            let mut id = 0;
            if register(this.host, PERIOD, &mut id) {
                this.gui.timer.set(Some(id));
            }
        }
    }
    true
}

unsafe extern "C" {
    fn objc_msgSend();
}
/// Send a message whose signature the caller vouches for. The unit's pointer has
/// another type in the runtime than here, which a checked call would refuse.
macro_rules! send {
    ($object:expr, $selector:expr $(, $argument:expr => $kind:ty)* ; $result:ty) => {{
        let call: unsafe extern "C" fn(*mut AnyObject, Sel $(, $kind)*) -> $result =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        call($object, $selector $(, $argument)*)
    }};
}
/// The factory of the view follows the AUCocoaUIBase protocol.
unsafe fn make_view(this: &Adapter) -> Option<Retained<NSView>> {
    let (location, class) = cocoa_view(this)?;
    unsafe {
        let bundles = AnyClass::get(c"NSBundle")? as *const AnyClass;
        let bundle = send!(bundles.cast_mut().cast(), sel!(bundleWithURL:), location.0 => Ref; *mut AnyObject);
        if bundle.is_null() {
            return None;
        }
        let class = send!(bundle, sel!(classNamed:), class.0 => Ref; *mut AnyObject);
        if class.is_null() {
            return None;
        }
        let factory = send!(class, sel!(alloc); *mut AnyObject);
        let factory = send!(factory, sel!(init); *mut AnyObject);
        let factory = Retained::from_raw(factory)?;
        let view = send!(
            Retained::as_ptr(&factory).cast_mut(),
            sel!(uiViewForAudioUnit:withSize:),
            this.unit.get() => Unit,
            NSSize::new(800., 600.) => NSSize;
            *mut NSView
        );
        Retained::retain(view)
    }
}
fn measure(this: &Adapter) -> (u32, u32) {
    this.gui.view().map_or((0, 0), |view| {
        let size = view.frame().size;
        (size.width.ceil() as u32, size.height.ceil() as u32)
    })
}
unsafe extern "C" fn destroy(plugin: *const clap_plugin) {
    let this = unsafe { adapter(plugin) };
    unsafe {
        if let Some(id) = this.gui.timer.take()
            && let Some(timers) =
                this.host_extension::<clap_host_timer_support>(CLAP_EXT_TIMER_SUPPORT)
            && let Some(unregister) = timers.unregister_timer
        {
            unregister(this.host, id);
        }
        // The view must be gone before the unit is.
        autoreleasepool(|_| {
            if let Some(view) = (*this.gui.view.get()).take() {
                view.removeFromSuperview();
            }
        });
    }
}
unsafe extern "C" fn get_size(
    plugin: *const clap_plugin,
    width: *mut u32,
    height: *mut u32,
) -> bool {
    let size = unsafe { adapter(plugin) }.gui.size.get();
    unsafe { (*width, *height) = size };
    size.0 > 0 && size.1 > 0
}
unsafe extern "C" fn set_parent(plugin: *const clap_plugin, window: *const clap_window) -> bool {
    let this = unsafe { adapter(plugin) };
    let Some(view) = this.gui.view() else {
        return false;
    };
    unsafe {
        let Some(parent) = (*window).specific.cocoa.cast::<NSView>().as_ref() else {
            return false;
        };
        // The window follows the size of the view, never the other way round.
        parent.setAutoresizesSubviews(false);
        view.setFrameOrigin(NSPoint::new(0., 0.));
        parent.addSubview(view);
    }
    true
}
unsafe extern "C" fn show(plugin: *const clap_plugin) -> bool {
    if let Some(view) = unsafe { adapter(plugin) }.gui.view() {
        view.setHidden(false);
    }
    true
}
unsafe extern "C" fn hide(plugin: *const clap_plugin) -> bool {
    if let Some(view) = unsafe { adapter(plugin) }.gui.view() {
        view.setHidden(true);
    }
    true
}
/// A unit resizes its view by itself. The window follows it.
unsafe extern "C" fn on_timer(plugin: *const clap_plugin, _: u32) {
    let this = unsafe { adapter(plugin) };
    let size = measure(this);
    if size == this.gui.size.get() || size.0 == 0 || size.1 == 0 {
        return;
    }
    this.gui.size.set(size);
    unsafe {
        if let Some(gui) = this.host_extension::<clap_host_gui>(CLAP_EXT_GUI)
            && let Some(resize) = gui.request_resize
        {
            resize(this.host, size.0, size.1);
        }
    }
}
