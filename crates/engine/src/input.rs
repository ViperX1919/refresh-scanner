//! Reads the keyboard without taking keys away from the game, and presses keys
//! for the "walk for me" option.

use serde::Deserialize;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE,
    KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_MOVE, MOUSEINPUT,
};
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

/// The key with this virtual-key code is held right now.
pub fn is_down(vk: u16) -> bool {
    // The top bit means "held right now".
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

impl Key {
    /// The key is held, whatever else is held with it (for movement keys).
    pub fn is_held(self) -> bool {
        is_down(self.vk)
    }

    /// The key is held with exactly the chosen modifiers (for hotkeys).
    pub fn is_pressed(self) -> bool {
        is_down(self.vk)
            && is_down(CTRL) == self.ctrl
            && is_down(SHIFT) == self.shift
            && is_down(ALT) == self.alt
    }
}

/// Games read the physical key (scan code), so send that rather than the
/// virtual-key code.
fn send(vk: u16, release: bool) {
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut flags = KEYEVENTF_SCANCODE;
    // Page keys, Home, End, arrows, Insert and Delete are "extended" keys.
    if (0x21..=0x2e).contains(&vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if release {
        flags |= KEYEVENTF_KEYUP;
    }
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
}

/// A key held down by this app. Dropping it always lets go.
pub struct Press(u16);

impl Press {
    pub fn new(key: Key) -> Self {
        send(key.vk, false);
        Self(key.vk)
    }
}

impl Drop for Press {
    fn drop(&mut self) {
        send(self.0, true);
    }
}

/// Moves the mouse as a hand would; right and down are positive.
pub fn move_mouse(dx: i32, dy: i32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
}

/// Process that owns the focused window.
pub fn foreground_pid() -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid
}
