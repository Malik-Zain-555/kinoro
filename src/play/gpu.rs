//! The graphics chip, shared by the decoder and the window.

use windows::{
    core::{Interface, Result},
    Win32::{
        Foundation::HMODULE,
        Graphics::{Direct3D::*, Direct3D10::ID3D10Multithread, Direct3D11::*},
        Media::MediaFoundation::{IMFDXGIDeviceManager, MFCreateDXGIDeviceManager},
    },
};

#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub manager: IMFDXGIDeviceManager,
}
// Protected below.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

impl Gpu {
    pub fn new() -> Result<Gpu> {
        // Without a usable chip, Windows draws with the processor.
        Self::with(D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
            .or_else(|_| Self::with(D3D_DRIVER_TYPE_HARDWARE, Default::default()))
            .or_else(|_| Self::with(D3D_DRIVER_TYPE_WARP, Default::default()))
    }

    fn with(kind: D3D_DRIVER_TYPE, more: D3D11_CREATE_DEVICE_FLAG) -> Result<Gpu> {
        unsafe {
            let (mut device, mut context) = (None, None);
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | more;
            D3D11CreateDevice(None, kind, HMODULE::default(), flags, Some(&levels), D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))?;
            let (device, context): (ID3D11Device, ID3D11DeviceContext) = (device.expect("made"), context.expect("made"));
            let _ = device.cast::<ID3D10Multithread>()?.SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager = manager.expect("made");
            manager.ResetDevice(&device, token)?;
            Ok(Gpu { device, context, manager })
        }
    }
}
