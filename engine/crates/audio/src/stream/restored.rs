//! A restored lossless take (FLAC) read packet by packet through `pak`, as
//! a kira decoder, so the same sinc stage can follow it as the ADPCM takes.

use super::StreamTake;
use kira::sound::streaming::Decoder;
use kira::Frame;
use std::io::{Seek, SeekFrom};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::formats::{FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};

struct PackedMusic {
    inner: pak::Reader,
    bytes: u64,
}

impl std::io::Read for PackedMusic {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl std::io::Seek for PackedMusic {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(to)
    }
}

impl MediaSource for PackedMusic {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.bytes)
    }
}

pub(crate) struct Restored {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track: u32,
    rate: u32,
    frames: usize,
}

fn io(e: symphonia::core::errors::Error) -> std::io::Error {
    match e {
        symphonia::core::errors::Error::IoError(e) => e,
        e => std::io::Error::other(e),
    }
}

/// Open a restored take, refusing one whose rate or length is not the
/// retail cue's.
pub(crate) fn open(take: &StreamTake) -> anyhow::Result<Restored> {
    let mut inner = pak::open(&take.path)?;
    let bytes = inner.seek(SeekFrom::End(0))?;
    inner.rewind()?;
    let mss = MediaSourceStream::new(Box::new(PackedMusic { inner, bytes }), Default::default());
    let reader = symphonia::default::get_probe()
        .format(
            &Default::default(),
            mss,
            &Default::default(),
            &Default::default(),
        )?
        .format;
    let t = reader
        .default_track()
        .ok_or_else(|| anyhow::anyhow!("{}: no audio track", take.path.display()))?;
    let rate = t.codec_params.sample_rate.unwrap_or(0);
    let frames = t.codec_params.n_frames.unwrap_or(0) as usize;
    let track = t.id;
    let decoder = symphonia::default::get_codecs().make(&t.codec_params, &Default::default())?;
    anyhow::ensure!(
        frames == take.frames() && rate == take.frequency,
        "restored music {} has different timing from the retail cue",
        take.path.display()
    );
    Ok(Restored {
        reader,
        decoder,
        track,
        rate,
        frames,
    })
}

impl Decoder for Restored {
    type Error = std::io::Error;

    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn num_frames(&self) -> usize {
        self.frames
    }

    /// The next packet's frames; empty at the end of the file.
    fn decode(&mut self) -> Result<Vec<Frame>, Self::Error> {
        let packet = loop {
            match self.reader.next_packet() {
                Ok(p) if p.track_id() == self.track => break p,
                Ok(_) => {}
                Err(symphonia::core::errors::Error::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(Vec::new());
                }
                Err(e) => return Err(io(e)),
            }
        };
        let buf = self.decoder.decode(&packet).map_err(io)?;
        let spec = *buf.spec();
        let ch = spec.channels.count();
        if !(1..=2).contains(&ch) {
            return Err(std::io::Error::other(
                "restored music is not mono or stereo",
            ));
        }
        let mut samples = SampleBuffer::<f32>::new(buf.capacity() as u64, spec);
        samples.copy_interleaved_ref(buf);
        Ok(samples
            .samples()
            .chunks_exact(ch)
            .map(|f| Frame::new(f[0], f[ch - 1]))
            .collect())
    }

    fn seek(&mut self, index: usize) -> Result<usize, Self::Error> {
        let to = self
            .reader
            .seek(
                SeekMode::Accurate,
                SeekTo::TimeStamp {
                    ts: index as u64,
                    track_id: self.track,
                },
            )
            .map_err(io)?;
        self.decoder.reset();
        Ok(to.actual_ts as usize)
    }
}
