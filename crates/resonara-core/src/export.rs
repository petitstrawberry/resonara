//! The samples of an exported WAV file.
use crate::Result;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SampleDepth {
    Int16,
    #[default]
    Int24,
    Float32,
}

impl SampleDepth {
    pub fn bits(self) -> u16 {
        match self {
            Self::Int16 => 16,
            Self::Int24 => 24,
            Self::Float32 => 32,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportFormat {
    pub depth: SampleDepth,
    /// Noise that keeps the rounding of integer samples from following the
    /// sound. Float samples are not rounded and get none.
    pub dither: bool,
}

impl ExportFormat {
    pub const FLOAT: Self = Self {
        depth: SampleDepth::Float32,
        dither: false,
    };
}

impl Default for ExportFormat {
    fn default() -> Self {
        Self {
            depth: SampleDepth::default(),
            dither: true,
        }
    }
}

/// Triangular noise of up to one step either way. Every export starts with the
/// same seed, so equal projects make equal files.
struct Dither(u64);

impl Dither {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn next(&mut self) -> f64 {
        self.uniform() - self.uniform()
    }
}

pub(crate) struct Writer {
    file: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
    format: ExportFormat,
    dither: Dither,
    clipped: u64,
}

impl Writer {
    pub fn create(path: &Path, sample_rate: u32, format: ExportFormat) -> Result<Self> {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate,
            bits_per_sample: format.depth.bits(),
            sample_format: if format.depth == SampleDepth::Float32 {
                hound::SampleFormat::Float
            } else {
                hound::SampleFormat::Int
            },
        };
        Ok(Self {
            file: hound::WavWriter::create(path, spec)?,
            format,
            dither: Dither(0x9e37_79b9_7f4a_7c15),
            clipped: 0,
        })
    }

    pub fn write(&mut self, sample: f32) -> Result<()> {
        if self.format.depth == SampleDepth::Float32 {
            return Ok(self.file.write_sample(sample)?);
        }
        self.clipped += u64::from(sample.abs() > 1.);
        let full = f64::from(1u32 << (self.format.depth.bits() - 1));
        let noise = if self.format.dither {
            self.dither.next()
        } else {
            0.
        };
        let step = (f64::from(sample) * full + noise).round();
        Ok(self
            .file
            .write_sample(step.clamp(-full, full - 1.) as i32)?)
    }

    /// The number of samples that were above full scale and had to be cut.
    pub fn finish(self) -> Result<u64> {
        self.file.finalize()?;
        Ok(self.clipped)
    }
}
