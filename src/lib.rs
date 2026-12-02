// SPDX-License-Identifier: GPL-3.0-only
mod audio;
mod controller;
mod forza;
mod hiding;
mod persona;
mod report;
mod sony_descriptors;
mod usb_haptics;
mod usbip;
mod usbip_audio;
#[cfg(target_os = "linux")]
mod vhci;

use controller::{Controller, DeviceInfo};
use report::{Forwarding, Settings};
use serde_json::{json, Value};
use std::ffi::{c_char, CStr, CString};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Backend {
    devices: Vec<DeviceInfo>,
    active: Option<(DeviceInfo, Controller)>,
    virtual_pad: Option<usbip::Server>,
    forwarding: Arc<Mutex<Forwarding>>,
    #[cfg(target_os = "linux")]
    grab: Option<hiding::Grab>,
}

impl Backend {
    fn disconnect(&mut self) {
        self.virtual_pad = None;
        #[cfg(target_os = "linux")]
        {
            self.grab = None;
        }
        self.active = None;
    }

    fn call(&mut self, request: Value) -> Result<Value, String> {
        match request["op"].as_str() {
            #[cfg(target_os = "linux")]
            Some("attach-linux") => {
                let port = request["port"]
                    .as_u64()
                    .and_then(|port| u16::try_from(port).ok())
                    .filter(|port| *port >= 1024)
                    .ok_or("Invalid local USB/IP TCP port")?;
                Ok(json!(vhci::attach(port).map_err(|e| e.to_string())?))
            }
            Some("scan") => {
                self.devices = controller::devices().map_err(|e| e.to_string())?;
                Ok(json!(self.devices))
            }
            Some("open") => {
                let path = request["path"].as_str().ok_or("Missing device path")?;
                let info = self
                    .devices
                    .iter()
                    .find(|d| d.path == path)
                    .ok_or("Device is no longer listed")?
                    .clone();
                self.disconnect();
                let device = Controller::open(info.clone())?;
                self.active = Some((info, device));
                Ok(json!(null))
            }
            Some("close") => {
                self.disconnect();
                Ok(json!(null))
            }
            Some("state") => {
                let state = self
                    .active
                    .as_ref()
                    .map(|(_, device)| json!(&*device.state.lock().unwrap()));
                let running = self.virtual_pad.is_some();
                let attached = self
                    .virtual_pad
                    .as_ref()
                    .is_some_and(|server| server.attached.load(Ordering::Acquire));
                #[cfg(target_os = "linux")]
                let physical_hidden = Some(self.grab.is_some());
                #[cfg(not(target_os = "linux"))]
                let physical_hidden: Option<bool> = None;
                Ok(json!({
                    "controller": state, "running": running, "attached": attached,
                    "physical_hidden": physical_hidden,
                }))
            }
            Some("apply") => {
                let (_, device) = self.active.as_ref().ok_or("Open a controller first")?;
                let settings: Settings = serde_json::from_value(request["settings"].clone())
                    .map_err(|e| e.to_string())?;
                device.apply(settings)?;
                Ok(json!(null))
            }
            Some("forza-defaults") => Ok(json!({
                "profile": forza::Profile::default(),
                "network": forza::Network::default(),
            })),
            Some("forza") => {
                let enabled = request["enabled"].as_bool().ok_or("Missing Forza toggle")?;
                let network: forza::Network = serde_json::from_value(request["network"].clone())
                    .map_err(|error| format!("Forza settings: {error}"))?;
                let profile: forza::Profile = serde_json::from_value(request["profile"].clone())
                    .map_err(|error| format!("Forza profile: {error}"))?;
                network.validate()?;
                profile.road_tuning.validate()?;
                if enabled {
                    let (_, device) = self.active.as_ref().ok_or("Open a controller first")?;
                    device.set_forza(Some((network, profile)))?;
                } else if let Some((_, device)) = &self.active {
                    device.set_forza(None)?;
                }
                Ok(json!(null))
            }
            Some("forza-preview") => {
                let (_, device) = self
                    .active
                    .as_ref()
                    .ok_or("Connect a controller to test the effect")?;
                let effect =
                    serde_json::from_value(request["effect"].clone()).map_err(|e| e.to_string())?;
                let profile: forza::Profile = serde_json::from_value(request["profile"].clone())
                    .map_err(|e| e.to_string())?;
                profile.road_tuning.validate()?;
                device.preview_forza(effect, profile)?;
                Ok(json!(null))
            }
            Some("test-haptics") => {
                let (info, device) = self.active.as_ref().ok_or("Open a controller first")?;
                if !info.bluetooth {
                    return Err("PCM haptics test requires a Bluetooth connection. Test rumble is available over USB.".into());
                }
                device.test_haptics()?;
                Ok(json!(null))
            }
            Some("forwarding") => {
                let next = serde_json::from_value(request["channels"].clone())
                    .map_err(|e| e.to_string())?;
                let settings = serde_json::from_value(request["settings"].clone())
                    .map_err(|e| e.to_string())?;
                let mut policy = self.forwarding.lock().unwrap();
                if self.virtual_pad.is_some() {
                    if let (Some((_, device)), Some(output)) =
                        (&self.active, policy.restore_disabled(next, settings))
                    {
                        device.send(output)?;
                    }
                }
                if let Some((_, device)) = &self.active {
                    device
                        .game_audio
                        .enable(next.game_haptics, next.game_speaker);
                }
                *policy = next;
                Ok(json!(null))
            }
            Some("rumble") => {
                let (_, device) = self.active.as_ref().ok_or("Open a controller first")?;
                let strength = request["strength"]
                    .as_u64()
                    .ok_or("Missing intensity")?
                    .min(255) as u8;
                device.send(report::motor_output(strength, strength))?;
                Ok(json!(null))
            }
            Some("start") => {
                if self.virtual_pad.is_some() {
                    return Err("USB/IP server is already running".into());
                }
                let (info, device) = self.active.as_ref().ok_or("Open a controller first")?;
                let persona = request["persona"]
                    .as_str()
                    .and_then(persona::Persona::parse)
                    .ok_or("Unknown virtual controller")?;
                let state = device.state.clone();
                let game_audio = (persona == persona::Persona::DualSense && info.bluetooth)
                    .then(|| device.game_audio.clone());
                let forwarding = *self.forwarding.lock().unwrap();
                device
                    .game_audio
                    .enable(forwarding.game_haptics, forwarding.game_speaker);
                let policy = self.forwarding.clone();
                let send = device.output_sink();
                let server = usbip::Server::start(
                    persona,
                    game_audio,
                    move || {
                        let state = state.lock().unwrap();
                        (state.input.unwrap_or_default(), state.raw)
                    },
                    move |output| {
                        if let Some(output) = policy.lock().unwrap().filter(output) {
                            send(output);
                        }
                    },
                )
                .map_err(|e| format!("Local USB/IP: {e}"))?;
                let port = server.port;
                self.virtual_pad = Some(server);
                Ok(json!({"port": port, "bus": usbip::BUS_ID}))
            }
            Some("stop") => {
                self.virtual_pad = None;
                #[cfg(target_os = "linux")]
                {
                    self.grab = None;
                }
                Ok(json!(null))
            }
            #[cfg(windows)]
            Some("hide" | "physical-id") => {
                let (info, _) = self.active.as_ref().ok_or("Open a controller first")?;
                Ok(json!(hiding::instance_id(&info.path)?))
            }
            #[cfg(target_os = "linux")]
            Some("hide") => {
                let (info, _) = self.active.as_ref().ok_or("Open a controller first")?;
                if request["enabled"].as_bool() == Some(true) {
                    if self.grab.is_none() {
                        self.grab = Some(hiding::Grab::acquire(&info.path)?);
                    }
                } else {
                    self.grab = None;
                }
                Ok(json!(null))
            }
            _ => Err("Unknown operation".into()),
        }
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        self.disconnect();
    }
}

// The Qt caller owns the backend and calls it exclusively on the GUI thread.
#[no_mangle]
pub extern "C" fn rs_new() -> *mut Backend {
    Box::into_raw(Box::new(Backend::default()))
}

#[no_mangle]
pub unsafe extern "C" fn rs_delete(backend: *mut Backend) {
    drop(Box::from_raw(backend));
}

#[no_mangle]
pub unsafe extern "C" fn rs_call(backend: *mut Backend, request: *const c_char) -> *mut c_char {
    let request = serde_json::from_slice(CStr::from_ptr(request).to_bytes());
    let result = request
        .map_err(|e| e.to_string())
        .and_then(|request| (*backend).call(request));
    let response = match result {
        Ok(value) => json!({"value": value}),
        Err(error) => json!({"error": error}),
    };
    CString::new(response.to_string())
        .expect("JSON escapes NUL")
        .into_raw()
}

#[no_mangle]
pub unsafe extern "C" fn rs_free(response: *mut c_char) {
    drop(CString::from_raw(response));
}

#[cfg(test)]
mod hardware_tests {
    use super::*;
    use std::{
        thread,
        time::{Duration, Instant},
    };

    #[test]
    #[ignore = "requires a physical DualSense accessible to this process"]
    fn physical_controller_input_and_output() {
        let mut backend = Backend::default();
        let devices = backend.call(json!({"op": "scan"})).unwrap();
        let device = devices
            .as_array()
            .unwrap()
            .first()
            .expect("physical DualSense");
        eprintln!(
            "Controller: {} Bluetooth: {}",
            device["name"], device["bluetooth"]
        );
        backend
            .call(json!({"op": "open", "path": device["path"]}))
            .unwrap();
        let controller = &backend.active.as_ref().unwrap().1;
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let state = controller.state.lock().unwrap();
            assert!(!state.disconnected, "{:?}", state.error);
            if state.raw.is_some() {
                let input = state.input.unwrap();
                eprintln!(
                    "Full input report: axes {:?}, battery {:?}%",
                    input.axes, input.battery
                );
                break;
            }
            assert!(Instant::now() < deadline, "No full input report");
            drop(state);
            thread::sleep(Duration::from_millis(20));
        }
        let settings = Settings {
            left_trigger: 2,
            right_trigger: 2,
            ..Settings::default()
        };
        for command in [
            json!({"op": "apply", "settings": settings}),
            json!({"op": "rumble", "strength": 55}),
            json!({"op": "rumble", "strength": 0}),
            json!({"op": "apply", "settings": Settings::default()}),
        ] {
            backend.call(command.clone()).unwrap();
            thread::sleep(Duration::from_millis(200));
            let state = backend.call(json!({"op": "state"})).unwrap();
            assert_eq!(state["controller"]["disconnected"], false, "{state}");
            assert!(state["controller"]["error"].is_null(), "{command}: {state}");
        }
        #[cfg(windows)]
        {
            let instance = backend
                .call(json!({"op": "hide", "enabled": true}))
                .unwrap();
            eprintln!("HidHide device instance: {instance}");
        }
        backend.call(json!({"op": "close"})).unwrap();
    }
}
