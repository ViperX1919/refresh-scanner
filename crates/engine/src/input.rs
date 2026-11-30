//! Reads the keyboard without taking keys away from the game.

use serde::Deserialize;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

const SHIFT: u16 = 0x10;
const CTRL: u16 = 0x11;
const ALT: u16 = 0x12;

/// A key chosen by the user, as a Windows virtual-key code.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Key {
    pub vk: u16,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

fn down(vk: u16) -> bool {
    // The top bit means "held right now".
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

impl Key {
    /// The key is held, whatever else is held with it (for movement keys).
    pub fn is_held(self) -> bool {
        down(self.vk)
    }

    /// The key is held with exactly the chosen modifiers (for hotkeys).
    pub fn is_pressed(self) -> bool {
        down(self.vk)
            && down(CTRL) == self.ctrl
            && down(SHIFT) == self.shift
            && down(ALT) == self.alt
    }
}

/// Process that owns the focused window.
pub fn foreground_pid() -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid
}
