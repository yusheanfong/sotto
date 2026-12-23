//! Puts text on the clipboard, or at the cursor: borrow the clipboard, press
//! Cmd+V, give it back.
use crate::on_main_after;
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
};
use objc2_app_kit::{
    NSPasteboard, NSPasteboardItem, NSPasteboardItemDataProvider, NSPasteboardType,
    NSPasteboardTypeString, NSPasteboardWriting,
};
use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGPreflightPostEventAccess, CGRequestPostEventAccess,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString, ns_string};
use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

const KEY_V: u16 = 9;

/// May Sotto press keys in other apps? The older Accessibility check also says yes
/// when only some apps are allowed (macOS 27.3), and then the keys get lost.
pub fn allowed() -> bool {
    CGPreflightPostEventAccess()
}

/// Puts Sotto in the list in System Settings, so it can be allowed there.
pub fn request() {
    CGRequestPostEventAccess();
}

pub fn copy(text: &str) {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
}

struct Offered {
    text: String,
    taken: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[name = "SottoOffer"]
    #[ivars = Offered]
    /// Text on the clipboard that notices when an app picks it up.
    struct Offer;

    unsafe impl NSObjectProtocol for Offer {}

    unsafe impl NSPasteboardItemDataProvider for Offer {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide(
            &self,
            _: Option<&NSPasteboard>,
            item: &NSPasteboardItem,
            kind: &NSPasteboardType,
        ) {
            self.ivars().taken.set(true);
            item.setString_forType(&NSString::from_str(&self.ivars().text), kind);
        }
    }
);

fn offer(board: &NSPasteboard, text: &str) -> Retained<Offer> {
    let this = Offer::alloc().set_ivars(Offered {
        text: text.into(),
        taken: Cell::new(false),
    });
    // SAFETY: NSObject's `init` has this signature.
    let this: Retained<Offer> = unsafe { msg_send![super(this), init] };
    let item = NSPasteboardItem::new();
    let kinds = NSArray::from_slice(&[unsafe { NSPasteboardTypeString }]);
    item.setDataProvider_forTypes(ProtocolObject::from_ref(&*this), &kinds);
    // Asks clipboard managers not to keep this in their history.
    item.setString_forType(ns_string!(""), ns_string!("org.nspasteboard.TransientType"));
    board.clearContents();
    board.writeObjects(&NSArray::from_retained_slice(&[
        ProtocolObject::from_retained(item),
    ]));
    this
}

thread_local!(static OFFER: RefCell<Option<Retained<Offer>>> = const { RefCell::new(None) });

/// If no app takes the text, it stays on the clipboard and the pill says so.
pub fn paste(text: &str) {
    let board = NSPasteboard::generalPasteboard();
    let before = snapshot(&board);
    OFFER.set(Some(offer(&board, text)));
    let ours = board.changeCount();
    press_cmd_v();
    // The other app reads the clipboard a moment later, so wait before
    // restoring it, and leave it alone if someone copied something meanwhile.
    on_main_after(Duration::from_millis(600), move |a| {
        let board = NSPasteboard::generalPasteboard();
        if board.changeCount() != ours {
            return;
        }
        let Some(offer) = OFFER.take() else { return };
        if offer.ivars().taken.get() {
            restore(&board, &before);
        } else {
            copy(&offer.ivars().text);
            a.paste_failed();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offer_knows_whether_an_app_took_it() {
        // Its own clipboard, so the real one isn't touched.
        let board = NSPasteboard::pasteboardWithUniqueName();
        let offer = offer(&board, "hello");
        assert!(!offer.ivars().taken.get());
        let read = board.stringForType(unsafe { NSPasteboardTypeString });
        assert_eq!(read.map(|s| s.to_string()).as_deref(), Some("hello"));
        assert!(offer.ivars().taken.get());
        // SAFETY: takes and returns nothing.
        let _: () = unsafe { msg_send![&board, releaseGlobally] };
    }
}
