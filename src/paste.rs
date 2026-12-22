//! Puts text on the clipboard, or at the cursor: borrow the clipboard, press
//! Cmd+V, give it back.
use crate::on_main_after;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};
use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
};
use objc2_foundation::{NSArray, NSString, ns_string};
use std::time::Duration;

const KEY_V: u16 = 9;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrustedWithOptions(options: Option<&CFDictionary>) -> u8;
    static kAXTrustedCheckOptionPrompt: &'static CFString;
}

/// May Sotto press keys in other apps? `ask` also shows Apple's prompt if not.
pub fn allowed(ask: bool) -> bool {
    // SAFETY: a constant string, and the documented key and value types.
    unsafe {
        let options =
            CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(ask)]);
        AXIsProcessTrustedWithOptions(Some(options.as_opaque())) != 0
    }
}

pub fn copy(text: &str) {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
}

pub fn paste(text: &str) {
    let board = NSPasteboard::generalPasteboard();
    let before = snapshot(&board);
    copy(text);
    // Asks clipboard managers not to keep this in their history.
    board.setString_forType(ns_string!(""), ns_string!("org.nspasteboard.TransientType"));
    let ours = board.changeCount();
    press_cmd_v();
    // The other app reads the clipboard a moment later, so wait before
    // restoring it, and leave it alone if someone copied something meanwhile.
    on_main_after(Duration::from_millis(600), move |_| {
        let board = NSPasteboard::generalPasteboard();
        if board.changeCount() == ours {
            restore(&board, &before);
        }
    });
}

type Saved = Vec<Vec<(String, Vec<u8>)>>;

fn snapshot(board: &NSPasteboard) -> Saved {
    let Some(items) = board.pasteboardItems() else {
        return vec![];
    };
    items
        .iter()
        .map(|item| {
            item.types()
                .iter()
                .filter_map(|t| Some((t.to_string(), item.dataForType(&t)?.to_vec())))
                .collect()
        })
        .collect()
}

fn restore(board: &NSPasteboard, saved: &Saved) {
    board.clearContents();
    let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = saved
        .iter()
        .map(|types| {
            let item = NSPasteboardItem::new();
            for (kind, bytes) in types {
                item.setData_forType(
                    &objc2_foundation::NSData::with_bytes(bytes),
                    &NSString::from_str(kind),
                );
            }
            ProtocolObject::from_retained(item)
        })
        .collect();
    if !items.is_empty() {
        board.writeObjects(&NSArray::from_retained_slice(&items));
    }
}

fn press_cmd_v() {
    let source = CGEventSource::new(CGEventSourceStateID::Private);
    for down in [true, false] {
        let event = CGEvent::new_keyboard_event(source.as_deref(), KEY_V, down);
        CGEvent::set_flags(event.as_deref(), CGEventFlags::MaskCommand);
        CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
    }
}
