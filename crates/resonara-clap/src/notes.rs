//! Notes sent to instruments, in the dialect that their note port accepts.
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

#[repr(C)]
#[derive(Clone, Copy)]
union Event {
    header: clap_event_header,
    note: clap_event_note,
    midi: clap_event_midi,
}

/// Preallocated events of one block.
pub(super) struct NoteQueue {
    dialect: NoteDialect,
    events: Vec<Event>,
}
impl NoteQueue {
    pub(super) fn new(dialect: NoteDialect) -> Self {
        Self {
            dialect,
            events: Vec::with_capacity(MAX_NOTE_EVENTS),
        }
    }
    /// The returned list borrows this queue until the next call. `notes` has
    /// passed `valid`, so the storage never grows.
    pub(super) fn fill(&mut self, notes: &[NoteEvent]) -> clap_input_events {
        self.events.clear();
        for note in notes {
            self.events.push(self.dialect.event(note));
        }
        clap_input_events {
            ctx: (&self.events as *const Vec<Event>).cast_mut().cast(),
            size: Some(queue_size),
            get: Some(queue_get),
        }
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
