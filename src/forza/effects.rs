// SPDX-License-Identifier: GPL-3.0-only
use super::{Driving, Profile};
use crate::audio::{AudioFrame, HAPTIC_REPORT_PERIOD_US};
use crate::report::{self, Output};
use std::f32::consts::TAU;
use std::time::Instant;

const REDLINE_RPM_RATIO: f32 = 0.88;

#[derive(Default)]
pub struct Effects {
    gear: Option<u8>,
    shift_at: Option<Instant>,
    redline_at: Option<Instant>,
}

#[derive(Default)]
pub struct HapticRenderer {
    phases: [f32; 5],
}

#[derive(Clone, Copy)]
pub struct Feedback {
    brake: [u8; 11],
    color: Option<[u8; 3]>,
    leds: Option<u8>,
    body: [Layer; 5],
}

#[derive(Clone, Copy)]
struct Layer {
    hz: f32,
    gain: [f32; 2],
}

impl Feedback {
    pub fn output(self, bluetooth: bool) -> Output {
        let motors = (!bluetooth).then(|| {
            let [left, right] = self.body.iter().fold([0.0, 0.0], |[left, right], layer| {
                [left + layer.gain[0], right + layer.gain[1]]
            });
            ((unit(left) * 220.0) as u8, (unit(right) * 220.0) as u8)
        });
        let free_trigger = report::trigger_resistance([0; 10]);
        report::driving_output(self.brake, free_trigger, motors, self.color, self.leds)
    }
}

fn unit(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

impl Effects {
    pub fn update(&mut self, data: Driving, now: Instant) {
        if self
            .gear
            .replace(data.gear)
            .is_some_and(|gear| gear != data.gear)
        {
            self.shift_at = Some(now);
        }
        if data.rpm >= REDLINE_RPM_RATIO {
            self.redline_at.get_or_insert(now);
        } else {
            self.redline_at = None;
        }
    }

    pub fn feedback(&self, data: Driving, profile: &Profile, now: Instant) -> Feedback {
        let max_level = if profile.enable_brake_resistance {
            profile.brake_max_level.clamp(0.0, 8.0).round() as u8
        } else {
            0
        };
        let brake = if max_level == 0 {
            [0; 10]
        } else {
            std::array::from_fn(|zone| {
                1 + (f32::from(max_level - 1) * zone as f32 / 9.0).round() as u8
            })
        };
        let brake = report::trigger_resistance(brake);
        let color = profile.enable_tachometer_lightbar.then(|| {
            let low_rpm = [57.0, 197.0, 187.0];
            let high_rpm = [255.0, 38.0, 80.0];
            std::array::from_fn(|channel| {
                let brightness = unit(profile.tachometer_brightness);
                ((low_rpm[channel] + (high_rpm[channel] - low_rpm[channel]) * data.rpm)
                    * brightness) as u8
            })
        });
        let leds = profile.enable_gear_player_leds.then(|| {
            let max_gear = profile.gear_leds_max_gear.clamp(1.0, 5.0).round() as u8;
            [0, 4, 10, 21, 27, 31][usize::from(data.gear.min(max_gear))]
        });
        let shift = self
            .shift_at
            .filter(|_| profile.enable_grip_gear_shift_haptics)
            .map_or(0.0, |time| {
                unit(1.0 - now.duration_since(time).as_secs_f32() / 0.08)
            });
        let redline_elapsed = self
            .redline_at
            .filter(|_| profile.enable_grip_redline_haptics)
            .map(|start| now.duration_since(start).as_secs_f32());
        let redline = redline_elapsed.map_or(0.0, |elapsed| {
            let pulse = if (elapsed * 10.0).fract() < 0.8 {
                1.0
            } else {
                0.8
            };
            let attack = unit(1.0 - elapsed / 0.1);
            profile.redline_haptics_intensity * 0.42 * (pulse + attack * 0.8)
        });
        let background = if redline_elapsed.is_some() { 0.8 } else { 1.0 };
        let master = if profile.enable_body_haptics {
            profile.body_haptics_intensity.clamp(0.0, 2.0)
        } else {
            0.0
        };
        let layer = |hz, gain: [f32; 2]| Layer {
            hz,
            gain: gain.map(|value| unit(value * master)),
        };
        let intensity = |enabled, strength| if enabled { strength } else { 0.0 };
        let engine = intensity(
            profile.enable_engine_haptics,
            profile.engine_haptics_intensity,
        );
        let road = intensity(profile.enable_road_haptics, profile.road_haptics_intensity);
        let slip = intensity(profile.enable_slip_haptics, profile.slip_haptics_intensity);
        let engine_max_hz = profile.engine_haptics_max_hz.clamp(24.0, 120.0);
        let road_max_hz = profile.road_haptics_max_hz.clamp(40.0, 120.0);
        Feedback {
            brake,
            color,
            leds,
            body: [
                layer(
                    18.0 + data.rpm * (engine_max_hz - 18.0),
                    [background * data.rpm * (0.18 + data.gas * 0.255) * engine; 2],
                ),
                layer(
                    35.0 + unit(data.speed / 55.0) * (road_max_hz - 35.0),
                    data.road
                        .map(|texture| background * (texture * 0.44 + data.water * 0.18) * road),
                ),
                layer(
                    profile.slip_haptics_hz.clamp(24.0, 120.0),
                    [background * unit(data.slip) * 0.28 * slip; 2],
                ),
                layer(
                    profile.gear_shift_haptics_hz.clamp(24.0, 120.0),
                    [shift * profile.gear_shift_haptics_intensity; 2],
                ),
                layer(profile.redline_haptics_hz.clamp(24.0, 120.0), [redline; 2]),
            ],
        }
    }
}

impl HapticRenderer {
    pub fn render(&mut self, feedback: Feedback, frame: &mut AudioFrame) {
        let samples = frame.haptics.len() / 2;
        let duration = HAPTIC_REPORT_PERIOD_US as f32 * 0.000_001;
        for (index, pair) in frame.haptics.chunks_exact_mut(2).enumerate() {
            let time = index as f32 * duration / samples as f32;
            let mut mixed = [0.0f32; 2];
            for (layer, phase) in feedback.body.iter().zip(self.phases) {
                let wave = (TAU * (phase + time * layer.hz)).sin();
                for (value, gain) in mixed.iter_mut().zip(layer.gain) {
                    *value += wave * gain;
                }
            }
            for (sample, value) in pair.iter_mut().zip(mixed) {
                *sample = (value.clamp(-1.0, 1.0) * 105.0) as i8 as u8;
            }
        }
        for (phase, layer) in self.phases.iter_mut().zip(feedback.body) {
            *phase = (*phase + layer.hz * duration).fract();
        }
    }
}
