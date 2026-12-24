//! The settings window. Built when opened and released when closed.
use crate::{App, Delegate, models};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::ProtocolObject, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSEdgeInsets, NSOperatingSystemVersion, NSPoint, NSProcessInfo, NSRect, NSSize,
    NSString, ns_string,
};

const WIDTH: f64 = 520.0;
const DIALOG_WIDTH: f64 = 340.0;
const LINES_HEIGHT: f64 = 160.0;

pub struct Window {
    window: Retained<NSWindow>,
    title: Retained<NSTextField>,
    status: Retained<NSTextField>,
    fix: Retained<NSButton>,
    key: Retained<NSButton>,
    paste: Retained<NSSwitch>,
    tidy: Retained<NSSwitch>,
    groq_key: Retained<NSButton>,
    mic: Retained<NSPopUpButton>,
    model: Retained<NSPopUpButton>,
    login: Retained<NSSwitch>,
}

fn rgb(hex: u32) -> Retained<NSColor> {
    let part = |shift: u32| f64::from((hex >> shift) & 0xff) / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(part(16), part(8), part(0), 1.0)
}

fn text(
    s: &str,
    size: f64,
    weight: f64,
    color: u32,
    mtm: MainThreadMarker,
) -> Retained<NSTextField> {
    let field = NSTextField::wrappingLabelWithString(&NSString::from_str(s), mtm);
    field.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    field.setTextColor(Some(&rgb(color)));
    field.setSelectable(false);
    field
}

fn stack(
    views: &[&NSView],
    orientation: NSUserInterfaceLayoutOrientation,
    spacing: f64,
    mtm: MainThreadMarker,
) -> Retained<NSStackView> {
    let stack = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm);
    stack.setOrientation(orientation);
    stack.setSpacing(spacing);
    stack
}

fn paint(view: &NSView, hex: u32, radius: f64) {
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        layer.setBackgroundColor(Some(&rgb(hex).CGColor()));
        layer.setCornerRadius(radius);
    }
}

fn row(
    name: &str,
    hint: Option<&str>,
    control: &NSView,
    mtm: MainThreadMarker,
) -> Retained<NSStackView> {
    let name = text(name, 13.0, unsafe { NSFontWeightMedium }, 0xf1f3f2, mtm);
    let mut words: Vec<Retained<NSTextField>> = vec![name];
    if let Some(hint) = hint {
        words.push(text(
            hint,
            12.0,
            unsafe { NSFontWeightRegular },
            0x89918d,
            mtm,
        ));
    }
    let views: Vec<&NSView> = words.iter().map(|w| &***w as &NSView).collect();
    let words = stack(&views, NSUserInterfaceLayoutOrientation::Vertical, 1.0, mtm);
    words.setAlignment(NSLayoutAttribute::Leading);
    let row = stack(
        &[&words, control],
        NSUserInterfaceLayoutOrientation::Horizontal,
        16.0,
        mtm,
    );
    row.setDistribution(NSStackViewDistribution::EqualSpacing);
    row.setEdgeInsets(NSEdgeInsets {
        top: 10.0,
        left: 14.0,
        bottom: 10.0,
        right: 14.0,
    });
    row.heightAnchor()
        .constraintGreaterThanOrEqualToConstant(50.0)
        .setActive(true);
    row
}

fn group(rows: &[Retained<NSStackView>], mtm: MainThreadMarker) -> Retained<NSStackView> {
    let group = stack(&[], NSUserInterfaceLayoutOrientation::Vertical, 0.0, mtm);
    paint(&group, 0x1b1f1d, 10.0);
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            let line = NSView::new(mtm);
            paint(&line, 0x2a302d, 0.0);
            group.addArrangedSubview(&line);
            line.heightAnchor()
                .constraintEqualToConstant(1.0)
                .setActive(true);
            line.widthAnchor()
                .constraintEqualToAnchor(&group.widthAnchor())
                .setActive(true);
        }
        group.addArrangedSubview(row);
        row.widthAnchor()
            .constraintEqualToAnchor(&group.widthAnchor())
            .setActive(true);
    }
    group
}

impl Window {
    pub fn open(app: &App, delegate: &Delegate, mtm: MainThreadMarker) -> Window {
        let config = app.config.borrow();
        let target = Some(delegate as &objc2::runtime::AnyObject);

        let title = text("", 20.0, unsafe { NSFontWeightSemibold }, 0xf1f3f2, mtm);
        let status = text("", 13.0, unsafe { NSFontWeightRegular }, 0xa3aaa7, mtm);
        status.setPreferredMaxLayoutWidth(340.0);
        let button = |label: &NSString, action| unsafe {
            NSButton::buttonWithTitle_target_action(label, target, Some(action), mtm)
        };
        let fix = button(ns_string!("Fix"), sel!(fixClicked:));
        let key = button(
            &NSString::from_str(&config.shortcut.name()),
            sel!(keyClicked:),
        );

        let labelled = |title: &NSString, label: &NSString, action| {
            let button = button(title, action);
            button.setAccessibilityLabel(Some(label));
            button
        };
        let groq_key = labelled(
            ns_string!("Add…"),
            ns_string!("Groq key"),
            sel!(groqKeyClicked:),
        );
        let dictionary = labelled(
            ns_string!("Edit…"),
            ns_string!("Dictionary"),
            sel!(dictionaryClicked:),
        );
        let snippets = labelled(
            ns_string!("Edit…"),
            ns_string!("Snippets"),
            sel!(snippetsClicked:),
        );

        let popup = |label: &NSString, action| {
            let popup = NSPopUpButton::initWithFrame_pullsDown(
                NSPopUpButton::alloc(mtm),
                NSRect::ZERO,
                false,
            );
            unsafe {
                popup.setTarget(target);
                popup.setAction(Some(action));
            }
            popup.setAccessibilityLabel(Some(label));
            popup
                .widthAnchor()
                .constraintLessThanOrEqualToConstant(230.0)
                .setActive(true);
            popup
        };
        let mic = popup(ns_string!("Microphone"), sel!(micChanged:));
        let model = popup(ns_string!("Speech model"), sel!(modelChanged:));
        for m in &models::MODELS {
            model.addItemWithTitle(&NSString::from_str(m.label));
        }
        let switch = |label: &NSString, action| {
            let switch = NSSwitch::new(mtm);
            unsafe {
                switch.setTarget(target);
                switch.setAction(Some(action));
            }
            switch.setAccessibilityLabel(Some(label));
            switch
        };
        let paste = switch(ns_string!("Paste for me"), sel!(pasteChanged:));
        let tidy = switch(ns_string!("Tidy my words"), sel!(tidyChanged:));
        let login = switch(ns_string!("Open at login"), sel!(loginChanged:));

        let words = stack(
            &[&title, &status],
            NSUserInterfaceLayoutOrientation::Vertical,
            3.0,
            mtm,
        );
        words.setAlignment(NSLayoutAttribute::Leading);
        // Pinned to each side, so the title stays left when the button hides.
        let header = stack(&[], NSUserInterfaceLayoutOrientation::Horizontal, 16.0, mtm);
        header.addView_inGravity(&words, NSStackViewGravity::Leading);
        header.addView_inGravity(&fix, NSStackViewGravity::Trailing);
        header.setEdgeInsets(NSEdgeInsets {
            top: 4.0,
            left: 6.0,
            bottom: 8.0,
            right: 6.0,
        });

        let keys = group(
            &[
                row(
                    "Shortcut",
                    Some("Hold it while you talk, or double-tap to go hands-free"),
                    &key,
                    mtm,
                ),
                row(
                    "Paste for me",
                    Some("Needs a permission that lets Sotto control your Mac"),
                    &paste,
                    mtm,
                ),
            ],
            mtm,
        );
        let wording = group(
            &[
                row(
                    "Tidy my words",
                    Some("Sends your words to Groq, never your voice"),
                    &tidy,
                    mtm,
                ),
                row(
                    "Groq key",
                    Some("Kept in this Mac's Keychain"),
                    &groq_key,
                    mtm,
                ),
                row(
                    "Dictionary",
                    Some("Fixes names, like Claude Code"),
                    &dictionary,
                    mtm,
                ),
                row(
                    "Snippets",
                    Some("Say a short phrase, get a saved text"),
                    &snippets,
                    mtm,
                ),
            ],
            mtm,
        );
        let voice = group(
            &[
                row("Microphone", None, &mic, mtm),
                row(
                    "Speech model",
                    Some("Runs on this Mac, your voice is never sent"),
                    &model,
                    mtm,
                ),
                row("Open at login", None, &login, mtm),
            ],
            mtm,
        );

        let page = stack(
            &[&header, &keys, &wording, &voice],
            NSUserInterfaceLayoutOrientation::Vertical,
            12.0,
            mtm,
        );
        page.setEdgeInsets(NSEdgeInsets {
            top: 40.0,
            left: 16.0,
            bottom: 16.0,
            right: 16.0,
        });
        for part in [&header, &keys, &wording, &voice] {
            part.widthAnchor()
                .constraintEqualToConstant(WIDTH - 32.0)
                .setActive(true);
        }

        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, 420.0)),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::FullSizeContentView,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(ns_string!("Sotto"));
        window.setTitlebarAppearsTransparent(true);
        window.setMovableByWindowBackground(true);
        window.setRestorable(false);
        window.setAppearance(
            NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref(),
        );
        window.setBackgroundColor(Some(&rgb(0x151817)));
        window.setContentView(Some(&page));
        window.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        drop(config);

        let this = Window {
            window,
            title,
            status,
            fix,
            key,
            paste,
            tidy,
            groq_key,
            mic,
            model,
            login,
        };
        this.refresh(app);
        this.fill_mics(app);
        this.window.setContentSize(page.fittingSize());
        this.window.center();
        this
    }

    pub fn front(&self, mtm: MainThreadMarker) {
        let app = NSApplication::sharedApplication(mtm);
        #[allow(deprecated)] // the replacement can't bring us forward from the menu bar
        app.activateIgnoringOtherApps(true);
        self.window.makeKeyAndOrderFront(None);
    }

    /// Everything that can change while the window is open.
    pub fn refresh(&self, app: &App) {
        let config = app.config.borrow();
        let name = config.shortcut.name();
        // Don't promise a shortcut that can't work yet.
        let title = if app.capturing() {
            "Pick a shortcut".into()
        } else if app.hotkey.borrow().is_none() {
            "Shortcut not working".into()
        } else if app.not_ready().is_some() {
            "Almost ready".into()
        } else {
            format!("Hold {name} to talk")
        };
        self.title.setStringValue(&NSString::from_str(&title));
        self.key.setTitle(&NSString::from_str(if app.capturing() {
            "Press the keys"
        } else {
            &name
        }));
        let state = |on| {
            if on {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            }
        };
        self.paste.setState(state(config.auto_paste));
        self.tidy.setState(state(config.tidy));
        self.groq_key.setTitle(if app.key.borrow().is_some() {
            ns_string!("Change…")
        } else {
            ns_string!("Add…")
        });
        let index = models::MODELS
            .iter()
            .position(|m| m.id == models::find(&config.model).id);
        self.model.selectItemAtIndex(index.unwrap_or(0) as isize);
        self.login.setState(state(crate::login_enabled()));

        let (message, fix) = app.status();
        self.status.setStringValue(&NSString::from_str(&message));
        self.fix.setHidden(fix.is_none());
        self.fix
            .setTitle(&NSString::from_str(fix.map_or("", |f| f.label())));
    }

    fn fill_mics(&self, app: &App) {
        let chosen = app.config.borrow().mic.clone();
        self.mic.removeAllItems();
        self.mic.addItemWithTitle(ns_string!("System default"));
        for (i, (id, name)) in app.mics.borrow().iter().enumerate() {
            // Through the menu, since addItemWithTitle drops duplicate names.
            let item = NSMenuItem::new(self.mic.mtm());
            item.setTitle(&NSString::from_str(name));
            if let Some(menu) = self.mic.menu() {
                menu.addItem(&item);
            }
            if chosen.as_ref() == Some(id) {
                self.mic.selectItemAtIndex(i as isize + 1);
            }
        }
    }
}

pub fn menu_icon() -> Option<Retained<NSImage>> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        ns_string!("waveform"),
        Some(ns_string!("Sotto")),
    );
    image.inspect(|i| i.setTemplate(true))
}

pub fn alert(message: &str, mtm: MainThreadMarker) {
    let alert = NSAlert::init(NSAlert::alloc(mtm));
    alert.setMessageText(&NSString::from_str(message));
    alert.runModal();
}

fn edit_dialog(title: &str, steps: &str, control: &NSView, focus: &NSView) -> bool {
    let mtm = control.mtm();
    let alert = NSAlert::init(NSAlert::alloc(mtm));
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(steps));
    alert.addButtonWithTitle(ns_string!("Save"));
    alert.addButtonWithTitle(ns_string!("Cancel"));
    alert.setAccessoryView(Some(control));
    alert.window().setInitialFirstResponder(Some(focus));
    alert.runModal() == NSAlertFirstButtonReturn
}

pub fn ask_key(mtm: MainThreadMarker) -> Option<String> {
    let field = NSSecureTextField::new(mtm);
    field.setAccessibilityLabel(Some(ns_string!("Groq key")));
    field.setFrameSize(NSSize::new(DIALOG_WIDTH, field.fittingSize().height));
    edit_dialog(
        "Groq key",
        "Get a free key at console.groq.com/keys. It is kept in this Mac's Keychain. \
         Save it empty to remove the key.",
        &field,
        &field,
    )
    .then(|| field.stringValue().to_string())
}

pub fn edit_lines(name: &str, title: &str, lines: &str, mtm: MainThreadMarker) -> Option<String> {
    let scroll = NSTextView::scrollableTextView(mtm);
    let text = scroll.documentView()?.downcast::<NSTextView>().ok()?;
    text.setRichText(false);
    text.setAllowsUndo(true);
    text.setAutomaticQuoteSubstitutionEnabled(false);
    text.setAutomaticDashSubstitutionEnabled(false);
    text.setAutomaticTextReplacementEnabled(false);
    text.setAutomaticSpellingCorrectionEnabled(false);
    text.setFont(Some(&NSFont::systemFontOfSize(13.0)));
    text.setString(&NSString::from_str(lines));
    text.setAccessibilityLabel(Some(&NSString::from_str(name)));
    scroll.setBorderType(NSBorderType::BezelBorder);
    scroll.setFrameSize(NSSize::new(DIALOG_WIDTH, LINES_HEIGHT));
    edit_dialog(
        title,
        "One entry per line: what you say = what you get",
        &scroll,
        &text,
    )
    .then(|| text.string().to_string())
}

/// How to allow pasting on this version of macOS. True if the user wants to go there.
pub fn explain_pasting(mtm: MainThreadMarker) -> bool {
    let split = NSOperatingSystemVersion {
        majorVersion: 27,
        minorVersion: 3,
        patchVersion: 0,
    };
    let steps = if NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(split) {
        "1. Click + and pick Sotto.\n\
         2. Click Override System Protections. Choose Apps isn't enough for pasting.\n\
         3. Agree to each part, then click Allow System & App Protection Override.\n\
         4. Quit Sotto and open it again.\n\n\
         This lets Sotto control your Mac and read your data. Sotto only uses it to press ⌘V."
    } else {
        "1. Turn on Sotto in the list.\n\
         2. Quit Sotto and open it again.\n\n\
         This lets Sotto control your Mac. Sotto only uses it to press ⌘V."
    };
    let alert = NSAlert::init(NSAlert::alloc(mtm));
    alert.setMessageText(ns_string!("Let Sotto paste for you"));
    alert.setInformativeText(&NSString::from_str(steps));
    alert.addButtonWithTitle(ns_string!("Open Settings"));
    alert.addButtonWithTitle(ns_string!("Not Now"));
    alert.runModal() == NSAlertFirstButtonReturn
}
