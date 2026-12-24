//! Sotto: hold a key, talk, let go, and the words land at the cursor.
mod audio;
mod hotkey;
mod key;
mod models;
mod paste;
mod pill;
mod speech;
mod store;
mod tidy;
mod window;
mod words;

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained, DispatchTime};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, ProtocolObject},
    sel,
};
use objc2_app_kit::*;
use objc2_av_foundation::{AVCaptureDevice, AVMediaTypeAudio};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSObject, NSObjectProtocol,
    NSRunLoop, NSString, NSURL, ns_string,
};
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::{
    cell::{Cell, OnceCell, RefCell},
    path::Path,
    ptr::NonNull,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread,
    time::{Duration, Instant},
};

pub struct App {
    config: RefCell<store::Config>,
    pill: pill::Pill,
    speech: Arc<speech::Speech>,
    recorder: mpsc::Sender<Take>,
    hotkey: RefCell<Option<hotkey::Hotkey>>,
    hotkey_error: RefCell<Option<String>>,
    /// Escape, taken only while recording.
    escape: RefCell<Option<hotkey::Hotkey>>,
    talk: RefCell<hotkey::Talk>,
    download: RefCell<Option<String>>,
    download_error: RefCell<Option<String>>,
    last_text: RefCell<Option<String>>,
    being_written: Cell<u32>,
    key: RefCell<Option<String>>,
    polish: Arc<Mutex<tidy::Polish>>,
    asking: Arc<tidy::Asking>,
    written: mpsc::Receiver<Written>,
    keychain: DispatchRetained<DispatchQueue>,
    window: RefCell<Option<window::Window>>,
    capture: RefCell<Option<Retained<AnyObject>>>,
    mics: RefCell<Vec<(String, String)>>,
    status_item: Retained<NSStatusItem>,
}

const MAX_TAKE: Duration = Duration::from_secs(600);
const MIC_CLOSES: Duration = Duration::from_secs(1);

/// What the recorder thread is asked to do.
enum Take {
    Start(u32, Option<String>),
    Stop,
    Cancel,
    Quit(mpsc::Sender<()>),
}

enum Fix {
    AllowMic,
    OpenMicSettings,
    Download,
    AddKey,
    AllowPasting,
}

impl Fix {
    fn label(&self) -> &'static str {
        match self {
            Fix::AllowMic | Fix::AllowPasting => "Allow",
            Fix::OpenMicSettings => "Open Settings",
            Fix::Download => "Download",
            Fix::AddKey => "Add Key",
        }
    }
}

type Written = Result<(String, Option<tidy::Problem>), String>;

thread_local!(static APP: OnceCell<App> = const { OnceCell::new() });

/// Runs `f` with the app on the main thread, in the order sent.
fn on_main(f: impl FnOnce(&App) + Send + 'static) {
    DispatchQueue::main().exec_async(move || APP.with(|a| a.get().map(f)).unwrap_or(()));
}

fn on_main_after(delay: Duration, f: impl FnOnce(&App) + Send + 'static) {
    let run = move || APP.with(|a| a.get().map(f)).unwrap_or(());
    if let Ok(when) = DispatchTime::try_from(delay) {
        let _ = DispatchQueue::main().after(when, run);
    }
}

/// Opening a microphone can take a moment, so it never happens on the main
/// thread. One thread also keeps start and stop in order.
fn recorder(
    speech: Arc<speech::Speech>,
    polish: Arc<Mutex<tidy::Polish>>,
    asking: Arc<tidy::Asking>,
    written: mpsc::Sender<Written>,
) -> mpsc::Sender<Take> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut mic: Option<(u32, audio::Mic)> = None;
        loop {
            // If the key's release is ever missed, don't leave the microphone on.
            let take = match rx.recv_timeout(MAX_TAKE) {
                Ok(take) => take,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some((take, _)) = mic {
                        on_main(move |a| a.take_ended(take));
                    }
                    Take::Stop
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            };
            match take {
                Take::Start(take, device) => {
                    speech.warm();
                    let level = |v| on_main(move |a| a.pill.set_level(v));
                    let fail = move |_| on_main(move |a| a.mic_lost(take));
                    match audio::Mic::start(device, level, fail) {
                        Ok(m) => {
                            mic = Some((take, m));
                            on_main(move |a| a.mic_opened(take));
                        }
                        Err(e) => {
                            eprintln!("microphone: {e}");
                            on_main(move |a| {
                                a.take_ended(take);
                                a.pill.message("Can't open the microphone");
                            });
                        }
                    }
                }
                Take::Stop => {
                    let Some((_, m)) = mic.take() else { continue };
                    let (polish, asking) = (polish.clone(), asking.clone());
                    let written = written.clone();
                    let finished = move |result| {
                        let _ = written.send(result);
                        on_main(App::finished);
                    };
                    on_main(|a| {
                        a.being_written.set(a.being_written.get() + 1);
                        a.pill.writing();
                    });
                    match m.finish() {
                        Ok(samples) => speech.transcribe(samples, move |said| {
                            let polish = latest(&polish).clone();
                            finished(said.map(|said| polish.apply(&said, &asking)));
                        }),
                        Err(e) => finished(Err(e)),
                    }
                }
                Take::Cancel => {
                    if mic.take().is_some() {
                        on_main(App::rest_pill);
                    }
                }
                Take::Quit(ready) => {
                    let _ = ready.send(());
                }
            }
        }
    });
    tx
}

impl App {
    fn key_event(&self, event: hotkey::Event, at: Instant) {
        let action = self.talk.borrow_mut().on(event, at);
        match action {
            Some(hotkey::Action::Start(take)) => {
                if let Some(problem) = self.not_ready() {
                    self.talk.borrow_mut().ended(take);
                    self.pill.message(problem);
                    return;
                }
                self.take_escape(self.config.borrow().shortcut.mods);
                let mic = self.config.borrow().mic.clone();
                let _ = self.recorder.send(Take::Start(take, mic));
            }
            Some(hotkey::Action::KeepOn) => {
                self.take_escape(0);
                self.pill.hands_free();
            }
            Some(hotkey::Action::Stop) => self.end_take(Take::Stop),
            Some(hotkey::Action::Discard) => self.end_take(Take::Cancel),
            None => {}
        }
    }

    fn take_escape(&self, mods: u32) {
        drop(self.escape.take());
        *self.escape.borrow_mut() = hotkey::Hotkey::cancel(mods).ok();
    }

    fn end_take(&self, how: Take) {
        drop(self.escape.take());
        let _ = self.recorder.send(how);
    }

    fn take_ended(&self, take: u32) {
        self.talk.borrow_mut().ended(take);
        if !self.recording() {
            drop(self.escape.take());
        }
    }

    fn mic_opened(&self, take: u32) {
        let talk = self.talk.borrow();
        if talk.is_live(take) {
            self.pill.show();
            if talk.hands_free() {
                self.pill.hands_free();
            }
        }
    }

    fn mic_lost(&self, take: u32) {
        if !self.talk.borrow().is_live(take) {
            return;
        }
        let action = self.talk.borrow_mut().mic_lost(take);
        match action {
            Some(_) => self.end_take(Take::Stop),
            None => self.pill.message("Microphone stopped"),
        }
    }

    fn recording(&self) -> bool {
        self.talk.borrow().recording()
    }

    fn rest_pill(&self) {
        if self.being_written.get() > 0 {
            self.pill.writing();
        } else {
            self.pill.hide();
        }
    }

    fn finished(&self) {
        let Ok(result) = self.written.try_recv() else {
            return;
        };
        self.being_written.set(self.being_written.get() - 1);
        let note = match result {
            Ok((text, _)) if text.is_empty() => Some("No speech heard".into()),
            Ok((text, problem)) => {
                let pasting = self.config.borrow().auto_paste && paste::allowed();
                if pasting {
                    paste::paste(&format!("{text} "));
                } else {
                    paste::copy(&text);
                }
                *self.last_text.borrow_mut() = Some(text);
                self.refresh();
                note(problem, pasting)
            }
            Err(e) => {
                eprintln!("speech: {e}");
                Some("Something went wrong".into())
            }
        };
        if self.recording() {
            return;
        }
        match note {
            Some(note) => self.pill.message(&note),
            None => self.rest_pill(),
        }
    }

    fn quit(&self) {
        self.asking.stop();
        let (tell, ready) = mpsc::channel();
        let _ = self.recorder.send(Take::Quit(tell));
        let _ = ready.recv_timeout(MIC_CLOSES);
        self.speech.stop();
        let text = all_words(self.written.try_iter());
        if !text.is_empty() {
            paste::copy(&text);
        }
    }

    fn model(&self) -> &'static models::Model {
        models::find(&self.config.borrow().model)
    }

    fn not_ready(&self) -> Option<&'static str> {
        if audio::permission() != audio::Permission::Granted {
            Some("Microphone is off for Sotto")
        } else if !self.model().ready() {
            Some("Speech model isn't ready yet")
        } else {
            None
        }
    }

    /// The line under the title, and the button that fixes it.
    fn status(&self) -> (String, Option<Fix>) {
        if self.capturing() {
            return (
                "Press a key together with Command, Option or Control.".into(),
                None,
            );
        }
        if let Some(error) = self.hotkey_error.borrow().as_ref() {
            return (error.clone(), None);
        }
        match audio::permission() {
            audio::Permission::Granted => {}
            audio::Permission::NotAsked => {
                return ("Sotto needs your microphone.".into(), Some(Fix::AllowMic));
            }
            audio::Permission::Denied => {
                return (
                    "The microphone is turned off for Sotto.".into(),
                    Some(Fix::OpenMicSettings),
                );
            }
        }
        if let Some(progress) = self.download.borrow().as_ref() {
            return (progress.clone(), None);
        }
        if !self.model().ready() {
            let error = self.download_error.borrow().clone();
            return (
                error.unwrap_or("The speech model isn't downloaded yet.".into()),
                Some(Fix::Download),
            );
        }
        if self.config.borrow().tidy && self.key.borrow().is_none() {
            return (
                "Add your Groq key to tidy your words.".into(),
                Some(Fix::AddKey),
            );
        }
        if !self.config.borrow().auto_paste {
            return ("Let go, then press ⌘V to paste your words.".into(), None);
        }
        if !paste::allowed() {
            return (
                "Until you allow pasting, press ⌘V yourself.".into(),
                Some(Fix::AllowPasting),
            );
        }
        (
            "Let go and the words land where your cursor is.".into(),
            None,
        )
    }

    fn refresh(&self) {
        if let Some(w) = self.window.borrow().as_ref() {
            w.refresh(self);
        }
        if let Some(mtm) = MainThreadMarker::new() {
            self.status_item.setMenu(Some(&self.menu(mtm)));
        }
    }

    fn menu(&self, mtm: MainThreadMarker) -> Retained<NSMenu> {
        let menu = NSMenu::new(mtm);
        let hint = format!("Hold {} to talk", self.config.borrow().shortcut.name());
        add_item(&menu, &hint, None, "", mtm);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let copy = self.last_text.borrow().is_some().then_some(sel!(copyLast:));
        add_item(&menu, "Copy Last Dictation", copy, "", mtm);
        add_item(&menu, "Settings…", Some(sel!(openSettings:)), ",", mtm);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        add_item(&menu, "Quit Sotto", Some(sel!(terminate:)), "q", mtm);
        menu
    }

    fn change(&self, edit: impl FnOnce(&mut store::Config)) {
        edit(&mut self.config.borrow_mut());
        store::save(&self.config.borrow());
        self.share_polish();
        self.refresh();
    }

    fn share_polish(&self) {
        let config = self.config.borrow();
        *latest(&self.polish) = tidy::Polish {
            dictionary: config.dictionary.clone(),
            snippets: config.snippets.clone(),
            tidy: config.tidy,
            key: self.key.borrow().clone(),
        };
    }

    fn set_key(&self, key: Option<String>) {
        *self.key.borrow_mut() = key;
        self.share_polish();
        self.refresh();
    }

    fn capturing(&self) -> bool {
        self.capture.borrow().is_some()
    }

    /// Registers the shortcut, replacing the previous one.
    fn set_hotkey(&self) {
        drop(self.hotkey.take());
        let (hotkey, error) = match hotkey::Hotkey::talk(self.config.borrow().shortcut) {
            Ok(h) => (Some(h), None),
            Err(e) => (None, Some(e)),
        };
        *self.hotkey.borrow_mut() = hotkey;
        *self.hotkey_error.borrow_mut() = error;
    }

    fn start_download(&self) {
        if self.download.borrow().is_some() {
            return;
        }
        *self.download.borrow_mut() = Some("Starting the speech model download…".into());
        *self.download_error.borrow_mut() = None;
        self.refresh();
        self.model().download(|progress| {
            on_main(move |a| {
                *a.download.borrow_mut() = match progress {
                    models::Progress::Percent(p) => {
                        Some(format!("Downloading the speech model, {p}%"))
                    }
                    models::Progress::Checking => Some("Checking the download…".into()),
                    models::Progress::Done => {
                        a.speech.warm();
                        None
                    }
                    models::Progress::Failed(e) => {
                        *a.download_error.borrow_mut() = Some(e);
                        None
                    }
                };
                a.refresh();
            })
        });
    }

    fn load_key(&self) {
        self.keychain.exec_async(|| {
            let Some(key) = key::load() else { return };
            on_main(|a| a.set_key(Some(key)));
        });
    }

    fn edit_key(&self, mtm: MainThreadMarker) {
        self.end_capture();
        let Some(typed) = window::ask_key(mtm) else {
            return;
        };
        let key = typed.trim().to_string();
        self.keychain.exec_async(move || {
            let saved = key::save(&key);
            on_main(move |a| match saved {
                Ok(()) => a.set_key(Some(key).filter(|key| !key.is_empty())),
                Err(e) => alert_soon(e),
            });
        });
    }

    fn edit_words(
        &self,
        name: &str,
        list: fn(&mut store::Config) -> &mut Vec<words::Entry>,
        mtm: MainThreadMarker,
    ) {
        self.end_capture();
        let mut title = name.to_string();
        let mut lines = words::show(list(&mut self.config.borrow_mut()));
        while let Some(typed) = window::edit_lines(name, &title, &lines, mtm) {
            match words::parse(&typed) {
                Ok(entries) => return self.change(|c| *list(c) = entries),
                Err(line) => title = format!("Line {line} needs words on both sides of ="),
            }
            lines = typed;
        }
    }

    fn ask_to_paste(&self, mtm: MainThreadMarker) {
        if window::explain_pasting(mtm) {
            paste::request();
            open_privacy("Privacy_Accessibility");
        }
    }

    fn paste_failed(&self) {
        if !self.recording() {
            self.pill.message("Couldn't paste. Press ⌘V");
        }
    }

    fn ask_for_mic(&self) {
        let done = RcBlock::new(|allowed: Bool| {
            eprintln!("microphone allowed: {}", allowed.as_bool());
            on_main(App::refresh);
        });
        if let Some(audio) = unsafe { AVMediaTypeAudio } {
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &done) };
        }
    }

    fn open_window(&self, delegate: &Delegate) {
        let mtm = delegate.mtm();
        if self.window.borrow().is_none() {
            *self.mics.borrow_mut() = audio::devices();
            let w = window::Window::open(self, delegate, mtm);
            *self.window.borrow_mut() = Some(w);
            if self.key.borrow().is_none() {
                self.load_key();
            }
        }
        self.refresh();
        show_in_dock(true);
        if let Some(w) = self.window.borrow().as_ref() {
            w.front(mtm);
        }
    }

    fn end_capture(&self) {
        let Some(monitor) = self.capture.take() else {
            return;
        };
        unsafe { NSEvent::removeMonitor(&monitor) };
        self.set_hotkey();
        self.refresh();
    }
}

fn latest(polish: &Mutex<tidy::Polish>) -> MutexGuard<'_, tidy::Polish> {
    polish.lock().unwrap_or_else(PoisonError::into_inner)
}

fn note(problem: Option<tidy::Problem>, pasting: bool) -> Option<String> {
    let problem = problem.map(tidy::Problem::words);
    if pasting {
        problem.map(Into::into)
    } else {
        Some(format!("{}. Press ⌘V", problem.unwrap_or("Copied")))
    }
}

fn all_words(written: impl Iterator<Item = Written>) -> String {
    let words: Vec<String> = written
        .flatten()
        .map(|(text, _)| text)
        .filter(|text| !text.is_empty())
        .collect();
    words.join(" ")
}

fn alert_soon(message: String) {
    let show = RcBlock::new(move || {
        if let Some(mtm) = MainThreadMarker::new() {
            window::alert(&message, mtm);
        }
    });
    // SAFETY: the block is made and run on the main thread.
    unsafe { NSRunLoop::mainRunLoop().performBlock(&show) };
}

fn add_item(
    menu: &NSMenu,
    title: &str,
    action: Option<objc2::runtime::Sel>,
    key: &str,
    mtm: MainThreadMarker,
) {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            action,
            &NSString::from_str(key),
        )
    };
    menu.addItem(&item);
}

fn combo_from(event: &NSEvent) -> hotkey::Combo {
    let flags = event.modifierFlags();
    let mods = [
        (NSEventModifierFlags::Command, hotkey::COMMAND),
        (NSEventModifierFlags::Shift, hotkey::SHIFT),
        (NSEventModifierFlags::Option, hotkey::OPTION),
        (NSEventModifierFlags::Control, hotkey::CONTROL),
    ];
    let mods = mods
        .iter()
        .filter(|(flag, _)| flags.contains(*flag))
        .map(|(_, bit)| bit)
        .sum();
    hotkey::Combo {
        key: event.keyCode(),
        mods,
    }
}

fn login_enabled() -> bool {
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

/// Sotto is only in the Dock and in Cmd+Tab while its window is open. The menu
/// bar icon always stays.
fn show_in_dock(show: bool) {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).setActivationPolicy(if show {
            NSApplicationActivationPolicy::Regular
        } else {
            NSApplicationActivationPolicy::Accessory
        });
    }
}

fn open_privacy(pane: &str) {
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(&url)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

pub struct Ivars;

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SottoDelegate"]
    #[ivars = Ivars]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self, _: &NSNotification) {
            self.with(|a| {
                a.share_polish();
                a.set_hotkey();
                a.refresh();
                if a.model().ready() {
                    a.speech.warm(); // the first load ever takes seconds, so do it early
                }
                if a.config.borrow().tidy {
                    a.load_key();
                }
                if audio::permission() == audio::Permission::NotAsked {
                    a.ask_for_mic();
                }
                if !a.model().ready() {
                    a.start_download();
                }
                if !launched_at_login() {
                    a.open_window(self);
                }
            });
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn quitting(&self, _: &NSNotification) {
            self.with(App::quit);
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopened(&self, _: &NSApplication, _: bool) -> bool {
            self.with(|a| a.open_window(self));
            false
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn closing(&self, _: &NSNotification) {
            self.with(App::end_capture);
            // Dropping it now would free the window while it is still closing.
            on_main(|a| {
                drop(a.window.take());
                show_in_dock(false);
            });
        }
    }

    impl Delegate {
        #[unsafe(method(appSwitched:))]
        fn app_switched(&self, _: &NSNotification) {
            // Coming back from System Settings, the permission may have changed.
            self.with(|a| {
                if a.window.borrow().is_some() {
                    a.refresh();
                }
            });
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _: &AnyObject) {
            self.with(|a| a.open_window(self));
        }

        #[unsafe(method(copyLast:))]
        fn copy_last(&self, _: &AnyObject) {
            self.with(|a| a.last_text.borrow().iter().for_each(|t| paste::copy(t)));
        }

        #[unsafe(method(fixClicked:))]
        fn fix(&self, _: &AnyObject) {
            self.with(|a| match a.status().1 {
                Some(Fix::AllowMic) => a.ask_for_mic(),
                Some(Fix::OpenMicSettings) => open_privacy("Privacy_Microphone"),
                Some(Fix::Download) => a.start_download(),
                Some(Fix::AddKey) => a.edit_key(self.mtm()),
                Some(Fix::AllowPasting) => a.ask_to_paste(self.mtm()),
                None => a.refresh(),
            });
        }

        #[unsafe(method(keyClicked:))]
        fn key_clicked(&self, _: &AnyObject) {
            self.with(|a| {
                if a.capturing() {
                    return a.end_capture();
                }
                // Let go of the current shortcut, so it can be pressed here too.
                drop(a.hotkey.take());
                let block = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
                    let combo = combo_from(unsafe { event.as_ref() });
                    // Later, because this handler can't remove itself.
                    on_main(move |a| {
                        if combo.is_safe() {
                            a.config.borrow_mut().shortcut = combo;
                            store::save(&a.config.borrow());
                            a.end_capture();
                        } else if combo.key == hotkey::ESCAPE {
                            a.end_capture();
                        }
                    });
                    std::ptr::null_mut()
                });
                *a.capture.borrow_mut() = unsafe {
                    NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block)
                };
                a.refresh();
            });
        }

        #[unsafe(method(pasteChanged:))]
        fn paste_changed(&self, switch: &NSSwitch) {
            let on = switch.state() == NSControlStateValueOn;
            self.with(|a| a.change(|c| c.auto_paste = on));
        }

        #[unsafe(method(tidyChanged:))]
        fn tidy_changed(&self, switch: &NSSwitch) {
            let on = switch.state() == NSControlStateValueOn;
            self.with(|a| {
                a.change(|c| c.tidy = on);
                if on && a.key.borrow().is_none() {
                    a.load_key();
                }
            });
        }

        #[unsafe(method(groqKeyClicked:))]
        fn groq_key_clicked(&self, _: &AnyObject) {
            self.with(|a| a.edit_key(self.mtm()));
        }

        #[unsafe(method(dictionaryClicked:))]
        fn dictionary_clicked(&self, _: &AnyObject) {
            self.with(|a| a.edit_words("Dictionary", |c| &mut c.dictionary, self.mtm()));
        }

        #[unsafe(method(snippetsClicked:))]
        fn snippets_clicked(&self, _: &AnyObject) {
            self.with(|a| a.edit_words("Snippets", |c| &mut c.snippets, self.mtm()));
        }

        #[unsafe(method(micChanged:))]
        fn mic_changed(&self, popup: &NSPopUpButton) {
            let index = popup.indexOfSelectedItem();
            self.with(|a| {
                let id = usize::try_from(index - 1).ok().and_then(|i| Some(a.mics.borrow().get(i)?.0.clone()));
                a.change(|c| c.mic = id);
            });
        }

        #[unsafe(method(modelChanged:))]
        fn model_changed(&self, popup: &NSPopUpButton) {
            let Some(model) = models::MODELS.get(popup.indexOfSelectedItem() as usize) else { return };
            self.with(|a| {
                // One download at a time keeps its progress honest.
                if a.download.borrow().is_some() {
                    return a.refresh();
                }
                a.change(|c| c.model = model.id.into());
                a.speech.set_model(model.path());
                if !model.ready() {
                    a.start_download();
                }
            });
        }

        #[unsafe(method(loginChanged:))]
        fn login_changed(&self, _: &AnyObject) {
            let service = unsafe { SMAppService::mainAppService() };
            let result = unsafe {
                if login_enabled() { service.unregisterAndReturnError() } else { service.registerAndReturnError() }
            };
            if let Err(e) = result {
                window::alert(&e.localizedDescription().to_string(), self.mtm());
            }
            self.with(App::refresh);
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars);
        unsafe { msg_send![super(this), init] }
    }

    fn with(&self, f: impl FnOnce(&App)) {
        let _ = self.ivars();
        APP.with(|a| a.get().map(f));
    }
}

/// macOS marks login launches, so the window doesn't pop up every morning.
fn launched_at_login() -> bool {
    const PROP_DATA: u32 = u32::from_be_bytes(*b"prdt");
    const LOGIN_ITEM: u32 = u32::from_be_bytes(*b"lgit");
    let Some(event) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else {
        return false;
    };
    // SAFETY: both methods exist on NSAppleEventDescriptor with these types.
    unsafe {
        let data: Option<Retained<NSAppleEventDescriptor>> =
            msg_send![&event, paramDescriptorForKeyword: PROP_DATA];
        data.is_some_and(|d| {
            let code: u32 = msg_send![&d, enumCodeValue];
            code == LOGIN_ITEM
        })
    }
}

fn main() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let ns_app = NSApplication::sharedApplication(mtm);
    show_in_dock(false);

    transcribe_cpp::disable_logging();
    hotkey::listen(|e| {
        let at = Instant::now();
        on_main(move |a| a.key_event(e, at))
    });

    let config = store::load();
    // A bad model is replaced straight away.
    let check = |path: &Path| {
        models::check(path).inspect_err(|e| {
            eprintln!("speech model: {e}");
            on_main(|a| {
                if !a.model().ready() {
                    a.start_download();
                }
            });
        })
    };
    let speech = Arc::new(speech::Speech::new(
        models::find(&config.model).path(),
        check,
    ));
    let status_item =
        NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = status_item.button(mtm) {
        button.setImage(window::menu_icon().as_deref());
    }
    let polish = Arc::default();
    let asking = Arc::default();
    let (tell, written) = mpsc::channel();
    let app = App {
        config: RefCell::new(config),
        pill: pill::Pill::new(mtm),
        recorder: recorder(
            speech.clone(),
            Arc::clone(&polish),
            Arc::clone(&asking),
            tell,
        ),
        speech,
        hotkey: RefCell::default(),
        talk: RefCell::default(),
        hotkey_error: RefCell::default(),
        escape: RefCell::default(),
        download: RefCell::default(),
        download_error: RefCell::default(),
        last_text: RefCell::default(),
        being_written: Cell::default(),
        key: RefCell::default(),
        polish,
        asking,
        written,
        keychain: DispatchQueue::new("Sotto keychain", DispatchQueueAttr::SERIAL),
        window: RefCell::default(),
        capture: RefCell::default(),
        mics: RefCell::default(),
        status_item,
    };
    APP.with(|a| a.set(app).ok());

    let delegate = Delegate::new(mtm);
    ns_app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    unsafe {
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .addObserver_selector_name_object(
                &delegate,
                sel!(appSwitched:),
                Some(NSWorkspaceDidActivateApplicationNotification),
                None,
            );
    }

    let bar = NSMenu::new(mtm);
    let holder = NSMenuItem::new(mtm);
    let menu = NSMenu::new(mtm);
    add_item(&menu, "Settings…", Some(sel!(openSettings:)), ",", mtm);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&menu, "Hide Sotto", Some(sel!(hide:)), "h", mtm);
    add_item(&menu, "Close Window", Some(sel!(performClose:)), "w", mtm);
    add_item(&menu, "Quit Sotto", Some(sel!(terminate:)), "q", mtm);
    holder.setSubmenu(Some(&menu));
    bar.addItem(&holder);
    let holder = NSMenuItem::new(mtm);
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Edit"));
    add_item(&menu, "Undo", Some(sel!(undo:)), "z", mtm);
    add_item(&menu, "Redo", Some(sel!(redo:)), "Z", mtm);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&menu, "Cut", Some(sel!(cut:)), "x", mtm);
    add_item(&menu, "Copy", Some(sel!(copy:)), "c", mtm);
    add_item(&menu, "Paste", Some(sel!(paste:)), "v", mtm);
    add_item(&menu, "Select All", Some(sel!(selectAll:)), "a", mtm);
    holder.setSubmenu(Some(&menu));
    bar.addItem(&holder);
    ns_app.setMainMenu(Some(&bar));

    ns_app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use tidy::Problem;

    #[test]
    fn every_dictation_still_waiting_is_kept_when_quitting() {
        let waiting = [
            Ok(("First one.".into(), None)),
            Err("no model".into()),
            Ok((String::new(), None)),
            Ok(("Second one.".into(), Some(tidy::Problem::Failed))),
        ];
        assert_eq!(all_words(waiting.into_iter()), "First one. Second one.");
        assert_eq!(all_words([].into_iter()), "");
    }

    #[test]
    fn the_pill_says_why_words_are_untidied_and_when_to_paste() {
        let note = |problem, pasting| note(problem, pasting).unwrap_or_default();
        assert_eq!(note(None, true), "");
        assert_eq!(note(None, false), "Copied. Press ⌘V");
        assert_eq!(note(Some(Problem::Offline), true), "No tidy");
        assert_eq!(note(Some(Problem::Offline), false), "No tidy. Press ⌘V");
        assert_eq!(
            note(Some(Problem::NoKey), false),
            "No tidy: add your Groq key. Press ⌘V"
        );
    }
}
