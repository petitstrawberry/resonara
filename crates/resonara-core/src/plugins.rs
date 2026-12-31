//! Control-thread-only CLAP preparation and persisted plug-in descriptions.
//!
//! Project files are data, never dynamic-library search paths. Only application
//! installation/search configuration authorizes a library location.
use crate::Result;
use resonara_clap::{HostPlugin, PluginOwner, RealtimePlugin};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;
mod catalog;
pub use catalog::{ClapCatalog, ClapChoice, scan_installed};

pub const BUNDLED_GAIN_LIBRARY: &str = "resonara-gain.clap";
pub const BUNDLED_GAIN_ID: &str = "org.resonara.gain";
pub const BUNDLED_FREEVERB_LIBRARY: &str = "resonara-freeverb.clap";
pub const BUNDLED_FREEVERB_ID: &str = "org.resonara.freeverb";
pub const BUNDLED_SYNTH_LIBRARY: &str = "resonara-synth.clap";
pub const BUNDLED_SYNTH_ID: &str = "org.resonara.synth";
/// In place of a library: the plug-in is an Audio Unit, found by its identity
/// in the registry of macOS.
pub const AUDIO_UNIT_LIBRARY: &str = "AudioUnit";
pub const MAX_STATE_BYTES: usize = 1024 * 1024;
pub const MAX_PROJECT_STATE_BYTES: usize = 16 * MAX_STATE_BYTES;
pub const MAX_PARAMETERS: usize = 1024;
const MAX_TEXT_BYTES: usize = 4096;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ClapParameter {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub value: f64,
    #[serde(default)]
    pub stepped: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ClapInsert {
    /// A display/identity basename only; never passed to the loader as a path.
    pub library: String,
    pub plugin_id: String,
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_state")]
    pub state: Vec<u8>,
    #[serde(default, deserialize_with = "deserialize_parameters")]
    pub parameters: Vec<ClapParameter>,
}

impl ClapInsert {
    /// Validate storage independently of local plug-in availability.
    pub fn validate(&self) -> Result<()> {
        if self.library.is_empty()
            || self.plugin_id.is_empty()
            || [&self.library, &self.plugin_id, &self.name]
                .iter()
                .any(|text| text.len() > MAX_TEXT_BYTES || text.contains('\0'))
        {
            return Err("Invalid CLAP plug-in metadata".into());
        }
        if self.state.len() > MAX_STATE_BYTES {
            return Err("CLAP state storage budget exceeded".into());
        }
        if self.parameters.len() > MAX_PARAMETERS {
            return Err("CLAP parameter count budget exceeded".into());
        }
        let mut ids = BTreeSet::new();
        for parameter in &self.parameters {
            if !ids.insert(parameter.id)
                || parameter.name.len() > MAX_TEXT_BYTES
                || parameter.name.contains('\0')
                || !parameter.min.is_finite()
                || !parameter.max.is_finite()
                || !parameter.value.is_finite()
                || parameter.min > parameter.max
                || !(parameter.min..=parameter.max).contains(&parameter.value)
            {
                return Err("Invalid CLAP parameter metadata".into());
            }
        }
        Ok(())
    }
    pub fn is_audio_unit(&self) -> bool {
        self.library == AUDIO_UNIT_LIBRARY
    }
    pub fn is_bundled_gain(&self) -> bool {
        self.library == BUNDLED_GAIN_LIBRARY && self.plugin_id == BUNDLED_GAIN_ID
    }
    pub fn is_bundled_freeverb(&self) -> bool {
        self.library == BUNDLED_FREEVERB_LIBRARY && self.plugin_id == BUNDLED_FREEVERB_ID
    }
    pub fn is_bundled_synth(&self) -> bool {
        self.library == BUNDLED_SYNTH_LIBRARY && self.plugin_id == BUNDLED_SYNTH_ID
    }
}

fn deserialize_limited<'de, D, T>(
    deserializer: D,
    limit: usize,
) -> std::result::Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Limited<T>(usize, std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Limited<T> {
        type Value = Vec<T>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            write!(formatter, "an array with at most {} entries", self.0)
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut values = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(self.0));
            while let Some(value) = seq.next_element()? {
                if values.len() == self.0 {
                    return Err(serde::de::Error::custom("CLAP storage budget exceeded"));
                }
                values.push(value);
            }
            Ok(values)
        }
    }
    deserializer.deserialize_seq(Limited(limit, std::marker::PhantomData))
}
fn deserialize_state<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<u8>, D::Error> {
    deserialize_limited(deserializer, MAX_STATE_BYTES)
}
fn deserialize_parameters<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<ClapParameter>, D::Error> {
    deserialize_limited(deserializer, MAX_PARAMETERS)
}

/// Resolve only application configuration and fixed installation locations.
/// A configured path is authoritative: failure does not unexpectedly load a
/// different installation. Relative configuration paths are rejected.
fn bundled_gain_path() -> Result<PathBuf> {
    bundled_path(BUNDLED_GAIN_LIBRARY, "RESONARA_CLAP_LIBRARY")
}
fn bundled_path(library: &str, override_name: &str) -> Result<PathBuf> {
    if let Some(path) = std::env::var_os(override_name) {
        let path = PathBuf::from(path);
        if !path.is_absolute() || !path.is_file() {
            return Err(
                format!("{override_name} must name an existing absolute library file").into(),
            );
        }
        return Ok(path);
    }
    // Prefer an app's own sidecar. Native targets without current_exe still
    // reach system/user installations and CLAP_PATH through the catalog below.
    if let Ok(executable) = std::env::current_exe() {
        for root in catalog::executable_roots(&executable) {
            let path = root.join(library);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    catalog::resolve(library)
        .map_err(|error| format!("Bundled {library} is unavailable: {error}").into())
}

/// Cheap UI availability hint only. An existing file can still fail ABI/state
/// validation during preparation; `Controls::unavailable_plugins` reports that.
pub fn is_available(insert: &ClapInsert) -> bool {
    if insert.is_audio_unit() {
        return audio_unit_installed(&insert.plugin_id);
    }
    library_path(insert).is_ok()
}

#[cfg(target_os = "macos")]
fn audio_unit_installed(id: &str) -> bool {
    resonara_clap::au::is_installed(id)
}
#[cfg(not(target_os = "macos"))]
fn audio_unit_installed(_: &str) -> bool {
    false
}
#[cfg(target_os = "macos")]
fn load_audio_unit(id: &str) -> Result<HostPlugin> {
    Ok(HostPlugin::load_audio_unit(id)?)
}
#[cfg(not(target_os = "macos"))]
fn load_audio_unit(_: &str) -> Result<HostPlugin> {
    Err("Audio Units are available on macOS only".into())
}

fn library_path(insert: &ClapInsert) -> Result<PathBuf> {
    if insert.library == BUNDLED_SYNTH_LIBRARY {
        return if insert.is_bundled_synth() {
            bundled_path(BUNDLED_SYNTH_LIBRARY, "RESONARA_SYNTH_LIBRARY")
        } else {
            Err("Unknown bundled CLAP identity".into())
        };
    }
    if insert.library == BUNDLED_FREEVERB_LIBRARY {
        return if insert.is_bundled_freeverb() {
            bundled_path(BUNDLED_FREEVERB_LIBRARY, "RESONARA_FREEVERB_LIBRARY")
        } else {
            Err("Unknown bundled CLAP identity".into())
        };
    }
    // Preserve the bundled override and reject an unrelated ID masquerading as it.
    if insert.library == BUNDLED_GAIN_LIBRARY {
        return if insert.is_bundled_gain() {
            bundled_gain_path()
        } else {
            Err("Unknown bundled CLAP identity".into())
        };
    }
    catalog::resolve(&insert.library)
}

fn load_inactive(insert: &ClapInsert) -> Result<HostPlugin> {
    insert.validate()?;
    let mut host = if insert.is_audio_unit() {
        load_audio_unit(&insert.plugin_id)?
    } else {
        HostPlugin::load(&library_path(insert)?, Some(&insert.plugin_id))?
    };
    // Even an empty blob must be accepted by the effect. Never silently turn
    // a missing/corrupt saved state into a default-sounding successful export.
    host.load_state(&insert.state)?;
    remember_sidechain(insert, &host);
    Ok(host)
}

fn snapshot(host: &mut HostPlugin, library: &str) -> Result<ClapInsert> {
    let plugin_id = host.descriptor().id.clone();
    let name = host.descriptor().name.clone();
    let parameters = host
        .parameters()
        .iter()
        .map(|parameter| {
            Ok(ClapParameter {
                id: parameter.id,
                name: parameter.name.clone(),
                min: parameter.min_value,
                max: parameter.max_value,
                value: host.parameter_value(parameter.id)?,
                stepped: parameter.stepped,
                read_only: parameter.read_only,
                hidden: parameter.hidden,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let insert = ClapInsert {
        library: library.into(),
        plugin_id,
        name,
        state: host.save_state()?,
        parameters,
    };
    insert.validate()?;
    remember_sidechain(&insert, host);
    Ok(insert)
}

/// Which plug-ins have a side-chain input, as far as they have been loaded.
static SIDECHAINS: Mutex<BTreeMap<(String, String), bool>> = Mutex::new(BTreeMap::new());
fn remember_sidechain(insert: &ClapInsert, host: &HostPlugin) {
    SIDECHAINS.lock().unwrap_or_else(|e| e.into_inner()).insert(
        (insert.library.clone(), insert.plugin_id.clone()),
        host.has_sidechain(),
    );
}
/// Whether the plug-in has a side-chain input; None before it was first loaded.
pub fn has_sidechain(insert: &ClapInsert) -> Option<bool> {
    SIDECHAINS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&(insert.library.clone(), insert.plugin_id.clone()))
        .copied()
}

/// Inspect the bundled effect on the calling control thread, including its
/// default opaque state and generic parameter metadata. No activated DSP leaks.
pub fn load_bundled_gain() -> Result<ClapInsert> {
    let mut host = HostPlugin::load(&bundled_gain_path()?, Some(BUNDLED_GAIN_ID))?;
    snapshot(&mut host, BUNDLED_GAIN_LIBRARY)
}
pub fn load_bundled_freeverb() -> Result<ClapInsert> {
    let path = bundled_path(BUNDLED_FREEVERB_LIBRARY, "RESONARA_FREEVERB_LIBRARY")?;
    let mut host = HostPlugin::load(&path, Some(BUNDLED_FREEVERB_ID))?;
    snapshot(&mut host, BUNDLED_FREEVERB_LIBRARY)
}

pub fn load_bundled_synth() -> Result<ClapInsert> {
    let path = bundled_path(BUNDLED_SYNTH_LIBRARY, "RESONARA_SYNTH_LIBRARY")?;
    let mut host = HostPlugin::load(&path, Some(BUNDLED_SYNTH_ID))?;
    snapshot(&mut host, BUNDLED_SYNTH_LIBRARY)
}

/// Load a catalog identity on the owner/control thread, with default opaque state.
pub fn load_installed(choice: &ClapChoice) -> Result<ClapInsert> {
    let mut host = if choice.library == AUDIO_UNIT_LIBRARY {
        load_audio_unit(&choice.plugin_id)?
    } else {
        HostPlugin::load(&catalog::resolve(&choice.library)?, Some(&choice.plugin_id))?
    };
    snapshot(&mut host, &choice.library)
}

/// Restore, edit and resnapshot an inactive instance on the control thread.
/// Cached UI metadata never replaces the plug-in's authoritative state.
pub fn set_parameter(insert: &ClapInsert, id: u32, value: f64) -> Result<ClapInsert> {
    set_parameters(insert, &[(id, value)])
}

/// Apply one editor submission to one inactive instance, then save once.
pub fn set_parameters(insert: &ClapInsert, values: &[(u32, f64)]) -> Result<ClapInsert> {
    let mut host = load_inactive(insert)?;
    for &(id, value) in values {
        host.set_parameter(id, value)?;
    }
    snapshot(&mut host, &insert.library)
}

/// Where a plug-in is used in the graph.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Role {
    Effect,
    Instrument,
}
pub(crate) fn activate(
    insert: &ClapInsert,
    role: Role,
    sample_rate: u32,
    quantum: usize,
    sidechain: bool,
) -> Result<(PluginOwner, RealtimePlugin)> {
    let mut host = load_inactive(insert)?;
    host.connect_sidechain(sidechain)?;
    if host.descriptor().is_instrument() != (role == Role::Instrument) {
        return Err("CLAP plug-in cannot be used in this place".into());
    }
    Ok(host.activate(sample_rate as f64, quantum)?)
}

/// Main-thread editor for a stopped/bypassed insert. Playback editors instead
/// use the live PluginOwner, never a second instance of the playing processor.
pub struct ClapEditor {
    host: HostPlugin,
    library: String,
}
impl ClapEditor {
    pub fn open(insert: &ClapInsert) -> Result<Option<Self>> {
        let host = load_inactive(insert)?;
        if !host.open_editor()? {
            return Ok(None);
        }
        Ok(Some(Self {
            host,
            library: insert.library.clone(),
        }))
    }
    pub fn poll(&mut self) -> Result<bool> {
        self.host.service_main_thread()?;
        Ok(self.host.editor_is_open()?)
    }
    pub fn snapshot(&mut self, force: bool) -> Result<Option<ClapInsert>> {
        if !force && !self.host.take_editor_dirty()? {
            return Ok(None);
        }
        snapshot(&mut self.host, &self.library).map(Some)
    }
    pub fn close(&self) -> Result<()> {
        self.host.close_editor()?;
        Ok(())
    }
}
pub(crate) fn snapshot_live(
    owner: &PluginOwner,
    previous: &ClapInsert,
    force: bool,
    automated: impl Fn(u32) -> bool,
) -> Result<Option<ClapInsert>> {
    let announced = owner.has_changed();
    let Some((values, state)) = owner.editor_snapshot(force)? else {
        return Ok(None);
    };
    // Where automation has moved a parameter is not an edit.
    let mut moved = values.iter().filter(|(id, value)| {
        let known = previous.parameters.iter().find(|p| p.id == *id);
        known.is_some_and(|parameter| parameter.value != *value)
    });
    if !announced && moved.clone().count() > 0 && moved.all(|(id, _)| automated(*id)) {
        return Ok(None);
    }
    let mut insert = previous.clone();
    insert.state = state;
    for parameter in &mut insert.parameters {
        if let Some((_, value)) = values.iter().find(|(id, _)| *id == parameter.id) {
            parameter.value = *value;
        }
    }
    insert.validate()?;
    Ok(Some(insert))
}
