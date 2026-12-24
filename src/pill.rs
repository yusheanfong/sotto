//! The black pill that drops from under the notch and shows your voice.
//!
//! `Motion` is the pure maths (what the pill looks like after `dt` seconds).
//! `Stage` owns the panel and its layers and copies `Motion` onto them each frame.
//! Core Animation layers are used instead of `drawRect:` so nothing is redrawn on the CPU.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSBackingStoreType, NSColor, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSPanel, NSScreen, NSStatusWindowLevel,
    NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::{CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGPath};
use objc2_foundation::{
    NSAttributedString, NSDictionary, NSObject, NSRunLoop, NSRunLoopCommonModes, NSString,
};
use objc2_quartz_core::{
    CADisplayLink, CAFrameRateRange, CALayer, CATextLayer, CATransaction, kCATruncationEnd,
};

const HEIGHT: f64 = 32.0;
const QUIET_WIDTH: f64 = 112.0;
const TALK_STRETCH: f64 = 96.0;
const WRITING_WIDTH: f64 = 92.0;
const TEXT_PAD: f64 = 20.0;
const GAP_BELOW_NOTCH: f64 = 9.0;
/// Hidden pose: this far up (behind the notch) and this small.
const HIDDEN_RISE: f64 = 42.0;
const HIDDEN_SCALE: f64 = 0.72;

/// Bars on each side of the centre one, and the distance between them.
const SIDE_BARS: usize = 24;
const BAR_GAP: f64 = 4.0;
/// How often the levels move one bar outward.
const SHIFT_EVERY: f64 = 0.05;
const MESSAGE_SECS: f64 = 1.4;

const BORDER: u32 = 0x2b302e;
const INK: u32 = 0xf4f7f5;

const PANEL_WIDTH: f64 = 480.0;
/// Room below the pill so its shadow is not cut off.
const SHADOW_ROOM: f64 = 48.0;
/// Everything is 1.5 or 2.5 pt tall, an odd number of Retina pixels. A quarter point
/// off centre puts those edges on whole pixels, so the lines stay sharp.
const AXIS: f64 = 0.25;

// ---------------------------------------------------------------- pure maths

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Listening,
    Writing,
    Message,
}

/// A value moving to `to` over `secs`. Can be redirected mid-way without a jump.
#[derive(Clone, Copy)]
struct Tween {
    from: f64,
    to: f64,
    elapsed: f64,
    secs: f64,
    curve: fn(f64) -> f64,
}

impl Tween {
    fn at(value: f64, curve: fn(f64) -> f64) -> Tween {
        Tween {
            from: value,
            to: value,
            elapsed: 0.0,
            secs: 0.0,
            curve,
        }
    }
    fn go(&mut self, to: f64, secs: f64) {
        if self.to != to {
            *self = Tween {
                from: self.value(),
                to,
                elapsed: 0.0,
                secs,
                curve: self.curve,
            };
        }
    }
    fn done(&self) -> bool {
        self.elapsed >= self.secs
    }
    fn value(&self) -> f64 {
        if self.done() {
            return self.to;
        }
        self.from + (self.to - self.from) * (self.curve)(self.elapsed / self.secs)
    }
}

/// CSS `cubic-bezier(.16, 1, .3, 1)`.
fn ease_out(x: f64) -> f64 {
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let s: f64 = (lo + hi) / 2.0;
        let r = 1.0 - s;
        if 3.0 * r * r * s * 0.16 + 3.0 * r * s * s * 0.3 + s * s * s < x {
            lo = s;
        } else {
            hi = s;
        }
    }
    1.0 - (1.0 - lo).powi(3)
}

/// The mockup's "move this fraction closer per 60 Hz frame", for any frame length.
fn closer(value: &mut f64, target: f64, per_frame: f64, dt: f64) {
    *value += (target - *value) * (1.0 - (1.0 - per_frame).powf(dt * 60.0));
}

struct Motion {
    mode: Mode,
    /// Seconds since the mode began.
    time: f64,
    level: f64,
    /// Recent levels, newest first. The newest is drawn in the centre.
    history: [f64; SIDE_BARS + 1],
    until_shift: f64,
    /// Slow-moving loudness that drives the stretch.
    loudness: f64,
    width: f64,
    text_width: f64,
    /// 0 = tucked behind the notch, 1 = in place.
    open: Tween,
    opacity: Tween,
    reduce_motion: bool,
}

impl Motion {
    fn new() -> Motion {
        Motion {
            mode: Mode::Listening,
            time: 0.0,
            level: 0.0,
            history: [0.0; SIDE_BARS + 1],
            until_shift: SHIFT_EVERY,
            loudness: 0.0,
            width: QUIET_WIDTH,
            text_width: 0.0,
            open: Tween::at(0.0, ease_out),
            opacity: Tween::at(0.0, |x| x * (2.0 - x)), // close to CSS ease-out
            reduce_motion: false,
        }
    }

    /// `fresh` = the pill was fully hidden, so it can start at its final width.
    fn enter(&mut self, mode: Mode, fresh: bool) {
        self.mode = mode;
        self.time = 0.0;
        if mode == Mode::Listening {
            self.level = 0.0;
            self.loudness = 0.0;
            self.history.fill(0.0);
            self.until_shift = SHIFT_EVERY;
        }
        if fresh {
            self.width = self.target_width();
        }
        if self.reduce_motion {
            self.open = Tween::at(1.0, ease_out);
        } else {
            self.open.go(1.0, 0.38);
        }
        self.opacity.go(1.0, 0.1);
    }

    fn leave(&mut self) {
        if !self.reduce_motion {
            self.open.go(0.0, 0.3);
        }
        self.opacity.go(0.0, 0.14);
    }

    /// True once the hide animation has finished.
    fn gone(&self) -> bool {
        self.opacity.to == 0.0 && self.opacity.done() && self.open.done()
    }

    fn target_width(&self) -> f64 {
        match self.mode {
            Mode::Listening => QUIET_WIDTH + (self.loudness * 1.7).min(1.0) * TALK_STRETCH,
            Mode::Writing => WRITING_WIDTH,
            Mode::Message => self.text_width + 2.0 * TEXT_PAD,
        }
    }

    fn step(&mut self, dt: f64) {
        self.time += dt;
        self.open.elapsed += dt;
        self.opacity.elapsed += dt;
        if self.mode == Mode::Listening {
            self.until_shift -= dt;
            while self.until_shift <= 0.0 {
                self.until_shift += SHIFT_EVERY;
                self.history.copy_within(..SIDE_BARS, 1);
            }
            closer(&mut self.history[0], self.level, 0.55, dt);
            let rate = if self.level > self.loudness {
                0.16
            } else {
                0.035
            };
            closer(&mut self.loudness, self.level, rate, dt);
        }
        let target = self.target_width();
        closer(&mut self.width, target, 0.14, dt);
        if self.mode == Mode::Message && self.time >= MESSAGE_SECS {
            self.leave();
        }
    }

    /// Half the length of the thin line; bars stay inside it too.
    fn half_line(&self) -> f64 {
        self.width / 2.0 - 14.0
    }

    /// Height and opacity of the bar `i` places from the centre, if it is tall enough to see.
    fn bar(&self, i: usize) -> Option<(f64, f64)> {
        let (x, half) = (i as f64 * BAR_GAP, self.half_line());
        if self.mode != Mode::Listening || x > half {
            return None;
        }
        let level = self.history[i];
        let taper = (1.0 - x / (half + 6.0)).max(0.0).sqrt();
        let height = level * 22.0 * (0.3 + 0.7 * taper);
        (height >= 1.6).then(|| (height, 0.45 + 0.55 * (level * 1.3).min(1.0)))
    }

    /// Centre of the bright segment that slides along the line while writing.
    fn sweep(&self, segment: f64) -> f64 {
        if self.reduce_motion {
            return 0.0;
        }
        -(self.half_line() - segment / 2.0) * (self.time * 5.0).cos()
    }

    /// Text waits until the pill has nearly reached its size, so it never spills out.
    fn text_opacity(&self) -> f64 {
        if self.mode != Mode::Message {
            return 0.0;
        }
        (1.0 - (self.width - self.target_width()).abs() / TEXT_PAD).max(0.0)
    }
}

// ------------------------------------------------------------------- drawing

struct Layers {
    /// Carries the slide, scale and fade. Its origin is the pill's centre.
    root: Retained<CALayer>,
    body: Retained<CALayer>,
    line: Retained<CALayer>,
    segment: Retained<CALayer>,
    /// (places from the centre, layer)
    bars: Vec<(usize, Retained<CALayer>)>,
    text: Retained<CATextLayer>,
}

fn size(width: f64, height: f64) -> CGRect {
    CGRect::new(CGPoint::ZERO, CGSize::new(width, height))
}

fn rgb(hex: u32) -> objc2_core_foundation::CFRetained<CGColor> {
    let part = |shift: u32| f64::from(hex >> shift & 0xff) / 255.0;
    CGColor::new_srgb(part(16), part(8), part(0), 1.0)
}

impl Layers {
    fn new() -> Layers {
        let root = CALayer::new();

        let body = CALayer::new();
        body.setBackgroundColor(Some(&rgb(0x050606)));
        body.setBorderColor(Some(&rgb(BORDER)));
        body.setBorderWidth(1.0);
        body.setCornerRadius(HEIGHT / 2.0);
        body.setShadowColor(Some(&rgb(0x000000)));
        body.setShadowOpacity(0.42);
        body.setShadowOffset(CGSize::new(0.0, -8.0));
        body.setShadowRadius(11.0); // CSS blur of 22px = 11 pt here
        root.addSublayer(&body);

        let ink = rgb(INK);
        let stroke = |thickness: f64, x: f64| {
            let layer = CALayer::new();
            layer.setBackgroundColor(Some(&ink));
            layer.setCornerRadius(thickness / 2.0);
            layer.setPosition(CGPoint::new(x, AXIS));
            root.addSublayer(&layer);
            layer
        };
        let line = stroke(1.5, 0.0);
        let segment = stroke(2.5, 0.0);
        let side = SIDE_BARS as isize;
        let bars = (-side..=side)
            .map(|i| (i.unsigned_abs(), stroke(2.0, i as f64 * BAR_GAP)))
            .collect();

        let text = CATextLayer::new();
        // SAFETY: AppKit/QuartzCore constants, always present.
        text.setTruncationMode(unsafe { kCATruncationEnd });
        root.addSublayer(&text);

        Layers {
            root,
            body,
            line,
            segment,
            bars,
            text,
        }
    }

    fn outline(&self, hex: u32) {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.body.setBorderColor(Some(&rgb(hex)));
        CATransaction::commit();
    }

    fn draw(&self, m: &Motion) {
        CATransaction::begin();
        // We animate ourselves; without this every change would also get a 0.25 s ease.
        CATransaction::setDisableActions(true);

        let open = m.open.value();
        let scale = HIDDEN_SCALE + (1.0 - HIDDEN_SCALE) * open;
        self.root.setAffineTransform(CGAffineTransform {
            a: scale,
            b: 0.0,
            c: 0.0,
            d: scale,
            tx: 0.0,
            ty: HIDDEN_RISE * (1.0 - open),
        });
        self.root.setOpacity(m.opacity.value() as f32);

        let bounds = size(m.width, HEIGHT);
        self.body.setBounds(bounds);
        // An explicit outline spares the window server from tracing the shadow every frame.
        // SAFETY: a null transform is allowed, and the radius is at most half of each side.
        let outline = unsafe {
            CGPath::with_rounded_rect(bounds, HEIGHT / 2.0, HEIGHT / 2.0, std::ptr::null())
        };
        self.body.setShadowPath(Some(&outline));

        self.line.setBounds(size(2.0 * m.half_line(), 1.5));
        self.line.setOpacity(match m.mode {
            Mode::Listening => 0.62,
            Mode::Writing => 0.3,
            Mode::Message => 0.0,
        });

        const SEGMENT: f64 = 22.0;
        self.segment.setHidden(m.mode != Mode::Writing);
        self.segment.setBounds(size(SEGMENT, 2.5));
        self.segment
            .setPosition(CGPoint::new(m.sweep(SEGMENT), AXIS));

        for (i, layer) in &self.bars {
            let bar = m.bar(*i);
            layer.setHidden(bar.is_none());
            if let Some((height, opacity)) = bar {
                layer.setBounds(size(2.0, height));
                layer.setOpacity(opacity as f32);
            }
        }

        self.text.setOpacity(m.text_opacity() as f32);
        CATransaction::commit();
    }

    /// Sets the message and returns the width it takes.
    fn set_text(&self, text: &str) -> f64 {
        let font = NSFont::systemFontOfSize(12.0);
        let color = NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from(0xa3) / 255.0,
            f64::from(0xaa) / 255.0,
            f64::from(0xa7) / 255.0,
            1.0,
        );
        // SAFETY: the keys are AppKit constants and each value has the type its key expects.
        let styled = unsafe {
            let attributes = NSDictionary::<NSString, AnyObject>::from_slices(
                &[NSFontAttributeName, NSForegroundColorAttributeName],
                &[font.as_ref(), color.as_ref()],
            );
            NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes)
        };
        let measured = styled.size();
        // Even whole points keep the glyphs on the pixel grid once centred.
        let width = ((measured.width / 2.0).ceil() * 2.0).min(PANEL_WIDTH - 120.0);
        let height = (measured.height / 2.0).ceil() * 2.0;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: CATextLayer accepts an attributed string.
        unsafe { self.text.setString(Some(&styled)) };
        self.text.setBounds(size(width, height));
        CATransaction::commit();
        width
    }
}

// -------------------------------------------------------------- panel + timer

struct StageState {
    panel: Retained<NSPanel>,
    layers: Layers,
    motion: RefCell<Motion>,
    /// Exists only while the pill is visible, so a hidden pill costs nothing.
    link: RefCell<Option<Retained<CADisplayLink>>>,
    last_frame: Cell<Option<f64>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing rules and Stage does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = StageState]
    struct Stage;

    impl Stage {
        #[unsafe(method(frame:))]
        fn frame(&self, link: &CADisplayLink) {
            let now = link.timestamp();
            // The cap stops a stall (sleep, busy app) from skipping the whole animation.
            let dt = self.ivars().last_frame.replace(Some(now)).map_or(0.0, |t| (now - t).clamp(0.0, 0.1));
            let mut motion = self.ivars().motion.borrow_mut();
            motion.step(dt);
            self.ivars().layers.draw(&motion);
            let gone = motion.gone();
            drop(motion);
            if gone {
                self.stop();
            }
        }
    }
);

impl Stage {
    fn new(mtm: MainThreadMarker) -> Retained<Stage> {
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            size(PANEL_WIDTH, 100.0),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: we hold the panel in a Retained, so AppKit must not release it on close.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false); // drawn by the body layer, so it follows the animation
        panel.setIgnoresMouseEvents(true);
        panel.setHidesOnDeactivate(false); // panels vanish with an inactive app by default
        // Without this macOS adds its own zoom on top of our drop-down.
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        panel.setLevel(NSStatusWindowLevel); // one above the menu bar
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );

        let layers = Layers::new();
        if let Some(view) = panel.contentView() {
            view.setWantsLayer(true);
            if let Some(layer) = view.layer() {
                layer.addSublayer(&layers.root);
            }
        }

        let this = Stage::alloc(mtm).set_ivars(StageState {
            panel,
            layers,
            motion: RefCell::new(Motion::new()),
            link: RefCell::new(None),
            last_frame: Cell::new(None),
        });
        // SAFETY: plain NSObject init.
        unsafe { msg_send![super(this), init] }
    }

    fn running(&self) -> bool {
        self.ivars().link.borrow().is_some()
    }

    fn enter(&self, mode: Mode) {
        let s = self.ivars();
        self.place();
        s.layers.outline(BORDER);
        let reduce = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        {
            let mut motion = s.motion.borrow_mut();
            motion.reduce_motion = reduce;
            motion.enter(mode, !self.running());
            s.layers.draw(&motion);
        }
        self.start();
    }

    /// Puts the panel at the top of the right screen. Done on every show: displays change.
    fn place(&self) {
        let s = self.ivars();
        let mtm = self.mtm();
        let screens = NSScreen::screens(mtm);
        let notched = screens.iter().find(|s| s.safeAreaInsets().top > 0.0);
        let Some(screen) = notched.or_else(|| NSScreen::mainScreen(mtm)) else {
            return; // no display attached; the pill just is not seen
        };
        let frame = screen.frame();
        let top = frame.origin.y + frame.size.height;
        let notch = screen.safeAreaInsets().top;
        let covered = if notch > 0.0 {
            notch
        } else {
            let usable = screen.visibleFrame();
            top - (usable.origin.y + usable.size.height) // the menu bar
        };
        let pill_top = covered + GAP_BELOW_NOTCH;
        let height = (pill_top + HEIGHT + SHADOW_ROOM).ceil();
        // The notch is always in the middle of its screen.
        let left = (frame.origin.x + (frame.size.width - PANEL_WIDTH) / 2.0).round();
        s.panel.setFrame_display(
            CGRect::new(
                CGPoint::new(left, top - height),
                CGSize::new(PANEL_WIDTH, height),
            ),
            false,
        );
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        s.layers.root.setPosition(CGPoint::new(
            PANEL_WIDTH / 2.0,
            height - pill_top - HEIGHT / 2.0,
        ));
        s.layers.text.setContentsScale(screen.backingScaleFactor());
        CATransaction::commit();
    }

    fn start(&self) {
        let s = self.ivars();
        // Not makeKey: the app being typed in must keep the focus.
        s.panel.orderFrontRegardless();
        if self.running() {
            return;
        }
        let Some(view) = s.panel.contentView() else {
            return;
        };
        // SAFETY: `frame:` exists above and takes the link. The link keeps `self` alive
        // until `stop` invalidates it.
        let link = unsafe { view.displayLinkWithTarget_selector(self, sel!(frame:)) };
        // 60 is plenty for this, and halves the work on 120 Hz displays.
        link.setPreferredFrameRateRange(CAFrameRateRange {
            minimum: 30.0,
            maximum: 60.0,
            preferred: 60.0,
        });
        // Common modes: keep moving while a menu is open or a window is dragged.
        // SAFETY: main run loop, constant mode name.
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::currentRunLoop(), NSRunLoopCommonModes) };
        s.last_frame.set(None);
        s.link.replace(Some(link));
    }

    fn stop(&self) {
        if let Some(link) = self.ivars().link.take() {
            link.invalidate();
        }
        self.ivars().panel.orderOut(None);
    }
}

// ----------------------------------------------------------------- public API

pub struct Pill {
    stage: Retained<Stage>,
}

impl Pill {
    pub fn new(mtm: MainThreadMarker) -> Pill {
        Pill {
            stage: Stage::new(mtm),
        }
    }

    /// Drops down in the listening state with an empty history.
    pub fn show(&self) {
        self.stage.enter(Mode::Listening);
    }

    pub fn hands_free(&self) {
        self.stage.ivars().layers.outline(INK);
    }

    /// Voice level, 0..1.
    pub fn set_level(&self, v: f32) {
        // Core Animation throws on NaN sizes, so never let one in.
        let level = if v.is_finite() {
            f64::from(v.clamp(0.0, 1.0))
        } else {
            0.0
        };
        self.stage.ivars().motion.borrow_mut().level = level;
    }

    /// The key was released; text is on its way.
    pub fn writing(&self) {
        self.stage.enter(Mode::Writing);
    }

    /// Shows a short text, then hides by itself.
    pub fn message(&self, text: &str) {
        let width = self.stage.ivars().layers.set_text(text);
        self.stage.ivars().motion.borrow_mut().text_width = width;
        self.stage.enter(Mode::Message);
    }

    pub fn hide(&self) {
        if self.stage.running() {
            self.stage.ivars().motion.borrow_mut().leave();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(m: &mut Motion, secs: f64, fps: f64) {
        for _ in 0..(secs * fps).round() as usize {
            m.step(1.0 / fps);
        }
    }

    fn talking() -> Motion {
        let mut m = Motion::new();
        m.enter(Mode::Listening, true);
        m.level = 0.8;
        m
    }

    #[test]
    fn curve_matches_css() {
        assert!(ease_out(0.0) < 1e-6);
        assert!((ease_out(1.0) - 1.0).abs() < 1e-6);
        // Solved by hand: at s = 0.5, x = 0.2975 and y = 0.875.
        assert!((ease_out(0.2975) - 0.875).abs() < 1e-4);
    }

    #[test]
    fn stretches_with_voice_and_settles_when_quiet() {
        let mut m = talking();
        run(&mut m, 2.0, 60.0);
        assert!((m.width - 208.0).abs() < 1.0, "{}", m.width);
        m.level = 0.0;
        run(&mut m, 5.0, 60.0);
        assert!((m.width - 112.0).abs() < 0.5, "{}", m.width);
        assert_eq!(m.bar(0), None);
    }

    #[test]
    fn same_result_at_any_frame_rate() {
        let (mut slow, mut fast) = (talking(), talking());
        run(&mut slow, 0.5, 30.0);
        run(&mut fast, 0.5, 120.0);
        assert!(
            (slow.width - fast.width).abs() < 3.0,
            "{} {}",
            slow.width,
            fast.width
        );
        assert!((slow.loudness - fast.loudness).abs() < 1e-9);
    }

    #[test]
    fn bars_grow_from_the_centre_outward() {
        let mut m = talking();
        run(&mut m, 0.12, 60.0);
        assert!(m.bar(0).is_some());
        assert_eq!(m.bar(8), None);
        run(&mut m, 1.0, 60.0);
        let (centre, edge) = (m.bar(0).unwrap().0, m.bar(15).unwrap().0);
        assert!(centre > edge && centre <= 22.0, "{centre} {edge}");
    }

    #[test]
    fn message_hides_itself_unless_replaced() {
        let mut m = Motion::new();
        m.enter(Mode::Message, true);
        run(&mut m, 1.3, 60.0);
        assert_eq!(m.opacity.to, 1.0);
        run(&mut m, 0.6, 60.0);
        assert!(m.gone());

        m.enter(Mode::Message, true);
        run(&mut m, 1.0, 60.0);
        m.enter(Mode::Listening, false);
        run(&mut m, 5.0, 60.0);
        assert!(!m.gone());
    }

    #[test]
    fn interrupted_hide_continues_without_a_jump() {
        let mut m = talking();
        run(&mut m, 1.0, 60.0);
        m.leave();
        run(&mut m, 0.05, 60.0);
        let before = m.open.value();
        assert!(before > 0.0 && before < 1.0);
        m.enter(Mode::Listening, false);
        assert!((m.open.value() - before).abs() < 1e-9);
        run(&mut m, 1.0, 60.0);
        assert!(!m.gone() && m.open.value() == 1.0);
        m.leave();
        m.leave();
        run(&mut m, 0.4, 60.0);
        assert!(m.gone());
    }

    #[test]
    fn reduce_motion_only_fades() {
        let mut m = Motion::new();
        m.reduce_motion = true;
        m.enter(Mode::Writing, true);
        assert_eq!(m.open.value(), 1.0);
        run(&mut m, 0.4, 60.0);
        assert_eq!(m.sweep(22.0), 0.0);
        m.leave();
        assert_eq!(m.open.value(), 1.0);
        run(&mut m, 0.2, 60.0);
        assert!(m.gone());
    }
}
