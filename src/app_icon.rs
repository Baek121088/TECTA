//! Window and taskbar icon, embedded in the executable.
//!
//! winit's icon type is not reachable without a direct `winit` dependency, so
//! the icon is attached with two Win32 calls instead. The PNG is decoded with
//! Bevy's own image support.

use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::prelude::*;

const ICON_PNG: &[u8] = include_bytes!("../assets/icon-256.png");

pub struct AppIconPlugin;

impl Plugin for AppIconPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(windows)]
        app.add_systems(Update, set_window_icon);
    }
}

/// RGBA8 pixels of a square image.
struct Rgba {
    size: u32,
    pixels: Vec<u8>,
}

fn decode() -> Option<Rgba> {
    let image = Image::from_buffer(
        ICON_PNG,
        ImageType::Extension("png"),
        CompressedImageFormats::NONE,
        true,
        ImageSampler::default(),
        RenderAssetUsages::default(),
    )
    .ok()?;
    let (size, height) = (image.width(), image.height());
    let pixels = image.data?;
    (height == size && pixels.len() == (size * size * 4) as usize).then_some(Rgba { size, pixels })
}

/// Alpha-weighted box filter down to `target`, which must divide the source.
fn downscale(source: &Rgba, target: u32) -> Rgba {
    let step = source.size / target;
    let mut pixels = Vec::with_capacity((target * target * 4) as usize);
    for y in 0..target {
        for x in 0..target {
            let mut sum = [0u32; 3];
            let mut alpha = 0u32;
            for dy in 0..step {
                for dx in 0..step {
                    let i = (((y * step + dy) * source.size + x * step + dx) * 4) as usize;
                    let a = u32::from(source.pixels[i + 3]);
                    for (total, &value) in sum.iter_mut().zip(&source.pixels[i..i + 3]) {
                        *total += u32::from(value) * a;
                    }
                    alpha += a;
                }
            }
            for channel in sum {
                pixels.push(channel.checked_div(alpha).unwrap_or(0) as u8);
            }
            pixels.push((alpha / (step * step)) as u8);
        }
    }
    Rgba {
        size: target,
        pixels,
    }
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn FindWindowExW(
            parent: isize,
            after: isize,
            class: *const u16,
            title: *const u16,
        ) -> isize;
        pub fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
        pub fn SendMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
        pub fn CreateIcon(
            instance: *mut c_void,
            width: i32,
            height: i32,
            planes: u8,
            bits_per_pixel: u8,
            and_bits: *const u8,
            xor_bits: *const u8,
        ) -> isize;
    }

    pub const WM_SETICON: u32 = 0x0080;
    pub const ICON_SMALL: usize = 0;
    pub const ICON_BIG: usize = 1;
}

#[cfg(windows)]
fn make_icon(image: &Rgba) -> Option<isize> {
    let size = image.size as usize;
    // 32-bit icons carry their own alpha; the AND mask is all zero.
    let and_mask = vec![0u8; size * size / 8];
    let bgra: Vec<u8> = image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], p[3]])
        .collect();
    // SAFETY: both buffers outlive the call and have the sizes CreateIcon reads
    // for a size x size, 1-plane, 32-bit icon.
    let icon = unsafe {
        win32::CreateIcon(
            std::ptr::null_mut(),
            image.size as i32,
            image.size as i32,
            1,
            32,
            and_mask.as_ptr(),
            bgra.as_ptr(),
        )
    };
    (icon != 0).then_some(icon)
}

/// This process's window with `title`; another running TECTA has the same one.
#[cfg(windows)]
fn own_window(title: &[u16]) -> isize {
    let mut handle = 0;
    loop {
        // SAFETY: `title` is NUL-terminated and outlives the call.
        handle = unsafe { win32::FindWindowExW(0, handle, std::ptr::null(), title.as_ptr()) };
        let mut process = 0;
        // SAFETY: `process` is a valid out pointer for the duration of the call.
        unsafe { win32::GetWindowThreadProcessId(handle, &mut process) };
        if handle == 0 || process == std::process::id() {
            return handle;
        }
    }
}

/// Runs until the primary window exists, then attaches the icon once. It must
/// run on the main thread: the Win32 calls message the window synchronously,
/// which deadlocks when sent from a worker while the event loop waits on it.
#[cfg(windows)]
fn set_window_icon(
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut done: Local<bool>,
    _main_thread: bevy::ecs::system::NonSendMarker,
) {
    if *done {
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    let title: Vec<u16> = window.title.encode_utf16().chain([0]).collect();
    let handle = own_window(&title);
    if handle == 0 {
        return;
    }
    *done = true;
    let Some(big) = decode() else {
        warn!("app icon could not be decoded");
        return;
    };
    let small = downscale(&big, 32);
    for (kind, image) in [(win32::ICON_BIG, &big), (win32::ICON_SMALL, &small)] {
        if let Some(icon) = make_icon(image) {
            // SAFETY: `handle` is our window and `icon` a valid icon handle.
            unsafe { win32::SendMessageW(handle, win32::WM_SETICON, kind, icon) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_icon_decodes_and_downscales() {
        let icon = decode().expect("embedded icon decodes");
        assert_eq!(icon.size, 256);
        let small = downscale(&icon, 32);
        assert_eq!(small.size, 32);
        assert_eq!(small.pixels.len(), 32 * 32 * 4);
    }
}
