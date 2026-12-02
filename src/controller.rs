// SPDX-License-Identifier: GPL-3.0-only
use crate::audio::{speaker_encoder, AudioFrame, GameAudio, HAPTIC_REPORT_PERIOD_US};
use crate::forza;
use crate::report::{self, Input, Output, Settings};
use crate::usb_haptics::UsbHaptics;
use hidapi::{BusType, HidApi};
use serde::Serialize;
use std::ffi::CString;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Serialize)]
pub struct DeviceInfo {
    pub path: String,
    pub name: String,
    pub bluetooth: bool,
    pub edge: bool,
    pub serial: String,
}

pub fn devices() -> Result<Vec<DeviceInfo>, hidapi::HidError> {
    let api = HidApi::new()?;
    Ok(api
        .device_list()
        .filter(|d| {
            d.vendor_id() == 0x054c
                && matches!(d.product_id(), 0x0ce6 | 0x0df2)
                && !d
                    .product_string()
                    .is_some_and(|name| name.starts_with("RustSense Virtual"))
                && !d
                    .serial_number()
                    .is_some_and(|serial| serial.starts_with("RUSTSENSE-VIRTUAL"))
                && d.usage_page() == 1
                && matches!(d.usage(), 4 | 5)
        })
        .map(|d| DeviceInfo {
            path: d.path().to_string_lossy().into_owned(),
            name: d.product_string().unwrap_or("DualSense").into(),
            bluetooth: matches!(d.bus_type(), BusType::Bluetooth),
            edge: d.product_id() == 0x0df2,
            serial: d.serial_number().unwrap_or("").into(),
        })
        .collect())
}

#[derive(Default, Serialize)]
pub struct State {
    pub input: Option<Input>,
    #[serde(skip)]
    pub raw: Option<[u8; 64]>,
    pub disconnected: bool,
    pub error: Option<String>,
    pub forza: Option<bool>,
}

enum Command {
    Output(Output),
    Settings(Settings),
    Forward(Output),
    Forza(
        Option<Box<(forza::Network, forza::Profile)>>,
        mpsc::SyncSender<Result<(), String>>,
    ),
    ForzaPreview(forza::PreviewEffect, Box<forza::Profile>),
    TestHaptics,
    Stop,
}

pub struct Controller {
    pub state: Arc<Mutex<State>>,
    pub game_audio: Arc<GameAudio>,
    sender: mpsc::Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

const HAPTIC_REPORT_PERIOD: Duration = Duration::from_micros(HAPTIC_REPORT_PERIOD_US);
const GAME_AUDIO_IDLE: Duration = Duration::from_millis(100);
const PCM_RETRY: Duration = Duration::from_secs(3);
const MIX_TAIL: Duration = Duration::from_secs(2);

fn next_pcm_deadline(due: Instant, now: Instant, bluetooth: bool) -> Instant {
    let next = due + HAPTIC_REPORT_PERIOD;
    if bluetooth {
        // Let one report catch up immediately after a stall without replaying a backlog.
        next.max(now)
    } else if next > now {
        next
    } else {
        now + HAPTIC_REPORT_PERIOD
    }
}

#[cfg(test)]
#[test]
fn bluetooth_pcm_recovers_from_a_missed_deadline_without_an_extra_wait() {
    let due = Instant::now();
    let now = due + Duration::from_millis(32);
    let catch_up = next_pcm_deadline(due, now, true);
    assert_eq!(catch_up, now);
    assert_eq!(
        next_pcm_deadline(catch_up, now, true),
        now + HAPTIC_REPORT_PERIOD
    );
    assert_eq!(
        next_pcm_deadline(due, due + Duration::from_millis(3), true),
        due + HAPTIC_REPORT_PERIOD
    );
}

struct GamePlayback {
    packet: u8,
    last_signal: Instant,
    speaker: Option<opus::Encoder>,
}

impl GamePlayback {
    fn start(
        use_speaker: bool,
        now: Instant,
        send: &impl Fn(&[u8]) -> Result<(), String>,
    ) -> Result<Self, String> {
        let speaker = if use_speaker {
            let mut encoder = speaker_encoder().map_err(|err| err.to_string())?;
            send(&report::speaker_prime())?;
            let silence = AudioFrame::default().encode_speaker(&mut encoder)?;
            send(&report::speaker_pcm(0, &silence, &[0; 64]))?;
            Some(encoder)
        } else {
            send(&report::haptic_prime())?;
            send(&report::haptic_pcm(0, &[0; 64]))?;
            None
        };
        Ok(Self {
            packet: 1,
            last_signal: now,
            speaker,
        })
    }

    fn send(
        &mut self,
        frame: &AudioFrame,
        send: &impl Fn(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        if let Some(encoder) = &mut self.speaker {
            let packet = frame.encode_speaker(encoder)?;
            send(&report::speaker_pcm(self.packet, &packet, &frame.haptics))
        } else {
            send(&report::haptic_pcm(self.packet, &frame.haptics))
        }
    }
}

fn send_game_audio(
    audio: &GameAudio,
    feedback: Option<forza::Feedback>,
    haptic_renderer: &mut forza::HapticRenderer,
    playback: &mut Option<GamePlayback>,
    send: &impl Fn(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let now = Instant::now();
    let mut frame = audio.pop().unwrap_or_default();
    haptic_renderer.mix(feedback, &mut frame);
    let speaker_signal = frame.speaker.iter().any(|sample| *sample != 0);
    let has_signal = speaker_signal || frame.haptics.iter().any(|sample| *sample != 0);
    if playback.is_none() && !has_signal {
        return Ok(());
    }
    let entering_speaker = speaker_signal
        && playback
            .as_ref()
            .is_none_or(|stream| stream.speaker.is_none());
    if playback.is_none() || entering_speaker {
        *playback = Some(GamePlayback::start(speaker_signal, now, send)?);
    }

    let stream = playback.as_mut().unwrap();
    if has_signal {
        stream.last_signal = now;
    }
    let idle = now.duration_since(stream.last_signal) >= GAME_AUDIO_IDLE;
    stream.send(&frame, send)?;
    if idle {
        *playback = None;
    } else {
        stream.packet = stream.packet.wrapping_add(1);
    }
    Ok(())
}

impl Controller {
    pub fn open(info: DeviceInfo) -> Result<Self, String> {
        let (sender, receiver) = mpsc::channel();
        let (opened, result) = mpsc::sync_channel(0);
        let state = Arc::new(Mutex::new(State::default()));
        let snapshot = state.clone();
        let game_audio = Arc::new(GameAudio::default());
        let audio = game_audio.clone();
        let thread = thread::Builder::new()
            .name("dualsense-hid".into())
            .spawn(move || {
                let device = HidApi::new().and_then(|api| {
                    let path = CString::new(info.path.as_str()).expect("HID path from HIDAPI");
                    api.open_path(&path)
                });
                let device = match device {
                    Ok(device) => device,
                    Err(error) => {
                        let _ = opened.send(Err(error.to_string()));
                        return;
                    }
                };
                if opened.send(Ok(())).is_err() {
                    return;
                }
                if info.bluetooth {
                    // Reading calibration switches the device to its full Bluetooth reports.
                    let mut calibration = [0; 41];
                    calibration[0] = 5;
                    let _ = device.get_feature_report(&mut calibration);
                }
                let send_bytes = |bytes: &[u8]| match device.write(bytes) {
                    Ok(count) if count >= bytes.len() => Ok(()),
                    // The native backend returns zero for a synchronous WriteFile success.
                    #[cfg(windows)]
                    Ok(0) => Ok(()),
                    Ok(count) => Err(format!("Short HID write ({count}/{} bytes)", bytes.len())),
                    Err(error) => Err(error.to_string()),
                };
                let mut sequence = 0u8;
                let mut write = |output: &Output| {
                    let bytes = report::frame(output, info.bluetooth, info.edge, sequence);
                    sequence = sequence.wrapping_add(1);
                    send_bytes(&bytes)
                };
                let mut haptics = None;
                let mut game_playback: Option<GamePlayback> = None;
                let mut usb_pcm = None::<UsbHaptics>;
                let mut pcm_due = Instant::now();
                let mut retry_pcm_at = pcm_due;
                let mut tail_until = pcm_due;
                let mut forza: Option<forza::Receiver> = None;
                let mut forza_preview: Option<forza::Preview> = None;
                let mut haptic_renderer = forza::HapticRenderer::default();
                let mut forza_output: Option<Output> = None;
                let mut forza_status = None;
                let mut settings = Settings::default();
                let mut lighting_ready = !info.bluetooth;
                let mut buffer = [0; 128];
                loop {
                    match receiver.try_recv() {
                        Ok(
                            command @ (Command::Output(_)
                            | Command::Settings(_)
                            | Command::Forward(_)),
                        ) => {
                            let mut output = match command {
                                Command::Output(output) => output,
                                Command::Settings(next) => {
                                    settings = next;
                                    report::settings_output(settings, None)
                                }
                                Command::Forward(mut output) => {
                                    if game_playback.is_some() || haptics.is_some() {
                                        output[0] &= !0x03;
                                        output[38] &= !0x0c;
                                    }
                                    output
                                }
                                _ => unreachable!(),
                            };
                            if let Some(forza) = forza_output {
                                output[0] &= !0x0f;
                                output[1] &= !(forza[1] & 0x14);
                                output[38] &= !0x0c;
                            }
                            let result = (|| {
                                if !lighting_ready && report::updates_lighting(&output) {
                                    write(&report::lighting_setup())?;
                                    lighting_ready = true;
                                }
                                write(&output)
                            })();
                            snapshot.lock().unwrap().error = result.err();
                        }
                        Ok(Command::Forza(config, response)) => {
                            let result =
                                forza::Receiver::configure(&mut forza, config.map(|pair| *pair));
                            let _ = response.send(result);
                        }
                        Ok(Command::ForzaPreview(effect, profile)) => {
                            haptics = None;
                            forza_preview =
                                Some(forza::Preview::new(effect, *profile, Instant::now()));
                        }
                        Ok(Command::TestHaptics) => match send_bytes(&report::haptic_prime()) {
                            Ok(()) => {
                                audio.discard();
                                game_playback = None;
                                forza_preview = None;
                                haptics = Some((0, Instant::now()));
                            }
                            Err(error) => snapshot.lock().unwrap().error = Some(error),
                        },
                        Ok(Command::Stop) | Err(mpsc::TryRecvError::Disconnected) => {
                            if let Some(mut stream) = game_playback.take() {
                                let _ = stream.send(&AudioFrame::default(), &send_bytes);
                            }
                            let mut reset = report::motor_output(0, 0);
                            reset[0] |= 0x0c;
                            reset[10] = 0x05;
                            reset[21] = 0x05;
                            let _ = write(&reset);
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => {}
                    }
                    let feedback =
                        match forza.as_mut().map(|receiver| receiver.poll(Instant::now())) {
                            Some(Ok(driving)) => driving,
                            Some(Err(error)) => {
                                forza = None;
                                snapshot.lock().unwrap().error =
                                    Some(format!("Forza Data Out: {error}"));
                                None
                            }
                            None => None,
                        };
                    let status = forza.as_ref().map(|_| feedback.is_some());
                    if status != forza_status {
                        snapshot.lock().unwrap().forza = status;
                        forza_status = status;
                    }
                    let preview = forza_preview
                        .as_mut()
                        .and_then(|preview| preview.feedback(Instant::now()));
                    if preview.is_none() {
                        forza_preview = None;
                    }
                    let feedback = preview.or(feedback);
                    let now = Instant::now();
                    if feedback.is_some() {
                        tail_until = now + MIX_TAIL;
                        if !info.bluetooth && usb_pcm.is_none() && now >= retry_pcm_at {
                            match UsbHaptics::open(&info.path) {
                                Ok(stream) => usb_pcm = Some(stream),
                                Err(_) => {
                                    retry_pcm_at = now + PCM_RETRY;
                                }
                            }
                        }
                    }
                    let bt_pcm = info.bluetooth && now >= retry_pcm_at;
                    let native = bt_pcm || usb_pcm.is_some();
                    let next_output = feedback.map(|data| data.output(native));
                    if next_output != forza_output {
                        let mut output = match next_output {
                            Some(output) => output,
                            None => {
                                let motors = forza_output
                                    .filter(|previous| previous[0] & 0x03 != 0)
                                    .map(|_| (0, 0));
                                report::trigger_output(
                                    settings.left_trigger,
                                    settings.right_trigger,
                                    motors,
                                )
                            }
                        };
                        if let Some(previous) = forza_output {
                            let restore = previous[1] & !output[1];
                            if restore & 0x04 != 0 {
                                output[1] |= 0x04;
                                output[44..47].copy_from_slice(&settings.color);
                            }
                            if restore & 0x10 != 0 {
                                output[1] |= 0x10;
                                output[43] = settings.player_leds & 31;
                            }
                        }
                        let result = (|| {
                            if !lighting_ready && report::updates_lighting(&output) {
                                write(&report::lighting_setup())?;
                                lighting_ready = true;
                            }
                            write(&output)
                        })();
                        if let Err(error) = result {
                            snapshot.lock().unwrap().error = Some(error);
                        }
                        forza_output = next_output;
                    }
                    if let Some((packet, due)) = haptics {
                        let now = Instant::now();
                        if now >= due {
                            let result = send_bytes(&report::haptic_sample(packet));
                            haptics = if result.is_ok() && packet + 1 < report::HAPTIC_FRAMES {
                                Some((packet + 1, (due + HAPTIC_REPORT_PERIOD).max(now)))
                            } else {
                                None
                            };
                            snapshot.lock().unwrap().error = result.err();
                        }
                    }
                    let now = Instant::now();
                    let mixing =
                        now < tail_until || (bt_pcm && (audio.active() || game_playback.is_some()));
                    if haptics.is_none() && mixing && now >= pcm_due {
                        let played = if bt_pcm {
                            send_game_audio(
                                &audio,
                                feedback,
                                &mut haptic_renderer,
                                &mut game_playback,
                                &send_bytes,
                            )
                        } else {
                            let mix = haptic_renderer.mix(feedback, &mut AudioFrame::default());
                            if let Some(stream) = &mut usb_pcm {
                                stream.push(&mix)
                            } else {
                                Ok(())
                            }
                        };
                        if let Err(error) = played {
                            usb_pcm = None;
                            game_playback = None;
                            retry_pcm_at = now + PCM_RETRY;
                            snapshot.lock().unwrap().error = Some(error);
                        }
                        pcm_due = next_pcm_deadline(pcm_due, now, bt_pcm);
                    } else if !mixing && haptics.is_none() {
                        usb_pcm = None;
                        pcm_due = now;
                    }
                    let due = haptics
                        .map(|(_, due)| due)
                        .or_else(|| mixing.then_some(pcm_due));
                    let read_timeout = due.map_or(4, |due| {
                        let remaining = due.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            0
                        } else {
                            remaining.as_millis().clamp(1, 4) as i32
                        }
                    });
                    match device.read_timeout(&mut buffer, read_timeout) {
                        Ok(count) => {
                            if let Some(input) = report::decode(&buffer[..count], info.bluetooth) {
                                let mut state = snapshot.lock().unwrap();
                                state.input = Some(input);
                                state.raw = match &buffer[..count] {
                                    [1, ..] if !info.bluetooth && count >= 64 => {
                                        buffer[..64].try_into().ok()
                                    }
                                    [0x31, _, ..] if info.bluetooth && count >= 65 => {
                                        let mut raw = [0; 64];
                                        raw[0] = 1;
                                        raw[1..].copy_from_slice(&buffer[2..65]);
                                        Some(raw)
                                    }
                                    _ => None,
                                };
                            }
                        }
                        Err(error) => {
                            let mut state = snapshot.lock().unwrap();
                            state.input = None;
                            state.raw = None;
                            state.disconnected = true;
                            state.error = Some(error.to_string());
                            break;
                        }
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        result.recv().map_err(|error| error.to_string())??;
        Ok(Self {
            state,
            game_audio,
            sender,
            thread: Some(thread),
        })
    }

    pub fn send(&self, output: Output) -> Result<(), String> {
        self.sender
            .send(Command::Output(output))
            .map_err(|error| error.to_string())
    }

    pub fn apply(&self, settings: Settings) -> Result<(), String> {
        self.sender
            .send(Command::Settings(settings))
            .map_err(|error| error.to_string())
    }

    pub fn set_forza(
        &self,
        config: Option<(forza::Network, forza::Profile)>,
    ) -> Result<(), String> {
        let (response, result) = mpsc::sync_channel(0);
        self.sender
            .send(Command::Forza(config.map(Box::new), response))
            .map_err(|error| error.to_string())?;
        result
            .recv_timeout(Duration::from_secs(2))
            .map_err(|error| error.to_string())?
    }

    pub fn test_haptics(&self) -> Result<(), String> {
        self.sender
            .send(Command::TestHaptics)
            .map_err(|error| error.to_string())
    }

    pub fn preview_forza(
        &self,
        effect: forza::PreviewEffect,
        profile: forza::Profile,
    ) -> Result<(), String> {
        self.sender
            .send(Command::ForzaPreview(effect, Box::new(profile)))
            .map_err(|error| error.to_string())
    }

    pub fn output_sink(&self) -> impl Fn(Output) + Send + 'static {
        let sender = self.sender.clone();
        move |output| {
            let _ = sender.send(Command::Forward(output));
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        let _ = self.sender.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
