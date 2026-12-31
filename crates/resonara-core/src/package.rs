//! Project files: a ZIP archive with the project and the audio it uses.
//!
//! `project.json` is the project, in which each clip names its audio by the path
//! in the archive. Clips that share their source share one entry. Audio is written as WAV without loss; any format
//! that can be imported is read.
use crate::{Clip, Project, Result, audio};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::{BufWriter, Cursor, Read, Seek, Write},
    path::Path,
    sync::Arc,
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

/// The extension of project files.
pub const EXTENSION: &str = "resonara";
const PROJECT: &str = "project.json";

type Samples = Arc<Vec<[f32; 2]>>;

pub fn supported_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

impl Project {
    /// Write the project and its audio as one archive.
    pub fn write_package(&self, output: impl Write + Seek) -> Result<()> {
        self.validate()?;
        let mut names = HashMap::new();
        let mut sources: Vec<(&Samples, u16)> = Vec::new();
        // The samples go into entries of their own, so the copy has none.
        let mut light = self.clone();
        let mut paths = Vec::new();
        for (track, light) in self.tracks.iter().zip(&mut light.tracks) {
            for (clip, light) in track.clips.iter().zip(&mut light.clips) {
                let source = (Arc::as_ptr(&clip.samples), clip.source_channels);
                let index = *names.entry(source).or_insert_with(|| {
                    sources.push((&clip.samples, clip.source_channels));
                    sources.len()
                });
                paths.push(format!("audio/{index}.wav"));
                light.samples = Samples::default();
            }
        }
        let mut project = serde_json::to_value(&light)?;
        for (clip, path) in clips(&mut project).zip(paths) {
            clip.remove("samples");
            clip.insert("audio".into(), path.into());
        }

        let mut zip = ZipWriter::new(output);
        let options = SimpleFileOptions::default();
        zip.start_file(
            PROJECT,
            options.compression_method(CompressionMethod::Deflated),
        )?;
        serde_json::to_writer(BufWriter::new(&mut zip), &project)?;
        for (index, (samples, channels)) in sources.into_iter().enumerate() {
            zip.start_file(
                format!("audio/{}.wav", index + 1),
                options.compression_method(CompressionMethod::Stored),
            )?;
            let mut entry = BufWriter::with_capacity(256 * 1024, &mut zip);
            write_wav(&mut entry, samples, channels, self.sample_rate)?;
            entry.flush()?;
        }
        zip.finish()?.flush()?;
        Ok(())
    }

    /// Read an archive written by `write_package`.
    pub fn read_package(input: impl Read + Seek) -> Result<Self> {
        let mut zip = ZipArchive::new(input)?;
        let mut project: Value =
            serde_json::from_reader(std::io::BufReader::new(zip.by_name(PROJECT)?))?;
        let mut paths = Vec::new();
        for clip in clips(&mut project) {
            match clip.remove("audio") {
                Some(Value::String(path)) => paths.push(path),
                _ => return Err("A region has no audio in the project file".into()),
            }
            clip.insert("samples".into(), Value::Array(Vec::new()));
        }
        let mut project: Project = serde_json::from_value(project)?;
        let mut sources: HashMap<String, Samples> = HashMap::new();
        let clips = project.tracks.iter_mut().flat_map(|t| &mut t.clips);
        for (clip, path) in clips.zip(paths) {
            let clip: &mut Clip = clip;
            clip.samples = match sources.get(&path) {
                Some(samples) => samples.clone(),
                None => {
                    let mut bytes = Vec::new();
                    zip.by_name(&path)
                        .map_err(|e| format!("{path}: {e}"))?
                        .read_to_end(&mut bytes)?;
                    let extension = Path::new(&path).extension().and_then(|e| e.to_str());
                    let decoded = audio::decode(Cursor::new(bytes), extension)
                        .map_err(|e| format!("{path}: {e}"))?;
                    if decoded.rate != project.sample_rate {
                        return Err(
                            format!("{path} is not at the sample rate of the project").into()
                        );
                    }
                    let samples = Arc::new(decoded.samples);
                    sources.insert(path, samples.clone());
                    samples
                }
            };
        }
        project.validate()?;
        Ok(project)
    }
}

fn clips(project: &mut Value) -> impl Iterator<Item = &mut serde_json::Map<String, Value>> {
    project
        .get_mut("tracks")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|track| track.get_mut("clips")?.as_array_mut())
        .flatten()
        .filter_map(Value::as_object_mut)
}

/// The narrowest PCM width that holds every sample exactly, or 32 for float.
fn width(samples: &[[f32; 2]]) -> u16 {
    let fits = |bits: i32| {
        let scale = 2f32.powi(bits - 1);
        samples.iter().flatten().all(|s| {
            let v = s * scale;
            v.fract() == 0. && (-scale..scale).contains(&v)
        })
    };
    if fits(16) {
        16
    } else if fits(24) {
        24
    } else {
        32
    }
}

fn write_wav(out: &mut impl Write, samples: &[[f32; 2]], channels: u16, rate: u32) -> Result<()> {
    let bits = width(samples);
    let frame = channels * (bits / 8);
    let size = samples.len() as u64 * u64::from(frame);
    let size = u32::try_from(size)
        .ok()
        .filter(|size| *size <= u32::MAX - 64)
        .ok_or("An audio source is too long to save")?;
    // Every width gives an even size except mono 24-bit with an odd length.
    let padding = size % 2;
    out.write_all(b"RIFF")?;
    out.write_all(&(36 + size + padding).to_le_bytes())?;
    out.write_all(b"WAVEfmt \x10\0\0\0")?;
    out.write_all(&(if bits == 32 { 3u16 } else { 1 }).to_le_bytes())?;
    out.write_all(&channels.to_le_bytes())?;
    out.write_all(&rate.to_le_bytes())?;
    out.write_all(&(rate * u32::from(frame)).to_le_bytes())?;
    out.write_all(&frame.to_le_bytes())?;
    out.write_all(&bits.to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&size.to_le_bytes())?;
    let scale = 2f32.powi(i32::from(bits) - 1);
    for sample in samples.iter().flat_map(|f| &f[..channels as usize]) {
        if bits == 32 {
            out.write_all(&sample.to_le_bytes())?;
        } else {
            let value = (sample * scale) as i32;
            out.write_all(&value.to_le_bytes()[..usize::from(bits / 8)])?;
        }
    }
    out.write_all(&[0][..padding as usize])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Track;

    fn clip(samples: Vec<[f32; 2]>, channels: u16) -> Clip {
        Clip {
            source_channels: channels,
            start: 0,
            source_offset: 0,
            frames: samples.len(),
            samples: Arc::new(samples),
            edit: Default::default(),
        }
    }
    fn project(clips: Vec<Clip>) -> Project {
        Project {
            tracks: vec![Track {
                name: "Audio".into(),
                clips,
                ..Default::default()
            }],
            ..Default::default()
        }
    }
    fn package(p: &Project) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        p.write_package(&mut out).unwrap();
        out.into_inner()
    }
    fn bits(p: &Project) -> u16 {
        width(&p.tracks[0].clips[0].samples)
    }

    #[test]
    fn audio_returns_exactly_in_every_width() {
        let i16s = [-32768., -1., 0., 1., 32767.].map(|v| v / 32768.);
        let i24s = [-8388608., -1., 5., 8388607., 256.].map(|v| v / 8388608.);
        let floats = [1., -1.5, 1e-9, 0.1, -0.];
        for (values, expected) in [(i16s, 16), (i24s, 24), (floats, 32)] {
            for channels in [1, 2] {
                let samples: Vec<_> = values
                    .iter()
                    .zip(values.iter().rev())
                    .map(|(l, r)| [*l, if channels == 1 { *l } else { *r }])
                    .collect();
                let p = project(vec![clip(samples.clone(), channels)]);
                assert_eq!(bits(&p), expected);
                let read = Project::read_package(Cursor::new(package(&p))).unwrap();
                let c = &read.tracks[0].clips[0];
                assert_eq!(c.source_channels, channels);
                assert_eq!(*c.samples, samples);
            }
        }
    }

    #[test]
    fn regions_of_one_source_share_it_in_the_file_and_after_opening() {
        let source = clip(vec![[0.25; 2]; 4800], 1);
        let mut p = project(vec![source.clone()]);
        let single = package(&p).len();
        for i in 1..8 {
            let mut next = source.clone();
            next.start = i * 4800;
            next.source_offset = 100;
            next.frames = 1000;
            p.tracks[0].clips.push(next);
        }
        let bytes = package(&p);
        assert!(bytes.len() < single + 1000, "{} {single}", bytes.len());
        let read = Project::read_package(Cursor::new(bytes)).unwrap();
        let clips = &read.tracks[0].clips;
        assert_eq!((clips[3].start, clips[3].source_offset), (3 * 4800, 100));
        assert!(
            clips
                .iter()
                .all(|c| Arc::ptr_eq(&c.samples, &clips[0].samples))
        );
    }

    #[test]
    fn everything_besides_the_audio_is_kept() {
        let p = Project::demo();
        let read = Project::read_package(Cursor::new(package(&p))).unwrap();
        assert_eq!(
            serde_json::to_value(&read).unwrap(),
            serde_json::to_value(&p).unwrap()
        );
    }

    #[test]
    fn damaged_packages_are_refused() {
        let bytes = package(&project(vec![clip(vec![[0.5; 2]; 100], 2)]));
        assert!(Project::read_package(Cursor::new(&bytes[..bytes.len() / 2])).is_err());
        assert!(Project::read_package(Cursor::new(b"PK")).is_err());
        assert!(Project::read_package(Cursor::new(b"")).is_err());
        assert!(Project::read_package(Cursor::new(b"{}")).is_err());

        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let mut json = serde_json::to_value(project(vec![clip(vec![], 1)])).unwrap();
        for c in clips(&mut json) {
            c.remove("samples");
            c.insert("audio".into(), "audio/9.wav".into());
        }
        zip.start_file(PROJECT, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&serde_json::to_vec(&json).unwrap()).unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let error = Project::read_package(Cursor::new(bytes))
            .unwrap_err()
            .to_string();
        assert!(error.contains("audio/9.wav"), "{error}");
    }
}
