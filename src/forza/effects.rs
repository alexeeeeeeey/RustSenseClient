// SPDX-License-Identifier: GPL-3.0-only
use super::dynamics::{Dynamics, Pulse, PulseRenderer};
use super::engine::{EngineLoad, EngineRenderer, EngineSignal};
use super::road::{smoothing, RoadEffects, RoadRenderer, RoadSignal, RoadTuning};
use super::{Driving, Profile};
use crate::audio::{AudioFrame, HAPTIC_SAMPLES, HAPTIC_SAMPLE_RATE};
use crate::report::{self, Output};
use std::f32::consts::TAU;
use std::time::Instant;

const REDLINE_RPM_RATIO: f32 = 0.88;
const BODY_LAYERS: usize = 5;

#[derive(Default)]
pub struct Effects {
    engine_load: EngineLoad,
    road: RoadEffects,
    dynamics: Dynamics,
    gear: Option<u8>,
    shift_at: Option<Instant>,
    redline_at: Option<Instant>,
}

#[derive(Default)]
pub struct HapticRenderer {
    phases: [f32; BODY_LAYERS],
    tones: [Layer; BODY_LAYERS],
    engine: EngineRenderer,
    road: RoadRenderer,
    transmission: PulseRenderer,
    tuning: RoadTuning,
    duck: [f32; 2],
    had_engine: bool,
}

#[derive(Clone, Copy)]
pub struct Feedback {
    brake: [u8; 11],
    color: Option<[u8; 3]>,
    leds: Option<u8>,
    body: [Layer; BODY_LAYERS],
    engine: Option<EngineSignal>,
    road: RoadSignal,
    transmission: Option<Pulse>,
    tuning: RoadTuning,
    at: Instant,
}

#[derive(Clone, Copy, Default)]
struct Layer {
    hz: f32,
    gain: [f32; 2],
}

impl Feedback {
    pub fn output(self, native_pcm: bool) -> Output {
        let motors = (!native_pcm).then(|| {
            let engine = self.engine.map_or(0.0, EngineSignal::rumble_strength);
            let road = self.road.levels(self.at, self.tuning);
            let shift = self
                .transmission
                .map_or([0.0; 2], |pulse| pulse.level(self.at));
            let motor = |side: usize| {
                let transient = road[3][side];
                let duck = ducking(transient, self.tuning);
                let body: f32 = self.body.iter().map(|layer| layer.gain[side]).sum();
                let texture: f32 = road[..3].iter().map(|layer| layer[side]).sum();
                let level = transient + (engine + body + texture + shift[side]) * (1.0 - duck);
                (limit(level, self.tuning.mixer_knee) * 220.0) as u8
            };
            (motor(0), motor(1))
        });
        let free_trigger = report::trigger_resistance([0; 10]);
        report::driving_output(self.brake, free_trigger, motors, self.color, self.leds)
    }
}

fn unit(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

fn ducking(hit: f32, tuning: RoadTuning) -> f32 {
    tuning.duck_depth * unit((hit - tuning.duck_threshold) / (1.0 - tuning.duck_threshold))
}

fn limit(sample: f32, knee: f32) -> f32 {
    let excess = (sample.abs() - knee).max(0.0);
    sample.signum() * (sample.abs().min(knee) + excess / (1.0 + excess / (1.0 - knee)))
}

impl Effects {
    pub fn update(&mut self, data: Driving, now: Instant, tuning: RoadTuning) {
        self.engine_load.update(data.engine, now);
        self.road.update(data.road, now, tuning);
        self.dynamics.update(data, now);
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
        let simulation_gain = background * engine.clamp(0.0, 2.0) * master;
        let simulation = (profile.engine_haptics_simulation && simulation_gain > 0.0).then(|| {
            EngineSignal::new(self.engine_load.apply(data.engine), simulation_gain)
                .with_frequency_scale(profile.engine_haptics_frequency_scale)
        });
        let basic_engine = if simulation.is_some() { 0.0 } else { engine };
        let road = intensity(profile.enable_road_haptics, profile.road_haptics_intensity);
        let slip = intensity(profile.enable_slip_haptics, profile.slip_haptics_intensity);
        let slip_hz = profile.slip_haptics_hz.clamp(24.0, 120.0);
        let (tire_hz, tire_gain) = if profile.tire_simulation {
            self.dynamics.tire_signal(now, slip_hz)
        } else {
            (slip_hz, [unit(data.slip) * 0.28; 2])
        };
        let transmission = (profile.transmission_simulation
            && profile.enable_grip_gear_shift_haptics)
            .then(|| self.dynamics.shift(now))
            .flatten()
            .map(|pulse| {
                pulse
                    .scaled(master * profile.gear_shift_haptics_intensity.clamp(0.0, 2.0))
                    .pitched(profile.gear_shift_haptics_hz.clamp(24.0, 120.0) / 53.0)
            });
        let basic_shift = if profile.transmission_simulation {
            0.0
        } else {
            shift
        };
        let engine_max_hz = profile.engine_haptics_max_hz.clamp(24.0, 120.0);
        let road_max_hz = profile.road_haptics_max_hz.clamp(40.0, 120.0);
        let road_gain = background * road;
        let tuning = profile.road_tuning;
        let (road_basic, surface) =
            if profile.road_haptics_simulation && road_gain > 0.0 && master > 0.0 {
                (
                    [0.0; 2],
                    self.road
                        .signal(data.speed, now, road_max_hz, road_gain * master, tuning),
                )
            } else {
                let (texture, water) = data.road.basic(data.speed);
                (
                    texture.map(|level| level * 0.44 + water * 0.18),
                    Default::default(),
                )
            };
        Feedback {
            brake,
            engine: simulation,
            road: surface,
            transmission,
            tuning,
            at: now,
            color,
            leds,
            body: [
                layer(
                    18.0 + data.rpm * (engine_max_hz - 18.0),
                    [background * data.rpm * (0.18 + data.engine.throttle * 0.255) * basic_engine;
                        2],
                ),
                layer(
                    35.0 + unit(data.speed / 55.0) * (road_max_hz - 35.0),
                    road_basic.map(|value| value * road_gain),
                ),
                layer(tire_hz, tire_gain.map(|value| value * background * slip)),
                layer(
                    profile.gear_shift_haptics_hz.clamp(24.0, 120.0),
                    [basic_shift * profile.gear_shift_haptics_intensity; 2],
                ),
                layer(profile.redline_haptics_hz.clamp(24.0, 120.0), [redline; 2]),
            ],
        }
    }
}

impl HapticRenderer {
    #[cfg(test)]
    pub fn render(&mut self, feedback: Feedback, frame: &mut AudioFrame) {
        self.mix(Some(feedback), frame);
    }

    pub fn mix(
        &mut self,
        feedback: Option<Feedback>,
        frame: &mut AudioFrame,
    ) -> [[f32; 2]; HAPTIC_SAMPLES] {
        let mut tones = self.tones;
        for tone in &mut tones {
            tone.gain = [0.0; 2];
        }
        let mut surface = RoadSignal::default();
        let mut engine = None;
        if let Some(feedback) = feedback {
            tones = feedback.body;
            surface = feedback.road;
            engine = feedback.engine;
            self.tuning = feedback.tuning;
            self.transmission.begin(feedback.transmission, feedback.at);
        }
        let mut engine_samples = (self.had_engine || engine.is_some()).then(|| {
            self.engine
                .samples(engine.unwrap_or_default(), HAPTIC_SAMPLES)
        });
        self.had_engine = engine.is_some();
        let tuning = self.tuning;
        let per_sample_ms = 1000.0 / HAPTIC_SAMPLE_RATE;
        let gain_step = smoothing(per_sample_ms, tuning.contact_attack_ms);
        let duck_attack = smoothing(per_sample_ms, tuning.duck_attack_ms);
        let duck_release = smoothing(per_sample_ms, tuning.duck_release_ms);
        let road = self.road.samples(surface, tuning, HAPTIC_SAMPLES);
        let mut output = [[0.0; 2]; HAPTIC_SAMPLES];
        for ((pcm, pair), road) in output
            .iter_mut()
            .zip(frame.haptics.chunks_exact_mut(2))
            .zip(road)
        {
            let motor = engine_samples
                .as_mut()
                .and_then(Iterator::next)
                .unwrap_or_default();
            let mut layers = [[0.0; 2]; BODY_LAYERS];
            for (((layer, current), target), phase) in layers
                .iter_mut()
                .zip(&mut self.tones)
                .zip(tones)
                .zip(&mut self.phases)
            {
                current.hz += gain_step * (target.hz - current.hz);
                let wave = (TAU * *phase).sin();
                *phase = (*phase + current.hz / HAPTIC_SAMPLE_RATE).fract();
                for (side, value) in layer.iter_mut().enumerate() {
                    current.gain[side] += gain_step * (target.gain[side] - current.gain[side]);
                    *value = current.gain[side] * wave;
                }
            }
            let shift = self.transmission.next();
            for side in 0..2 {
                let target = ducking(road.impact[side], tuning);
                let step = if target > self.duck[side] {
                    duck_attack
                } else {
                    duck_release
                };
                self.duck[side] += step * (target - self.duck[side]);
                let background = 1.0 - self.duck[side];
                let ambience: f32 = layers
                    .iter()
                    .chain(&road.layers[..3])
                    .map(|layer| layer[side])
                    .sum();
                let mut mixed =
                    (motor + shift[side] + ambience) * background + road.layers[3][side];
                // While Forza is active its model owns the haptic channels.
                // Outside Forza, leave the game's PCM intact and fade our tail.
                if feedback.is_none() {
                    mixed += f32::from(pair[side] as i8) / 105.0;
                }
                pcm[side] = limit(mixed, tuning.mixer_knee);
                if feedback.is_some() || mixed != f32::from(pair[side] as i8) / 105.0 {
                    pair[side] = (pcm[side] * 105.0).round() as i8 as u8;
                } else {
                    pcm[side] = f32::from(pair[side] as i8) / 128.0;
                }
            }
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forza::road::RoadInput;
    use std::time::Duration;

    #[test]
    fn mixer_limits_without_flat_tops_and_ducks_the_impact_side() {
        let tuning = RoadTuning {
            duck_threshold: 0.05,
            duck_depth: 0.8,
            suspension_gain: 1.0,
            ..RoadTuning::default()
        };
        let knee = tuning.mixer_knee;
        assert_eq!(limit(0.4, knee), 0.4);
        assert!(limit(1.5, knee) < limit(4.0, knee) && limit(4.0, knee) < 1.0);
        assert_eq!(limit(-1.5, knee), -limit(1.5, knee));

        let start = Instant::now();
        let now = start + Duration::from_millis(17);
        let input = |timestamp_ms, travel| RoadInput {
            timestamp_ms,
            travel: Some(travel),
            rumble: [0.0; 4],
            strips: [false; 4],
            puddles: [false; 4],
            compression: None,
        };
        let mut road = RoadEffects::default();
        road.update(input(0, [0.0; 4]), start, tuning);
        road.update(input(17, [0.06, 0.0, 0.0, 0.0]), now, tuning);
        let mut body = [Layer::default(); BODY_LAYERS];
        body[0] = Layer {
            hz: 75.0,
            gain: [0.7; 2],
        };
        let feedback = Feedback {
            brake: [0; 11],
            color: None,
            leds: None,
            body,
            engine: None,
            tuning,
            at: now,
            road: road.signal(20.0, now, 90.0, 1.0, tuning),
            transmission: None,
        };
        let mut renderer = HapticRenderer::default();
        let mut frame = AudioFrame::default();
        let mix = renderer.mix(Some(feedback), &mut frame);
        assert!(renderer.duck[0] > 0.0);
        assert_eq!(renderer.duck[1], 0.0);
        assert!(mix.iter().any(|sample| sample[0] != sample[1]));
        assert!(mix.iter().flatten().all(|sample| sample.abs() < 1.0));
    }
}
