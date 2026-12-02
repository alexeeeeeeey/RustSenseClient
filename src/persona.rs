// SPDX-License-Identifier: GPL-3.0-only
use crate::audio;
use crate::report::{motor_output, Input, Output};
use crate::sony_descriptors::*;

pub const DUALSENSE_AUDIO_SERIAL: &str = "RUSTSENSE-VIRTUAL-AUDIO2";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Persona {
    Xbox,
    DualShock4,
    DualSense,
}

impl Persona {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "xbox" => Some(Self::Xbox),
            "ds4" => Some(Self::DualShock4),
            "ds" => Some(Self::DualSense),
            _ => None,
        }
    }

    pub fn device(self) -> [u8; 18] {
        match self {
            Self::Xbox => [
                18, 1, 0, 2, 0xff, 0xff, 0xff, 8, 0x5e, 4, 0x8e, 2, 0x14, 1, 1, 2, 0, 1,
            ],
            Self::DualShock4 => [18, 1, 0, 2, 0, 0, 0, 64, 0x4c, 5, 0xcc, 9, 0, 1, 1, 2, 3, 1],
            Self::DualSense => [
                18, 1, 0, 2, 0, 0, 0, 64, 0x4c, 5, 0xe6, 0x0c, 0, 1, 1, 2, 3, 1,
            ],
        }
    }

    pub fn interfaces(self, usb_audio: bool) -> &'static [[u8; 4]] {
        match (self, usb_audio) {
            (Self::Xbox, _) => &[[0xff, 0x5d, 1, 0]],
            (Self::DualSense, true) => &[[1, 1, 0, 0], [1, 2, 0, 0], [3, 0, 0, 0]],
            _ => &[[3, 0, 0, 0]],
        }
    }

    pub fn control_descriptor(self, kind: u8) -> Option<Vec<u8>> {
        match kind {
            0x21 => Some(self.hid_descriptor()?.to_vec()),
            0x22 => Some(self.hid_report_descriptor()?.to_vec()),
            _ => None,
        }
    }

    fn hid_report_descriptor(self) -> Option<&'static [u8]> {
        match self {
            Self::Xbox => None,
            Self::DualShock4 => Some(DS4_HID),
            Self::DualSense => Some(DS_HID),
        }
    }

    fn hid_descriptor(self) -> Option<[u8; 9]> {
        let [lo, hi] = (self.hid_report_descriptor()?.len() as u16).to_le_bytes();
        Some([9, 0x21, 0x11, 1, 0, 1, 0x22, lo, hi])
    }

    pub fn config(self, usb_audio: bool) -> Vec<u8> {
        if let Some(hid) = self.hid_descriptor() {
            let interface_count = self.interfaces(usb_audio).len() as u8;
            let mut config = vec![9, 2, 0, 0, interface_count, 1, 0, 0x80, 50];
            if self == Self::DualSense && usb_audio {
                config.extend(audio::DESCRIPTORS);
            }
            config.extend([9, 4, interface_count - 1, 0, 2, 3, 0, 0, 0]);
            config.extend(hid);
            config.extend([7, 5, 0x84, 3, 64, 0, 4, 7, 5, 3, 3, 64, 0, 4]);
            let length = (config.len() as u16).to_le_bytes();
            config[2..4].copy_from_slice(&length);
            return config;
        }
        vec![
            9, 2, 49, 0, 1, 1, 0, 0xa0, 0xfa, 9, 4, 0, 0, 2, 0xff, 0x5d, 1, 0, 17, 0x21, 0, 1, 1,
            0x25, 0x81, 0x14, 0, 0, 0, 0, 0x13, 1, 8, 0, 0, 7, 5, 0x81, 3, 32, 0, 4, 7, 5, 1, 3,
            32, 0, 8,
        ]
    }

    pub fn endpoints(self) -> (u32, u32) {
        match self {
            Self::Xbox => (1, 1),
            _ => (4, 3),
        }
    }

    pub fn string(self, index: u8, usb_audio: bool) -> Option<&'static str> {
        match (self, index) {
            (Self::Xbox, 1) => Some("Microsoft Corporation"),
            (Self::Xbox, 2) => Some("Controller"),
            (Self::DualSense, 1) if usb_audio => Some("Sony Interactive Entertainment"),
            (Self::DualSense, 2) if usb_audio => Some("DualSense Wireless Controller"),
            (_, 1) => Some("RustSense"),
            (Self::DualShock4, 2) => Some("RustSense Virtual DualShock 4"),
            (Self::DualSense, 2) => Some("RustSense Virtual DualSense"),
            (Self::DualSense, 3) if usb_audio => Some(DUALSENSE_AUDIO_SERIAL),
            (Self::DualShock4 | Self::DualSense, 3) => Some("RUSTSENSE-VIRTUAL"),
            _ => None,
        }
    }

    pub fn feature(self, id: u8) -> Option<Vec<u8>> {
        let mac = [0x79, 0x53, 0x52, 0x00, 0x00, 0x02]; // Locally administered address, USB byte order.
        match (self, id) {
            (Self::DualShock4, 2) => Some(DS4_CALIBRATION.to_vec()),
            (Self::DualShock4, 0xa3) => Some(DS4_FIRMWARE.to_vec()),
            (Self::DualShock4, 0x12 | 0x81) => {
                let mut report = vec![0; if id == 0x12 { 16 } else { 7 }];
                report[0] = id;
                report[1..7].copy_from_slice(&mac);
                if id == 0x12 {
                    report[7..9].copy_from_slice(&[8, 0x25]);
                }
                Some(report)
            }
            (Self::DualSense, 5) => Some(DS_CALIBRATION.to_vec()),
            (Self::DualSense, 0x20) => Some(DS_FIRMWARE.to_vec()),
            (Self::DualSense, 9) => {
                let mut report = vec![0; 20];
                report[0] = id;
                report[1..7].copy_from_slice(&mac);
                report[7..9].copy_from_slice(&[8, 0x25]);
                Some(report)
            }
            (Self::DualSense, 0x81) => {
                let mut report = vec![0; 64];
                report[..2].copy_from_slice(&[id, 1]);
                Some(report)
            }
            (Self::DualSense, _) => {
                let length = match id {
                    0x08 => 48,
                    0x0a => 27,
                    0x21 => 5,
                    0x22 | 0x80 | 0x83 | 0x84 | 0xe0 | 0xf0 | 0xf1 | 0xf4 => 64,
                    0x82 => 10,
                    0x85 => 3,
                    0xa0 => 2,
                    0xf2 => 16,
                    0xf5 => 4,
                    _ => return None,
                };
                let mut report = vec![0; length];
                report[0] = id;
                Some(report)
            }
            _ => None,
        }
    }

    pub fn output(self, bytes: &[u8]) -> Option<Output> {
        match (self, bytes) {
            (Self::Xbox, [0, 8, _, left, right, ..]) => Some(motor_output(*left, *right)),
            (Self::DualShock4, [5, flags, _, _, right, left, red, green, blue, ..]) => {
                let mut output = [0; 47];
                if flags & 1 != 0 {
                    output = motor_output(*left, *right);
                }
                if flags & 2 != 0 {
                    output[1] = 4;
                    output[44..47].copy_from_slice(&[*red, *green, *blue]);
                }
                Some(output)
            }
            (Self::DualSense, [2, payload @ ..]) if payload.len() >= 47 => {
                payload[..47].try_into().ok()
            }
            _ => None,
        }
    }

    pub fn sony_input(self, input: Input, raw: Option<[u8; 64]>, sequence: u8) -> [u8; 64] {
        let mut report = [0; 64];
        report[0] = 1;
        if self == Self::DualSense {
            if let Some(raw) = raw {
                return raw;
            }
            report[1..7].copy_from_slice(&input.axes);
            report[7] = sequence;
            report[8..11].copy_from_slice(&input.buttons);
            report[33] = 0x80;
            report[37] = 0x80;
            report[53] = 0x20;
            return report;
        }
        report[1..5].copy_from_slice(&input.axes[..4]);
        report[5..7].copy_from_slice(&input.buttons[..2]);
        report[7] = (input.buttons[2] & 3) | ((sequence & 63) << 2);
        report[8..10].copy_from_slice(&input.axes[4..6]);
        for (offset, value) in input.gyro.into_iter().chain(input.accel).enumerate() {
            report[13 + offset * 2..15 + offset * 2].copy_from_slice(&value.to_le_bytes());
        }
        report[30] = input.battery.unwrap_or(100) / 10;
        report[33] = 1;
        report[34] = sequence;
        report[35] = 0x80;
        report[39] = 0x80;
        if let Some(raw) = raw {
            report[35..43].copy_from_slice(&raw[33..41]);
        }
        report
    }
}
