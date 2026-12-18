//! Capture audio WASAPI (son du PC en loopback, ou micro) envoyée en PCM brut
//! (float 32 bits, 48 kHz, stéréo) dans un named pipe lu par ffmpeg.
//!
//! WASAPI en loopback n'envoie rien quand le PC est silencieux : on comble alors
//! avec du silence pour que le flux reste continu et synchronisé avec la vidéo.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::Storage::FileSystem::{WriteFile, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_OUTBOUND};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};

pub const RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
const BYTES_PER_FRAME: usize = 8; // 2 canaux * 4 octets

#[derive(Clone, Copy, Debug)]
pub enum Source {
    /// Ce qui sort des haut-parleurs (le jeu, Discord...).
    System,
    /// Le micro par défaut.
    Mic,
}

/// Handle Windows transportable entre threads.
#[derive(Clone, Copy)]
struct SendHandle(isize);
unsafe impl Send for SendHandle {}
impl SendHandle {
    fn get(self) -> HANDLE {
        HANDLE(self.0 as *mut _)
    }
}

/// Crée le named pipe `\\.\pipe\<name>` et lance le thread qui y écrit l'audio
/// dès que ffmpeg s'y connecte. Retourne le chemin du pipe à donner à ffmpeg.
pub fn spawn(source: Source, name: &str, stop: Arc<AtomicBool>) -> anyhow::Result<String> {
    let path = format!(r"\\.\pipe\{name}");
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(PIPE_ACCESS_OUTBOUND.0),
            PIPE_TYPE_BYTE | PIPE_WAIT,
            1,
            1 << 20,
            0,
            0,
            None,
        )
    };
    if handle.is_invalid() {
        anyhow::bail!("impossible de créer le pipe {path}");
    }
    let h = SendHandle(handle.0 as isize);
    std::thread::Builder::new()
        .name(format!("audio-{source:?}"))
        .spawn(move || {
            let pipe = h.get();
            // Attend que ffmpeg ouvre le pipe.
            unsafe {
                let _ = ConnectNamedPipe(pipe, None);
            }
            if let Err(e) = capture_loop(source, pipe, &stop) {
                log::warn!("audio {source:?} : {e:#}, on envoie du silence à la place");
                silence_loop(pipe, &stop);
            }
            unsafe {
                let _ = CloseHandle(pipe);
            }
        })?;
    Ok(path)
}

fn write_all(pipe: HANDLE, bytes: &[u8]) -> bool {
    unsafe { WriteFile(pipe, Some(bytes), None, None).is_ok() }
}

/// Utilisé si le périphérique audio est absent : garde le flux vivant.
fn silence_loop(pipe: HANDLE, stop: &AtomicBool) {
    let start = Instant::now();
    let mut written: u64 = 0;
    let chunk = vec![0u8; (RATE as usize / 100) * BYTES_PER_FRAME];
    while !stop.load(Ordering::Relaxed) {
        let expected = (start.elapsed().as_secs_f64() * RATE as f64) as u64;
        while written + (RATE as u64 / 100) <= expected {
            if !write_all(pipe, &chunk) {
                return;
            }
            written += RATE as u64 / 100;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn capture_loop(source: Source, pipe: HANDLE, stop: &AtomicBool) -> anyhow::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let (flow, mut flags) = match source {
            Source::System => (eRender, AUDCLNT_STREAMFLAGS_LOOPBACK),
            Source::Mic => (eCapture, 0),
        };
        flags |= AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let device = enumerator.GetDefaultAudioEndpoint(flow, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;

        // Format demandé : float 32 bits, 48 kHz, stéréo (Windows convertit si besoin).
        let mut fmt = WAVEFORMATEXTENSIBLE::default();
        fmt.Format.wFormatTag = WAVE_FORMAT_EXTENSIBLE as u16;
        fmt.Format.nChannels = CHANNELS;
        fmt.Format.nSamplesPerSec = RATE;
        fmt.Format.wBitsPerSample = 32;
        fmt.Format.nBlockAlign = BYTES_PER_FRAME as u16;
        fmt.Format.nAvgBytesPerSec = RATE * BYTES_PER_FRAME as u32;
        fmt.Format.cbSize = 22;
        fmt.Samples.wValidBitsPerSample = 32;
        fmt.dwChannelMask = 0x3; // avant gauche + avant droit
        fmt.SubFormat = KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;

        // Buffer de 200 ms (unités de 100 ns).
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            2_000_000,
            0,
            &fmt as *const _ as *const WAVEFORMATEX,
            None,
        )?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        log::info!("audio {source:?} démarré");

        let start = Instant::now();
        let mut written: u64 = 0;
        let mut zeros: Vec<u8> = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
            loop {
                let next = capture.GetNextPacketSize()?;
                if next == 0 {
                    break;
                }
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames: u32 = 0;
                let mut bflags: u32 = 0;
                capture.GetBuffer(&mut data, &mut frames, &mut bflags, None, None)?;
                let len = frames as usize * BYTES_PER_FRAME;
                let ok = if bflags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                    zeros.resize(len, 0);
                    write_all(pipe, &zeros)
                } else {
                    write_all(pipe, std::slice::from_raw_parts(data, len))
                };
                capture.ReleaseBuffer(frames)?;
                if !ok {
                    let _ = client.Stop();
                    return Ok(()); // ffmpeg a fermé le pipe
                }
                written += frames as u64;
            }
            // Comble les trous (loopback silencieux) au-delà de 50 ms de retard.
            let expected = (start.elapsed().as_secs_f64() * RATE as f64) as u64;
            if expected > written + (RATE as u64 / 20) {
                let missing = (expected - written - RATE as u64 / 100) as usize;
                zeros.resize(missing * BYTES_PER_FRAME, 0);
                if !write_all(pipe, &zeros) {
                    break;
                }
                written += missing as u64;
            }
        }
        let _ = client.Stop();
    }
    Ok(())
}
