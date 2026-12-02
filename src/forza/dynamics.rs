// SPDX-License-Identifier: GPL-3.0-only
use super::road::smoothing;
use super::Driving;
use crate::audio::HAPTIC_SAMPLE_RATE;
use std::f32::consts::TAU;
use std::time::Instant;

#[derive(Clone, Copy, Default)]
pub struct DynamicsInput {
    pub slip_ratio: [f32; 4],
    pub slip_angle: [f32; 4],
    pub combined: [f32; 4],
    pub wheel_speed: [f32; 4],
    pub drivetrain: Option<u32>,
    pub brake: f32,
    pub clutch: f32,
    pub steer: f32,
    pub acceleration_z: f32,
}

#[derive(Clone, Copy)]
pub struct Pulse {
    at: Instant,
    gain: [f32; 2],
    hz: f32,
    decay: f32,
}

impl Pulse {
    fn new(at: Instant, gain: [f32; 2], hz: f32, decay: f32) -> Self {
        Self {
            at,
            gain,
            hz,
            decay,
        }
    }

    pub fn level(self, now: Instant) -> [f32; 2] {
        let age = now.saturating_duration_since(self.at).as_secs_f32();
        self.gain.map(|gain| gain * (-age / self.decay).exp())
    }

    fn alive(self, now: Instant) -> bool {
        now.saturating_duration_since(self.at).as_secs_f32() < 5.0 * self.decay
    }

    pub fn scaled(self, scale: f32) -> Self {
        Self {
            gain: self.gain.map(|gain| (gain * scale).clamp(0.0, 1.0)),
            ..self
        }
    }

    pub fn pitched(mut self, scale: f32) -> Self {
        self.hz = (self.hz * scale).clamp(18.0, 140.0);
        self
    }
}

#[derive(Default)]
pub struct PulseRenderer {
    event: Option<Instant>,
    active: Voice,
    tail: Voice,
}

#[derive(Default)]
struct Voice {
    phase: f32,
    hz: f32,
    decay: f32,
    level: [f32; 2],
}

impl PulseRenderer {
    pub fn begin(&mut self, pulse: Option<Pulse>, now: Instant) {
        if let Some(pulse) = pulse.filter(|pulse| self.event != Some(pulse.at)) {
            self.event = Some(pulse.at);
            self.tail = std::mem::replace(
                &mut self.active,
                Voice {
                    level: pulse.level(now),
                    hz: pulse.hz,
                    decay: (-1.0 / (pulse.decay * HAPTIC_SAMPLE_RATE)).exp(),
                    phase: 0.0,
                },
            );
        }
    }

    pub fn next(&mut self) -> [f32; 2] {
        let active = self.active.next();
        let tail = self.tail.next();
        [active[0] + tail[0], active[1] + tail[1]]
    }
}

impl Voice {
    fn next(&mut self) -> [f32; 2] {
        let level = self.level;
        let wave = (TAU * self.phase).sin();
        self.phase = (self.phase + self.hz / HAPTIC_SAMPLE_RATE).fract();
        self.level = level.map(|value| value * self.decay);
        level.map(|value| value * wave)
    }
}

#[derive(Default)]
pub struct Dynamics {
    last: Option<(Driving, Instant)>,
    tires: Tires,
    drivetrain: Transmission,
}

impl Dynamics {
    pub fn update(&mut self, current: Driving, now: Instant) {
        let Some((prior, received)) = self.last else {
            self.last = Some((current, now));
            return;
        };
        let dt = current
            .road
            .timestamp_ms
            .wrapping_sub(prior.road.timestamp_ms);
        if dt == 0 || dt >= (1 << 31) {
            if now.saturating_duration_since(received).as_millis() > 150 {
                *self = Self {
                    last: Some((current, now)),
                    ..Self::default()
                };
            }
            return;
        }
        self.last = Some((current, now));
        if dt > 70 {
            let radius = self.tires.radius;
            *self = Self {
                last: self.last,
                ..Self::default()
            };
            self.tires.radius = radius;
            return;
        }

        self.tires.update(current, dt as f32, now);
        self.drivetrain.update(current, prior, now);
    }

    pub fn tire_signal(&self, now: Instant, frequency: f32) -> (f32, [f32; 2]) {
        let mut gain = [0.0; 2];
        let mut hz = frequency;
        let mut strongest = 0.0;
        for (index, tire) in self.tires.wheels.iter().enumerate() {
            let relief = tire.recovered.map_or(0.0, |at| {
                0.1 * (-now.saturating_duration_since(at).as_secs_f32() / 0.055).exp()
            });
            let side = index % 2;
            let load = tire.slip * 0.46;
            gain[side] = (gain[side] + load * 0.62 + relief).min(0.7);
            if load > strongest {
                strongest = load;
                hz = frequency * tire.pitch;
            }
        }
        (hz, gain)
    }

    pub fn shift(&self, now: Instant) -> Option<Pulse> {
        self.drivetrain.pulse.filter(|pulse| pulse.alive(now))
    }
}

#[derive(Clone, Copy)]
struct Tire {
    slip: f32,
    pitch: f32,
    locking_ms: f32,
    was_sliding: bool,
    recovered: Option<Instant>,
}

impl Default for Tire {
    fn default() -> Self {
        Self {
            slip: 0.0,
            pitch: 1.0,
            locking_ms: 0.0,
            was_sliding: false,
            recovered: None,
        }
    }
}

struct Tires {
    wheels: [Tire; 4],
    radius: [f32; 4],
}

impl Default for Tires {
    fn default() -> Self {
        Self {
            wheels: [Tire::default(); 4],
            radius: [0.33; 4],
        }
    }
}

fn unit(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

fn ramp(value: f32, low: f32, high: f32) -> f32 {
    let fraction = unit((value - low) / (high - low));
    fraction * fraction * (3.0 - 2.0 * fraction)
}

impl Tires {
    fn update(&mut self, data: Driving, dt: f32, now: Instant) {
        let input = data.dynamics;
        let front = (input.slip_angle[0].abs() + input.slip_angle[1].abs()) * 0.5;
        let rear = (input.slip_angle[2].abs() + input.slip_angle[3].abs()) * 0.5;
        let motion = ramp(data.speed, 0.5, 4.0);
        for (index, wheel) in self.wheels.iter_mut().enumerate() {
            let front_wheel = index < 2;
            let driven = matches!(
                (input.drivetrain, front_wheel),
                (Some(0), true) | (Some(1), false) | (Some(2), _)
            );
            let rotation = input.wheel_speed[index].abs();
            let ratio = input.slip_ratio[index].abs();
            if ratio < 0.22
                && input.brake < 0.12
                && input.steer.abs() < 0.2
                && data.speed > 5.0
                && rotation > 5.0
            {
                let rolling = (data.speed / rotation).clamp(0.19, 0.57);
                self.radius[index] += smoothing(dt, 850.0) * (rolling - self.radius[index]);
            }
            let tread_speed = rotation * self.radius[index];
            let relative = tread_speed / data.speed.max(1.0);
            let spin = if driven {
                ramp(ratio, 0.55, 1.5)
                    * ramp(relative, 1.03, 1.35)
                    * ramp(data.engine.throttle, 0.08, 0.4)
                    * ramp(tread_speed, 1.5, 6.0)
            } else {
                0.0
            };
            let axle_bias = if front_wheel {
                front - rear
            } else {
                rear - front
            };
            let corner = ramp(input.steer.abs(), 0.08, 0.55);
            let push = ramp(axle_bias, 0.12, 0.85) * if front_wheel { corner } else { 1.0 };
            let lateral = ramp(input.slip_angle[index].abs(), 0.55, 1.55);
            let braking = input.brake > 0.24 && data.speed > 4.0 && relative < 0.25 && ratio > 0.7;
            wheel.locking_ms = if braking {
                (wheel.locking_ms + dt).min(160.0)
            } else {
                0.0
            };
            let lock = ramp(wheel.locking_ms, 52.0, 112.0);
            let combined = ramp(input.combined[index].abs(), 0.64, 1.85);
            let surface_slip = lateral.max(lock).max(combined * 0.67);
            let target = spin.max(motion * unit(surface_slip + 0.16 * push * lateral));
            if lock > 0.2 {
                wheel.pitch = 0.44;
            } else if spin > lateral && spin > 0.1 {
                wheel.pitch = 1.07;
            } else {
                wheel.pitch = if front_wheel {
                    0.86 + 0.13 * push
                } else {
                    0.76 - 0.22 * push
                };
            }
            let response = if target > wheel.slip { 32.0 } else { 92.0 };
            wheel.slip += smoothing(dt, response) * (target - wheel.slip);
            if wheel.slip > 0.59 {
                wheel.was_sliding = true;
            } else if wheel.was_sliding && wheel.slip < 0.27 && target < 0.19 {
                wheel.was_sliding = false;
                wheel.recovered = Some(now);
            }
        }
    }
}

#[derive(Default)]
struct Transmission {
    gear: Option<u8>,
    last_load: Option<(Instant, f32, f32)>,
    shift: Option<Shift>,
    pulse: Option<Pulse>,
}

struct Shift {
    at: Instant,
    torque: f32,
    rpm: f32,
    up: bool,
    cut: bool,
    recovered: bool,
}

impl Transmission {
    fn update(&mut self, current: Driving, previous: Driving, now: Instant) {
        let gear_known = |gear| (1..=10).contains(&gear);
        let torque = current.engine.torque.max(0.0);
        let prior_torque = previous.engine.torque.max(0.0);
        let rpm = current.engine.rpm;
        if current.speed < 2.0 || current.engine.rpm < 300.0 {
            *self = Self::default();
            return;
        }
        if !gear_known(current.gear) {
            return;
        }
        let gear = self
            .gear
            .replace(current.gear)
            .or_else(|| gear_known(previous.gear).then_some(previous.gear));
        if let Some(gear) = gear.filter(|&gear| gear != current.gear) {
            let (_, base_torque, base_rpm) = self
                .last_load
                .filter(|(at, _, _)| now.saturating_duration_since(*at).as_millis() < 260)
                .unwrap_or((now, prior_torque, previous.engine.rpm));
            let strength = 0.10 + 0.25 * ramp(base_torque, 35.0, 570.0);
            self.pulse = Some(Pulse::new(now, [strength; 2], 54.0, 0.034));
            self.shift = Some(Shift {
                at: now,
                torque: base_torque.max(65.0),
                rpm: base_rpm,
                up: current.gear > gear,
                cut: torque.min(prior_torque) < base_torque * 0.55,
                recovered: false,
            });
            return;
        }
        if torque > 65.0 && current.dynamics.clutch < 0.2 {
            self.last_load = Some((now, torque, rpm));
        }

        let shift = self
            .shift
            .as_mut()
            .filter(|shift| now.saturating_duration_since(shift.at).as_millis() <= 480);
        if let Some(shift) = shift {
            if !shift.cut && torque < shift.torque * 0.55 {
                shift.cut = true;
                let cut = 0.20 * ramp(shift.torque - torque, 25.0, 350.0);
                if cut > 0.0
                    && self.pulse.is_none_or(|pulse| {
                        now.saturating_duration_since(pulse.at).as_millis() > 38
                    })
                {
                    self.pulse = Some(Pulse::new(now, [cut; 2], 41.0, 0.029));
                }
            }
            let elapsed = now.saturating_duration_since(shift.at).as_millis();
            let engaged = current.dynamics.clutch < 0.22
                && (previous.dynamics.clutch >= 0.22
                    || torque - prior_torque > 37.0
                    || elapsed > 90);
            if !shift.recovered && elapsed >= 34 && engaged && torque >= shift.torque * 0.65 {
                let rpm_delta = rpm - shift.rpm;
                let wrong_way = if shift.up { rpm_delta } else { -rpm_delta };
                let jerk =
                    (current.dynamics.acceleration_z - previous.dynamics.acceleration_z).abs();
                let harsh = ramp(wrong_way, 180.0, 1000.0) * ramp(jerk, 1.6, 8.0);
                if !shift.cut && harsh <= 0.0 {
                    return;
                }
                let strength =
                    (0.17 + 0.24 * ramp(torque - prior_torque, 30.0, 330.0) + 0.35 * harsh)
                        .min(0.8);
                self.pulse = Some(Pulse::new(now, [strength; 2], 57.0 - 17.0 * harsh, 0.038));
                shift.recovered = true;
            }
            return;
        }

        self.shift = None;
        let lift = previous.engine.throttle - current.engine.throttle;
        let jerk = (previous.dynamics.acceleration_z - current.dynamics.acceleration_z).max(0.0);
        let clutch_bite = previous.dynamics.clutch > 0.45 && current.dynamics.clutch < 0.2;
        if clutch_bite {
            let mismatch = ramp((rpm - previous.engine.rpm).abs(), 240.0, 1150.0);
            let torque_jump = ramp(torque - prior_torque, 80.0, 350.0);
            let surge = ramp(
                (current.dynamics.acceleration_z - previous.dynamics.acceleration_z).abs(),
                1.6,
                8.0,
            );
            let harsh = mismatch * torque_jump * surge;
            if harsh > 0.1 {
                self.pulse = Some(Pulse::new(now, [0.65 * harsh; 2], 39.0, 0.04));
                return;
            }
        }
        let lift_strength = ramp(lift, 0.24, 0.73)
            * ramp(prior_torque - torque, 45.0, 310.0)
            * (0.13 + 0.18 * ramp(jerk, 0.6, 5.0));
        if lift_strength > 0.02 && current.dynamics.clutch < 0.3 {
            self.pulse = Some(Pulse::new(now, [lift_strength; 2], 43.0, 0.030));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn point(ms: u32) -> Driving {
        let mut packet = [0; super::super::PACKET_BYTES + 1];
        packet[0] = 1;
        packet[4..8].copy_from_slice(&ms.to_le_bytes());
        packet[8..12].copy_from_slice(&8000.0_f32.to_le_bytes());
        packet[16..20].copy_from_slice(&5000.0_f32.to_le_bytes());
        packet[256..260].copy_from_slice(&20.0_f32.to_le_bytes());
        packet[264..268].copy_from_slice(&420.0_f32.to_le_bytes());
        packet[315] = 200;
        packet[319] = 3;
        let mut data = super::super::decode(&packet).unwrap().unwrap();
        data.dynamics.wheel_speed = [61.0; 4];
        data
    }

    #[test]
    fn driven_axle_and_recovery_affect_tires_and_lock_needs_time() {
        let start = Instant::now();
        let mut tires = Dynamics::default();
        for ms in [0, 16, 32, 48, 64, 80] {
            let mut data = point(ms);
            data.dynamics.drivetrain = Some(1);
            data.dynamics.slip_ratio = [1.8, 0.0, 0.0, 1.8];
            data.dynamics.wheel_speed = [120.0, 61.0, 61.0, 120.0];
            tires.update(data, start + Duration::from_millis(u64::from(ms)));
        }
        let (_, slide) = tires.tire_signal(start + Duration::from_millis(80), 82.0);
        assert_eq!(slide[0], 0.0);
        assert!(slide[1] > 0.20);
        for ms in (96..=448).step_by(16) {
            tires.update(point(ms), start + Duration::from_millis(u64::from(ms)));
        }
        let (_, recovered) = tires.tire_signal(start + Duration::from_millis(448), 82.0);
        assert!(recovered[1] < slide[1] * 0.15);
        assert!(tires.tires.wheels[3].recovered.is_some());

        let mut brakes = Dynamics::default();
        for ms in (0..=128).step_by(16) {
            let mut data = point(ms);
            data.dynamics.brake = 1.0;
            data.dynamics.wheel_speed[0] = 0.0;
            data.dynamics.slip_ratio[0] = -1.6;
            let now = start + Duration::from_millis(u64::from(ms));
            brakes.update(data, now);
            if ms == 32 {
                assert_eq!(brakes.tire_signal(now, 82.0).1, [0.0; 2]);
            }
        }
        let (hz, locked) = brakes.tire_signal(start + Duration::from_millis(128), 82.0);
        assert!(hz < 45.0 && locked[0] > 0.1);
        assert_eq!(locked[1], 0.0);
    }

    #[test]
    fn transmission_tracks_torque_cut_before_gear_change_and_return() {
        let start = Instant::now();
        let mut dynamics = Dynamics::default();
        dynamics.update(point(0), start);
        dynamics.update(point(16), start + Duration::from_millis(16));
        let mut data = point(32);
        data.dynamics.clutch = 1.0;
        data.engine.torque = 0.0;
        dynamics.update(data, start + Duration::from_millis(32));
        data.gear = 4;
        data.road.timestamp_ms = 48;
        let shift = start + Duration::from_millis(48);
        dynamics.update(data, shift);
        let change = dynamics.shift(shift).unwrap().level(shift);
        let mut loaded = point(96);
        loaded.gear = 4;
        loaded.engine.rpm = 5900.0;
        loaded.dynamics.acceleration_z = 8.0;
        let now = start + Duration::from_millis(96);
        dynamics.update(loaded, now);
        let engagement = dynamics.shift(now).unwrap();
        assert_eq!(engagement.at, now);
        assert!(engagement.level(now)[0] > change[0]);

        let mut lift = Dynamics::default();
        lift.update(point(0), start);
        loaded = point(16);
        loaded.engine.throttle = 0.0;
        loaded.engine.torque = 0.0;
        let now = start + Duration::from_millis(16);
        lift.update(loaded, now);
        assert!(lift.shift(now).unwrap().level(now)[0] > 0.0);
    }
}
