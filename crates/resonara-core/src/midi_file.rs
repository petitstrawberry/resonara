//! Standard MIDI Files, reduced to notes, tempo and time signature.
use crate::{
    Result, TimeSignature,
    notes::{KEYS, MAX_REGION_NOTES, MAX_TICKS, Note, TICKS_PER_QUARTER},
};
use std::path::Path;

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TRACKS: usize = 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MidiTrack {
    pub name: Option<String>,
    /// In start order, in ticks of `TICKS_PER_QUARTER`.
    pub notes: Vec<Note>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MidiFile {
    /// Tracks that contain notes.
    pub tracks: Vec<MidiTrack>,
    /// The first tempo, in quarter notes per minute.
    pub tempo: Option<f64>,
    /// The first time signature.
    pub time_signature: Option<TimeSignature>,
}

pub fn read(path: &Path) -> Result<MidiFile> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("MIDI file is larger than 64 MiB".into());
    }
    parse(&bytes)
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        if count > self.0.len() {
            return Err("MIDI file ends unexpectedly".into());
        }
        let (taken, rest) = self.0.split_at(count);
        self.0 = rest;
        Ok(taken)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into()?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }
    /// Seven bits per byte, four bytes at most.
    fn variable(&mut self) -> Result<u32> {
        let mut value = 0;
        for _ in 0..4 {
            let byte = self.byte()?;
            value = value << 7 | (byte & 0x7f) as u32;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("Invalid MIDI variable-length number".into())
    }
}

pub fn parse(bytes: &[u8]) -> Result<MidiFile> {
    let mut reader = Reader(bytes);
    if reader.take(4).ok() != Some(b"MThd") {
        return Err("Not a Standard MIDI File".into());
    }
    let length = reader.u32()? as usize;
    let mut header = Reader(reader.take(length)?);
    let format = header.u16()?;
    if format > 1 {
        return Err("Only MIDI file formats 0 and 1 are supported".into());
    }
    let declared = header.u16()?;
    let division = header.u16()?;
    if division == 0 || division & 0x8000 != 0 {
        return Err("MIDI files with SMPTE time are not supported".into());
    }
    let mut file = MidiFile::default();
    let mut found = 0;
    // Tempo and time signature may be in any track; the earliest event counts.
    let mut tempo_at = u64::MAX;
    let mut signature_at = u64::MAX;
    while found < declared as usize && !reader.0.is_empty() {
        let kind = reader.take(4)?;
        let length = reader.u32()? as usize;
        // Some writers leave the last length too long.
        let body = reader.take(length.min(reader.0.len()))?;
        if kind != b"MTrk" {
            continue;
        }
        found += 1;
        if found > MAX_TRACKS {
            return Err("MIDI file has too many tracks".into());
        }
        let parsed = parse_track(body, division)?;
        if let Some((at, tempo)) = parsed.tempo
            && at < tempo_at
        {
            (tempo_at, file.tempo) = (at, Some(tempo));
        }
        if let Some((at, signature)) = parsed.signature
            && at < signature_at
        {
            (signature_at, file.time_signature) = (at, Some(signature));
        }
        if format == 0 {
            file.tracks.extend(split_channels(parsed));
        } else {
            let notes: Vec<_> = parsed.notes.into_iter().map(|(_, note)| note).collect();
            if !notes.is_empty() {
                file.tracks.push(MidiTrack {
                    name: parsed.name,
                    notes,
                });
            }
        }
    }
    if found == 0 {
        return Err("MIDI file has no tracks".into());
    }
    Ok(file)
}

/// Format 0 stores every part in one track, one channel each.
fn split_channels(parsed: ParsedTrack) -> Vec<MidiTrack> {
    let mut tracks: Vec<_> = (0..16u8)
        .filter_map(|channel| {
            let notes: Vec<_> = parsed
                .notes
                .iter()
                .filter(|(from, _)| *from == channel)
                .map(|(_, note)| *note)
                .collect();
            (!notes.is_empty()).then(|| MidiTrack {
                name: Some(format!("Channel {}", channel + 1)),
                notes,
            })
        })
        .collect();
    if let [track] = tracks.as_mut_slice() {
        track.name = parsed.name;
    }
    tracks
}

#[derive(Default)]
struct ParsedTrack {
    name: Option<String>,
    notes: Vec<(u8, Note)>,
    tempo: Option<(u64, f64)>,
    signature: Option<(u64, TimeSignature)>,
}
fn parse_track(body: &[u8], division: u16) -> Result<ParsedTrack> {
    let mut reader = Reader(body);
    let mut track = ParsedTrack::default();
    let mut time = 0u64;
    let mut running = None;
    // Start and velocity of sounding notes, by channel and key.
    let mut sounding = vec![None::<(u64, u8)>; 16 * KEYS];
    let scale = |time: u64| (time * TICKS_PER_QUARTER + division as u64 / 2) / division as u64;
    let finish = |track: &mut ParsedTrack, slot: usize, start: u64, velocity: u8, end: u64| {
        if track.notes.len() == MAX_REGION_NOTES {
            return Err("MIDI track has too many notes".into());
        }
        let start = scale(start);
        track.notes.push((
            (slot / KEYS) as u8,
            Note {
                start,
                length: (scale(end) - start).max(1),
                key: (slot % KEYS) as u8,
                velocity,
            },
        ));
        Result::Ok(())
    };
    while !reader.0.is_empty() {
        time += reader.variable()? as u64;
        if scale(time) > MAX_TICKS {
            return Err("MIDI file is too long".into());
        }
        let mut status = reader.0.first().copied().ok_or("MIDI event is missing")?;
        if status & 0x80 != 0 {
            reader.byte()?;
        } else {
            status = running.ok_or("MIDI event without status")?;
        }
        match status {
            0xff => {
                running = None;
                let kind = reader.byte()?;
                let length = reader.variable()? as usize;
                let data = reader.take(length)?;
                match (kind, data) {
                    (0x2f, _) => break,
                    (0x03, _) if track.name.is_none() => {
                        let name: String = String::from_utf8_lossy(data)
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(64)
                            .collect();
                        let name = name.trim();
                        track.name = (!name.is_empty()).then(|| name.into());
                    }
                    (0x51, &[a, b, c]) if track.tempo.is_none() => {
                        let micros = u32::from_be_bytes([0, a, b, c]);
                        if micros != 0 {
                            track.tempo = Some((time, 60_000_000. / micros as f64));
                        }
                    }
                    (0x58, &[numerator, power, ..]) if track.signature.is_none() => {
                        let signature = TimeSignature {
                            numerator,
                            denominator: 1u8.checked_shl(power as u32).unwrap_or(0),
                        };
                        if signature.valid() {
                            track.signature = Some((time, signature));
                        }
                    }
                    _ => {}
                }
            }
            0xf0 | 0xf7 => {
                running = None;
                let length = reader.variable()? as usize;
                reader.take(length)?;
            }
            0x80..=0xef => {
                running = Some(status);
                let first = reader.byte()?;
                let second = match status & 0xf0 {
                    0xc0 | 0xd0 => 0,
                    _ => reader.byte()?,
                };
                if first > 127 || second > 127 {
                    return Err("Invalid MIDI data byte".into());
                }
                if matches!(status & 0xf0, 0x80 | 0x90) {
                    let slot = (status & 0x0f) as usize * KEYS + first as usize;
                    // A second strike also ends the first.
                    if let Some((start, velocity)) = sounding[slot].take() {
                        finish(&mut track, slot, start, velocity, time)?;
                    }
                    if status & 0xf0 == 0x90 && second != 0 {
                        sounding[slot] = Some((time, second));
                    }
                }
            }
            _ => return Err("Invalid MIDI status byte".into()),
        }
    }
    for (slot, note) in sounding.into_iter().enumerate() {
        if let Some((start, velocity)) = note {
            finish(&mut track, slot, start, velocity, time)?;
        }
    }
    track
        .notes
        .sort_by_key(|(channel, note)| (note.start, note.key, *channel));
    Ok(track)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(format: u16, division: u16, tracks: &[&[u8]]) -> Vec<u8> {
        let mut bytes = b"MThd\0\0\0\x06".to_vec();
        for value in [format, tracks.len() as u16, division] {
            bytes.extend(value.to_be_bytes());
        }
        for track in tracks {
            bytes.extend(b"MTrk");
            bytes.extend((track.len() as u32).to_be_bytes());
            bytes.extend(*track);
        }
        bytes
    }
    fn note(start: u64, length: u64, key: u8, velocity: u8) -> Note {
        Note {
            start,
            length,
            key,
            velocity,
        }
    }

    #[test]
    fn reads_running_status_names_tempo_and_meter() {
        let conductor: &[u8] = &[
            0, 0xff, 0x51, 3, 0x07, 0xa1, 0x20, // 500000 µs, 120 BPM
            0, 0xff, 0x58, 4, 6, 3, 24, 8, // 6/8
            0, 0xff, 0x2f, 0,
        ];
        let part: &[u8] = &[
            0, 0xff, 0x03, 5, b'P', b'i', b'a', b'n', b'o', // name
            0, 0x90, 60, 100, // strike
            0x60, 60, 0, // 96 ticks later, velocity 0 with running status
            0x81, 0x40, 0x90, 64, 80, // 192 ticks later
            0x60, 0x80, 64, 0, //
            0, 0xff, 0x2f, 0,
        ];
        let parsed = parse(&file(1, 96, &[conductor, part])).unwrap();
        assert_eq!(parsed.tempo, Some(120.));
        assert_eq!(
            parsed.time_signature,
            Some(TimeSignature {
                numerator: 6,
                denominator: 8
            })
        );
        assert_eq!(
            parsed.tracks,
            [MidiTrack {
                name: Some("Piano".into()),
                notes: vec![note(0, 960, 60, 100), note(2880, 960, 64, 80)],
            }]
        );
    }
    #[test]
    fn single_track_files_are_divided_by_channel() {
        let track: &[u8] = &[
            0, 0x90, 60, 100, 0, 0x99, 36, 90, 10, 0x80, 60, 0, 0, 0x89, 36, 0,
        ];
        let parsed = parse(&file(0, 960, &[track])).unwrap();
        let names: Vec<_> = parsed.tracks.iter().map(|t| t.name.as_deref()).collect();
        assert_eq!(names, [Some("Channel 1"), Some("Channel 10")]);
        assert_eq!(parsed.tracks[1].notes, [note(0, 10, 36, 90)]);
    }
    #[test]
    fn a_repeated_or_unfinished_note_ends() {
        let track: &[u8] = &[0, 0x90, 60, 1, 10, 60, 2, 10, 0xff, 0x2f, 0];
        let parsed = parse(&file(1, 960, &[track])).unwrap();
        assert_eq!(
            parsed.tracks[0].notes,
            [note(0, 10, 60, 1), note(10, 10, 60, 2)]
        );
    }
    #[test]
    fn skips_system_exclusive_controllers_and_unknown_chunks() {
        let track: &[u8] = &[
            0, 0xf0, 2, 1, 0xf7, 0, 0xb0, 7, 100, 0, 0xc0, 5, 0, 0xe0, 0, 64, 0, 0x90, 60, 9, 5,
            0x80, 60, 0,
        ];
        let mut bytes = file(1, 960, &[]);
        bytes[11] = 1;
        bytes.extend(b"XFIH\0\0\0\x02ab");
        bytes.extend(b"MTrk");
        bytes.extend((track.len() as u32).to_be_bytes());
        bytes.extend(track);
        assert_eq!(parse(&bytes).unwrap().tracks[0].notes, [note(0, 5, 60, 9)]);
    }
    #[test]
    fn damaged_files_are_errors() {
        assert!(parse(b"").is_err());
        assert!(parse(b"RIFF").is_err());
        assert!(parse(&file(2, 960, &[&[]])).is_err());
        assert!(parse(&file(1, 0, &[&[]])).is_err());
        assert!(parse(&file(1, 0xe250, &[&[]])).is_err());
        let track: &[u8] = &[0, 0x90, 60, 100, 0x60, 0x80, 60, 0];
        let whole = file(1, 96, &[track]);
        for length in 0..whole.len() {
            // Never panics; a cut may still leave a readable prefix.
            let _ = parse(&whole[..length]);
        }
        assert!(parse(&file(1, 96, &[&[0, 60, 1]])).is_err());
        assert!(parse(&file(1, 96, &[&[0, 0x90, 200, 1]])).is_err());
    }
}
