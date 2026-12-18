//! Appends lines to `%LOCALAPPDATA%\VivaPinataHD\vphd.log`, each prefixed with the system tick
//! count in milliseconds, when the `log` setting is on; test mode always turns it on. Every line is
//! kept: the file is never trimmed or rotated. A line that cannot be written goes to the debugger
//! output instead.

use std::io::Write;
use windows::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::core::PCWSTR;

#[cfg(not(test))]
fn path() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(std::path::Path::new(&base).join("VivaPinataHD").join("vphd.log"))
}

/// Test builds write to a log in the temp folder, so the game's log holds only the game's lines.
#[cfg(test)]
fn path() -> Option<std::path::PathBuf> {
    Some(std::env::temp_dir().join("vphd-d3d9-tests").join("vphd.log"))
}

fn to_debugger(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe { OutputDebugStringW(PCWSTR(wide.as_ptr())) };
}

/// The system tick count in milliseconds, as each log line is stamped.
pub fn tick() -> u64 {
    unsafe { GetTickCount64() }
}

/// Writes one line to the log when the `log` setting is on.
pub fn line(text: &str) {
    if !crate::config::get().log {
        return;
    }
    let stamped = format!("[{:>10}] {text}\n", tick());
    let Some(p) = path() else {
        to_debugger(&format!("vphd: LOCALAPPDATA unset; {stamped}"));
        return;
    };
    let written = p
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(&p))
        .and_then(|mut f| f.write_all(stamped.as_bytes()));
    if let Err(e) = written {
        to_debugger(&format!("vphd: log write to {} failed ({e}); {stamped}", p.display()));
    }
}
