use super::*;

fn on(time: u32, key: u8, velocity: f32) -> NoteEvent {
    NoteEvent {
        time,
        key,
        kind: NoteEventKind::On { velocity },
    }
}
fn off(time: u32, key: u8) -> NoteEvent {
    NoteEvent {
        time,
        key,
        kind: NoteEventKind::Off,
    }
}
fn headers(list: &clap_input_events) -> Vec<*const clap_event_header> {
    let count = unsafe { list.size.unwrap()(list) };
    assert!(unsafe { list.get.unwrap()(list, count) }.is_null());
    (0..count)
        .map(|index| unsafe { list.get.unwrap()(list, index) })
        .collect()
}

#[test]
fn clap_dialect_keeps_time_key_and_velocity() {
    let mut queue = NoteQueue::new(NoteDialect::Clap);
    let list = queue.fill(&[on(3, 60, 0.5), off(100, 60)]);
    let events: Vec<_> = headers(&list)
        .into_iter()
        .map(|header| unsafe { *header.cast::<clap_event_note>() })
        .collect();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].header.type_, CLAP_EVENT_NOTE_ON);
    assert_eq!(
        (events[0].header.time, events[0].key, events[0].velocity),
        (3, 60, 0.5)
    );
    assert_eq!(events[1].header.type_, CLAP_EVENT_NOTE_OFF);
    assert_eq!((events[1].header.time, events[1].key), (100, 60));
}

#[test]
fn midi_dialect_never_turns_a_quiet_note_into_a_note_off() {
    let mut queue = NoteQueue::new(NoteDialect::Midi);
    let list = queue.fill(&[on(0, 64, 0.001), on(1, 65, 1.), off(2, 64)]);
    let data: Vec<_> = headers(&list)
        .into_iter()
        .map(|header| unsafe { (*header.cast::<clap_event_midi>()).data })
        .collect();
    assert_eq!(data, [[0x90, 64, 1], [0x90, 65, 127], [0x80, 64, 0]]);
}

#[test]
fn a_queue_starts_empty_for_every_block_and_never_grows() {
    let mut queue = NoteQueue::new(NoteDialect::Clap);
    let full = vec![off(0, 1); MAX_NOTE_EVENTS];
    assert!(notes::valid(&full, 1));
    assert_eq!(headers(&queue.fill(&full)).len(), MAX_NOTE_EVENTS);
    assert_eq!(headers(&queue.fill(&[])).len(), 0);
}

#[test]
fn notes_must_be_ordered_and_inside_the_block() {
    assert!(notes::valid(&[on(0, 0, 1.), off(0, 0), off(127, 127)], 128));
    assert!(!notes::valid(&[off(5, 60), on(4, 60, 1.)], 128));
    assert!(!notes::valid(&[off(128, 60)], 128));
    assert!(!notes::valid(&[off(0, 128)], 128));
    for velocity in [0., -1., 1.1, f32::NAN] {
        assert!(!notes::valid(&[on(0, 60, velocity)], 128));
    }
    assert!(!notes::valid(&vec![off(0, 1); MAX_NOTE_EVENTS + 1], 128));
}
