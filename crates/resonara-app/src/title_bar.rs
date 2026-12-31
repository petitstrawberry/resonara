//! Lines the window buttons of macOS up with the header, which takes the place
//! of a title bar there.
use objc2_app_kit::{NSView, NSWindowButton, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::RawWindowHandle;
use scarlet_ui::PlatformWindow;

const LEFT: f64 = 22.;
const STEP: f64 = 20.;

/// Center the buttons at `center` points from the top of the window. AppKit
/// moves them back whenever it lays out the window, so this is called in every
/// cycle and does nothing while they are in place.
pub fn place_buttons(window: &dyn PlatformWindow, center: f64) {
    let Some(RawWindowHandle::AppKit(handle)) = window.raw_window_handle() else {
        return;
    };
    // SAFETY: the window owns this view and is borrowed for the whole call,
    // which happens on the main thread, where the event loop runs.
    unsafe {
        let view: &NSView = handle.ns_view.cast().as_ref();
        let Some(window) = view.window() else { return };
        if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return;
        }
        let Some(close) = window.standardWindowButton(NSWindowButton::NSWindowCloseButton) else {
            return;
        };
        let Some(bar) = close.superview() else { return };
        let Some(container) = bar.superview() else {
            return;
        };
        // As wide as the window: AppKit draws the edge light and the round
        // corners of the window on this view.
        let frame = window.frame().size;
        let size = NSSize::new(frame.width, center * 2.);
        let place = NSRect::new(NSPoint::new(0., frame.height - size.height), size);
        if container.frame() != place {
            container.setFrame(place);
        }
        let inside = NSRect::new(NSPoint::new(0., 0.), size);
        if bar.frame() != inside {
            bar.setFrame(inside);
        }
        for (i, kind) in [
            NSWindowButton::NSWindowCloseButton,
            NSWindowButton::NSWindowMiniaturizeButton,
            NSWindowButton::NSWindowZoomButton,
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(button) = window.standardWindowButton(kind) {
                let y = center - button.frame().size.height * 0.5;
                let origin = NSPoint::new(LEFT + STEP * i as f64, y);
                if button.frame().origin != origin {
                    button.setFrameOrigin(origin);
                }
            }
        }
    }
}
