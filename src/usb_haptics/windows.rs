// SPDX-License-Identifier: GPL-3.0-only
use super::{FRAMES, PCM_RATE};
use ::windows::core::{GUID, PCWSTR, PWSTR};
use ::windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_Interface_PropertyW, CM_Locate_DevNodeW,
    CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
};
use ::windows::Win32::Devices::Properties::{
    DEVPKEY_Device_ContainerId, DEVPKEY_Device_InstanceId, DEVPROP_TYPE_GUID, DEVPROP_TYPE_STRING,
};
use ::windows::Win32::Foundation::PROPERTYKEY;
use ::windows::Win32::Media::Audio::{
    eRender, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
};
use ::windows::Win32::Media::KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM;
use ::windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
use ::windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED, STGM_READ,
};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub struct Endpoint {
    render: IAudioRenderClient,
    client: IAudioClient,
    capacity: u32,
    _apartment: Apartment,
}

impl Endpoint {
    pub fn open(path: &str) -> Result<Self, String> {
        unsafe { Self::open_wasapi(path) }
    }

    unsafe fn open_wasapi(path: &str) -> Result<Self, String> {
        let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let container = usb_container(&path).ok_or("DualSense USB device container unavailable")?;
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let apartment = Apartment;
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let outputs = devices
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|e| e.to_string())?;
        let mut failure = "DualSense USB audio endpoint unavailable".to_string();
        for index in 0..outputs.GetCount().map_err(|e| e.to_string())? {
            let Ok(device) = outputs.Item(index) else {
                continue;
            };
            if endpoint_container(&device) != Some(container) {
                continue;
            }
            match open_quad(&device) {
                Ok((client, render, capacity)) => {
                    return Ok(Self {
                        render,
                        client,
                        capacity,
                        _apartment: apartment,
                    })
                }
                Err(error) => failure = error,
            }
        }
        Err(failure)
    }

    pub fn push(&mut self, block: &[i16; FRAMES * 4]) -> Result<(), String> {
        unsafe {
            let padding = self.client.GetCurrentPadding().map_err(|e| e.to_string())?;
            if self.capacity.saturating_sub(padding) < FRAMES as u32 {
                return Ok(());
            }
            let buffer = self
                .render
                .GetBuffer(FRAMES as u32)
                .map_err(|e| e.to_string())?;
            std::ptr::copy_nonoverlapping(block.as_ptr().cast::<u8>(), buffer, size_of_val(block));
            self.render
                .ReleaseBuffer(FRAMES as u32, 0)
                .map_err(|e| e.to_string())
        }
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

unsafe fn usb_container(path: &[u16]) -> Option<GUID> {
    let mut instance = [0u16; 512];
    let mut size = size_of_val(&instance) as u32;
    let mut kind = Default::default();
    let result = CM_Get_Device_Interface_PropertyW(
        PCWSTR(path.as_ptr()),
        &DEVPKEY_Device_InstanceId,
        &mut kind,
        Some(instance.as_mut_ptr().cast()),
        &mut size,
        0,
    );
    if result != CR_SUCCESS || kind != DEVPROP_TYPE_STRING {
        return None;
    }
    let mut node = 0;
    if CM_Locate_DevNodeW(
        &mut node,
        PWSTR(instance.as_mut_ptr()),
        CM_LOCATE_DEVNODE_NORMAL,
    ) != CR_SUCCESS
    {
        return None;
    }
    let mut guid = GUID::zeroed();
    size = size_of::<GUID>() as u32;
    let result = CM_Get_DevNode_PropertyW(
        node,
        &DEVPKEY_Device_ContainerId,
        &mut kind,
        Some((&mut guid as *mut GUID).cast()),
        &mut size,
        0,
    );
    (result == CR_SUCCESS && kind == DEVPROP_TYPE_GUID && guid != GUID::zeroed()).then_some(guid)
}

unsafe fn endpoint_container(device: &IMMDevice) -> Option<GUID> {
    let properties = device.OpenPropertyStore(STGM_READ).ok()?;
    // PKEY_Device_ContainerId and DEVPKEY_Device_ContainerId share the same key.
    let key = PROPERTYKEY {
        fmtid: DEVPKEY_Device_ContainerId.fmtid,
        pid: DEVPKEY_Device_ContainerId.pid,
    };
    let value = properties.GetValue(&key).ok()?;
    let guid = PropVariantToGUID(&value).ok();
    let mut value = value;
    let _ = ::windows::Win32::System::Com::StructuredStorage::PropVariantClear(&mut value);
    guid
}

unsafe fn open_quad(device: &IMMDevice) -> Result<(IAudioClient, IAudioRenderClient, u32), String> {
    let client: IAudioClient = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| e.to_string())?;
    let mix = client.GetMixFormat().map_err(|e| e.to_string())?;
    let quad = (*mix).nChannels == 4
        && (*mix).wFormatTag == 0xfffe
        && (*mix).cbSize >= 22
        && (*mix.cast::<WAVEFORMATEXTENSIBLE>()).dwChannelMask == 0x33;
    CoTaskMemFree(Some(mix.cast()));
    if !quad {
        return Err("Configure the DualSense USB speaker endpoint as Quadraphonic".into());
    }
    let format = WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: 0xfffe,
            nChannels: 4,
            nSamplesPerSec: PCM_RATE,
            nAvgBytesPerSec: PCM_RATE * 8,
            nBlockAlign: 8,
            wBitsPerSample: 16,
            cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: 16,
        },
        dwChannelMask: 0x33,
        SubFormat: KSDATAFORMAT_SUBTYPE_PCM,
    };
    client
        .Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            330_000,
            0,
            std::ptr::addr_of!(format.Format),
            None,
        )
        .map_err(|e| e.to_string())?;
    let capacity = client.GetBufferSize().map_err(|e| e.to_string())?;
    if capacity < FRAMES as u32 {
        return Err("DualSense USB audio buffer is too small".into());
    }
    let render: IAudioRenderClient = client.GetService().map_err(|e| e.to_string())?;
    render.GetBuffer(FRAMES as u32).map_err(|e| e.to_string())?;
    render
        .ReleaseBuffer(FRAMES as u32, 2)
        .map_err(|e| e.to_string())?;
    client.Start().map_err(|e| e.to_string())?;
    Ok((client, render, capacity))
}
