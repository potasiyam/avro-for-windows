//! Global mode-switch hotkey: a worker thread calls `RegisterHotKey` with
//! `hwnd = NULL` and pumps its own message queue; WM_HOTKEY toggles the
//! system input via [`crate::switch::toggle`], reported over a status
//! channel. Re-registerable live via [`Hotkey::set`]. (A system hotkey,
//! not a TSF preserved key.)

use std::sync::mpsc::{self, Receiver, Sender};

use windows::Win32::UI::{
    Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS},
    WindowsAndMessaging::{PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY, WM_QUIT},
};

/// Hotkey id for register/unregister (arbitrary, non-zero; wParam of WM_HOTKEY).
const HOTKEY_ID: i32 = 0x3001;
/// Worker loop idle time between queue pumps (keeps the command channel fresh).
const POLL_MS: std::time::Duration = std::time::Duration::from_millis(25);

/// One toggle per physical press: `RegisterHotKey` delivers `WM_HOTKEY` on
/// every auto-repeat while held, and a time debounce either slows holds or
/// swallows fast taps — so gate on KEY STATE instead (stay disarmed until
/// physical release, via `GetAsyncKeyState`).
fn rearm_step(armed: bool, key_down: bool) -> bool {
    armed || !key_down
}

/// Is the key currently physically down (high bit of `GetAsyncKeyState`)?
fn key_down(vk: u32) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: pointerless Win32 thread/state query; nothing to violate.
    unsafe { (GetAsyncKeyState(vk as i32) as u16) & 0x8000 != 0 }
}

/// Commands sent from the GUI thread to the hotkey thread.
#[derive(Clone, Copy)]
pub enum HotkeyCmd {
    /// Register (or re-register) the hotkey `(vk, modifier_mask)`.
    Set(u32, u32),
    /// Unregister and exit the loop (app shutdown).
    Quit,
}

/// Events the hotkey worker publishes to the GUI, so the settings window can
/// distinguish a healthy hotkey from a failed registration (e.g. F12 already
/// owned by another app) and surface the failure loudly instead of silently.
#[derive(Clone, Debug)]
pub enum HotkeyStatus {
    /// The combo `(vk, mods)` is now registered and the worker is live.
    Registered(u32, u32),
    /// `RegisterHotKey` failed; `e` is the Win32 error (typically
    /// `ERROR_HOTKEY_ALREADY_REGISTERED`). The GUI should make this visible.
    RegistrationFailed(String),
    /// A hotkey press toggled the input; `s` describes the new input.
    Switched(String),
}

/// A live global hotkey. Dropping it asks the worker to unregister and exit;
/// the OS also releases the hotkey when the process ends.
pub struct Hotkey {
    cmd: Sender<HotkeyCmd>,
}

impl Hotkey {
    /// Spawn the hotkey thread, register `(vk, mods)`, and start the queue
    /// pump. `status` receives [`HotkeyStatus`] messages. Returns `None` if the
    /// thread cannot be spawned (not a hotkey failure — registration errors
    /// are reported over `status` instead).
    pub fn spawn(vk: u32, mods: u32, status: Sender<HotkeyStatus>) -> Option<Self> {
        let (cmd, rx) = mpsc::channel::<HotkeyCmd>();
        let _handle = std::thread::Builder::new()
            .name("avro-hotkey".into())
            .spawn(move || worker(vk, mods, rx, status))
            .ok()?;
        Some(Hotkey { cmd })
    }

    /// Re-register the hotkey `(vk, mods)`. Applied on the worker's next tick.
    pub fn set(&self, vk: u32, mods: u32) {
        let _ = self.cmd.send(HotkeyCmd::Set(vk, mods));
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        let _ = self.cmd.send(HotkeyCmd::Quit);
    }
}

/// Parse the persisted `ModeSwitchVk` (hex, e.g. "0x7B" for F12) into a VK
/// code. Returns `None` for anything that is not a valid key code.
pub fn parse_vk(s: &str) -> Option<u32> {
    let t = s.trim();
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    u32::from_str_radix(t, 16)
        .ok()
        .filter(|v| (1..=255).contains(v))
}

/// Parse the persisted `ModeSwitchMods` (decimal, TF_MOD_* mask) into the
/// modifier bits `RegisterHotKey` accepts (same bit values).
pub fn parse_mods(s: &str) -> Option<u32> {
    let v = s.trim().parse::<u32>().ok()?;
    // Only allow the modifier bits we map (Alt/Ctrl/Shift/Win); mask anything
    // else so a bogus value can never create an unregisterable hotkey.
    Some(v & 0xF)
}

/// `RegisterHotKey` takes `MOD_*` masks; `ModeSwitchMods` persists a
/// `TF_MOD_*` mask (ALT=1, CONTROL=2, SHIFT=4, WIN=8) which shares the same
/// bit values, so the stored mask passes straight through.
fn do_register(vk: u32, mods: u32) -> Result<(), windows::core::Error> {
    unsafe { RegisterHotKey(None, HOTKEY_ID, HOT_KEY_MODIFIERS(mods), vk) }
}

fn do_unregister() {
    unsafe {
        let _ = UnregisterHotKey(None, HOTKEY_ID);
    }
}

/// The worker body: registers the initial hotkey, then cycles: drain command
/// channel, pump the thread's message queue (WM_HOTKEY fires the switch, WM_QUIT
/// exits), short sleep.
fn worker(vk: u32, mods: u32, rx: Receiver<HotkeyCmd>, status: Sender<HotkeyStatus>) {
    let mut current: Option<(u32, u32)> = None;
    let apply =
        |nvk: u32, nm: u32, current: &mut Option<(u32, u32)>, status: &Sender<HotkeyStatus>| {
            do_unregister();
            match do_register(nvk, nm) {
                Ok(()) => {
                    *current = Some((nvk, nm));
                    let _ = status.send(HotkeyStatus::Registered(nvk, nm));
                }
                Err(e) => {
                    *current = None;
                    let _ = status.send(HotkeyStatus::RegistrationFailed(format!("{e}")));
                }
            }
        };

    apply(vk, mods, &mut current, &status);
    crate::probe(&format!(
        "hotkey: worker started vk=0x{vk:X} mods={mods} registered={}",
        current.is_some()
    ));

    // Release-gate state: armed = the last fired press's key has been
    // released since (see `rearm_step`).
    let mut armed = true;
    loop {
        // 0. Re-arm once the hotkey key is physically up again.
        if !armed {
            if let Some((vk, _)) = current {
                if rearm_step(armed, key_down(vk)) {
                    armed = true;
                    crate::probe("hotkey: re-armed");
                }
            } else {
                armed = true;
            }
        }

        // 1. Drain commands first so a `Set`/`Quit` lands even after a long stop.
        match rx.try_recv() {
            Ok(HotkeyCmd::Set(nvk, nm)) => {
                apply(nvk, nm, &mut current, &status);
                armed = true; // fresh key: any stale hold state is meaningless
            }
            Ok(HotkeyCmd::Quit) => {
                do_unregister();
                break;
            }
            Err(_) => {}
        }

        // 2. Pump our queue: WM_HOTKEY fires the input switch; WM_QUIT exits.
        loop {
            let mut msg = MSG::default();
            let has = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() };
            if !has {
                break;
            }
            if msg.message == WM_QUIT {
                do_unregister();
                return;
            }
            if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_ID {
                // Every delivery is logged so a "missed" press is
                // attributable: no line = never arrived; armed=false = gate.
                crate::probe(&format!("hotkey: WM_HOTKEY received (armed={armed})"));
                if !armed {
                    crate::probe("hotkey: repeat while held ignored (release-gate)");
                    continue;
                }
                armed = false;
                let result = crate::switch::toggle(None, None, || None);
                crate::probe(&format!("hotkey: {}", result.status.text));
                let _ = status.send(HotkeyStatus::Switched(result.status.text));
            }
        }

        std::thread::sleep(POLL_MS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rearm_requires_key_release() {
        // Armed stays armed (arming is only consulted after a fire).
        assert!(rearm_step(true, true));
        assert!(rearm_step(true, false));
        // Disarmed: only a physical release re-arms.
        assert!(!rearm_step(false, true), "still held -> stay disarmed");
        assert!(rearm_step(false, false), "released -> re-arm");
    }
}
