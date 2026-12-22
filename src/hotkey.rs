//! The talk shortcut, registered with macOS itself.
//!
//! macOS tells us when this one shortcut goes down and up, and hides it from other apps. Sotto never
//! sees any other key, so it needs no permission for this.

use serde::{Deserialize, Serialize};
use std::{cell::Cell, ffi::c_void, ptr::null_mut};

/// A key plus the modifiers held with it (Carbon's bits, see the constants below).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    pub key: u16,
    pub mods: u32,
}

pub const COMMAND: u32 = 0x100;
pub const SHIFT: u32 = 0x200;
pub const OPTION: u32 = 0x800;
pub const CONTROL: u32 = 0x1000;
pub const ESCAPE: u16 = 53;

impl Combo {
    /// A plain letter or Space as the shortcut would make that key useless for typing.
    pub fn is_safe(self) -> bool {
        let f_key = matches!(self.key, 64 | 79 | 80 | 90 | 96..=101 | 103 | 105..=107 | 109 | 111 | 113 | 118 | 120 | 122);
        f_key || self.mods & (COMMAND | OPTION | CONTROL) != 0
    }

    pub fn name(self) -> String {
        let mut parts: Vec<String> = [
            (CONTROL, "Control"),
            (OPTION, "Option"),
            (SHIFT, "Shift"),
            (COMMAND, "Command"),
        ]
        .iter()
        .filter(|(bit, _)| self.mods & bit != 0)
        .map(|(_, name)| name.to_string())
        .collect();
        parts.push(key_name(self.key));
        parts.join("+")
    }
}

/// Names follow the US layout; the key position is what counts for the binding.
#[rustfmt::skip]
fn key_name(keycode: u16) -> String {
    let name = match keycode {
        0 => "A", 1 => "S", 2 => "D", 3 => "F", 4 => "H", 5 => "G", 6 => "Z", 7 => "X",
        8 => "C", 9 => "V", 10 => "§", 11 => "B", 12 => "Q", 13 => "W", 14 => "E", 15 => "R",
        16 => "Y", 17 => "T", 18 => "1", 19 => "2", 20 => "3", 21 => "4", 22 => "6", 23 => "5",
        24 => "=", 25 => "9", 26 => "7", 27 => "-", 28 => "8", 29 => "0", 30 => "]", 31 => "O",
        32 => "U", 33 => "[", 34 => "I", 35 => "P", 36 => "Return", 37 => "L", 38 => "J",
        39 => "'", 40 => "K", 41 => ";", 42 => "\\", 43 => ",", 44 => "/", 45 => "N", 46 => "M",
        47 => ".", 48 => "Tab", 49 => "Space", 50 => "`", 51 => "Delete", 53 => "Escape",
        54 => "Right Command", 55 => "Left Command", 56 => "Left Shift", 57 => "Caps Lock",
        58 => "Left Option", 59 => "Left Control", 60 => "Right Shift", 61 => "Right Option",
        62 => "Right Control", 63 => "Fn",
        64 => "F17", 79 => "F18", 80 => "F19", 90 => "F20", 96 => "F5", 97 => "F6", 98 => "F7",
        99 => "F3", 100 => "F8", 101 => "F9", 103 => "F11", 105 => "F13", 106 => "F16",
        107 => "F14", 109 => "F10", 111 => "F12", 113 => "F15", 118 => "F4", 120 => "F2",
        122 => "F1",
        65 => "Keypad .", 67 => "Keypad *", 69 => "Keypad +", 71 => "Keypad Clear",
        75 => "Keypad /", 76 => "Keypad Enter", 78 => "Keypad -", 81 => "Keypad =",
        82 => "Keypad 0", 83 => "Keypad 1", 84 => "Keypad 2", 85 => "Keypad 3",
        86 => "Keypad 4", 87 => "Keypad 5", 88 => "Keypad 6", 89 => "Keypad 7",
        91 => "Keypad 8", 92 => "Keypad 9",
        114 => "Help", 115 => "Home", 116 => "Page Up", 117 => "Forward Delete", 119 => "End",
        121 => "Page Down", 123 => "Left Arrow", 124 => "Right Arrow", 125 => "Down Arrow",
        126 => "Up Arrow",
        _ => return format!("Key {keycode}"),
    };
    name.to_string()
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

type Handler = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetEventDispatcherTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        count: usize,
        types: *const EventType,
        data: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        key: u32,
        mods: u32,
        id: HotKeyId,
        target: *mut c_void,
        options: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(hot_key: *mut c_void) -> i32;
    fn GetEventKind(event: *mut c_void) -> u32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        kind: u32,
        actual_kind: *mut u32,
        size: usize,
        actual_size: *mut usize,
        out: *mut c_void,
    ) -> i32;
}

const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
const PRESSED: u32 = 5;
const RELEASED: u32 = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    Start,
    Stop,
    Cancel,
}

const TALK: u32 = 1;
const CANCEL: u32 = 2;

thread_local!(static ON_EVENT: Cell<Option<fn(Event)>> = const { Cell::new(None) });

unsafe extern "C" fn handle(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
    let mut id = HotKeyId::default();
    // SAFETY: `event` is valid during this call and `id` has the size and type asked for.
    let (status, kind) = unsafe {
        let status = GetEventParameter(
            event,
            DIRECT_OBJECT,
            HOT_KEY_ID,
            null_mut(),
            size_of::<HotKeyId>(),
            null_mut(),
            (&raw mut id).cast(),
        );
        (status, GetEventKind(event))
    };
    let event = match (id.id, kind) {
        _ if status != 0 => return status,
        (TALK, PRESSED) => Event::Start,
        (TALK, RELEASED) => Event::Stop,
        (CANCEL, PRESSED) => Event::Cancel,
        _ => return 0,
    };
    if let Some(f) = ON_EVENT.get() {
        f(event);
    }
    0
}

/// Call once, on the main thread, before registering anything.
pub fn listen(on_event: fn(Event)) {
    ON_EVENT.set(Some(on_event));
    let types = [
        EventType {
            class: KEYBOARD,
            kind: PRESSED,
        },
        EventType {
            class: KEYBOARD,
            kind: RELEASED,
        },
    ];
    // SAFETY: the handler has the right signature and stays valid for ever.
    let status = unsafe {
        InstallEventHandler(
            GetEventDispatcherTarget(),
            handle,
            types.len(),
            types.as_ptr(),
            null_mut(),
            null_mut(),
        )
    };
    if status != 0 {
        eprintln!("could not listen for shortcuts: {status}");
    }
}

/// A registered shortcut. Dropping it gives the keys back.
pub struct Hotkey(*mut c_void);

impl Hotkey {
    pub fn talk(combo: Combo) -> Result<Hotkey, String> {
        Self::register(combo, TALK)
    }

    /// Escape, only taken while recording. The talk shortcut's modifiers are
    /// still held then, so they have to be part of it.
    pub fn cancel(talk: Combo) -> Result<Hotkey, String> {
        Self::register(
            Combo {
                key: ESCAPE,
                mods: talk.mods,
            },
            CANCEL,
        )
    }

    fn register(combo: Combo, id: u32) -> Result<Hotkey, String> {
        let id = HotKeyId {
            signature: u32::from_be_bytes(*b"SOTT"),
            id,
        };
        let mut hot_key = null_mut();
        // SAFETY: plain values, and `hot_key` outlives the call.
        let status = unsafe {
            RegisterEventHotKey(
                combo.key.into(),
                combo.mods,
                id,
                GetEventDispatcherTarget(),
                0,
                &mut hot_key,
            )
        };
        if status == 0 {
            Ok(Hotkey(hot_key))
        } else {
            Err(format!(
                "{} can't be used. Pick another shortcut.",
                combo.name()
            ))
        }
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        // SAFETY: a live reference from RegisterEventHotKey, released once.
        unsafe { UnregisterEventHotKey(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_like_the_keyboard() {
        assert_eq!(
            Combo {
                key: 49,
                mods: OPTION
            }
            .name(),
            "Option+Space"
        );
        assert_eq!(
            Combo {
                key: 2,
                mods: COMMAND | SHIFT
            }
            .name(),
            "Shift+Command+D"
        );
        assert_eq!(Combo { key: 96, mods: 0 }.name(), "F5");
    }

    #[test]
    fn plain_typing_keys_are_refused() {
        assert!(!Combo { key: 49, mods: 0 }.is_safe());
        assert!(
            !Combo {
                key: 0,
                mods: SHIFT
            }
            .is_safe()
        );
        assert!(
            Combo {
                key: 49,
                mods: OPTION
            }
            .is_safe()
        );
        assert!(Combo { key: 96, mods: 0 }.is_safe());
    }

    unsafe extern "C" {
        fn CreateEvent(
            allocator: *const c_void,
            class: u32,
            kind: u32,
            when: f64,
            attributes: u32,
            out: *mut *mut c_void,
        ) -> i32;
        fn SetEventParameter(
            event: *mut c_void,
            name: u32,
            kind: u32,
            size: usize,
            data: *const c_void,
        ) -> i32;
        fn SendEventToEventTarget(event: *mut c_void, target: *mut c_void) -> i32;
        fn ReleaseEvent(event: *mut c_void);
    }

    thread_local!(static SEEN: std::cell::RefCell<Vec<Event>> = const { std::cell::RefCell::new(vec![]) });

    /// Carbon isn't thread-safe, and tests run on several threads. The app stays on the main one.
    static CARBON: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn real_shortcut_events_become_start_stop_and_cancel() {
        let _turn = CARBON.lock();
        listen(|e| SEEN.with_borrow_mut(|s| s.push(e)));
        for (id, kind) in [
            (TALK, PRESSED),
            (TALK, RELEASED),
            (CANCEL, PRESSED),
            (CANCEL, RELEASED),
        ] {
            let id = HotKeyId { signature: 0, id };
            let mut event = null_mut();
            // SAFETY: documented calls with matching types; the event is released once.
            unsafe {
                assert_eq!(
                    CreateEvent(null_mut(), KEYBOARD, kind, 0.0, 0, &mut event),
                    0
                );
                assert_eq!(
                    SetEventParameter(
                        event,
                        DIRECT_OBJECT,
                        HOT_KEY_ID,
                        size_of::<HotKeyId>(),
                        (&raw const id).cast()
                    ),
                    0
                );
                SendEventToEventTarget(event, GetEventDispatcherTarget());
                ReleaseEvent(event);
            }
        }
        assert_eq!(SEEN.take(), [Event::Start, Event::Stop, Event::Cancel]);
    }

    #[test]
    fn macos_takes_a_shortcut_and_frees_it_again() {
        let _turn = CARBON.lock();
        let combo = Combo {
            key: 80,
            mods: CONTROL | OPTION | SHIFT | COMMAND,
        }; // F19, nobody uses it
        for _ in 0..2 {
            assert!(Hotkey::talk(combo).is_ok());
        }
    }
}
