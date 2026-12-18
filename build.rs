//! Adds the icon, and translates the shaders for the graphics chip now, so that it costs no time at the start.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use windows::{
        core::{s, PCSTR},
        Win32::Graphics::Direct3D::Fxc::D3DCompile,
    };
    println!("cargo:rerun-if-changed=src/play/paint.hlsl");
    println!("cargo:rerun-if-changed=icon.ico");
    if std::path::Path::new("icon.ico").exists() {
        winresource::WindowsResource::new().set_icon("icon.ico").compile().expect("the Windows SDK adds the icon");
    }
    let source = std::fs::read("src/play/paint.hlsl").expect("the shaders");
    let to = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("set by cargo"));
    let optimize = 1 << 15;
    for (name, entry, kind) in [("vertex", s!("vertex"), s!("vs_4_0")), ("flat", s!("flat"), s!("ps_4_0")), ("video", s!("video"), s!("ps_4_0"))] {
        let (mut code, mut problem) = (None, None);
        let r = unsafe {
            D3DCompile(source.as_ptr() as _, source.len(), PCSTR::null(), None, None, entry, kind, optimize, 0, &mut code, Some(&mut problem))
        };
        let bytes = |b: &windows::Win32::Graphics::Direct3D::ID3DBlob| unsafe {
            std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec()
        };
        if let Err(e) = r {
            panic!("{name}: {e} {}", problem.map(|p| String::from_utf8_lossy(&bytes(&p)).into_owned()).unwrap_or_default());
        }
        std::fs::write(to.join(format!("{name}.cso")), bytes(&code.expect("no error"))).expect("OUT_DIR is writable");
    }
}
