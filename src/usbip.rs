// SPDX-License-Identifier: GPL-3.0-only
// Xbox descriptors and packet layout ported from DualSenseClient (GPL-3.0).
use crate::audio::{self, GameAudio};
use crate::persona::Persona;
use crate::report::{motor_output, Input, Output};
use crate::usbip_audio::IsoPlayback;

type InputFrame = (Input, Option<[u8; 64]>);
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const BUS_ID: &str = "1-1";
const VERSION: u16 = 0x0111;
pub struct Server {
    pub port: u16,
    stopped: Arc<AtomicBool>,
    pub attached: Arc<AtomicBool>,
    socket: Arc<Mutex<Option<TcpStream>>>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(
        persona: Persona,
        audio: Option<Arc<GameAudio>>,
        input: impl Fn() -> InputFrame + Send + 'static,
        output: impl Fn(Output) + Send + 'static,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let stopped = Arc::new(AtomicBool::new(false));
        let attached = Arc::new(AtomicBool::new(false));
        let socket = Arc::new(Mutex::new(None));
        let stop = stopped.clone();
        let connected = attached.clone();
        let active = socket.clone();
        let thread = thread::Builder::new().name("usbip".into()).spawn(move || {
            while !stop.load(Ordering::Acquire) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                };
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                if let Ok(clone) = stream.try_clone() {
                    let mut slot = active.lock().unwrap();
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    *slot = Some(clone);
                    drop(slot);
                    let _ = stream.set_nodelay(true);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                    let result = session(
                        &mut stream,
                        &connected,
                        persona,
                        audio.as_ref(),
                        &input,
                        &output,
                    );
                    #[cfg(test)]
                    if let Err(error) = &result {
                        eprintln!("USB/IP session: {error}");
                    }
                    let _ = result;
                    *active.lock().unwrap() = None;
                }
            }
        })?;
        Ok(Self {
            port,
            stopped,
            attached,
            socket,
            thread: Some(thread),
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(socket) = &*self.socket.lock().unwrap() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn session(
    stream: &mut TcpStream,
    attached: &AtomicBool,
    persona: Persona,
    audio: Option<&Arc<GameAudio>>,
    input: &impl Fn() -> InputFrame,
    forward: &impl Fn(Output),
) -> io::Result<()> {
    let mut request = [0; 8];
    stream.read_exact(&mut request)?;
    if request[..2] != VERSION.to_be_bytes() || word(&request, 4) != 0 {
        return Ok(());
    }
    match u16::from_be_bytes([request[2], request[3]]) {
        0x8005 => {
            handshake(stream, 5, 0)?;
            stream.write_all(&1u32.to_be_bytes())?;
            stream.write_all(&device_info(persona, audio.is_some()))?;
            for interface in persona.interfaces(audio.is_some()) {
                stream.write_all(interface)?;
            }
            Ok(())
        }
        0x8003 => {
            let mut id = [0; 32];
            stream.read_exact(&mut id)?;
            if id.split(|byte| *byte == 0).next() != Some(BUS_ID.as_bytes()) {
                return handshake(stream, 3, 1);
            }
            handshake(stream, 3, 0)?;
            stream.write_all(&device_info(persona, audio.is_some()))?;
            stream.set_read_timeout(None)?;
            let result = transfers(stream, attached, persona, audio, input, forward);
            attached.store(false, Ordering::Release);
            forward(motor_output(0, 0));
            result
        }
        _ => Ok(()),
    }
}

fn handshake(stream: &mut TcpStream, command: u16, status: u32) -> io::Result<()> {
    let mut response = [0; 8];
    response[..2].copy_from_slice(&VERSION.to_be_bytes());
    response[2..4].copy_from_slice(&command.to_be_bytes());
    response[4..].copy_from_slice(&status.to_be_bytes());
    stream.write_all(&response)
}

fn device_info(persona: Persona, audio: bool) -> [u8; 312] {
    let mut info = [0; 312];
    let path = b"/sys/devices/virtual/rustsense/1-1";
    info[..path.len()].copy_from_slice(path);
    info[256..256 + BUS_ID.len()].copy_from_slice(BUS_ID.as_bytes());
    for (offset, value) in [(288, 1), (292, 1), (296, 2)] {
        set_word(&mut info, offset, value);
    }
    let descriptor = persona.device();
    for (source, target) in [(8, 300), (10, 302), (12, 304)] {
        info[target..target + 2].copy_from_slice(&[descriptor[source + 1], descriptor[source]]);
    }
    info[306..309].copy_from_slice(&descriptor[4..7]);
    info[309..].copy_from_slice(&[1, 1, persona.interfaces(audio).len() as u8]);
    info
}

#[derive(Clone)]
pub struct ReplyWriter(Arc<Mutex<TcpStream>>);

impl ReplyWriter {
    pub fn send(&self, header: &[u8], data: &[u8]) -> io::Result<()> {
        let mut stream = self.0.lock().unwrap();
        stream.write_all(header)?;
        stream.write_all(data)
    }

    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        self.0.lock().unwrap().shutdown(how)
    }
}

fn transfers(
    stream: &mut TcpStream,
    attached: &AtomicBool,
    persona: Persona,
    audio: Option<&Arc<GameAudio>>,
    input: &impl Fn() -> InputFrame,
    forward: &impl Fn(Output),
) -> io::Result<()> {
    let writer = ReplyWriter(Arc::new(Mutex::new(stream.try_clone()?)));
    let playback = audio
        .map(|sink| IsoPlayback::new(writer.clone(), sink.clone()))
        .transpose()?;
    let mut audio_controls = playback.as_ref().map(|_| audio::Controls::default());
    let mut configuration = 0;
    let mut next_input = Instant::now();
    let mut sequence = 0u8;
    let (ep_in, ep_out) = persona.endpoints();
    loop {
        let mut request = [0; 48];
        stream.read_exact(&mut request)?;
        let operation = word(&request, 0);
        let mut reply = [0; 48];
        reply[4..8].copy_from_slice(&request[4..8]);
        if operation == 2 {
            if let Some(playback) = &playback {
                playback.unlink(&request)?;
            } else {
                set_word(&mut reply, 0, 4);
                writer.send(&reply, &[])?;
            }
            continue;
        }
        let direction = word(&request, 12);
        let endpoint = word(&request, 16);
        let length = word(&request, 24) as usize;
        let packets = word(&request, 32);
        if operation != 1 || direction > 1 || length > 65536 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unsupported USB/IP transfer",
            ));
        }
        if !matches!(packets, 0 | u32::MAX) {
            let Some(playback) = &playback else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "No audio interface",
                ));
            };
            playback.submit(
                stream,
                request,
                audio_controls.as_ref().is_some_and(|a| a.playing),
            )?;
            continue;
        }
        let incoming = direction == 1;
        let output = if incoming {
            Vec::new()
        } else {
            let mut output = vec![0; length];
            stream.read_exact(&mut output)?;
            output
        };
        let result = match (endpoint, incoming) {
            (0, _) => {
                let setup = &request[40..];
                if setup[..2] == [0x21, 9] && setup[3] == 2 {
                    if let Some(report) = persona.output(&output) {
                        forward(report);
                    }
                }
                let was_playing = audio_controls.as_ref().is_some_and(|audio| audio.playing);
                let old_volume = audio_controls.as_ref().map(audio::Controls::speaker_volume);
                let response = control(
                    persona,
                    setup,
                    &output,
                    &mut configuration,
                    audio_controls.as_mut(),
                );
                if let (Some(playback), Some(audio)) = (&playback, &audio_controls) {
                    if was_playing != audio.playing {
                        playback.set_playing(audio.playing);
                    }
                    let (muted, volume) = audio.speaker_volume();
                    if old_volume != Some((muted, volume)) {
                        playback.set_speaker_volume(muted, volume);
                    }
                }
                response
            }
            (endpoint, true) if endpoint == ep_in => {
                thread::sleep(next_input.saturating_duration_since(Instant::now()));
                next_input = Instant::now() + Duration::from_millis(4);
                sequence = sequence.wrapping_add(1);
                let (input, raw) = input();
                Some(if persona == Persona::Xbox {
                    xbox_report(input).to_vec()
                } else {
                    persona.sony_input(input, raw, sequence).to_vec()
                })
            }
            (endpoint, false) if endpoint == ep_out => {
                if let Some(report) = persona.output(&output) {
                    forward(report);
                }
                Some(Vec::new())
            }
            _ => None,
        };
        set_word(&mut reply, 0, 3);
        // USB/IP uses zeroes for the device, endpoint and direction in return headers.
        if let Some(mut data) = result {
            data.truncate(length);
            let actual = if incoming { data.len() } else { length };
            set_word(&mut reply, 24, actual as u32);
            set_word(&mut reply, 32, packets);
            writer.send(&reply, if incoming { &data } else { &[] })?;
            if endpoint == 0 && request[40..42] == [0, 9] {
                attached.store(configuration != 0, Ordering::Release);
            }
        } else {
            set_word(&mut reply, 20, (-32i32) as u32); // -EPIPE: stall
            set_word(&mut reply, 32, packets);
            writer.send(&reply, &[])?;
        }
    }
}

fn control(
    persona: Persona,
    setup: &[u8],
    payload: &[u8],
    configuration: &mut u8,
    audio: Option<&mut audio::Controls>,
) -> Option<Vec<u8>> {
    let has_audio = audio.is_some();
    if let Some(audio) = audio {
        if setup[4..6] == [audio::PLAYBACK_INTERFACE, 0] {
            match (setup[0], setup[1]) {
                (0x01, 11) if setup[2..4] == [0, 0] || setup[2..4] == [1, 0] => {
                    audio.playing = setup[2] == 1;
                    return Some(Vec::new());
                }
                (0x01, 11) => return None,
                (0x81, 10) => return Some(vec![u8::from(audio.playing)]),
                _ => {}
            }
        }
        if setup[0] == 0 && setup[1] == 9 && setup[2] < 2 {
            audio.playing = false;
        }
        if matches!(setup[0], 0xa1 | 0x21) && setup[4..6] == [0, 2] {
            return audio.request(setup, payload);
        }
    }
    match (setup[0], setup[1]) {
        (0x80, 6) => match (setup[3], setup[2]) {
            (1, 0) => Some(persona.device().to_vec()),
            (2, 0) => Some(persona.config(has_audio)),
            (3, 0) => Some(vec![4, 3, 9, 4]),
            (3, index) => persona.string(index, has_audio).map(usb_string),
            _ => None,
        },
        (0x81, 6) if setup[2] == 0 => persona.control_descriptor(setup[3]),
        (0xa1, 1) if setup[3] == 3 => persona.feature(setup[2]),
        (0x21, 9..=11) if persona != Persona::Xbox => Some(Vec::new()),
        (0, 9) if setup[2] < 2 => {
            *configuration = setup[2];
            Some(Vec::new())
        }
        (0, 5) | (1, 11) | (2, 1) => Some(Vec::new()),
        (0x80, 8) => Some(vec![*configuration]),
        (0x81, 10) => Some(vec![0]),
        (0x80..=0x82, 0) => Some(vec![0, 0]),
        _ => None,
    }
}

fn usb_string(value: &str) -> Vec<u8> {
    let mut bytes = vec![0, 3];
    bytes.extend(value.encode_utf16().flat_map(u16::to_le_bytes));
    bytes[0] = bytes.len() as u8;
    bytes
}

fn xbox_button_mask(input: Input) -> u16 {
    let [face, buttons, system] = input.buttons;
    let dpad = [1, 9, 8, 10, 2, 6, 4, 5]
        .get(usize::from(face & 15))
        .copied()
        .unwrap_or(0);
    let mut mapped: u16 = dpad;
    for (value, bit, xbox) in [
        (face, 0x10, 0x4000),
        (face, 0x20, 0x1000),
        (face, 0x40, 0x2000),
        (face, 0x80, 0x8000),
        (buttons, 1, 0x0100),
        (buttons, 2, 0x0200),
        (buttons, 0x10, 0x0020),
        (buttons, 0x20, 0x0010),
        (buttons, 0x40, 0x0040),
        (buttons, 0x80, 0x0080),
        (system, 1, 0x0400),
    ] {
        if value & bit != 0 {
            mapped |= xbox;
        }
    }
    mapped
}

fn xbox_report(input: Input) -> [u8; 20] {
    let mut packet = [0; 20];
    packet[1] = 20;
    packet[2..4].copy_from_slice(&xbox_button_mask(input).to_le_bytes());
    packet[4..6].copy_from_slice(&input.axes[4..6]);
    for (axis, value) in input.axes[..4].iter().enumerate() {
        let delta = i16::from(*value) - 128;
        let signed = if axis % 2 == 0 { delta } else { -delta };
        let scaled = (i32::from(signed) * 258).clamp(-32768, 32767) as i16;
        packet[6 + axis * 2..8 + axis * 2].copy_from_slice(&scaled.to_le_bytes());
    }
    packet
}

pub fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

pub fn set_word(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xbox_maps_buttons_and_keeps_center_neutral() {
        let input = Input {
            buttons: [0x21, 0x20, 1],
            ..Input::default()
        };
        let report = xbox_report(input);
        assert_eq!(report[..6], [0, 20, 0x19, 0x14, 0, 0]);
        assert_eq!(report[6..14], [0; 8]);
        assert_eq!(Persona::Xbox.config(false).len(), 49);
    }

    #[test]
    fn list_import_control_and_disconnect() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = session(
                    &mut stream,
                    &AtomicBool::new(false),
                    Persona::Xbox,
                    None,
                    &|| (Input::default(), None),
                    &|_| {},
                );
            }
        });
        let connect = || {
            let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            stream
        };
        let mut list = connect();
        list.write_all(&[1, 17, 0x80, 5, 0, 0, 0, 0]).unwrap();
        let mut response = Vec::new();
        list.read_to_end(&mut response).unwrap();
        assert_eq!(response.len(), 328);
        assert_eq!(&response[268..271], BUS_ID.as_bytes());

        let mut stream = connect();
        let mut request = [0; 40];
        request[..4].copy_from_slice(&[1, 17, 0x80, 3]);
        request[8..11].copy_from_slice(BUS_ID.as_bytes());
        stream.write_all(&request).unwrap();
        let mut import = [0; 320];
        stream.read_exact(&mut import).unwrap();
        assert_eq!(import[..8], [1, 17, 0, 3, 0, 0, 0, 0]);
        let mut urb = [0; 48];
        set_word(&mut urb, 0, 1);
        set_word(&mut urb, 4, 123);
        set_word(&mut urb, 12, 1);
        set_word(&mut urb, 24, 18);
        urb[40..].copy_from_slice(&[0x80, 6, 0, 1, 0, 0, 18, 0]);
        stream.write_all(&urb).unwrap();
        let mut reply = [0; 66];
        stream.read_exact(&mut reply).unwrap();
        assert_eq!(word(&reply, 4), 123);
        assert_eq!(word(&reply, 24), 18);
        assert_eq!(reply[48..], Persona::Xbox.device());
        drop(stream);
        task.join().unwrap();
    }

    #[test]
    fn dualsense_audio_stream_accepts_iso_out_and_keeps_rear_channels() {
        let audio = Arc::new(GameAudio::default());
        audio.enable(true, true);
        let server = Server::start(
            Persona::DualSense,
            Some(audio.clone()),
            || (Input::default(), None),
            |_| {},
        )
        .unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut import = [0; 40];
        import[..4].copy_from_slice(&[1, 17, 0x80, 3]);
        import[8..11].copy_from_slice(BUS_ID.as_bytes());
        stream.write_all(&import).unwrap();
        let mut imported = [0; 320];
        stream.read_exact(&mut imported).unwrap();
        assert_eq!(imported[319], 3);
        assert!(!server.attached.load(Ordering::Acquire));

        let mut command = [0; 48];
        set_word(&mut command, 0, 1);
        command[40..].copy_from_slice(&[0, 9, 1, 0, 0, 0, 0, 0]);
        stream.write_all(&command).unwrap();
        let mut configured = [0; 48];
        stream.read_exact(&mut configured).unwrap();
        set_word(&mut command, 12, 1);
        set_word(&mut command, 24, 64);
        command[40..].copy_from_slice(&[0xa1, 1, 0x22, 3, 2, 0, 64, 0]);
        stream.write_all(&command).unwrap();
        let mut hardware_info = [0; 48 + 64];
        stream.read_exact(&mut hardware_info).unwrap();
        assert_eq!(word(&hardware_info, 20), 0);
        assert_eq!(word(&hardware_info, 24), 64);
        assert_eq!(hardware_info[48], 0x22);
        assert!(server.attached.load(Ordering::Acquire));

        set_word(&mut command, 4, 1);
        set_word(&mut command, 12, 0);
        set_word(&mut command, 24, 0);
        set_word(&mut command, 32, u32::MAX);
        command[40..].copy_from_slice(&[1, 11, 1, 0, 1, 0, 0, 0]);
        stream.write_all(&command).unwrap();
        let mut completion = [0; 48];
        stream.read_exact(&mut completion).unwrap();
        assert_eq!(word(&completion, 20), 0);

        const PACKETS: usize = 11;
        const PACKET_LENGTH: usize = 48 * 8;
        let mut request = vec![0; 48 + (PACKET_LENGTH + 16) * PACKETS];
        set_word(&mut request, 0, 1);
        set_word(&mut request, 4, 2);
        set_word(&mut request, 16, 1);
        set_word(&mut request, 24, (PACKET_LENGTH * PACKETS) as u32);
        set_word(&mut request, 32, PACKETS as u32);
        let tail = 48 + PACKET_LENGTH * PACKETS;
        for frame in request[48..tail].chunks_exact_mut(8) {
            frame.copy_from_slice(&[255, 127, 255, 127, 0, 64, 0, 192]);
        }
        for (index, descriptor) in request[tail..].chunks_exact_mut(16).enumerate() {
            set_word(descriptor, 0, (index * PACKET_LENGTH) as u32);
            set_word(descriptor, 4, PACKET_LENGTH as u32);
        }
        stream.write_all(&request).unwrap();
        let mut reply = [0; 48 + PACKETS * 16];
        stream.read_exact(&mut reply).unwrap();
        assert_eq!(word(&reply, 4), 2);
        assert_eq!(word(&reply, 20), 0);
        assert_eq!(word(&reply, 24), (PACKET_LENGTH * PACKETS) as u32);
        for descriptor in reply[48..].chunks_exact(16) {
            assert_eq!(word(descriptor, 8), PACKET_LENGTH as u32);
            assert_eq!(word(descriptor, 12), 0);
        }
        let output = audio.pop().unwrap();
        assert_eq!(output.haptics.as_slice(), [64, 192].repeat(32));
        assert_eq!(&output.speaker[..2], &[32767; 2]);
        drop(stream);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires usbip-win2 on the host"]
    fn windows_driver_enumerates_virtual_controllers() {
        use std::{path::PathBuf, process::Command};
        let executable = std::env::var_os("RUSTSENSE_USBIP")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\USBip\usbip.exe"));
        let run = |args: &[&str]| {
            let result = Command::new(&executable).args(args).output().unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout).into_owned();
            assert!(
                result.status.success(),
                "{args:?}: {stdout} {}",
                String::from_utf8_lossy(&result.stderr)
            );
            stdout
        };
        for (persona, vid_pid) in [
            (Persona::Xbox, "VID_045E&PID_028E"),
            (Persona::DualShock4, "VID_054C&PID_09CC"),
            (Persona::DualSense, "VID_054C&PID_0CE6"),
        ] {
            let server = Server::start(
                persona,
                (persona == Persona::DualSense).then(|| Arc::new(GameAudio::default())),
                || (Input::default(), None),
                |_| {},
            )
            .unwrap();
            let tcp_port = server.port.to_string();
            let attached = run(&[
                "--tcp-port",
                &tcp_port,
                "attach",
                "-r",
                "127.0.0.1",
                "-b",
                BUS_ID,
            ]);
            let port = attached
                .split_whitespace()
                .skip_while(|part| *part != "port")
                .nth(1)
                .and_then(|value| value.trim_end_matches('.').parse::<u16>().ok())
                .expect(&attached)
                .to_string();
            eprintln!("{vid_pid}: {attached}");
            let present = |expected| {
                let test = if expected { "$device" } else { "-not $device" };
                let script = format!(
                    r#"
                    for ($i = 0; $i -lt 8; $i++) {{
                        $device = Get-PnpDevice -PresentOnly -InstanceId 'USB\{vid_pid}*' -ErrorAction SilentlyContinue
                        if ({test}) {{ exit 0 }}
                        Start-Sleep -Milliseconds 200
                    }}
                    exit 1
                "#
                );
                Command::new("powershell.exe")
                    .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                    .status()
                    .is_ok_and(|status| status.success())
            };
            let enumerated = present(true);
            drop(server);
            let removed = present(false);
            if !removed {
                run(&["detach", "-p", &port]);
            }
            assert!(enumerated, "Windows PnP did not enumerate {vid_pid}");
            assert!(removed, "Windows PnP kept {vid_pid} after server close");
        }
    }
}
