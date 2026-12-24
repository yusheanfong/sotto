//! Drives the pill with a fake voice, then exits by itself:
//! `cargo run --example pill_demo -- <state> [seconds] [shot.png shot_time]`
//! States: quiet, talking, handsfree, writing, message, hidden, cycle, stress, focus.
//! The screenshot holds the pill's own window only, which needs no Screen Recording permission.

#[path = "../src/pill.rs"]
mod pill;

use std::cell::Cell;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBitmapImageFileType, NSBitmapImageRep,
    NSWorkspace,
};
use objc2_core_graphics::{CGRectNull, CGWindowImageOption, CGWindowListOption};
use objc2_foundation::{NSDictionary, NSString, NSTimer};
use pill::Pill;

const TICK: f64 = 0.03;

/// The mockup's fake voice: syllables with natural pauses.
fn voice(t: f64) -> f32 {
    let p = t % 2.7;
    if p > 1.95 {
        return 0.0;
    }
    let syllable = (t * 8.3).sin().abs() * 0.7 + (t * 13.7 + 1.0).sin().abs() * 0.3;
    let swell = 0.55 + 0.45 * (t * 2.1 + 0.6).sin().powi(2);
    (syllable * swell * ((1.95 - p) * 6.0).min(1.0)).min(1.0) as f32
}

fn save_shot(app: &NSApplication, path: &str) {
    let Some(window) = app.windows().firstObject() else {
        return;
    };
    #[allow(deprecated)] // the replacement, ScreenCaptureKit, asks for permission
    let image = objc2_core_graphics::CGWindowListCreateImage(
        // SAFETY: constant that means "just the window's own bounds".
        unsafe { CGRectNull },
        CGWindowListOption::OptionIncludingWindow,
        window.windowNumber() as u32,
        CGWindowImageOption::BoundsIgnoreFraming | CGWindowImageOption::BestResolution,
    );
    let Some(image) = image else {
        return eprintln!("no image");
    };
    let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
    // SAFETY: no properties are passed, so there are no value types to get wrong.
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    };
    let saved = png.is_some_and(|d| d.writeToFile_atomically(&NSString::from_str(path), true));
    println!(
        "app active {}, pill has keys {}",
        app.isActive(),
        window.isKeyWindow()
    );
    println!("{path}: {}", if saved { "saved" } else { "FAILED" });
}

fn main() {
    let state = std::env::args().nth(1).unwrap_or_else(|| "cycle".into());
    let seconds: f64 = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(5.0);
    let shot = std::env::args().nth(3);
    let shot_time: f64 = std::env::args()
        .nth(4)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let pill = Pill::new(mtm);
    if state == "message" {
        pill.message("No speech heard");
    } else if state != "focus" {
        pill.show();
    }
    if state == "handsfree" {
        pill.hands_free();
    }
    for window in app.windows() {
        println!("window {} {:?}", window.windowNumber(), window.frame());
    }

    let ticks = Cell::new(0u32);
    let front = Cell::new(0);
    let tick = RcBlock::new(move |timer: NonNull<NSTimer>| {
        let n = ticks.replace(ticks.get() + 1);
        let t = f64::from(n) * TICK;
        let at = |secs: f64| n == (secs / TICK).round() as u32;
        match state.as_str() {
            "talking" | "handsfree" => pill.set_level(voice(t)),
            "writing" if at(0.5) => pill.writing(),
            "message" if n > 0 && n.is_multiple_of(33) => pill.message("No speech heard"),
            "hidden" if at(0.5) => pill.hide(),
            // Stop the fake voice too, so any CPU use left would be the pill's own.
            "hidden" if at(1.0) => {
                // SAFETY: the timer is alive while its block runs.
                unsafe { timer.as_ref() }.invalidate();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs_f64(
                        (seconds - 1.0).max(0.0),
                    ));
                    std::process::exit(0);
                });
            }
            "cycle" => {
                pill.set_level(voice(t));
                if at(2.5) {
                    pill.writing();
                } else if at(3.0) {
                    pill.message("No speech heard");
                }
            }
            // Lets the launch settle, then reports if any call moves the focus to us.
            "focus" if t >= 1.0 => {
                let workspace = NSWorkspace::sharedWorkspace();
                let now = workspace
                    .frontmostApplication()
                    .map_or(0, |a| a.processIdentifier());
                if front.replace(now) != now {
                    println!(
                        "{t:.2}s frontmost pid {now}, ours is {}",
                        std::process::id()
                    );
                }
                match n % 40 {
                    0 => pill.show(),
                    10 => pill.writing(),
                    20 => pill.message("No speech heard"),
                    30 => pill.hide(),
                    _ => {}
                }
            }
            // Every call, in a scrambled order, faster than any animation can finish.
            "stress" => match n * 7 % 11 {
                0 | 5 => pill.show(),
                1 | 6 => pill.hide(),
                2 => pill.writing(),
                3 => pill.message("No speech heard"),
                4 => pill.set_level(f32::NAN),
                _ => pill.set_level(voice(t)),
            },
            _ => {}
        }
        if let Some(path) = shot.as_deref().filter(|_| at(shot_time)) {
            save_shot(&NSApplication::sharedApplication(mtm), path);
        }
        if t >= seconds {
            std::process::exit(0);
        }
    });
    // SAFETY: created and fired on the main run loop, where the pill lives.
    let _timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(TICK, true, &tick) };
    app.run();
}
