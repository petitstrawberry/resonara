# Shared parts of the bundled plug-ins

Each bundled plug-in with a ScarletUI editor is its own Cargo workspace. They
include these sources, so that every plug-in stays one self-contained library.

- `clap/`: the CLAP entry, instances, parameters, notes, state and editor window.
  The crate root supplies the identity, the parameters and the sound; see the
  top of `plugin.rs`.
- `editor/`: embedding in the window of the host and the knob; see `embedded.rs`.
- `clap-sys/`: freestanding CLAP bindings with their licenses.
- `build_plugin.rs`: link policy for `build.rs`.
- `build_plugin.py`: build and audit, called by the `build.py` of each plug-in.
  `test-build.py` tests the audit.
