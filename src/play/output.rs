//! The sound card, through WASAPI. Counts in pairs of samples at 48 kHz.

use crate::media::RATE;
use windows::{
    core::Result,
    Win32::{
        Media::{Audio::*, Multimedia::WAVE_FORMAT_IEEE_FLOAT},
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL},
    },
};

pub struct Output {
    client: IAudioClient,
    render: IAudioRenderClient,
    clock: IAudioClock,
    volume: ISimpleAudioVolume,
    ticks: u64,
    size: u32,
    id: String,
}

fn standard() -> Result<(IMMDevice, String)> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = all.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let id = device.GetId()?;
        let name = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0 as _));
        Ok((device, name))
    }
}

impl Output {
    pub fn open() -> Result<Output> {
        let (device, id) = standard()?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: 2,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_500_000, 0, &format, None)?;
            let clock: IAudioClock = client.GetService()?;
            Ok(Output {
                render: client.GetService()?,
                volume: client.GetService()?,
                ticks: clock.GetFrequency()?.max(1),
                size: client.GetBufferSize()?,
                clock,
                client,
                id,
            })
        }
    }

    /// Whether the user has switched to another device.
    pub fn is_outdated(&self) -> bool {
        standard().is_ok_and(|(_, id)| id != self.id)
    }

    pub fn room(&self) -> Result<usize> {
        Ok((self.size - unsafe { self.client.GetCurrentPadding() }?) as usize)
    }

    /// As much as fits. Returns how many pairs that were.
    pub fn write(&self, samples: &[f32]) -> Result<usize> {
        let n = self.room()?.min(samples.len() / 2);
        if n > 0 {
            unsafe {
                let to = self.render.GetBuffer(n as u32)?;
                std::ptr::copy_nonoverlapping(samples.as_ptr(), to as *mut f32, n * 2);
                self.render.ReleaseBuffer(n as u32, 0)?;
            }
        }
        Ok(n)
    }

    /// Pairs that have been heard since the last `clear`.
    pub fn played(&self) -> Result<f64> {
        let mut at = 0;
        unsafe { self.clock.GetPosition(&mut at, None)? };
        Ok(at as f64 / self.ticks as f64 * RATE as f64)
    }

    pub fn start(&self) -> Result<()> {
        unsafe { self.client.Start() }
    }

    pub fn stop(&self) {
        let _ = unsafe { self.client.Stop() };
    }

    pub fn clear(&self) {
        self.stop();
        let _ = unsafe { self.client.Reset() };
    }

    pub fn set_volume(&self, v: f32) {
        let _ = unsafe { self.volume.SetMasterVolume(v.clamp(0.0, 1.0), std::ptr::null()) };
    }
}
