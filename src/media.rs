//! Reading files: pictures as textures that never leave the graphics chip, sound as 48 kHz stereo. Windows does the
//! decoding, and ffmpeg takes over for files that Windows cannot open.

use crate::{ffmpeg, gpu::Gpu};
use std::path::Path;
use windows::{
    core::{Interface, Result as Win, GUID, HSTRING},
    Win32::{
        Foundation::E_FAIL,
        Graphics::Direct3D11::{ID3D11Texture2D, D3D11_BIND_DECODER, D3D11_BIND_SHADER_RESOURCE},
        Media::MediaFoundation::*,
        System::Com::{CoInitializeEx, StructuredStorage::PROPVARIANT, COINIT_MULTITHREADED},
    },
};

pub const RATE: u32 = 48_000;
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const FILE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;

/// Every thread that reads calls this first. Not the one with the window, which has another kind of COM.
pub fn start() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    start_windows();
}

pub fn start_windows() {
    let _ = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) };
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub width: u32,
    pub height: u32,
    /// Shape of the picture after stretching its pixels.
    pub aspect: f32,
    /// Quarter turns clockwise.
    pub turns: u32,
    pub fps: f64,
    pub ten_bit: bool,
    pub full_range: bool,
    pub colors: Colors,
    pub curve: Curve,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Colors {
    Bt601,
    Bt709,
    Bt2020,
}

/// How bright the numbers are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    Normal,
    Pq,
    Hlg,
}

pub enum Picture {
    /// A layer of a texture. The sample keeps the decoder from using it again.
    Gpu { texture: ID3D11Texture2D, layer: u32, keep: IMFSample },
    /// NV12 or P010 without gaps between the lines.
    Memory(Vec<u8>),
}

pub struct Frame {
    pub time: f64,
    pub length: f64,
    pub look: Look,
    pub picture: Picture,
}
// The device is protected for use from several threads (see gpu.rs), and samples may move between them.
unsafe impl Send for Frame {}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub language: String,
    pub name: String,
}

fn open(path: &Path, gpu: Option<&Gpu>) -> Win<IMFSourceReader> {
    unsafe {
        // As a stream, because an address would give "#" and "%" a meaning.
        let bytes = MFCreateFile(MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_FILEFLAGS_NONE, &HSTRING::from(path))?;
        bytes.cast::<IMFAttributes>()?.SetString(&MF_BYTESTREAM_ORIGIN_NAME, &HSTRING::from(path))?;
        let mut a = None;
        MFCreateAttributes(&mut a, 3)?;
        let a = a.expect("just made");
        if let Some(g) = gpu {
            a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &g.manager)?;
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        }
        MFCreateSourceReaderFromByteStream(&bytes, &a)
    }
}

fn duration(r: &IMFSourceReader) -> f64 {
    let d = unsafe { r.GetPresentationAttribute(FILE, &MF_PD_DURATION) };
    d.ok().and_then(|v| u64::try_from(&v).ok()).map_or(0.0, |t| t as f64 / 1e7)
}

fn seek(r: &IMFSourceReader, to: f64) -> Win<()> {
    unsafe { r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((to.max(0.0) * 1e7) as i64)) }
}

fn text(r: &IMFSourceReader, stream: u32, what: &GUID) -> String {
    unsafe { r.GetPresentationAttribute(stream, what) }.map(|v| v.to_string()).unwrap_or_default()
}

/// The numbers of the streams of one kind.
fn streams(r: &IMFSourceReader, kind: GUID) -> Vec<u32> {
    let mut all = vec![];
    for i in 0.. {
        let Ok(t) = (unsafe { r.GetNativeMediaType(i, 0) }) else { break };
        if unsafe { t.GetMajorType() } == Ok(kind) {
            all.push(i);
        }
    }
    all
}

struct Sample {
    time: f64,
    sample: Option<IMFSample>,
    changed: bool,
    end: bool,
}

fn read(r: &IMFSourceReader, stream: u32) -> Win<Sample> {
    let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
    unsafe { r.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))? };
    let has = |f: MF_SOURCE_READER_FLAG| flags & f.0 as u32 != 0;
    if has(MF_SOURCE_READERF_ERROR) {
        return Err(E_FAIL.into());
    }
    Ok(Sample { time: time as f64 / 1e7, sample, changed: has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED), end: has(MF_SOURCE_READERF_ENDOFSTREAM) })
}

fn look(r: &IMFSourceReader) -> Win<Look> {
    unsafe {
        let t = r.GetCurrentMediaType(VIDEO)?;
        let pair = |k: &GUID| t.GetUINT64(k).ok().map(|v| ((v >> 32) as u32, v as u32)).filter(|p| p.0 > 0 && p.1 > 0);
        let number = |k: &GUID| t.GetUINT32(k).unwrap_or(0) as i32;
        let (mut width, mut height) = pair(&MF_MT_FRAME_SIZE).ok_or(E_FAIL)?;
        // Decoders round up to whole blocks. This says what to show.
        let mut area = MFVideoArea::default();
        let bytes = std::slice::from_raw_parts_mut(&mut area as *mut _ as *mut u8, size_of::<MFVideoArea>());
        if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() && area.Area.cx > 0 && area.Area.cy > 0 {
            (width, height) = (width.min(area.Area.cx as u32), height.min(area.Area.cy as u32));
        }
        let (px, py) = pair(&MF_MT_PIXEL_ASPECT_RATIO).unwrap_or((1, 1));
        let (n, d) = pair(&MF_MT_FRAME_RATE).unwrap_or((30, 1));
        let turns = r.GetNativeMediaType(VIDEO, 0).and_then(|t| t.GetUINT32(&MF_MT_VIDEO_ROTATION)).unwrap_or(0) / 90 % 4;
        Ok(Look {
            width,
            height,
            aspect: width as f32 * px as f32 / (height as f32 * py as f32),
            turns,
            fps: n as f64 / d as f64,
            ten_bit: t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_P010,
            full_range: number(&MF_MT_VIDEO_NOMINAL_RANGE) == MFNominalRange_0_255.0,
            colors: match MFVideoTransferMatrix(number(&MF_MT_YUV_MATRIX)) {
                MFVideoTransferMatrix_BT601 => Colors::Bt601,
                MFVideoTransferMatrix_BT2020_10 | MFVideoTransferMatrix_BT2020_12 => Colors::Bt2020,
                MFVideoTransferMatrix_BT709 => Colors::Bt709,
                // Some files only say which red, green and blue they mean.
                _ if number(&MF_MT_VIDEO_PRIMARIES) == MFVideoPrimaries_BT2020.0 => Colors::Bt2020,
                _ if height < 720 => Colors::Bt601,
                _ => Colors::Bt709,
            },
            curve: match MFVideoTransferFunction(number(&MF_MT_TRANSFER_FUNCTION)) {
                MFVideoTransFunc_2084 => Curve::Pq,
                MFVideoTransFunc_HLG => Curve::Hlg,
                _ => Curve::Normal,
            },
        })
    }
}

enum Pictures {
    Windows(IMFSourceReader),
    Ffmpeg(ffmpeg::Pictures),
}

pub struct Video {
    from: Pictures,
    pub look: Look,
    pub duration: f64,
    /// Frames before this one are only decoded, not shown.
    wanted: f64,
    /// MP4 files with B-frames start a few frames late, and say so in a place that Windows does not look at.
    late: Option<f64>,
    /// The first picture that can be had after a seek will do, until the next seek.
    pub rough: bool,
}
unsafe impl Send for Video {}

/// Asks the decoder for textures that can be drawn as they are, without a copy.
fn let_shader_read(r: &IMFSourceReader) -> Win<()> {
    unsafe {
        let mut t = None;
        r.cast::<IMFSourceReaderEx>()?.GetTransformForStream(VIDEO, 0, None, &mut t)?;
        let bind = (D3D11_BIND_DECODER.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
        t.ok_or(E_FAIL)?.GetOutputStreamAttributes(0)?.SetUINT32(&MF_SA_D3D11_BINDFLAGS, bind)
    }
}

fn gives_ten_bits(r: &IMFSourceReader) -> bool {
    let decoder = || unsafe {
        let mut t = None;
        r.cast::<IMFSourceReaderEx>()?.GetTransformForStream(VIDEO, 0, None, &mut t)?;
        t.ok_or(E_FAIL)?.GetOutputAvailableType(0, 0)?.GetGUID(&MF_MT_SUBTYPE)
    };
    decoder() == Ok(MFVideoFormat_P010)
}

impl Video {
    /// `None` if there is no picture in the file.
    pub fn open(path: &Path, gpu: &Gpu) -> Result<Option<Video>, String> {
        match Self::with_windows(path, gpu) {
            Ok(v) => Ok(v),
            Err(e) => {
                let Some(p) = ffmpeg::Pictures::open(path)? else { return Ok(None) };
                crate::note(|| format!("ffmpeg reads the picture, Windows said: {e}"));
                Ok(Some(Video { look: p.look, duration: p.duration, from: Pictures::Ffmpeg(p), wanted: 0.0, late: None, rough: false }))
            }
        }
    }

    fn with_windows(path: &Path, gpu: &Gpu) -> Win<Option<Video>> {
        let r = open(path, Some(gpu))?;
        if streams(&r, MFMediaType_Video).is_empty() {
            return Ok(None);
        }
        unsafe {
            r.SetStreamSelection(ALL, false)?;
            r.SetStreamSelection(VIDEO, true)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            let eight = r.SetCurrentMediaType(VIDEO, None, &t);
            let _ = let_shader_read(&r);
            // Ten bits can be had as eight, but that conversion is far too slow for 4K.
            if eight.is_err() || gives_ten_bits(&r) {
                t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_P010)?;
                r.SetCurrentMediaType(VIDEO, None, &t).or(eight)?;
            }
        }
        Ok(Some(Video { look: look(&r)?, duration: duration(&r), from: Pictures::Windows(r), wanted: 0.0, late: None, rough: false }))
    }

    /// After this, `next` gives the frame that is on screen at `to`.
    pub fn seek(&mut self, to: f64) -> Result<(), String> {
        (self.wanted, self.rough) = (to, false);
        match &mut self.from {
            Pictures::Windows(r) => seek(r, to + self.late.unwrap_or(0.0)).map_err(|e| e.message()),
            Pictures::Ffmpeg(p) => p.seek(to),
        }
    }

    /// `None` at the end, or when `stop` says that this is not wanted any more.
    pub fn next(&mut self, stop: impl Fn() -> bool) -> Result<Option<Frame>, String> {
        let r = match &mut self.from {
            Pictures::Ffmpeg(p) => return Ok(p.next()),
            Pictures::Windows(r) => r,
        };
        loop {
            if stop() {
                return Ok(None);
            }
            let s = read(r, VIDEO).map_err(|e| e.message())?;
            if s.changed {
                self.look = look(r).map_err(|e| e.message())?;
            }
            let Some(sample) = s.sample else {
                if s.end {
                    return Ok(None);
                }
                continue;
            };
            // The first one of all is the one at the start of the file.
            let late = *self.late.get_or_insert(if s.time < 0.2 { s.time } else { 0.0 });
            let time = s.time - late;
            let length = unsafe { sample.GetSampleDuration() }.map_or(1.0 / self.look.fps, |d| d as f64 / 1e7);
            // Half a millisecond for rounding.
            if time + length <= self.wanted + 0.0005 && !self.rough {
                continue;
            }
            let picture = picture(sample, &self.look).map_err(|e| e.message())?;
            return Ok(Some(Frame { time, length, look: self.look, picture }));
        }
    }
}

fn picture(sample: IMFSample, look: &Look) -> Win<Picture> {
    unsafe {
        let b = sample.GetBufferByIndex(0)?;
        if let Ok(d) = b.cast::<IMFDXGIBuffer>() {
            let mut t: Option<ID3D11Texture2D> = None;
            d.GetResource(&ID3D11Texture2D::IID, &mut t as *mut _ as _)?;
            if let Some(texture) = t {
                return Ok(Picture::Gpu { texture, layer: d.GetSubresourceIndex()?, keep: sample });
            }
        }
        // Decoded by the processor, for what the chip does not know.
        let b: IMF2DBuffer2 = b.cast()?;
        let (mut line, mut pitch, mut start, mut size) = (std::ptr::null_mut(), 0, std::ptr::null_mut(), 0);
        b.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut line, &mut pitch, &mut start, &mut size)?;
        let wide = (look.width as usize).next_multiple_of(2) * if look.ten_bit { 2 } else { 1 };
        let pitch = pitch as usize;
        // The colours start after the last line, which may be one that is not shown.
        let lines = size as usize / pitch * 2 / 3;
        let high = (look.height as usize).next_multiple_of(2).min(lines);
        let mut out = Vec::with_capacity(wide * high * 3 / 2);
        for y in (0..high).chain(lines..lines + high / 2) {
            out.extend_from_slice(std::slice::from_raw_parts(line.add(y * pitch), wide));
        }
        b.Unlock2D()?;
        Ok(Picture::Memory(out))
    }
}

/// Sound as pairs of left and right.
pub struct Pcm {
    pub time: f64,
    pub samples: Vec<f32>,
}

enum Sounds {
    Windows(IMFSourceReader, u32),
    Ffmpeg(ffmpeg::Sounds),
}

pub struct Audio {
    from: Sounds,
    pub tracks: Vec<Track>,
    pub duration: f64,
    wanted: f64,
}
unsafe impl Send for Audio {}

impl Audio {
    /// `None` if there is no sound in the file.
    pub fn open(path: &Path, track: usize) -> Result<Option<Audio>, String> {
        match Self::with_windows(path, track) {
            Ok(a) => Ok(a),
            Err(e) => {
                let Some(s) = ffmpeg::Sounds::open(path, track)? else { return Ok(None) };
                crate::note(|| format!("ffmpeg reads the sound, Windows said: {e}"));
                Ok(Some(Audio { tracks: s.tracks.clone(), duration: s.duration, from: Sounds::Ffmpeg(s), wanted: 0.0 }))
            }
        }
    }

    fn with_windows(path: &Path, track: usize) -> Win<Option<Audio>> {
        let r = open(path, None)?;
        let mut all = streams(&r, MFMediaType_Audio);
        // The one the file wants to be played first.
        all.sort_by_key(|s| unsafe { !r.GetStreamSelection(*s).is_ok_and(|b| b.as_bool()) });
        let Some(&stream) = all.get(track).or(all.first()) else { return Ok(None) };
        unsafe {
            r.SetStreamSelection(ALL, false)?;
            r.SetStreamSelection(stream, true)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 32)?;
            t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 8)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 8)?;
            r.SetCurrentMediaType(stream, None, &t)?;
            let got = r.GetCurrentMediaType(stream)?;
            if got.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)? != RATE || got.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? != 2 {
                return Err(MF_E_INVALIDMEDIATYPE.into());
            }
        }
        let tracks = all.iter().map(|s| Track { language: text(&r, *s, &MF_SD_LANGUAGE), name: text(&r, *s, &MF_SD_STREAM_NAME) }).collect();
        Ok(Some(Audio { tracks, duration: duration(&r), from: Sounds::Windows(r, stream), wanted: 0.0 }))
    }

    pub fn seek(&mut self, to: f64) -> Result<(), String> {
        self.wanted = to;
        match &mut self.from {
            Sounds::Windows(r, _) => seek(r, to).map_err(|e| e.message()),
            Sounds::Ffmpeg(p) => p.seek(to),
        }
    }

    pub fn next(&mut self) -> Result<Option<Pcm>, String> {
        let (r, stream) = match &mut self.from {
            Sounds::Ffmpeg(p) => return Ok(p.next()),
            Sounds::Windows(r, s) => (r, *s),
        };
        loop {
            let s = read(r, stream).map_err(|e| e.message())?;
            let Some(sample) = s.sample else {
                if s.end {
                    return Ok(None);
                }
                continue;
            };
            let mut samples = floats(&sample).map_err(|e| e.message())?;
            let mut time = s.time;
            // Cut to the sample, so that sound and picture start together after a seek.
            if time < self.wanted {
                let skip = ((self.wanted - time) * RATE as f64).round() as usize * 2;
                if skip >= samples.len() {
                    continue;
                }
                samples.drain(..skip);
                time = self.wanted;
            }
            return Ok(Some(Pcm { time, samples }));
        }
    }
}

fn floats(s: &IMFSample) -> Win<Vec<f32>> {
    unsafe {
        let b = s.ConvertToContiguousBuffer()?;
        let (mut p, mut n) = (std::ptr::null_mut(), 0);
        b.Lock(&mut p, None, Some(&mut n))?;
        let v = std::slice::from_raw_parts(p as *const f32, n as usize / 4).to_vec();
        b.Unlock()?;
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::{Painter, MAIN};
    use std::process::Command;

    /// A phone held upright writes a lying picture and how to turn it. What comes out has to look as ffmpeg shows it.
    #[test]
    fn turned_videos_stand_the_right_way_up() {
        start();
        let d = std::env::temp_dir().join("swoop-player-turned");
        std::fs::create_dir_all(&d).unwrap();
        let ffmpeg = |args: &[&str]| assert!(Command::new(ffmpeg::find().unwrap()).current_dir(&d).args(["-y", "-v", "error"]).args(args).status().unwrap().success());
        // Red on the left, blue on the right.
        ffmpeg(&["-f", "lavfi", "-i", "color=red:s=320x360:d=1,pad=640:360:0:0:blue", "-pix_fmt", "yuv420p", "lying.mp4"]);
        let gpu = Gpu::new().unwrap();
        for degrees in ["90", "180", "270"] {
            let turned = format!("{degrees}.mp4");
            ffmpeg(&["-display_rotation", degrees, "-i", "lying.mp4", "-c", "copy", &turned]);
            ffmpeg(&["-i", &turned, "-frames:v", "1", "right.png"]);
            let mut v = Video::open(&d.join(&turned), &gpu).unwrap().unwrap();
            let f = v.next(|| false).unwrap().unwrap();
            let mut p = Painter::without_window(&gpu).unwrap();
            p.set_picture(MAIN, &f).unwrap();
            let ours = p.still(MAIN, u32::MAX).unwrap().unwrap();
            let right = image::open(d.join("right.png")).unwrap().into_rgba8();
            assert_eq!(ours.dimensions(), right.dimensions(), "{degrees}");
            for (x, y) in [(20, 20), (right.width() - 20, right.height() - 20)] {
                let (a, b) = (ours.get_pixel(x, y), right.get_pixel(x, y));
                assert!((0..3).all(|i| a[i].abs_diff(b[i]) < 30), "{degrees} at {x} {y}: {a:?}, ffmpeg {b:?}");
            }
        }
    }
}
