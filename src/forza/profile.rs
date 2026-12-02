// SPDX-License-Identifier: GPL-3.0-only
use super::road::RoadTuning;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Profile {
    pub enable_body_haptics: bool,
    pub body_haptics_intensity: f32,
    pub enable_engine_haptics: bool,
    pub engine_haptics_simulation: bool,
    pub engine_haptics_frequency_scale: f32,
    pub engine_haptics_intensity: f32,
    pub engine_haptics_max_hz: f32,
    pub enable_grip_redline_haptics: bool,
    pub redline_haptics_intensity: f32,
    pub redline_haptics_hz: f32,
    pub enable_road_haptics: bool,
    pub road_haptics_simulation: bool,
    pub road_tuning: RoadTuning,
    pub road_haptics_intensity: f32,
    pub road_haptics_max_hz: f32,
    pub enable_slip_haptics: bool,
    pub tire_simulation: bool,
    pub slip_haptics_intensity: f32,
    pub slip_haptics_hz: f32,
    pub enable_grip_gear_shift_haptics: bool,
    pub transmission_simulation: bool,
    pub gear_shift_haptics_intensity: f32,
    pub gear_shift_haptics_hz: f32,
    pub enable_brake_resistance: bool,
    pub brake_max_level: f32,
    pub enable_tachometer_lightbar: bool,
    pub tachometer_brightness: f32,
    pub enable_gear_player_leds: bool,
    pub gear_leds_max_gear: f32,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            enable_body_haptics: true,
            body_haptics_intensity: 0.6,
            enable_engine_haptics: true,
            engine_haptics_simulation: true,
            engine_haptics_frequency_scale: 100.0,
            engine_haptics_intensity: 0.9,
            engine_haptics_max_hz: 55.0,
            enable_grip_redline_haptics: true,
            redline_haptics_intensity: 1.6,
            redline_haptics_hz: 67.0,
            enable_road_haptics: true,
            road_haptics_simulation: true,
            road_tuning: RoadTuning::default(),
            road_haptics_intensity: 1.6,
            road_haptics_max_hz: 90.0,
            enable_slip_haptics: true,
            tire_simulation: true,
            slip_haptics_intensity: 1.0,
            slip_haptics_hz: 82.0,
            enable_grip_gear_shift_haptics: true,
            transmission_simulation: true,
            gear_shift_haptics_intensity: 0.9,
            gear_shift_haptics_hz: 53.0,
            enable_brake_resistance: true,
            brake_max_level: 4.0,
            enable_tachometer_lightbar: true,
            tachometer_brightness: 1.0,
            enable_gear_player_leds: false,
            gear_leds_max_gear: 5.0,
        }
    }
}
