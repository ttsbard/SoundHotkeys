//! Resampling a track from the rate of its file to the rate of its device, and folding its
//! channels into those of the device.
//!
//! Both run in the audio callback, for every track on every device, so nothing here allocates
//! or locks: [`SincTable`] holds the weights of a windowed-sinc kernel for one pair of rates,
//! built once per pair, [`resample`] runs a stretch of interleaved frames through it, and
//! [`map_channels`] adds the result to what the device plays.

/// The taps of the kernel between rates that are close to each other.
const TAPS: usize = 32;
/// How finely the way between two frames of the file is tabulated.
const PHASES: usize = 512;

/// The weights that take a track from one sample rate to another.
#[derive(Debug)]
pub struct SincTable {
    /// The frames of the file a frame of the device reads on each side of its position.
    half: usize,
    /// Frames of the file per frame of the device.
    step: f64,
    /// `PHASES + 1` rows of `2 * half` weights; row `p` interpolates `p / PHASES` of the way
    /// between two frames.
    weights: Vec<f32>,
}

impl SincTable {
    /// The kernel that takes `source_rate` to `target_rate`.
    pub fn new(source_rate: u32, target_rate: u32) -> Self {
        let ratio = target_rate as f64 / source_rate as f64;
        // The kernel is a low-pass filter: it cuts below the Nyquist frequency of the device,
        // and is widened to stay steep the lower it has to cut.
        let cutoff = ratio.min(1.0);
        let widen = if cutoff >= 0.75 {
            1.0
        } else {
            (1.0 / cutoff).ceil()
        };
        let half = (TAPS as f64 / 2.0 * widen) as usize;
        let taps = 2 * half;

        let mut weights = Vec::with_capacity((PHASES + 1) * taps);
        for phase in 0..=PHASES {
            let fraction = phase as f64 / PHASES as f64;
            let row = weights.len();
            for k in 0..taps {
                let offset = k as f64 - (half - 1) as f64;
                weights.push(kernel(offset - fraction, cutoff, half as f64) as f32);
            }
            // Every row passes a constant unchanged.
            let sum: f32 = weights[row..].iter().sum();
            for weight in &mut weights[row..] {
                *weight /= sum;
            }
        }

        Self {
            half,
            step: source_rate as f64 / target_rate as f64,
            weights,
        }
    }

    /// The frames of the file a frame of the device reads past its position.
    pub fn half(&self) -> usize {
        self.half
    }

    /// Frames of the file per frame of the device.
    pub fn step(&self) -> f64 {
        self.step
    }

    fn row(&self, phase: usize) -> &[f32] {
        let taps = 2 * self.half;
        &self.weights[phase * taps..][..taps]
    }
}

/// The Blackman-Harris window times a sinc, the low-pass filter of cutoff `cutoff` (as a
/// fraction of the Nyquist frequency of the file) with its support in `-half..half`.
fn kernel(x: f64, cutoff: f64, half: f64) -> f64 {
    let scaled = cutoff * x;
    let sinc = if scaled == 0.0 {
        1.0
    } else {
        let argument = std::f64::consts::PI * scaled;
        argument.sin() / argument
    };

    // Where `x` is across the support of the kernel, 0 at one end and 1 at the other.
    let position = (x + half) / (2.0 * half);
    let window = if position <= 0.0 || position >= 1.0 {
        0.0
    } else {
        use std::f64::consts::TAU;
        0.35875 - 0.48829 * (TAU * position).cos() + 0.14128 * (2.0 * TAU * position).cos()
            - 0.01168 * (3.0 * TAU * position).cos()
    };

    cutoff * sinc * window
}

/// Resamples `count` frames of a track for the device.
///
/// The frames start at the fractional frame `position` of the file. `source` holds interleaved
/// frames of `channels` samples, the first of them being frame `base` of the file; a frame the
/// kernel reaches outside of it is read as the nearest one in it. The `count * channels`
/// resampled samples go to `out`, which has to be that long.
pub fn resample(
    table: &SincTable,
    source: &[f32],
    channels: usize,
    base: usize,
    position: f64,
    count: usize,
    out: &mut [f32],
) {
    debug_assert!(out.len() >= count * channels);

    let frames = source.len() / channels;
    if frames == 0 {
        out[..count * channels].fill(0.0);
        return;
    }
    let last = frames - 1;
    let base = base as isize;
    let first_tap = table.half as isize - 1;

    for (frame, out_frame) in out.chunks_exact_mut(channels).take(count).enumerate() {
        let frame_position = position + frame as f64 * table.step;
        let whole = frame_position.floor();
        // Rounded up to a whole phase, the fraction would read the row after the last one.
        let phase = (((frame_position - whole) as f32) * PHASES as f32) as usize;
        let phase = phase.min(PHASES - 1);
        let between = (frame_position - whole) as f32 * PHASES as f32 - phase as f32;
        let row = table.row(phase);
        let next_row = table.row(phase + 1);

        out_frame.fill(0.0);
        let whole = whole as isize;
        for k in 0..2 * table.half {
            let weight = row[k] + (next_row[k] - row[k]) * between;
            if weight == 0.0 {
                continue;
            }
            let source_frame = (whole + k as isize - first_tap - base).clamp(0, last as isize);
            let samples = &source[source_frame as usize * channels..][..channels];
            for (out, sample) in out_frame.iter_mut().zip(samples) {
                *out += *sample * weight;
            }
        }
    }
}

/// Adds `frames`, interleaved frames of `channels` samples playing at `gain`, to the output of
/// a device with `out_channels` channels.
///
/// A device with more channels than the file gets every file channel on several of its own; one
/// with fewer gets the average of the file channels that fall on each of them.
pub fn map_channels(
    frames: &[f32],
    channels: usize,
    out_channels: usize,
    gain: f32,
    out: &mut [f32],
) {
    if channels == out_channels {
        for (out, sample) in out.iter_mut().zip(frames) {
            *out += *sample * gain;
        }
    } else if channels < out_channels {
        for (frame, file_frame) in frames.chunks_exact(channels).enumerate() {
            let out_frame = &mut out[frame * out_channels..][..out_channels];
            for (channel, out) in out_frame.iter_mut().enumerate() {
                *out += file_frame[channel % channels] * gain;
            }
        }
    } else {
        // The file channels that fall on a device channel are averaged: the sum is kept apart
        // from the mix that is already in `out`.
        debug_assert!(out_channels <= FOLD.len());
        let fold = channels as f32 / out_channels as f32;
        let mut summed = FOLD;
        for (frame, file_frame) in frames.chunks_exact(channels).enumerate() {
            summed[..out_channels].fill(0.0);
            for (channel, sample) in file_frame.iter().enumerate() {
                summed[channel % out_channels] += *sample;
            }
            let out_frame = &mut out[frame * out_channels..][..out_channels];
            for (out, sample) in out_frame.iter_mut().zip(&summed[..out_channels]) {
                *out += *sample / fold * gain;
            }
        }
    }
}

/// What a frame is summed into before it is folded onto fewer channels.
const FOLD: [f32; 32] = [0.0; 32];

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    fn sine(rate: u32, frequency: f64, amplitude: f64, frames: usize, channels: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|frame| {
                let value = amplitude * (TAU * frequency * frame as f64 / rate as f64).sin();
                std::iter::repeat_n(value as f32, channels)
            })
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn the_kernel_passes_a_whole_position_unchanged() {
        let up = SincTable::new(44_100, 48_000);
        assert_eq!(up.half(), 16);
        assert_eq!(up.step(), 44_100.0 / 48_000.0);

        let row = up.row(0);
        assert!((row[15] - 1.0).abs() < 1e-6, "{row:?}");
        for (k, weight) in row.iter().enumerate() {
            if k != 15 {
                assert!(weight.abs() < 1e-6, "{row:?}");
            }
        }
        for phase in 0..=PHASES {
            let sum: f32 = up.row(phase).iter().sum();
            assert!((sum - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn resampling_keeps_a_tone_at_its_pitch_and_level() {
        // One second of a 1 kHz tone from a 44.1 kHz file, for a 48 kHz device.
        let source = sine(44_100, 1000.0, 0.5, 44_100, 2);
        let table = SincTable::new(44_100, 48_000);
        let count = 48_000;
        let mut out = vec![0.0; count * 2];
        resample(&table, &source, 2, 0, 0.0, count, &mut out);

        let interior = &out[2 * 64..2 * (count - 64)];
        assert!((rms(interior) - 0.5 / 2.0_f32.sqrt()).abs() < 1e-3);

        // Away from the edges, every sample is the tone itself.
        for frame in [1000, 12_345, 30_000, 47_000] {
            let expected = 0.5 * (TAU * 1000.0 * frame as f64 / 48_000.0).sin() as f32;
            let actual = out[2 * frame];
            assert!((actual - expected).abs() < 2e-3, "{actual} vs {expected}");
        }
    }

    #[test]
    fn resampling_back_keeps_the_tone_too() {
        // A 48 kHz file on a 44.1 kHz device: the kernel has to cut a little below 22 kHz.
        let source = sine(48_000, 1000.0, 0.8, 48_000, 1);
        let table = SincTable::new(48_000, 44_100);
        assert!(table.half() >= 16);

        let count = 44_100;
        let mut out = vec![0.0; count];
        resample(&table, &source, 1, 0, 0.0, count, &mut out);
        assert!((rms(&out[256..count - 256]) - 0.8 / 2.0_f32.sqrt()).abs() < 1e-3);

        let expected = 0.8 * (TAU * 1000.0 * 20_000.0 / 44_100.0).sin() as f32;
        assert!(
            (out[20_000] - expected).abs() < 2e-3,
            "{} vs {expected}",
            out[20_000]
        );
    }

    #[test]
    fn downsampling_cuts_what_the_device_cannot_play() {
        // A 30 kHz tone of a 96 kHz file is above what a 48 kHz device can play.
        let source = sine(96_000, 30_000.0, 1.0, 96_000, 1);
        let table = SincTable::new(96_000, 48_000);
        assert!(table.half() > 16, "the kernel widens when it cuts low");

        let mut out = vec![0.0; 48_000];
        resample(&table, &source, 1, 0, 0.0, 48_000, &mut out);
        assert!(out[512..47_488].iter().all(|sample| sample.abs() < 1e-3));

        // A tone the device can play stays.
        let source = sine(96_000, 10_000.0, 1.0, 96_000, 1);
        let mut out = vec![0.0; 48_000];
        resample(&table, &source, 1, 0, 0.0, 48_000, &mut out);
        assert!((rms(&out[512..47_488]) - 1.0 / 2.0_f32.sqrt()).abs() < 1e-3);
    }

    fn expect(actual: &[f32], expected: &[f32]) {
        for (actual, expected) in actual.iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-5, "{actual} vs {expected}");
        }
        assert_eq!(actual.len(), expected.len());
    }

    #[test]
    fn the_edges_of_the_source_are_repeated() {
        // A constant stereo track, half a frame of the file per frame of the device: whatever
        // frame the kernel reads, the value is the same.
        let source = [0.25, 1.0, 0.25, 1.0, 0.25, 1.0];
        let table = SincTable::new(48_000, 96_000);
        let mut out = vec![0.0; 2 * 3];

        // Before the source, where every frame before it is its first one.
        resample(&table, &source, 2, 1, -2.5, 3, &mut out);
        expect(&out, &[0.25, 1.0, 0.25, 1.0, 0.25, 1.0]);

        // Past it, where every frame after it is its last one.
        resample(&table, &source, 2, 1, 2.5, 3, &mut out);
        expect(&out, &[0.25, 1.0, 0.25, 1.0, 0.25, 1.0]);

        // A track that changes tells the frames apart again: on a whole position, a frame of
        // the device is a frame of the file, as it is. The frames are file frames 1, 2 and 3.
        let source = [0.25, 1.0, 0.25, 1.0, 0.5, 2.0];
        resample(&table, &source, 2, 1, 3.0, 1, &mut out);
        expect(&out[..2], &[0.5, 2.0]);
    }

    #[test]
    fn an_empty_source_is_silence() {
        let table = SincTable::new(44_100, 48_000);
        let mut out = vec![7.0; 3 * 2];
        resample(&table, &[], 2, 0, 0.0, 3, &mut out);
        assert_eq!(out, vec![0.0; 6]);
    }

    #[test]
    fn channels_are_folded_into_those_of_the_device() {
        // One mono frame onto two channels.
        let mut out = vec![0.0, 0.0];
        map_channels(&[0.5], 1, 2, 0.5, &mut out);
        assert_eq!(out, vec![0.25, 0.25]);

        // A stereo frame onto one: the average.
        let mut out = vec![0.0];
        map_channels(&[0.4, 0.8], 2, 1, 1.0, &mut out);
        assert!((out[0] - 0.6).abs() < 1e-6);

        // Stereo onto four: both file channels on both pairs.
        let mut out = vec![0.0; 4];
        map_channels(&[0.25, 0.75], 2, 4, 1.0, &mut out);
        expect(&out, &[0.25, 0.75, 0.25, 0.75]);

        // Four onto two: each device channel averages two file channels.
        let mut out = vec![0.0; 2];
        map_channels(&[0.2, 0.4, 0.6, 0.8], 4, 2, 1.0, &mut out);
        expect(&out, &[0.4, 0.6]);

        // Mixing adds to what is there.
        let mut out = vec![0.1, 0.1];
        map_channels(&[0.2, 0.3], 2, 2, 2.0, &mut out);
        expect(&out, &[0.5, 0.7]);

        // Several frames keep their order.
        let mut out = vec![0.0; 6];
        map_channels(&[1.0, 2.0, 3.0], 1, 2, 1.0, &mut out);
        expect(&out, &[1.0, 1.0, 2.0, 2.0, 3.0, 3.0]);
        let mut out = vec![0.0; 2];
        map_channels(&[1.0, 3.0, 2.0, 6.0], 2, 1, 1.0, &mut out);
        expect(&out, &[2.0, 4.0]);
    }
}
