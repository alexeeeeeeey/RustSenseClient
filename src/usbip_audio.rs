// SPDX-License-Identifier: GPL-3.0-only
use crate::audio::{self, GameAudio};
use crate::usbip::{set_word, word, ReplyWriter};
use std::collections::HashSet;
use std::io::{self, Read};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_PACKETS: usize = 128;
const PACKET_DESCRIPTOR_BYTES: usize = 16;
const USB_FRAME_PERIOD: Duration = Duration::from_millis(1);
const INVALID_ARGUMENT: u32 = (-22i32) as u32;
const STALLED: u32 = (-32i32) as u32;

struct Transfer {
    header: [u8; 48],
    payload: Vec<u8>,
    descriptors: Vec<u8>,
    generation: u64,
}

impl Transfer {
    fn sequence(&self) -> u32 {
        word(&self.header, 4)
    }

    fn packet(&self, index: usize) -> Option<&[u8]> {
        let offset = index * PACKET_DESCRIPTOR_BYTES;
        let start = word(&self.descriptors, offset) as usize;
        let length = word(&self.descriptors, offset + 4) as usize;
        if length > audio::PLAYBACK_PACKET_BYTES || length % audio::CHANNEL_FRAME_BYTES != 0 {
            return None;
        }
        self.payload.get(start..start.checked_add(length)?)
    }

    fn reply(mut self, writer: &ReplyWriter, status: u32) -> io::Result<()> {
        let mut reply = [0; 48];
        let count = self.descriptors.len() / PACKET_DESCRIPTOR_BYTES;
        let mut transferred = 0;
        for packet in self.descriptors.chunks_exact_mut(PACKET_DESCRIPTOR_BYTES) {
            let length = if status == 0 { word(packet, 4) } else { 0 };
            transferred += length;
            set_word(packet, 8, length);
            set_word(packet, 12, status);
        }
        set_word(&mut reply, 0, 3);
        set_word(&mut reply, 4, self.sequence());
        set_word(&mut reply, 20, status);
        set_word(&mut reply, 24, transferred);
        set_word(&mut reply, 28, word(&self.header, 28));
        set_word(&mut reply, 32, count as u32);
        set_word(&mut reply, 36, if status == 0 { 0 } else { count as u32 });
        writer.send(&reply, &self.descriptors)
    }
}

pub struct IsoPlayback {
    sender: Option<mpsc::SyncSender<Transfer>>,
    pending: Arc<Mutex<HashSet<u32>>>,
    stopped: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    audio: Arc<GameAudio>,
    writer: ReplyWriter,
    thread: Option<JoinHandle<()>>,
}

impl IsoPlayback {
    pub fn new(writer: ReplyWriter, audio: Arc<GameAudio>) -> io::Result<Self> {
        audio.set_speaker_volume(false, 0);
        let (sender, receiver) = mpsc::sync_channel::<Transfer>(32);
        let pending = Arc::new(Mutex::new(HashSet::new()));
        let stopped = Arc::new(AtomicBool::new(false));
        let generation = Arc::new(AtomicU64::new(0));
        let worker_pending = pending.clone();
        let worker_stopped = stopped.clone();
        let worker_generation = generation.clone();
        let worker_audio = audio.clone();
        let worker_writer = writer.clone();
        let thread = thread::Builder::new()
            .name("usbip-audio".into())
            .spawn(move || {
                let mut next_frame = Instant::now();
                while let Ok(transfer) = receiver.recv() {
                    let now = Instant::now();
                    if now.saturating_duration_since(next_frame) > Duration::from_millis(3) {
                        next_frame = now;
                    }
                    let sequence = transfer.sequence();
                    let count = transfer.descriptors.len() / PACKET_DESCRIPTOR_BYTES;
                    let mut status = 0;
                    for index in 0..count {
                        while let Some(wait) = next_frame.checked_duration_since(Instant::now()) {
                            if wait.is_zero() || worker_stopped.load(Ordering::Acquire) {
                                break;
                            }
                            thread::sleep(wait);
                        }
                        if worker_stopped.load(Ordering::Acquire) {
                            return;
                        }
                        if !worker_pending.lock().unwrap().contains(&sequence) {
                            break;
                        }
                        if transfer.generation != worker_generation.load(Ordering::Acquire) {
                            status = STALLED;
                            break;
                        }
                        if let Some(packet) = transfer.packet(index) {
                            worker_audio.push(packet);
                        }
                        next_frame += USB_FRAME_PERIOD;
                    }
                    let mut outstanding = worker_pending.lock().unwrap();
                    if outstanding.remove(&sequence)
                        && transfer.reply(&worker_writer, status).is_err()
                    {
                        let _ = worker_writer.shutdown(Shutdown::Both);
                        return;
                    }
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            pending,
            stopped,
            generation,
            audio,
            writer,
            thread: Some(thread),
        })
    }

    pub fn set_playing(&self, playing: bool) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.audio.stream(playing);
    }

    pub fn set_speaker_volume(&self, muted: bool, volume: i16) {
        self.audio.set_speaker_volume(muted, volume);
    }

    pub fn submit(
        &self,
        stream: &mut TcpStream,
        header: [u8; 48],
        playing: bool,
    ) -> io::Result<()> {
        let count = word(&header, 32) as usize;
        if count > MAX_PACKETS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Too many ISO packets",
            ));
        }
        let incoming = word(&header, 12) == 1;
        let mut payload = vec![
            0;
            if incoming {
                0
            } else {
                word(&header, 24) as usize
            }
        ];
        stream.read_exact(&mut payload)?;
        let mut descriptors = vec![0; count * PACKET_DESCRIPTOR_BYTES];
        stream.read_exact(&mut descriptors)?;
        let active_endpoint =
            playing && !incoming && word(&header, 16) == u32::from(audio::PLAYBACK_ENDPOINT);
        let transfer = Transfer {
            header,
            payload,
            descriptors,
            generation: self.generation.load(Ordering::Acquire),
        };
        if !active_endpoint {
            return transfer.reply(&self.writer, STALLED);
        }
        if (0..count).any(|index| transfer.packet(index).is_none()) {
            return transfer.reply(&self.writer, INVALID_ARGUMENT);
        }
        let sequence = transfer.sequence();
        let mut pending = self.pending.lock().unwrap();
        if !pending.insert(sequence) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Duplicate USB/IP sequence",
            ));
        }
        match self.sender.as_ref().unwrap().try_send(transfer) {
            Ok(()) => Ok(()),
            Err(
                mpsc::TrySendError::Full(transfer) | mpsc::TrySendError::Disconnected(transfer),
            ) => {
                pending.remove(&sequence);
                transfer.reply(&self.writer, INVALID_ARGUMENT)
            }
        }
    }

    pub fn unlink(&self, request: &[u8]) -> io::Result<()> {
        let mut pending = self.pending.lock().unwrap();
        let status = if pending.remove(&word(request, 20)) {
            (-104i32) as u32
        } else {
            0
        };
        let mut reply = [0; 48];
        set_word(&mut reply, 0, 4);
        set_word(&mut reply, 4, word(request, 4));
        set_word(&mut reply, 20, status);
        self.writer.send(&reply, &[])
    }
}

impl Drop for IsoPlayback {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.audio.stream(false);
    }
}
