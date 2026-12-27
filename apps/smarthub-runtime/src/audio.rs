use crate::config::Audio;

pub struct Clip {
    pub samples: Vec<i16>,
    pub sample_rate: u32,
    pub channels: usize,
}

pub struct Frontend {
    config: Audio,
    ring: Vec<i16>,
    cursor: usize,
    recording: Option<Vec<i16>>,
    quiet_ms: usize,
    previous_x: Vec<f32>,
    previous_y: Vec<f32>,
    pub frames: u64,
    pub clips: u64,
    pub rms: f32,
    pub bands: [f32; 16],
}

impl Frontend {
    pub fn new(config: Audio) -> Self {
        let size =
            (config.sample_rate as usize * config.channels * config.pre_roll_ms / 1000).max(1);
        Self {
            ring: vec![1; size],
            cursor: 0,
            recording: None,
            quiet_ms: 0,
            previous_x: vec![0.0; config.channels],
            previous_y: vec![0.0; config.channels],
            frames: 0,
            clips: 0,
            rms: 0.0,
            bands: [0.0; 16],
            config,
        }
    }

    pub fn process(&mut self, frame: &mut [i16]) -> Option<Clip> {
        let mut energy = 0.0;
        for (i, sample) in frame.iter_mut().enumerate() {
            let ch = i % self.config.channels;
            let x = *sample as f32 / 32768.0;
            let y = x - self.previous_x[ch] + 0.97 * self.previous_y[ch];
            self.previous_x[ch] = x;
            self.previous_y[ch] = y;
            *sample = (y.clamp(-1.0, 1.0) * 32767.0) as i16;
            energy += y * y;
        }
        self.rms = (energy / frame.len().max(1) as f32).sqrt();
        // A real, small spectral frontend. No keyword classification is claimed.
        let mono_samples = frame.len() / self.config.channels;
        for (band, value) in self.bands.iter_mut().enumerate() {
            let frequency = 150.0 + (band as f32) * 400.0;
            let coeff = 2.0
                * (2.0 * std::f32::consts::PI * frequency / self.config.sample_rate as f32).cos();
            let (mut q1, mut q2) = (0.0, 0.0);
            for samples in frame.chunks_exact(self.config.channels) {
                let mono = samples.iter().map(|s| *s as f32 / 32768.0).sum::<f32>()
                    / self.config.channels as f32;
                let q = mono + coeff * q1 - q2;
                q2 = q1;
                q1 = q;
            }
            *value = (q1 * q1 + q2 * q2 - coeff * q1 * q2).max(0.0) / mono_samples.max(1) as f32;
        }
        let active = self.rms >= self.config.vad_threshold;
        if active && self.recording.is_none() {
            let mut samples = Vec::with_capacity(self.max_samples());
            samples.extend_from_slice(&self.ring[self.cursor..]);
            samples.extend_from_slice(&self.ring[..self.cursor]);
            samples.truncate(self.max_samples());
            self.recording = Some(samples);
        }
        let max = self.max_samples();
        if let Some(recording) = &mut self.recording {
            let remaining = max.saturating_sub(recording.len());
            recording.extend_from_slice(&frame[..frame.len().min(remaining)]);
            if active {
                self.quiet_ms = 0;
            } else {
                self.quiet_ms += 20;
            }
        }
        for sample in frame.iter() {
            self.ring[self.cursor] = *sample;
            self.cursor = (self.cursor + 1) % self.ring.len();
        }
        self.frames += 1;
        let finished = self
            .recording
            .as_ref()
            .is_some_and(|r| r.len() >= max || self.quiet_ms >= self.config.end_silence_ms);
        if finished {
            self.clips += 1;
            self.quiet_ms = 0;
            return Some(Clip {
                samples: self.recording.take().unwrap(),
                sample_rate: self.config.sample_rate,
                channels: self.config.channels,
            });
        }
        None
    }

    fn max_samples(&self) -> usize {
        self.config.sample_rate as usize * self.config.channels * self.config.max_utterance_ms
            / 1000
    }
}

pub fn wav(clip: &Clip) -> Vec<u8> {
    let data_size = (clip.samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_size as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_size).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(clip.channels as u16).to_le_bytes());
    out.extend_from_slice(&clip.sample_rate.to_le_bytes());
    out.extend_from_slice(&(clip.sample_rate * clip.channels as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(clip.channels as u16 * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_size.to_le_bytes());
    for sample in &clip.samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

pub fn parse_wav(bytes: &[u8]) -> Result<Clip, String> {
    if bytes.len() < 44
        || bytes.len() > 2 * 1024 * 1024
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
    {
        return Err("Expected bounded PCM WAV".into());
    }
    let mut format = None;
    let mut data = None;
    let mut offset = 12;
    while offset + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let start = offset + 8;
        let end = start
            .checked_add(size)
            .filter(|end| *end <= bytes.len())
            .ok_or("Truncated WAV chunk")?;
        match &bytes[offset..offset + 4] {
            b"fmt " if size >= 16 => {
                let read16 =
                    |i| u16::from_le_bytes(bytes[start + i..start + i + 2].try_into().unwrap());
                let rate = u32::from_le_bytes(bytes[start + 4..start + 8].try_into().unwrap());
                if read16(0) != 1
                    || read16(14) != 16
                    || rate != 16_000
                    || !(1..=4).contains(&read16(2))
                {
                    return Err("WAV must be 16 kHz, PCM16, 1..4 channels".into());
                }
                format = Some((rate, read16(2) as usize));
            }
            b"data" => data = Some(&bytes[start..end]),
            _ => {}
        }
        offset = end + (size % 2);
    }
    let (sample_rate, channels) = format.ok_or("Missing WAV format")?;
    let data = data.ok_or("Missing WAV samples")?;
    if data.is_empty()
        || data.len() % (2 * channels) != 0
        || data.len() > sample_rate as usize * channels * 2 * 10
    {
        return Err("Invalid/long WAV samples".into());
    }
    Ok(Clip {
        sample_rate,
        channels,
        samples: data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i16::from_le_bytes([p[0], p[1]]))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pcm_roundtrip_and_reject_truncation() {
        let c = Clip {
            samples: vec![1, -2, 3, -4],
            sample_rate: 16_000,
            channels: 2,
        };
        let w = wav(&c);
        assert_eq!(parse_wav(&w).unwrap().samples, c.samples);
        for end in 0..44 {
            assert!(parse_wav(&w[..end]).is_err());
        }
        let mut corrupt = w.clone();
        corrupt[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_wav(&corrupt).is_err());
    }
    #[test]
    fn vad_stops_and_bounds_utterances() {
        let c = Audio {
            pre_roll_ms: 20,
            max_utterance_ms: 200,
            end_silence_ms: 40,
            ..Audio::default()
        };
        let mut f = Frontend::new(c);
        let mut clips = vec![];
        for _ in 0..20 {
            let mut frame = (0..640)
                .map(|i| if i % 4 < 2 { 8000 } else { -8000 })
                .collect::<Vec<_>>();
            if let Some(c) = f.process(&mut frame) {
                clips.push(c);
            }
        }
        for _ in 0..5 {
            if let Some(c) = f.process(&mut [0; 640]) {
                clips.push(c);
            }
        }
        assert!(!clips.is_empty());
        assert!(clips.iter().all(|c| c.samples.len() <= 16_000 * 2 / 5));
    }
}
