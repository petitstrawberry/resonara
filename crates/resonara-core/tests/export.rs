use resonara_core::{Clip, ClipEdit, ExportFormat, Project, SampleDepth, Track};
use std::{path::PathBuf, sync::Arc};

struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("resonara-export-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn project(samples: Vec<[f32; 2]>) -> Project {
    Project {
        master: 1.,
        tracks: vec![Track {
            name: "Track".into(),
            clips: vec![Clip {
                source_channels: 2,
                start: 0,
                source_offset: 0,
                frames: samples.len(),
                samples: Arc::new(samples),
                edit: ClipEdit::default(),
            }],
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn plain(depth: SampleDepth) -> ExportFormat {
    ExportFormat {
        depth,
        dither: false,
    }
}

fn read(path: &PathBuf) -> (hound::WavSpec, Vec<i32>) {
    let mut wav = hound::WavReader::open(path).unwrap();
    let samples = wav.samples::<i32>().map(Result::unwrap).collect();
    (wav.spec(), samples)
}

#[test]
fn integer_files_hold_rounded_samples_and_count_what_they_cut() {
    let temp = Temp::new("integer");
    let p = project(vec![[0., 0.5], [-0.5, 1.], [-1., 1.5], [-2., 0.25]]);
    for depth in [SampleDepth::Int16, SampleDepth::Int24] {
        let path = temp.0.join("mix.wav");
        assert_eq!(p.export(&path, plain(depth)).unwrap(), 2);
        let (spec, samples) = read(&path);
        assert_eq!(
            (spec.channels, spec.bits_per_sample, spec.sample_format),
            (2, depth.bits(), hound::SampleFormat::Int)
        );
        let full = 1 << (depth.bits() - 1);
        let expected = [
            0,
            full / 2,
            -full / 2,
            full - 1,
            -full,
            full - 1,
            -full,
            full / 4,
        ];
        assert_eq!(samples, expected);
    }
    let path = temp.0.join("float.wav");
    assert_eq!(p.export(&path, ExportFormat::FLOAT).unwrap(), 0);
    let mut wav = hound::WavReader::open(&path).unwrap();
    let samples: Vec<f32> = wav.samples().map(Result::unwrap).collect();
    assert_eq!(samples, [0., 0.5, -0.5, 1., -1., 1.5, -2., 0.25]);
}

#[test]
fn dither_keeps_a_level_below_one_step_and_repeats() {
    let temp = Temp::new("dither");
    let step = 1. / 32768.;
    let quiet = 0.3 * step;
    let p = project(vec![[quiet, -quiet]; 100_000]);
    let path = temp.0.join("mix.wav");
    p.export(&path, plain(SampleDepth::Int16)).unwrap();
    assert!(read(&path).1.iter().all(|sample| *sample == 0));

    let dithered = ExportFormat {
        depth: SampleDepth::Int16,
        dither: true,
    };
    p.export(&path, dithered).unwrap();
    let (_, samples) = read(&path);
    assert!(samples.iter().all(|sample| sample.abs() <= 1));
    for (channel, expected) in [(0, 0.3), (1, -0.3)] {
        let sum: i32 = samples.iter().skip(channel).step_by(2).sum();
        assert!((f64::from(sum) / 100_000. - expected).abs() < 0.01);
    }
    p.export(&path, dithered).unwrap();
    assert_eq!(read(&path).1, samples);
}
