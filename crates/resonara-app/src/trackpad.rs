//! Zoom gestures of the trackpads of macOS, and changes of Command over a view
//! without the focus. The window reports neither.
use block2::RcBlock;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventType};
use raw_window_handle::RawWindowHandle;
use scarlet_ui::PlatformWindow;
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    /// Fingers moved apart (above 1) or together, with Option or Shift held or not.
    Pinch { scale: f64, vertical: bool },
    /// A double tap with two fingers.
    Tap,
    /// Command was pressed or released.
    Command(bool),
}
thread_local! {
    static WINDOW: Cell<Option<isize>> = const { Cell::new(None) };
    static SEEN: RefCell<Vec<Gesture>> = const { RefCell::new(Vec::new()) };
}

/// Listen to the gestures over `window`. Later calls do nothing.
pub fn listen(window: &dyn PlatformWindow) {
    if WINDOW.get().is_some() {
        return;
    }
    let Some(RawWindowHandle::AppKit(handle)) = window.raw_window_handle() else {
        return;
    };
    // SAFETY: the window owns this view and is borrowed for the whole call. This
    // is the main thread, where AppKit calls the block too.
    unsafe {
        let view: &objc2_app_kit::NSView = handle.ns_view.cast().as_ref();
        let Some(window) = view.window() else { return };
        WINDOW.set(Some(window.windowNumber()));
        let block = RcBlock::new(|event: NonNull<NSEvent>| {
            note(event.as_ref());
            event.as_ptr()
        });
        // The listener stays until the application ends.
        std::mem::forget(NSEvent::addLocalMonitorForEventsMatchingMask_handler(
            NSEventMask::Magnify | NSEventMask::SmartMagnify | NSEventMask::FlagsChanged,
            &block,
        ));
    }
}

fn note(event: &NSEvent) {
    // SAFETY: each kind of event has the properties that are read from it.
    let gesture = unsafe {
        if Some(event.windowNumber()) != WINDOW.get() {
            return;
        }
        if event.r#type() == NSEventType::FlagsChanged {
            let keys = event.modifierFlags();
            Gesture::Command(keys.contains(NSEventModifierFlags::NSEventModifierFlagCommand))
        } else if event.r#type() == NSEventType::SmartMagnify {
            Gesture::Tap
        } else {
            let keys = event.modifierFlags();
            Gesture::Pinch {
                scale: (1. + event.magnification()).max(0.1),
                vertical: keys.contains(NSEventModifierFlags::NSEventModifierFlagOption)
                    || keys.contains(NSEventModifierFlags::NSEventModifierFlagShift),
            }
        }
    };
    SEEN.with_borrow_mut(|seen| seen.push(gesture));
}

/// The gestures since the last call.
pub fn take() -> Vec<Gesture> {
    SEEN.take()
}
