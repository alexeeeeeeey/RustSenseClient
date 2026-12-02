// SPDX-License-Identifier: GPL-3.0-only
// Report layouts ported from DualSenseClient (GPL-3.0).
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub color: [u8; 3],
    pub player_leds: u8,
    pub mute_led: u8,
    pub left_trigger: u8,
    pub right_trigger: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            color: [0, 85, 255],
            player_leds: 4,
            mute_led: 0,
            left_trigger: 0,
            right_trigger: 0,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct Input {
    pub axes: [u8; 6],
    pub buttons: [u8; 3],
    pub battery: Option<u8>,
    pub power: Option<u8>,
    pub gyro: [i16; 3],
    pub accel: [i16; 3],
    pub touch: [Option<[u16; 2]>; 2],
}

impl Default for Input {
    fn default() -> Self {
        Self {
            axes: [128, 128, 128, 128, 0, 0],
            buttons: [8, 0, 0],
            battery: None,
            power: None,
            gyro: [0; 3],
            accel: [0; 3],
            touch: [None; 2],
        }
    }
}

fn bluetooth_crc(prefix: u8, data: &[u8]) -> [u8; 4] {
    let mut crc = crc32fast::Hasher::new();
    crc.update(&[prefix]);
    crc.update(data);
    crc.finalize().to_le_bytes()
}

pub fn decode(raw: &[u8], bluetooth: bool) -> Option<Input> {
    let data = match (bluetooth, raw) {
        (false, [1, payload @ ..]) if payload.len() >= 63 => payload,
        (true, [0x31, flags, payload @ ..]) if payload.len() >= 63 && flags & 3 == 1 => {
            if raw.len() >= 78 && bluetooth_crc(0xa1, &raw[..74]) != raw[74..78] {
                return None;
            }
            payload
        }
        (true, [1, payload @ ..]) if payload.len() >= 9 => {
            return Some(Input {
                axes: [
                    payload[0], payload[1], payload[2], payload[3], payload[7], payload[8],
                ],
                buttons: [payload[4], payload[5], payload[6]],
                ..Input::default()
            });
        }
        _ => return None,
    };
    let read_i16 = |offset| i16::from_le_bytes([data[offset], data[offset + 1]]);
    let power = data[52] >> 4;
    let level = data[52] & 15;
    let decode_touch = |offset: usize| {
        let bytes = &data[offset..offset + 4];
        (bytes[0] & 0x80 == 0).then(|| {
            [
                u16::from(bytes[1]) | (u16::from(bytes[2] & 15) << 8),
                (u16::from(bytes[3]) << 4) | u16::from(bytes[2] >> 4),
            ]
        })
    };
    Some(Input {
        axes: data[..6].try_into().unwrap(),
        buttons: data[7..10].try_into().unwrap(),
        battery: match power {
            0 | 1 if level <= 10 => Some((level * 10 + 5).min(100)),
            2 => Some(100),
            _ => None,
        },
        power: Some(power),
        gyro: [read_i16(15), read_i16(17), read_i16(19)],
        accel: [read_i16(21), read_i16(23), read_i16(25)],
        touch: [decode_touch(32), decode_touch(36)],
    })
}

pub type Output = [u8; 47];

const LIGHTBAR_ENABLE: u8 = 0x04;
const PLAYER_LEDS_ENABLE: u8 = 0x10;
const LIGHTBAR_SETUP_ENABLE: u8 = 0x02;
const LIGHTBAR_FADE_OUT: u8 = 0x02;

pub fn updates_lighting(payload: &Output) -> bool {
    payload[1] & (LIGHTBAR_ENABLE | PLAYER_LEDS_ENABLE) != 0
}

pub fn lighting_setup() -> Output {
    let mut payload = [0; 47];
    payload[38] = LIGHTBAR_SETUP_ENABLE;
    payload[41] = LIGHTBAR_FADE_OUT;
    payload
}

pub fn settings_output(settings: Settings, motors: Option<(u8, u8)>) -> Output {
    let mut payload = trigger_output(settings.left_trigger, settings.right_trigger, motors);
    payload[1] = 0x01 | LIGHTBAR_ENABLE | PLAYER_LEDS_ENABLE;
    payload[8] = settings.mute_led.min(2);
    payload[43] = settings.player_leds & 31;
    payload[44..47].copy_from_slice(&settings.color);
    payload
}

pub fn trigger_output(left: u8, right: u8, motors: Option<(u8, u8)>) -> Output {
    driving_output(resistance(left), resistance(right), motors, None, None)
}

pub fn driving_output(
    left: [u8; 11],
    right: [u8; 11],
    motors: Option<(u8, u8)>,
    color: Option<[u8; 3]>,
    leds: Option<u8>,
) -> Output {
    let mut payload = motors.map_or([0; 47], |(left, right)| motor_output(left, right));
    payload[0] |= 0x0c;
    payload[10..21].copy_from_slice(&right);
    payload[21..32].copy_from_slice(&left);
    if let Some(color) = color {
        payload[1] |= LIGHTBAR_ENABLE;
        payload[44..47].copy_from_slice(&color);
    }
    if let Some(mask) = leds {
        payload[1] |= PLAYER_LEDS_ENABLE;
        payload[43] = mask;
    }
    payload
}

pub fn motor_output(left: u8, right: u8) -> Output {
    let mut payload = [0; 47];
    payload[..4].copy_from_slice(&[3, 0, right, left]);
    payload
}

fn resistance(strength: u8) -> [u8; 11] {
    trigger_resistance([strength; 10])
}

pub fn trigger_resistance(strengths: [u8; 10]) -> [u8; 11] {
    let mut data = [0; 11];
    let mut enabled = 0u16;
    let mut encoded = 0u32;
    for (index, strength) in strengths.into_iter().enumerate() {
        if strength != 0 {
            enabled |= 1 << index;
            encoded |= u32::from(strength.min(8) - 1) << (3 * index);
        }
    }
    if enabled == 0 {
        data[0] = 0x05;
    } else {
        data[0] = 0x21;
        data[1..3].copy_from_slice(&enabled.to_le_bytes());
        data[3..7].copy_from_slice(&encoded.to_le_bytes());
    }
    data
}

pub const HAPTIC_FRAMES: u8 = 60;

pub fn haptic_prime() -> [u8; 142] {
    let mut state = [0; 47];
    state[0] = 0x80;
    state[1] = 0x80;
    state[37] = 0x02;
    audio_prime(&state)
}

fn audio_prime(state: &Output) -> [u8; 142] {
    let mut report = [0; 142];
    report[..4].copy_from_slice(&[0x32, 0x10, 0x90, 63]);
    report[4..51].copy_from_slice(state);
    sign_audio(report)
}

fn speaker_state() -> Output {
    let mut state = [0; 47];
    state[0] = 0xb0;
    state[1] = 0x80;
    state[4] = 0x3f;
    state[5] = 0x50;
    state[7] = 0x30;
    state[37] = 0x02;
    state
}

pub fn speaker_prime() -> [u8; 142] {
    audio_prime(&speaker_state())
}

pub fn speaker_pcm(
    packet: u8,
    opus: &[u8; crate::audio::OPUS_BYTES],
    haptics: &[u8; 64],
) -> [u8; 398] {
    let mut report = [0; 398];
    report[..13].copy_from_slice(&[
        0x36,
        (packet & 15) << 4,
        0x91,
        7,
        0xfe,
        48,
        48,
        48,
        48,
        48,
        packet,
        0x90,
        63,
    ]);
    report[13..60].copy_from_slice(&speaker_state());
    report[76..78].copy_from_slice(&[0x92, 64]);
    report[78..142].copy_from_slice(haptics);
    report[142..144].copy_from_slice(&[0x93, crate::audio::OPUS_BYTES as u8]);
    report[144..344].copy_from_slice(opus);
    sign_audio(report)
}

pub fn haptic_sample(packet: u8) -> [u8; 142] {
    let mut pcm = [0; 64];
    // Two short pulses, voiced separately on the left and right actuators.
    let pulse = match packet {
        8..=26 => Some((0, packet - 8, 92.0)),
        34..=52 => Some((1, packet - 34, 155.0)),
        _ => None,
    };
    if let Some((channel, age, hz)) = pulse {
        for sample in 0..32 {
            let t = f32::from(age) * 32.0 + sample as f32;
            let envelope = (std::f32::consts::PI * t / (19.0 * 32.0)).sin();
            let wave = (std::f32::consts::TAU * hz * t / 3000.0).sin();
            pcm[sample * 2 + channel] = (wave * envelope * 110.0) as i8 as u8;
        }
    }
    haptic_pcm(packet, &pcm)
}

pub fn haptic_pcm(packet: u8, pcm: &[u8; 64]) -> [u8; 142] {
    let mut report = [0; 142];
    report[..10].copy_from_slice(&[
        0x32,
        (packet & 15) << 4,
        0x91,
        4,
        0x66,
        48,
        48,
        packet,
        0x92,
        64,
    ]);
    report[10..74].copy_from_slice(pcm);
    sign_audio(report)
}

fn sign_audio<const N: usize>(mut report: [u8; N]) -> [u8; N] {
    let crc = bluetooth_crc(0xa2, &report[..N - 4]);
    report[N - 4..].copy_from_slice(&crc);
    report
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default)]
pub struct Forwarding {
    pub rumble: bool,
    pub triggers: bool,
    pub lightbar: bool,
    pub player_leds: bool,
    pub mute_led: bool,
    pub game_haptics: bool,
    pub game_speaker: bool,
}

impl Default for Forwarding {
    fn default() -> Self {
        Self {
            rumble: true,
            triggers: true,
            lightbar: true,
            player_leds: true,
            mute_led: true,
            game_haptics: true,
            game_speaker: true,
        }
    }
}

impl Forwarding {
    pub fn filter(self, mut output: Output) -> Option<Output> {
        let flags0 = (if self.rumble { 0x03 } else { 0 }) | (if self.triggers { 0x0c } else { 0 });
        let flags1 = (if self.lightbar { 0x0c } else { 0 })
            | (if self.player_leds { 0x10 } else { 0 })
            | u8::from(self.mute_led);
        let flags2 = (if self.rumble { 0x0c } else { 0 }) | (if self.lightbar { 0x03 } else { 0 });
        output[0] &= flags0;
        output[1] &= flags1;
        output[38] &= flags2;
        (output[0] | output[1] | output[38] != 0).then_some(output)
    }

    pub fn restore_disabled(self, next: Self, settings: Settings) -> Option<Output> {
        Self {
            rumble: self.rumble && !next.rumble,
            triggers: self.triggers && !next.triggers,
            lightbar: self.lightbar && !next.lightbar,
            player_leds: self.player_leds && !next.player_leds,
            mute_led: self.mute_led && !next.mute_led,
            game_haptics: false,
            game_speaker: false,
        }
        .filter(settings_output(settings, Some((0, 0))))
    }
}

pub fn frame(payload: &Output, bluetooth: bool, edge: bool, sequence: u8) -> Vec<u8> {
    if bluetooth {
        let mut report = vec![0; 78];
        report[..3].copy_from_slice(&[0x31, (sequence & 15) << 4, 0x10]);
        report[3..50].copy_from_slice(payload);
        let crc = bluetooth_crc(0xa2, &report[..74]);
        report[74..].copy_from_slice(&crc);
        report
    } else {
        let mut report = vec![0; if edge { 64 } else { 48 }];
        report[0] = 2;
        report[1..48].copy_from_slice(payload);
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_zeroes_can_clear_triggers_and_rumble() {
        let output = settings_output(Settings::default(), Some((0, 0)));
        assert_eq!(output[0], 0x0f);
        assert_eq!([output[10], output[21]], [5, 5]);
        assert_eq!(frame(&output, false, true, 0).len(), 64);
        let bt = frame(&output, true, false, 3);
        assert_eq!(bt[..3], [0x31, 0x30, 0x10]);
        assert_eq!(bt[74..], [0x14, 0xf3, 0xf2, 0xcb]);
    }

    #[test]
    fn bluetooth_lighting_setup_precedes_independent_rgb_and_player_updates() {
        let setup = lighting_setup();
        assert!(!updates_lighting(&setup));
        assert_eq!(setup[38], 0x02);
        assert_eq!(setup[41], 0x02);
        let update = settings_output(
            Settings {
                color: [0x13, 0xc8, 0x69],
                player_leds: 0,
                ..Settings::default()
            },
            None,
        );
        assert!(updates_lighting(&update));
        let encoded = frame(&update, true, false, 1);
        assert_eq!(encoded[4] & 0x14, 0x14);
        assert_eq!(encoded[46..50], [0, 0x13, 0xc8, 0x69]);
    }

    #[test]
    fn native_haptics_uses_independent_actuator_channels() {
        let left = haptic_sample(15);
        let right = haptic_sample(42);
        assert_eq!(&haptic_prime()[..4], &[0x32, 0x10, 0x90, 63]);
        assert!(left[10..74].chunks_exact(2).all(|sample| sample[1] == 0));
        assert!(right[10..74].chunks_exact(2).all(|sample| sample[0] == 0));
        assert!(left[10..74].iter().any(|sample| *sample != 0));
        assert!(right[10..74].iter().any(|sample| *sample != 0));
        assert_eq!(&right[138..], &bluetooth_crc(0xa2, &right[..138]));
    }

    #[test]
    fn forwarding_masks_host_flags_and_releases_disabled_channels() {
        let policy = Forwarding {
            triggers: false,
            lightbar: false,
            ..Forwarding::default()
        };
        let filtered = policy.filter([0xff; 47]).unwrap();
        assert_eq!([filtered[0], filtered[1], filtered[38]], [0x03, 0x11, 0x0c]);
        let restored = Forwarding::default()
            .restore_disabled(policy, Settings::default())
            .unwrap();
        assert_eq!([restored[0], restored[1], restored[38]], [0x0c, 0x04, 0]);
    }

    #[test]
    fn decodes_usb_and_bluetooth_extended_input() {
        let mut usb = [0; 64];
        usb[0] = 1;
        usb[1] = 123;
        usb[53] = 0x15;
        let mut bt = [0; 78];
        bt[..2].copy_from_slice(&[0x31, 1]);
        bt[2..65].copy_from_slice(&usb[1..]);
        let crc = bluetooth_crc(0xa1, &bt[..74]);
        bt[74..].copy_from_slice(&crc);
        for (bytes, bluetooth) in [(&usb[..], false), (&bt[..], true)] {
            let input = decode(bytes, bluetooth).unwrap();
            assert_eq!(input.axes[0], 123);
            assert_eq!(input.battery, Some(55));
            assert_eq!(input.power, Some(1));
        }
        assert!(decode(&bt[..32], true).is_none());
        bt[2] ^= 1;
        assert!(decode(&bt, true).is_none());
    }
}
