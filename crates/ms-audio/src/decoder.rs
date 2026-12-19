//! Decoding audio files to PCM with Symphonia: MP3, WAV, OGG (Vorbis), FLAC, and AAC in M4A.
//!
//! This is `decode_audio` of `audio/effects.rs` in `app-tts-v2`, cut in two so that a long file
//! plays before it is decoded to the end: [`PcmDecoder::open`] probes a file and
//! [`PcmDecoder::decode_packet`] decodes it one packet at a time into a [`PcmBuffer`], which
//! the mixer reads while a decoder is still filling it. [`decode_file`] is the whole round
//! trip at once.
//!

use std::{
    fmt,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

use symphonia::core::{
    audio::{AudioBuffer, AudioBufferRef, Signal},
    codecs::{DecoderOptions, CODEC_TYPE_NULL},
    errors::Error as SymphoniaError,
    formats::FormatOptions,
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
    probe::Hint,
    sample::Sample,
};

/// The frames a [`PcmBuffer`] holds. `f32`, interleaved: the channels of a frame in a row.
type Samples = f32;

/// The frames of a [`PcmBuffer`] are kept in blocks of this many frames, so that a decoder
/// appends in pieces of a few kilobytes whatever the length of the file.
const BLOCK_FRAMES: usize = 4096;

/// Why a file could not be decoded.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("cannot open the file: {0}")]
    Open(#[from] io::Error),
    #[error("unsupported audio: {0}")]
    Unsupported(String),
    #[error("the file has no audio track")]
    NoTrack,
    #[error("the file has no audio")]
    NoAudio,
    #[error("{0}")]
    Decode(String),
}

impl From<SymphoniaError> for DecodeError {
    fn from(error: SymphoniaError) -> Self {
        match error {
            SymphoniaError::IoError(cause) => Self::Open(cause),
            SymphoniaError::Unsupported(feature) => Self::Unsupported(feature.to_owned()),
            other => Self::Decode(other.to_string()),
        }
    }
}
/// Interleaved `f32` PCM, possibly still being filled by a decoder.
///
/// The invariants of `AudioPcm` of `app-tts-v2`: at least one channel, a sample rate above
/// zero, a whole number of frames, and every sample finite.
///
/// A decoder appends to a buffer from its own thread while the mixer reads it, so its frames
/// are behind a lock of their own, and every method takes `&self`.
pub struct PcmBuffer {
    sample_rate: u32,
    channels: usize,
    /// The number of frames the container of the file announced, if it announced any.
    announced: Option<usize>,
    fill: Mutex<Fill>,
}

/// What a decoder fills in, and whether it is still at it.
#[derive(Debug, Default, PartialEq)]
struct Fill {
    /// Blocks of `BLOCK_FRAMES` interleaved frames; only `tail` samples of the last one count.
    blocks: Vec<Box<[Samples]>>,
    tail: usize,
    status: Status,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Status {
    /// A decoder is still appending.
    #[default]
    Filling,
    /// The file was decoded to its end.
    Complete,
    /// The decoder gave up; the frames it had are all there is.
    Failed(String),
    /// The sound was stopped, and no decoder goes on with it.
    Cancelled,
}

impl fmt::Debug for PcmBuffer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fill = self.lock();
        formatter
            .debug_struct("PcmBuffer")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("frames", &(fill.samples_len(self.channels) / self.channels))
            .field("announced", &self.announced)
            .field("status", &fill.status)
            .finish()
    }
}

impl Fill {
    /// The samples decoded so far.
    fn samples_len(&self, channels: usize) -> usize {
        (self.blocks.len().saturating_sub(1) * BLOCK_FRAMES) * channels + self.tail
    }
}

impl PcmBuffer {
    /// An empty buffer for a decoder to fill. `announced_frames` is the length the container
    /// of the file announced, if it announced any.
    pub fn empty(sample_rate: u32, channels: usize, announced_frames: Option<u64>) -> Self {
        debug_assert!(channels > 0);
        Self {
            sample_rate,
            channels,
            announced: announced_frames
                .and_then(|frames| usize::try_from(frames).ok())
                .filter(|&frames| frames > 0),
            fill: Mutex::new(Fill::default()),
        }
    }

    /// A complete buffer of interleaved `samples`.
    pub fn from_samples(samples: Vec<Samples>, sample_rate: u32, channels: usize) -> Self {
        debug_assert!(channels > 0);
        debug_assert!(samples.len().is_multiple_of(channels));
        debug_assert!(samples.iter().all(|sample| sample.is_finite()));
        let buffer = Self::empty(sample_rate, channels, None);
        buffer.push(&samples);
        buffer.finish();
        buffer
    }

    fn lock(&self) -> MutexGuard<'_, Fill> {
        self.fill.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// The frames decoded so far.
    pub fn frames(&self) -> usize {
        self.lock().samples_len(self.channels) / self.channels
    }

    /// How long the file is: all of it once the buffer is complete, the announced length
    /// before, and `None` while a decoder is filling a file whose length it does not know.
    pub fn length(&self) -> Option<usize> {
        let fill = self.lock();
        match fill.status {
            Status::Filling => self.announced,
            _ => Some(fill.samples_len(self.channels) / self.channels),
        }
    }

    /// Whether the buffer has every frame it will ever have: the file is decoded to the end,
    /// or the decoder gave up.
    pub fn is_complete(&self) -> bool {
        self.lock().status != Status::Filling
    }

    /// Whether the file was decoded to its end.
    pub fn is_decoded(&self) -> bool {
        self.lock().status == Status::Complete
    }

    /// Why the decoder gave up, if it did.
    pub fn failure(&self) -> Option<String> {
        match &self.lock().status {
            Status::Failed(reason) => Some(reason.clone()),
            _ => None,
        }
    }

    /// Whether the sound was stopped and no decoder goes on with it.
    pub fn is_cancelled(&self) -> bool {
        self.lock().status == Status::Cancelled
    }

    /// The duration of the file in milliseconds, as far as it is known.
    pub fn duration_ms(&self) -> u64 {
        let frames = self.length().unwrap_or(0) as u64;
        (frames * 1000 + u64::from(self.sample_rate) / 2) / u64::from(self.sample_rate)
    }

    /// The memory the decoded frames take up.
    pub fn size_bytes(&self) -> usize {
        self.lock().samples_len(self.channels) * size_of::<Samples>()
    }

    /// Appends whole interleaved frames.
    pub fn push(&self, samples: &[Samples]) {
        let fill = self.lock();
        self.append(fill, samples);
    }

    /// Appends whole interleaved frames of a decoder that is still at it: `false` when the
    /// sound was cancelled meanwhile, and nothing was kept of the frames.
    pub fn push_if_active(&self, samples: &[Samples]) -> bool {
        let fill = self.lock();
        if fill.status != Status::Filling {
            return false;
        }
        self.append(fill, samples);
        true
    }

    /// Appends the frames to the fill the lock was taken for.
    fn append(&self, mut fill: MutexGuard<'_, Fill>, samples: &[Samples]) {
        debug_assert!(samples.len().is_multiple_of(self.channels));
        debug_assert!(fill.status == Status::Filling);

        let capacity = BLOCK_FRAMES * self.channels;
        let mut rest = samples;
        while !rest.is_empty() {
            if fill.tail == capacity || fill.blocks.is_empty() {
                fill.blocks.push(vec![0.0; capacity].into_boxed_slice());
                fill.tail = 0;
            }
            let tail = fill.tail;
            let block = fill.blocks.last_mut().expect("a block was just pushed");
            let taken = (capacity - tail).min(rest.len());
            block[tail..tail + taken].copy_from_slice(&rest[..taken]);
            fill.tail = tail + taken;
            rest = &rest[taken..];
        }
    }

    /// Marks the file decoded to its end.
    pub fn finish(&self) {
        let mut fill = self.lock();
        if fill.status == Status::Filling {
            fill.status = Status::Complete;
        }
    }

    /// Marks the decoder as having given up; `reason` reaches the user if nothing of the file
    /// played.
    pub fn fail(&self, reason: impl Into<String>) {
        let mut fill = self.lock();
        if fill.status == Status::Filling {
            fill.status = Status::Failed(reason.into());
        }
    }

    /// Tells the decoder of a sound that was stopped to stop, while it is still at it: a
    /// buffer that is complete or failed stays what it is.
    pub fn cancel(&self) {
        let mut fill = self.lock();
        if fill.status == Status::Filling {
            fill.status = Status::Cancelled;
        }
    }

    /// Copies frames `from..to` of the file, interleaved, to `out`; what was not decoded yet
    /// is left out.
    pub fn copy_frames(&self, from: usize, to: usize, out: &mut Vec<Samples>) {
        let fill = self.lock();
        let to = to.min(fill.samples_len(self.channels) / self.channels);
        let channels = self.channels;
        let mut frame = from;
        while frame < to {
            let (index, offset) = (frame / BLOCK_FRAMES, frame % BLOCK_FRAMES);
            let block = &fill.blocks[index];
            // The last block may be short.
            let frames = if index == fill.blocks.len() - 1 {
                fill.tail / channels
            } else {
                BLOCK_FRAMES
            };
            let count = frames.saturating_sub(offset).min(to - frame);
            out.extend_from_slice(&block[offset * channels..(offset + count) * channels]);
            frame += count;
        }
    }

    /// Everything decoded so far, interleaved.
    pub fn samples(&self) -> Vec<Samples> {
        let mut samples = Vec::new();
        self.copy_frames(0, usize::MAX, &mut samples);
        samples
    }
}

/// A file opened for decoding, with the decoders the probe of its container picked.
pub struct PcmDecoder {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    /// The track that is decoded: the first one with audio, as in `decode_audio`.
    track_id: u32,
}

impl fmt::Debug for PcmDecoder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PcmDecoder")
            .field("track_id", &self.track_id)
            .finish()
    }
}

impl PcmDecoder {
    /// Opens the file and returns its decoder together with the empty buffer it will fill.
    pub fn open(path: &Path) -> Result<(Self, PcmBuffer), DecodeError> {
        let source = MediaSourceStream::new(
            Box::new(BufferedFile::new(File::open(path)?)?),
            Default::default(),
        );

        // The extension tells the probe what to try first; without one it tries every format.
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
            hint.with_extension(extension);
        }

        let probed = symphonia::default::get_probe().format(
            &hint,
            source,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )?;
        let format = probed.format;

        let track = format
            .tracks()
            .iter()
            .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or(DecodeError::NoTrack)?;
        let track_id = track.id;
        let params = &track.codec_params;
        let decoder = symphonia::default::get_codecs().make(params, &DecoderOptions::default())?;
        let sample_rate = params.sample_rate.ok_or_else(|| {
            DecodeError::Unsupported("the stream does not say its sample rate".to_owned())
        })?;
        let channels = params
            .channels
            .ok_or_else(|| {
                DecodeError::Unsupported("the stream does not say its channels".to_owned())
            })?
            .count();
        let announced = params.n_frames;

        Ok((
            Self {
                format,
                decoder,
                track_id,
            },
            PcmBuffer::empty(sample_rate, channels, announced),
        ))
    }

    /// Decodes the next packet of the file into `out`, interleaved, and returns whether there
    /// is more to decode.
    pub fn decode_packet(&mut self, out: &mut Vec<Samples>) -> Result<bool, DecodeError> {
        out.clear();
        loop {
            let packet = match self.format.next_packet() {
                Ok(packet) => packet,
                // The end of the file.
                Err(SymphoniaError::IoError(ref error))
                    if error.kind() == io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(false);
                }
                // A stream chained onto the file would need its decoders built again: the
                // file ends here.
                Err(SymphoniaError::ResetRequired) => return Ok(false),
                Err(error) => return Err(error.into()),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            return match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    interleave(&decoded, out)?;
                    if !out.is_empty() {
                        return Ok(true);
                    }
                    // A packet the decoder has nothing to give yet.
                    continue;
                }
                // A damaged packet is skipped: the rest of the file still plays.
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(SymphoniaError::ResetRequired) => Ok(false),
                Err(error) => Err(error.into()),
            };
        }
    }
}

/// Decodes a whole file to PCM.
pub fn decode_file(path: &Path) -> Result<PcmBuffer, DecodeError> {
    let (mut decoder, buffer) = PcmDecoder::open(path)?;
    let mut packet = Vec::new();
    loop {
        match decoder.decode_packet(&mut packet) {
            Ok(true) => buffer.push(&packet),
            Ok(false) => break,
            Err(error) if buffer.frames() == 0 => return Err(error),
            // As in `decode_audio`: what was decoded plays, the rest of the file does not.
            Err(error) => {
                log::warn!("{}: {}", path.display(), error);
                break;
            }
        }
    }
    buffer.finish();
    if buffer.frames() == 0 {
        return Err(DecodeError::NoAudio);
    }
    Ok(buffer)
}

/// A file Symphonia reads through a buffer: it asks for its packets in small pieces, and
/// every piece would be a read from the disk.
struct BufferedFile {
    reader: BufReader<File>,
    seekable: bool,
    byte_len: Option<u64>,
}

impl BufferedFile {
    fn new(file: File) -> io::Result<Self> {
        // Symphonia may ask for both on every packet: they are answered from here.
        let metadata = file.metadata()?;
        Ok(Self {
            reader: BufReader::new(file),
            seekable: metadata.is_file(),
            byte_len: Some(metadata.len()),
        })
    }
}

impl Read for BufferedFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buf)
    }
}

impl Seek for BufferedFile {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.reader.seek(position)
    }
}

impl MediaSource for BufferedFile {
    fn is_seekable(&self) -> bool {
        self.seekable
    }

    fn byte_len(&self) -> Option<u64> {
        self.byte_len
    }
}

/// Interleaves a decoded packet: the channels of a frame in a row, every sample `f32` in
/// `-1.0..1.0`, as in `decode_audio`. `out` stays empty for a packet without samples.
fn interleave(decoded: &AudioBufferRef, out: &mut Vec<Samples>) -> Result<(), DecodeError> {
    match decoded {
        AudioBufferRef::F32(buffer) => interleave_samples(buffer, out, |sample| sample),
        AudioBufferRef::S16(buffer) => {
            interleave_samples(buffer, out, |sample| f32::from(sample) / 32768.0);
        }
        AudioBufferRef::S24(buffer) => {
            interleave_samples(buffer, out, |sample| sample.inner() as f32 / 8388608.0);
        }
        AudioBufferRef::S32(buffer) => {
            interleave_samples(buffer, out, |sample| sample as f32 / 2147483648.0);
        }
        AudioBufferRef::U8(buffer) => {
            interleave_samples(buffer, out, |sample| (f32::from(sample) - 128.0) / 128.0);
        }
        _ => {
            return Err(DecodeError::Unsupported(
                "the sample format of the file".to_owned(),
            ))
        }
    }
    Ok(())
}

fn interleave_samples<S: Sample>(
    buffer: &AudioBuffer<S>,
    out: &mut Vec<Samples>,
    convert: impl Fn(S) -> f32,
) {
    let channels = buffer.spec().channels.count();
    let frames = buffer.frames();
    out.reserve(frames * channels);
    for frame in 0..frames {
        for channel in 0..channels {
            out.push(convert(buffer.chan(channel)[frame]));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    /// A UI sound of the fork: 44.1 kHz stereo, 16 bit.
    const FORK_UI_SOUND: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../src/res/audio/on.wav");

    /// The test sound of `app-tts-v2`: 44.1 kHz mono, about two seconds.
    fn test_mp3() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_sound.mp3")
    }

    /// A canonical WAV file: `format` 1 is integer PCM and 3 is IEEE float.
    fn wav(format: u16, bits: u16, channels: u16, sample_rate: u32, data: &[u8]) -> Vec<u8> {
        let block_align = channels * bits / 8;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&u32::to_le_bytes(36 + data.len() as u32));
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&format.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * u32::from(block_align)).to_le_bytes());
        bytes.extend_from_slice(&block_align.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&u32::to_le_bytes(data.len() as u32));
        bytes.extend_from_slice(data);
        bytes
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn close(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 1e-6, "{actual} vs {expected}");
    }

    #[test]
    fn a_16_bit_wav_decodes_sample_by_sample() {
        let dir = tempfile::tempdir().unwrap();
        let frames = [[0i16, -16_384], [16_384, 32_767], [-32_768, 0]];
        let data: Vec<u8> = frames
            .iter()
            .flat_map(|frame| frame.iter().flat_map(|sample| sample.to_le_bytes()))
            .collect();
        let path = write(dir.path(), "sound.wav", &wav(1, 16, 2, 44_100, &data));

        let pcm = decode_file(&path).unwrap();
        assert_eq!(pcm.sample_rate(), 44_100);
        assert_eq!(pcm.channels(), 2);
        assert_eq!(pcm.frames(), 3);
        assert!(pcm.is_complete());
        assert_eq!(pcm.length(), Some(3));
        assert_eq!(pcm.duration_ms(), 0);

        let samples = pcm.samples();
        close(samples[0], 0.0);
        close(samples[1], -0.5);
        close(samples[2], 0.5);
        close(samples[3], 32_767.0 / 32768.0);
        close(samples[4], -1.0);
        close(samples[5], 0.0);
    }

    #[test]
    fn every_sample_width_of_wav_decodes_to_the_same_scale() {
        let dir = tempfile::tempdir().unwrap();
        let cases: [(&str, u16, u16, Vec<u8>); 4] = [
            ("u8.wav", 1, 8, vec![192, 64]),
            (
                "s16.wav",
                1,
                16,
                [16384i16, -16384]
                    .iter()
                    .flat_map(|s| s.to_le_bytes())
                    .collect(),
            ),
            ("s24.wav", 1, 24, vec![0x00, 0x00, 0x40, 0x00, 0x00, 0xC0]),
            (
                "f32.wav",
                3,
                32,
                [0.25f32, -0.75]
                    .iter()
                    .flat_map(|s| s.to_le_bytes())
                    .collect(),
            ),
        ];
        for (name, format, bits, data) in cases {
            let path = write(dir.path(), name, &wav(format, bits, 2, 48_000, &data));
            let pcm = decode_file(&path).unwrap_or_else(|error| panic!("{name}: {error}"));
            let samples = pcm.samples();
            let expected = if name == "f32.wav" {
                [0.25, -0.75]
            } else {
                [0.5, -0.5]
            };
            close(samples[0], expected[0]);
            close(samples[1], expected[1]);
        }
    }

    #[test]
    fn a_file_that_is_not_audio_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            dir.path(),
            "notes.wav",
            b"these are not audio samples at all, sorry",
        );
        assert!(matches!(
            decode_file(&path),
            Err(DecodeError::Unsupported(_))
        ));
    }

    #[test]
    fn a_missing_file_fails_to_open() {
        assert!(matches!(
            decode_file(Path::new(r"Z:\definitely\missing\sound.wav")),
            Err(DecodeError::Open(_))
        ));
    }

    #[test]
    fn a_file_without_frames_has_no_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(dir.path(), "silence.wav", &wav(1, 16, 1, 44_100, &[]));
        assert!(matches!(decode_file(&path), Err(DecodeError::NoAudio)));
    }

    #[test]
    fn a_truncated_file_plays_what_it_has() {
        // Ten seconds of tone, of which only the first six seconds are still there.
        let dir = tempfile::tempdir().unwrap();
        let data: Vec<u8> = (0..48_000 * 10)
            .flat_map(|frame| (((frame % 100) * 200 - 9900) as i16).to_le_bytes())
            .collect();
        let whole = wav(1, 16, 1, 48_000, &data);
        let cut = &whole[..whole.len() * 6 / 10];
        let path = write(dir.path(), "cut.wav", cut);

        let pcm = decode_file(&path).unwrap();
        let frames = pcm.frames();
        assert!(
            ((48_000 * 5)..(48_000 * 6 + 1)).contains(&frames),
            "{frames}"
        );
        assert!(pcm.is_complete());
        assert_eq!(pcm.failure(), None);
    }

    #[test]
    fn the_packets_of_a_file_arrive_one_by_one() {
        let (mut decoder, pcm) = PcmDecoder::open(&test_mp3()).unwrap();
        assert_eq!(pcm.sample_rate(), 44_100);
        assert_eq!(pcm.channels(), 1);
        assert_eq!(pcm.frames(), 0);
        assert!(!pcm.is_complete());

        let mut packet = Vec::new();
        assert!(decoder.decode_packet(&mut packet).unwrap());
        let first = packet.len();
        assert!(first > 0 && first.is_multiple_of(pcm.channels()));
        pcm.push(&packet);
        assert_eq!(pcm.frames(), first);

        // Until the file is over, every packet is the same size: 1152 frames of MP3.
        let mut packets = 1;
        while decoder.decode_packet(&mut packet).unwrap() {
            assert_eq!(packet.len(), first, "packet {packets}");
            pcm.push(&packet);
            packets += 1;
        }
        pcm.finish();

        assert!(packets > 30, "{packets} packets");
        assert_eq!(pcm.frames(), packets * first);
        assert!(pcm.is_complete());
        assert_eq!(pcm.length(), Some(pcm.frames()));
    }

    #[test]
    fn the_test_mp3_decodes() {
        let pcm = decode_file(&test_mp3()).unwrap();
        assert_eq!((pcm.sample_rate(), pcm.channels()), (44_100, 1));
        assert!(
            (44_100..=3 * 44_100).contains(&pcm.frames()),
            "{}",
            pcm.frames()
        );

        let samples = pcm.samples();
        assert!(samples
            .iter()
            .all(|sample| sample.is_finite() && sample.abs() <= 1.0));
        let peak = samples
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        let energy =
            samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32;
        assert!(peak > 0.1 && energy > 1e-4, "peak {peak}, energy {energy}");
        assert!(pcm.duration_ms() > 500);
    }

    #[test]
    fn the_ui_sound_of_the_fork_decodes() {
        let pcm = decode_file(Path::new(FORK_UI_SOUND)).unwrap();
        assert_eq!((pcm.sample_rate(), pcm.channels()), (44_100, 2));
        assert_eq!(pcm.frames(), 81_415);
        assert_eq!(pcm.duration_ms(), 1846);

        // The UI sound rings at once, at a moderate level, and fades out.
        let samples = pcm.samples();
        assert!(samples.iter().take(80).all(|sample| sample.abs() < 1e-4));
        assert!(samples[81_415 * 2 - 88_200..]
            .iter()
            .all(|sample| sample.abs() < 1e-4));
        let peak = samples
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        assert!((0.05..=1.0).contains(&peak), "peak {peak}");
    }

    #[test]
    fn a_truncated_mp3_plays_what_it_has() {
        let dir = tempfile::tempdir().unwrap();
        let whole = std::fs::read(test_mp3()).unwrap();
        let path = write(dir.path(), "cut.mp3", &whole[..whole.len() / 2]);

        let pcm = decode_file(&path).unwrap();
        let frames = pcm.frames();
        assert!(frames > 0 && frames.is_multiple_of(1152), "{frames}");
        assert!(pcm.is_complete());
    }

    #[test]
    fn frames_are_kept_in_blocks() {
        let pcm = PcmBuffer::empty(48_000, 2, Some(10_000));
        assert_eq!(pcm.frames(), 0);
        assert_eq!(pcm.length(), Some(10_000));
        assert_eq!(pcm.duration_ms(), 208);

        // More than two blocks, in pieces that do not line up with them.
        let piece: Vec<f32> = (0..3_000).map(|index| index as f32 / 1000.0).collect();
        for _ in 0..5 {
            pcm.push(&piece);
        }
        pcm.push(&[7.0, 8.0, 9.0, 10.0]);
        let frames = 7502;
        assert_eq!(pcm.frames(), frames);

        // Reading from any frame gives the same interleaved frames.
        let all = pcm.samples();
        assert_eq!(all.len(), frames * 2);
        assert_eq!(all[15_000], 7.0);
        let mut part = Vec::new();
        pcm.copy_frames(4090, 4100, &mut part);
        assert_eq!(part, all[8180..8200]);

        // Past the end, nothing more is copied.
        let mut tail = Vec::new();
        pcm.copy_frames(7500, usize::MAX, &mut tail);
        assert_eq!(tail, all[15_000..]);

        pcm.finish();
        assert_eq!(pcm.length(), Some(7502));
        assert_eq!(pcm.duration_ms(), 156);
        assert_eq!(pcm.size_bytes(), frames * 2 * 4);
    }

    #[test]
    fn a_buffer_that_is_complete_stays_that_way() {
        let pcm = PcmBuffer::from_samples(vec![0.5, -0.5], 44_100, 1);
        assert!(pcm.is_complete());
        assert_eq!(pcm.failure(), None);

        pcm.fail("too late");
        pcm.finish();
        assert_eq!(pcm.failure(), None);

        let pcm = PcmBuffer::empty(44_100, 1, None);
        assert_eq!(pcm.length(), None);
        assert_eq!(pcm.duration_ms(), 0);
        pcm.fail("broken");
        assert!(pcm.is_complete());
        assert_eq!(pcm.failure(), Some("broken".to_owned()));
        pcm.finish();
        assert_eq!(pcm.failure(), Some("broken".to_owned()));

        pcm.cancel();
        assert_eq!(pcm.failure(), Some("broken".to_owned()));

        // A cancel stops a decoder that is still filling, and nothing else.
        let pcm = PcmBuffer::empty(44_100, 1, None);
        pcm.cancel();
        assert!(pcm.is_cancelled());
        assert_eq!(pcm.failure(), None);
    }

    #[test]
    fn a_cancelled_buffer_takes_no_more_frames() {
        let pcm = PcmBuffer::empty(44_100, 1, None);
        assert!(pcm.push_if_active(&[0.25, -0.25]));
        assert_eq!(pcm.frames(), 2);

        pcm.cancel();
        assert!(pcm.is_cancelled());
        assert!(!pcm.push_if_active(&[0.5, -0.5]));
        assert_eq!(pcm.frames(), 2, "a cancelled buffer keeps what it had");
    }
}
