// SPDX-License-Identifier: GPL-3.0-only
// UAC1 playback layout adapted from DualSenseClient's composite descriptor.
use std::collections::VecDeque;
use std::sync::Mutex;

pub const PLAYBACK_INTERFACE: u8 = 1;
pub const PLAYBACK_ENDPOINT: u8 = 1;
pub const PLAYBACK_PACKET_BYTES: usize = 392;
pub const CHANNEL_FRAME_BYTES: usize = 8;
pub const HAPTIC_REPORT_PERIOD_US: u64 = 10_667;
pub const HAPTIC_SAMPLE_RATE: f32 = 3_000.0;

// AudioControl and four-channel AudioStreaming, followed by HID in the configuration.
pub const DESCRIPTORS: &[u8] = &[
    9, 4, 0, 0, 0, 1, 1, 0, 0, // AudioControl, interface 0
    9, 0x24, 1, 0, 1, 42, 0, 1, 1, // Header, one streaming interface
    12, 0x24, 2, 1, 1, 1, 0, 4, 0x33, 0, 0, 0, // USB streaming input terminal, four channels
    12, 0x24, 6, 2, 1, 1, 3, 0, 0, 0, 0, 0, // Master mute and volume
    9, 0x24, 3, 3, 1, 3, 0, 2, 0, // Speaker output terminal
    9, 4, 1, 0, 0, 1, 2, 0, 0, // AudioStreaming alt 0, stopped
    9, 4, 1, 1, 1, 1, 2, 0, 0, // AudioStreaming alt 1, PCM
    7, 0x24, 1, 1, 1, 1, 0, // PCM, input terminal 1
    11, 0x24, 2, 1, 4, 2, 16, 1, 0x80, 0xbb, 0, // 48 kHz, S16LE, four channels
    9, 5, 1, 9, 0x88, 1, 1, 0, 0, // Adaptive ISO OUT, 392 bytes per ms
    7, 0x25, 1, 0, 0, 0, 0, // Class-specific endpoint
];

#[derive(Default)]
pub struct Controls {
    pub playing: bool,
    muted: bool,
    volume: i16,
}

impl Controls {
    pub fn speaker_volume(&self) -> (bool, i16) {
        (self.muted, self.volume)
    }

    pub fn request(&mut self, setup: &[u8], output: &[u8]) -> Option<Vec<u8>> {
        let control = setup[3];
        if setup[2] != 0 || setup[4..6] != [0, 2] {
            return None;
        }
        match (setup[0], setup[1], control) {
            (0xa1, 0x81, 1) => Some(vec![u8::from(self.muted)]),
            (0xa1, 0x81, 2) => Some(self.volume.to_le_bytes().to_vec()),
            (0xa1, 0x82, 2) => Some((-25_600i16).to_le_bytes().to_vec()),
            (0xa1, 0x83, 2) => Some(0i16.to_le_bytes().to_vec()),
            (0xa1, 0x84, 2) => Some(256i16.to_le_bytes().to_vec()),
            (0x21, 1, 1) if output.len() == 1 => {
                self.muted = output[0] != 0;
                Some(Vec::new())
            }
            (0x21, 1, 2) if output.len() == 2 => {
                self.volume = i16::from_le_bytes([output[0], output[1]]).clamp(-25_600, 0);
                Some(Vec::new())
            }
            _ => None,
        }
    }
}

const REPORT_FRAMES: usize = 512;
const DECIMATION: usize = 16;
pub const HAPTIC_SAMPLES: usize = REPORT_FRAMES / DECIMATION;
const OPUS_FRAMES: usize = 480;
pub const OPUS_BYTES: usize = 200;
const MAX_REPORTS: usize = 6;

pub struct AudioFrame {
    pub haptics: [u8; HAPTIC_SAMPLES * 2],
    pub speaker: [i16; REPORT_FRAMES * 2],
}

impl Default for AudioFrame {
    fn default() -> Self {
        Self {
            haptics: [0; 64],
            speaker: [0; REPORT_FRAMES * 2],
        }
    }
}

pub fn speaker_encoder() -> opus::Result<opus::Encoder> {
    let mut encoder =
        opus::Encoder::new(48_000, opus::Channels::Stereo, opus::Application::LowDelay)?;
    encoder.set_bitrate(opus::Bitrate::Bits(160_000))?;
    encoder.set_vbr(false)?;
    encoder.set_complexity(0)?;
    Ok(encoder)
}

impl AudioFrame {
    pub fn encode_speaker(&self, encoder: &mut opus::Encoder) -> Result<[u8; OPUS_BYTES], String> {
        let mut pcm = [0; OPUS_FRAMES * 2];
        // Resample one controller tick (512 frames) to a 10 ms Opus frame (480 frames).
        for (index, frame) in pcm.chunks_exact_mut(2).enumerate() {
            let position = index * REPORT_FRAMES;
            let source = (position / OPUS_FRAMES) * 2;
            let fraction = (position % OPUS_FRAMES) as i32;
            for channel in 0..2 {
                let a = i32::from(self.speaker[source + channel]);
                let b = i32::from(self.speaker[source + channel + 2]);
                frame[channel] = (a + (b - a) * fraction / OPUS_FRAMES as i32) as i16;
            }
        }
        let mut packet = [0; OPUS_BYTES];
        let written = encoder
            .encode(&pcm, &mut packet)
            .map_err(|err| err.to_string())?;
        if written != packet.len() {
            opus::packet::pad(&mut packet, written).map_err(|err| err.to_string())?;
        }
        Ok(packet)
    }
}

#[derive(Default)]
struct Pcm {
    haptics: bool,
    speaker: bool,
    streaming: bool,
    speaker_gain: Option<f32>,
    sums: [i32; 2],
    frames: usize,
    report: AudioFrame,
    ready: VecDeque<AudioFrame>,
}

impl Pcm {
    fn clear(&mut self) {
        self.sums = [0; 2];
        self.frames = 0;
        self.report = AudioFrame::default();
        self.ready.clear();
    }
}

#[derive(Default)]
pub struct GameAudio(Mutex<Pcm>);

impl GameAudio {
    pub fn enable(&self, haptics: bool, speaker: bool) {
        let mut pcm = self.0.lock().unwrap();
        if pcm.haptics != haptics || pcm.speaker != speaker {
            pcm.clear();
            pcm.haptics = haptics;
            pcm.speaker = speaker;
        }
    }

    pub fn set_speaker_volume(&self, muted: bool, volume: i16) {
        let mut pcm = self.0.lock().unwrap();
        pcm.speaker_gain = if muted {
            Some(0.0)
        } else if volume == 0 {
            None
        } else {
            Some(10.0f32.powf(f32::from(volume) / (20.0 * 256.0)))
        };
    }

    pub fn stream(&self, streaming: bool) {
        let mut pcm = self.0.lock().unwrap();
        pcm.streaming = streaming;
        pcm.clear();
    }

    pub fn push(&self, packet: &[u8]) {
        let mut pcm = self.0.lock().unwrap();
        if !pcm.streaming || !(pcm.haptics || pcm.speaker) {
            return;
        }
        for frame in packet.chunks_exact(CHANNEL_FRAME_BYTES) {
            let index = pcm.frames;
            let sample = |offset| i16::from_le_bytes([frame[offset], frame[offset + 1]]);
            if pcm.speaker {
                pcm.report.speaker[index * 2..index * 2 + 2]
                    .copy_from_slice(&[sample(0), sample(2)]);
            }
            if pcm.haptics {
                pcm.sums[0] += i32::from(sample(4));
                pcm.sums[1] += i32::from(sample(6));
                // Average each sixteen-frame window to convert 48 kHz S16LE into 3 kHz S8.
                if (index + 1) % DECIMATION == 0 {
                    let rear = index / DECIMATION * 2;
                    let pair = pcm
                        .sums
                        .map(|sum| (sum / (DECIMATION as i32 * 256)) as i8 as u8);
                    pcm.report.haptics[rear..rear + 2].copy_from_slice(&pair);
                    pcm.sums = [0; 2];
                }
            }
            pcm.frames += 1;
            if pcm.frames == REPORT_FRAMES {
                let report = std::mem::take(&mut pcm.report);
                if pcm.ready.len() == MAX_REPORTS {
                    pcm.ready.pop_front();
                }
                pcm.ready.push_back(report);
                pcm.frames = 0;
            }
        }
    }

    pub fn active(&self) -> bool {
        let pcm = self.0.lock().unwrap();
        pcm.streaming && (pcm.haptics || pcm.speaker)
    }

    pub fn pop(&self) -> Option<AudioFrame> {
        let mut pcm = self.0.lock().unwrap();
        let mut frame = pcm.ready.pop_front()?;
        if let Some(gain) = pcm.speaker_gain {
            for sample in &mut frame.speaker {
                *sample = (f32::from(*sample) * gain) as i16;
            }
        }
        Some(frame)
    }

    pub fn discard(&self) {
        self.0.lock().unwrap().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_rear_channels_across_usb_packet_boundaries() {
        let audio = GameAudio::default();
        audio.enable(true, true);
        audio.stream(true);
        let frame = [255, 127, 255, 127, 0, 64, 0, 192];
        for _ in 0..10 {
            audio.push(&frame.repeat(48));
        }
        assert!(audio.pop().is_none());
        audio.push(&frame.repeat(32));
        let output = audio.pop().unwrap();
        assert_eq!(output.haptics.as_slice(), [64, 192].repeat(32));
        assert_eq!(output.speaker, [32767; REPORT_FRAMES * 2]);
        audio.push(&frame.repeat(128));
        audio.stream(false);
        assert!(audio.pop().is_none());
    }

    #[test]
    fn speaker_mute_leaves_haptics_in_the_combined_report() {
        let audio = GameAudio::default();
        audio.enable(true, true);
        audio.stream(true);
        audio.set_speaker_volume(true, 0);
        audio.push(&[0xff, 0x7f, 0xff, 0x7f, 0, 64, 0, 192].repeat(REPORT_FRAMES));

        let frame = audio.pop().unwrap();
        assert_eq!(frame.speaker, [0; REPORT_FRAMES * 2]);

        let encoded = frame
            .encode_speaker(&mut speaker_encoder().unwrap())
            .unwrap();
        let packet = crate::report::speaker_pcm(3, &encoded, &frame.haptics);
        assert_eq!(&packet[..2], &[0x36, 0x30]);
        assert_eq!(&packet[78..142], [64, 192].repeat(32));
        assert_eq!(&packet[142..144], &[0x93, 200]);
        let mut decoder = opus::Decoder::new(48_000, opus::Channels::Stereo).unwrap();
        let mut decoded = [0; OPUS_FRAMES * 2];
        assert_eq!(
            decoder
                .decode(&packet[144..344], &mut decoded, false)
                .unwrap(),
            OPUS_FRAMES
        );
    }
}
