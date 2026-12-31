//! Events of a block: notes for instruments, in the dialect that their note port
//! accepts, and parameter values.
use super::*;

/// Notes accepted in one block.
pub const MAX_NOTE_EVENTS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NoteEventKind {
    /// Velocity in (0, 1].
    On {
        velocity: f32,
    },
    Off,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteEvent {
    /// Frames from the start of the block.
    pub time: u32,
    /// MIDI key number, 60 is middle C.
    pub key: u8,
    pub kind: NoteEventKind,
}

/// In time order, inside the block and representable in both dialects.
pub(super) fn valid(notes: &[NoteEvent], frames: usize) -> bool {
    notes.len() <= MAX_NOTE_EVENTS
        && notes.windows(2).all(|pair| pair[0].time <= pair[1].time)
        && notes.iter().all(|note| {
            (note.time as usize) < frames
                && note.key < 128
                && match note.kind {
                    NoteEventKind::On { velocity } => velocity > 0. && velocity <= 1.,
                    NoteEventKind::Off => true,
                }
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoteDialect {
    Clap,
    Midi,
}
impl NoteDialect {
    /// The dialect of a plug-in's first note input, preferring CLAP's own.
    pub(super) fn of(plugin: *const clap_plugin, ports: &clap_plugin_note_ports) -> Result<Self> {
        let (Some(count), Some(get)) = (ports.count, ports.get) else {
            return Err(Error::new("Invalid CLAP note ports"));
        };
        if unsafe { count(plugin, true) } == 0 {
            return Err(Error::new("CLAP instrument has no note input"));
        }
        let mut info: clap_note_port_info = unsafe { std::mem::zeroed() };
        if !unsafe { get(plugin, 0, true, &mut info) } {
            return Err(Error::new("Invalid CLAP note port metadata"));
        }
        if info.supported_dialects & CLAP_NOTE_DIALECT_CLAP != 0 {
            Ok(Self::Clap)
        } else if info.supported_dialects & CLAP_NOTE_DIALECT_MIDI != 0 {
            Ok(Self::Midi)
        } else {
            Err(Error::new(
                "CLAP instrument accepts neither CLAP nor MIDI notes",
            ))
        }
    }
}

/// Parameter values accepted in one block.
pub const MAX_PARAMETER_EVENTS: usize = 1024;

/// A new value of a parameter during a block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterEvent {
    /// Frames from the start of the block.
    pub time: u32,
    pub id: u32,
    pub value: f64,
}

/// In time order and inside the block.
pub(super) fn valid_parameters(parameters: &[ParameterEvent], frames: usize) -> bool {
    parameters.len() <= MAX_PARAMETER_EVENTS
        && parameters
            .windows(2)
            .all(|pair| pair[0].time <= pair[1].time)
        && parameters
            .iter()
            .all(|event| (event.time as usize) < frames && event.value.is_finite())
}

#[repr(C)]
#[derive(Clone, Copy)]
union Event {
    header: clap_event_header,
    note: clap_event_note,
    midi: clap_event_midi,
    parameter: clap_event_param_value,
}

/// Preallocated events of one block.
pub(super) struct EventQueue {
    /// None for effects, which take no notes.
    dialect: Option<NoteDialect>,
    events: Vec<Event>,
}
impl EventQueue {
    pub(super) fn new(dialect: Option<NoteDialect>) -> Self {
        let notes = dialect.map_or(0, |_| MAX_NOTE_EVENTS);
        Self {
            dialect,
            events: Vec::with_capacity(notes + MAX_PARAMETER_EVENTS),
        }
    }
    pub(super) fn takes_notes(&self) -> bool {
        self.dialect.is_some()
    }
    /// The returned list borrows this queue until the next call. Both kinds have
    /// passed their check, so the storage never grows. A value applies to the
    /// notes that begin with it.
    pub(super) fn fill(
        &mut self,
        notes: &[NoteEvent],
        parameters: &[ParameterEvent],
    ) -> clap_input_events {
        self.events.clear();
        let mut parameters = parameters.iter().peekable();
        if let Some(dialect) = self.dialect {
            for note in notes {
                while let Some(event) = parameters.next_if(|event| event.time <= note.time) {
                    self.events.push(parameter_event(event));
                }
                self.events.push(dialect.event(note));
            }
        }
        self.events.extend(parameters.map(parameter_event));
        clap_input_events {
            ctx: (&self.events as *const Vec<Event>).cast_mut().cast(),
            size: Some(queue_size),
            get: Some(queue_get),
        }
    }
}
fn parameter_event(event: &ParameterEvent) -> Event {
    Event {
        parameter: clap_event_param_value {
            header: clap_event_header {
                size: size_of::<clap_event_param_value>() as u32,
                time: event.time,
                space_id: CLAP_CORE_EVENT_SPACE_ID,
                type_: CLAP_EVENT_PARAM_VALUE,
                flags: 0,
            },
            param_id: event.id,
            cookie: ptr::null_mut(),
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value: event.value,
        },
    }
}
impl NoteDialect {
    fn event(self, note: &NoteEvent) -> Event {
        let header = |size: usize, type_| clap_event_header {
            size: size as u32,
            time: note.time,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_,
            flags: 0,
        };
        match self {
            Self::Clap => {
                let (type_, velocity) = match note.kind {
                    NoteEventKind::On { velocity } => (CLAP_EVENT_NOTE_ON, velocity as f64),
                    NoteEventKind::Off => (CLAP_EVENT_NOTE_OFF, 0.),
                };
                Event {
                    note: clap_event_note {
                        header: header(size_of::<clap_event_note>(), type_),
                        note_id: -1,
                        port_index: 0,
                        channel: 0,
                        key: note.key as i16,
                        velocity,
                    },
                }
            }
            Self::Midi => {
                let (status, velocity) = match note.kind {
                    // Velocity 0 would mean note-off.
                    NoteEventKind::On { velocity } => {
                        (0x90, (velocity * 127.).round().clamp(1., 127.) as u8)
                    }
                    NoteEventKind::Off => (0x80, 0),
                };
                Event {
                    midi: clap_event_midi {
                        header: header(size_of::<clap_event_midi>(), CLAP_EVENT_MIDI),
                        port_index: 0,
                        data: [status, note.key, velocity],
                    },
                }
            }
        }
    }
}
unsafe extern "C" fn queue_size(list: *const clap_input_events) -> u32 {
    unsafe { &*(*list).ctx.cast::<Vec<Event>>() }.len() as u32
}
unsafe extern "C" fn queue_get(
    list: *const clap_input_events,
    index: u32,
) -> *const clap_event_header {
    unsafe { &*(*list).ctx.cast::<Vec<Event>>() }
        .get(index as usize)
        .map_or(ptr::null(), |event| (event as *const Event).cast())
}
