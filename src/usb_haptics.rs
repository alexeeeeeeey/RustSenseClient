// SPDX-License-Identifier: GPL-3.0-only
use crate::audio::HAPTIC_SAMPLES;

const UPSAMPLE: usize = 16;
const FRAMES: usize = HAPTIC_SAMPLES * UPSAMPLE;
const PCM_RATE: u32 = 48_000;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux::Endpoint;
#[cfg(windows)]
use windows::Endpoint;

pub struct UsbHaptics {
    endpoint: Endpoint,
    previous: [f32; 2],
}

impl UsbHaptics {
    pub fn open(path: &str) -> Result<Self, String> {
        Ok(Self {
            endpoint: Endpoint::open(path)?,
            previous: [0.0; 2],
        })
    }

    pub fn push(&mut self, pcm: &[[f32; 2]; HAPTIC_SAMPLES]) -> Result<(), String> {
        let block = upsample(pcm, &mut self.previous);
        self.endpoint.push(&block)
    }
}

fn upsample(input: &[[f32; 2]; HAPTIC_SAMPLES], previous: &mut [f32; 2]) -> [i16; FRAMES * 4] {
    let mut output = [0; FRAMES * 4];
    for (&sample, segment) in input.iter().zip(output.chunks_exact_mut(UPSAMPLE * 4)) {
        for (index, frame) in segment.chunks_exact_mut(4).enumerate() {
            let frac = (index + 1) as f32 / UPSAMPLE as f32;
            for side in 0..2 {
                let value = previous[side] + frac * (sample[side] - previous[side]);
                // Match the Bluetooth headroom (105/128 of full scale).
                frame[side + 2] = (value * (32767.0 * 105.0 / 128.0)).round() as i16;
            }
        }
        *previous = sample;
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_pcm_keeps_the_front_channels_silent_and_interpolates_across_blocks() {
        let mut previous = [0.0; 2];
        let first = upsample(&[[0.8, -0.5]; HAPTIC_SAMPLES], &mut previous);
        let last = &first[first.len() - 4..];
        assert!((0..FRAMES).all(|i| first[i * 4..i * 4 + 2] == [0, 0]));
        assert!(last[2] > 0 && last[3] < 0);
        let next = upsample(&[[0.0; 2]; HAPTIC_SAMPLES], &mut previous);
        assert!(next[2] > 0 && next[2] < last[2]);
        assert_eq!(&next[next.len() - 4..], &[0; 4]);
    }
}
