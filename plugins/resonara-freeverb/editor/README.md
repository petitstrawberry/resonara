# Resonara Freeverb editor

Plugin-owned ScarletUI controls shared by the embedded Cocoa and Scarlet/SWS
adapters. Resonara does not depend on or instantiate this crate.

`FreeverbEditor::new([wet, dry, room_size, damping, width])` is the view. All
controls are bindings to one state with the five values, normalized to 0–1. They
show two decimal places and edit in steps of 0.01; a finer value from the host
stays until its control is moved. The selected preset is derived from the values.

`Response` draws the reverb from the same state and has the points to drag.

`Embedded` is what the adapters share: the rendering pipeline, taking over the
values from the host, sending changes back and advancing animations on each host
timer call.

`CocoaEditor` creates an NSView, attaches it through `clap.gui.set_parent`, forwards
input and caches the rendered bitmap. Every AppKit draw paints that cached image,
including redraws without ScarletUI damage. It uses flipped coordinates
consistently and follows the effective appearance of its view. The Cocoa adapter
pins its Mach-O image after its first GUI creation because registered Objective-C classes retain method
pointers; editor instances and bitmaps are still destroyed normally.
`SwsEditor` consumes the experimental C parent bridge supplied by a host and
presents BGRA frames. Neither adapter creates an application or an event loop.

The CLAP plugin owns both adapters and their lifetime. Host timers service GUI
updates on the main thread. GUI changes request a CLAP parameter flush; DSP sees
only atomics and never accesses ScarletUI objects. Editor teardown precedes
parent/window destruction. On Scarlet the editor uses ScarletUI with the
target's `std`, linked statically into the plugin; no SWS/window backend is
linked into the plugin itself.

The crate has its own Cargo workspace and lockfile, using the same pinned
ScarletUI revision as the host.

```sh
cargo test --locked --manifest-path plugins/resonara-freeverb/editor/Cargo.toml
cargo fmt --manifest-path plugins/resonara-freeverb/editor/Cargo.toml -- --check
```

`FREEVERB_EDITOR_IMAGES=<directory>` with the ignored test `write_images` writes
the editor in both color schemes as PPM.

MIT.
