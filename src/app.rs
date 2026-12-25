//! The window: input, page-turn animation, menus.
use crate::book::{Book, Frag, Toc};
use crate::engine::{Engine, Hit, Loc, Pic, Side};
use crate::layout::{Cfg, theme};
use crate::state::{State, Turn};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_core_graphics::{CGColor, CGImage};
use objc2_foundation::*;
use objc2_quartz_core::*;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Instant;

const FONTS: &[&str] = &["Iowan Old Style", "Charter", "Georgia", "Palatino", "Baskerville", "Hoefler Text", "Times New Roman", "Avenir Next", "Helvetica Neue", "Verdana"];
const THEMES: &[&str] = &["Match System", "Paper", "White", "Sepia", "Dark"];
const LEADINGS: &[(&str, f64)] = &[("Tight", 1.3), ("Normal", 1.45), ("Loose", 1.65)];
const TURNS: &[&str] = &["Flip", "Slide", "None"];
/// Places in the row of buttons, and the row's size.
const BOOKS: usize = 0;
const CONTENTS: usize = 1;
const FIND: usize = 2;
const LOOKS: usize = 3;
const BAR: NSSize = NSSize::new(4.0 * 32.0 + 8.0, 28.0);

#[derive(Clone, Copy, PartialEq)]
enum Asking { Find, Position }

struct App {
    st: State, book: Option<Arc<Book>>, path: String, eng: Option<Arc<Engine>>, loc: Loc,
    /// The exact position being read. Survives resizing and font changes, unlike a page number.
    anchor: (usize, u32),
    back: Vec<(usize, u32)>, toc: Vec<Toc>, hit: Option<Hit>, query: String, asking: Asking,
    worker: mpsc::Sender<(Arc<Engine>, Loc, bool)>,
    turned: Option<Instant>, turns: u32, loads: u32,
}

pub struct Ivars {
    app: RefCell<App>, stage: Retained<CALayer>, left: Retained<CALayer>, right: Retained<CALayer>, spine: Retained<CAGradientLayer>,
    leaves: RefCell<Vec<Retained<CALayer>>>, flight: Cell<u32>, label: Retained<NSTextField>, field: Retained<NSSearchField>,
    swipe: Cell<(f64, bool)>, wheel: Cell<Option<Instant>>, size: Cell<NSSize>,
    /// Books, contents, find and appearance. They sit in the title bar, or on the page in full screen.
    bar: Retained<NSView>, buttons: Vec<Retained<NSButton>>, holder: Retained<NSView>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "BookstackerView"]
    #[ivars = Ivars]
    pub struct View;

    unsafe impl NSObjectProtocol for View {}

    impl View {
        #[unsafe(method(acceptsFirstResponder))] fn accepts_first(&self) -> bool { true }
        #[unsafe(method(mouseDownCanMoveWindow))] fn can_move(&self) -> bool { false }
        #[unsafe(method(acceptsFirstMouse:))] fn first_mouse(&self, _: Option<&NSEvent>) -> bool { false }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, s: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: s] };
            if s != self.ivars().size.replace(s) { self.rebuild() }
        }
        #[unsafe(method(viewDidChangeBackingProperties))] fn backing(&self) { self.rebuild() }
        #[unsafe(method(viewDidChangeEffectiveAppearance))] fn appearance(&self) { if self.ivars().app.borrow().st.theme == 0 { self.rebuild() } }
        #[unsafe(method(viewDidEndLiveResize))] fn end_resize(&self) { self.prefetch() }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            let k = e.charactersIgnoringModifiers().and_then(|s| s.to_string().chars().next()).unwrap_or('\0');
            let shift = e.modifierFlags().contains(NSEventModifierFlags::Shift);
            let calm = e.isARepeat();
            let rtl = self.ivars().app.borrow().book.as_ref().is_some_and(|b| b.rtl);
            match k {
                '\u{F703}' => self.turn(!rtl, calm),
                '\u{F702}' => self.turn(rtl, calm),
                ' ' => self.turn(!shift, calm),
                '\u{F701}' | '\u{F72D}' | '\r' | 'j' => self.turn(true, calm),
                '\u{F700}' | '\u{F72C}' | '\u{7F}' | 'k' => self.turn(false, calm),
                '\u{F729}' => self.jump(0, 0),
                '\u{F72B}' => self.jump(usize::MAX, u32::MAX),
                't' => self.show_contents(),
                '\u{1B}' => self.clear_hit(),
                _ => { let _: () = unsafe { msg_send![super(self), keyDown: e] }; }
            }
        }

        #[unsafe(method(mouseDown:))] fn mouse_down(&self, _: &NSEvent) {}
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) { self.click(self.convertPoint_fromView(e.locationInWindow(), None)) }

        #[unsafe(method(scrollWheel:))]
        fn scroll(&self, e: &NSEvent) { self.wheel(e) }

        #[unsafe(method(draggingEntered:))] fn drag_in(&self, _: &AnyObject) -> NSDragOperation { NSDragOperation::Copy }
        #[unsafe(method(performDragOperation:))]
        fn drop(&self, d: &AnyObject) -> bool {
            let pb: Retained<NSPasteboard> = unsafe { msg_send![d, draggingPasteboard] };
            match NSURL::URLFromPasteboard(&pb).and_then(|u| u.path()) { Some(p) => { self.open(Path::new(&p.to_string())); true } None => false }
        }

        // Menu actions.
        #[unsafe(method(bookstackerOpen:))] fn a_open(&self, _: Option<&AnyObject>) { self.choose() }
        #[unsafe(method(bookstackerRecent:))]
        fn a_recent(&self, i: &NSMenuItem) {
            let p = self.ivars().app.borrow().st.places.get(i.tag() as usize).map(|p| p.path.clone());
            if let Some(p) = p { self.open(Path::new(&p)) }
        }
        #[unsafe(method(bookstackerContents:))] fn a_contents(&self, _: Option<&AnyObject>) { self.show_contents() }
        #[unsafe(method(bookstackerBooks:))] fn a_books(&self, _: Option<&AnyObject>) { self.show_books() }
        #[unsafe(method(bookstackerLooks:))] fn a_looks(&self, _: Option<&AnyObject>) { let m = NSMenu::new(self.mtm()); looks(self.mtm(), &m); self.drop_down(&m, None, LOOKS) }
        #[unsafe(method(bookstackerFull:))] fn a_full(&self, _: &NSNotification) { self.place_bar(true) }
        #[unsafe(method(bookstackerWindowed:))] fn a_windowed(&self, _: &NSNotification) { self.place_bar(false) }
        #[unsafe(method(bookstackerGo:))]
        fn a_go(&self, i: &NSMenuItem) {
            let t = self.ivars().app.borrow().toc.get(i.tag() as usize).cloned();
            if let Some(t) = t { self.hide_field(); self.follow(t.sec, &t.frag) }
        }
        #[unsafe(method(bookstackerNext:))] fn a_next(&self, _: Option<&AnyObject>) { self.turn(true, false) }
        #[unsafe(method(bookstackerPrevious:))] fn a_prev(&self, _: Option<&AnyObject>) { self.turn(false, false) }
        #[unsafe(method(bookstackerNextChapter:))] fn a_nextc(&self, _: Option<&AnyObject>) { self.chapter(true) }
        #[unsafe(method(bookstackerPreviousChapter:))] fn a_prevc(&self, _: Option<&AnyObject>) { self.chapter(false) }
        #[unsafe(method(bookstackerBack:))]
        fn a_back(&self, _: Option<&AnyObject>) { let b = self.ivars().app.borrow_mut().back.pop(); if let Some((s, o)) = b { self.go(s, o) } }
        #[unsafe(method(bookstackerFind:))] fn a_find(&self, _: Option<&AnyObject>) { self.ask(Asking::Find) }
        #[unsafe(method(bookstackerPosition:))] fn a_position(&self, _: Option<&AnyObject>) { self.ask(Asking::Position) }
        #[unsafe(method(bookstackerFindNext:))] fn a_fnext(&self, _: Option<&AnyObject>) { self.find(true) }
        #[unsafe(method(bookstackerFindPrevious:))] fn a_fprev(&self, _: Option<&AnyObject>) { self.find(false) }
        #[unsafe(method(bookstackerField:))] fn a_field(&self, _: Option<&AnyObject>) { self.answered() }
        #[unsafe(method(bookstackerBigger:))] fn a_big(&self, _: Option<&AnyObject>) { self.set(|s| s.size = (s.size + 1.0).min(48.0)) }
        #[unsafe(method(bookstackerSmaller:))] fn a_small(&self, _: Option<&AnyObject>) { self.set(|s| s.size = (s.size - 1.0).max(10.0)) }
        #[unsafe(method(bookstackerActual:))] fn a_actual(&self, _: Option<&AnyObject>) { self.set(|s| s.size = 19.0) }
        #[unsafe(method(bookstackerFont:))] fn a_font(&self, i: &NSMenuItem) { let t = i.tag() as usize; self.set(|s| s.font = FONTS[t].into()) }
        #[unsafe(method(bookstackerLeading:))] fn a_leading(&self, i: &NSMenuItem) { let t = i.tag() as usize; self.set(|s| s.leading = LEADINGS[t].1) }
        #[unsafe(method(bookstackerTheme:))] fn a_theme(&self, i: &NSMenuItem) { let t = i.tag() as usize; self.set(|s| s.theme = t) }
        #[unsafe(method(bookstackerTurn:))]
        fn a_turn(&self, i: &NSMenuItem) { let t = [Turn::Flip, Turn::Slide, Turn::None][i.tag() as usize]; self.set(|s| s.turn = t) }
        #[unsafe(method(bookstackerSpread:))] fn a_spread(&self, _: Option<&AnyObject>) { self.set(|s| s.spread = !s.spread) }
        #[unsafe(method(bookstackerJustify:))] fn a_justify(&self, _: Option<&AnyObject>) { self.set(|s| s.justify = !s.justify) }

        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, i: &NSMenuItem) -> bool { self.allowed(i) }
    }

    unsafe impl NSControlTextEditingDelegate for View {
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn field_command(&self, _: &NSControl, _: &NSTextView, s: Sel) -> bool {
            let esc = s == sel!(cancelOperation:);
            if esc { self.hide_field(); self.clear_hit() }
            esc
        }
    }
    unsafe impl NSTextFieldDelegate for View {}
    unsafe impl NSSearchFieldDelegate for View {}
);

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect { NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)) }

fn set_image(l: &CALayer, p: Option<&Pic>) {
    // CGImage is a valid layer content object, though typed as Core Foundation.
    unsafe { l.setContents(p.map(|p| &*(&**p as *const CGImage as *const AnyObject))) }
}

/// Runs layer changes without Core Animation's default cross-fades.
fn still(f: impl FnOnce()) { CATransaction::begin(); CATransaction::setDisableActions(true); f(); CATransaction::commit() }

impl View {
    fn new(mtm: MainThreadMarker, frame: NSRect, st: State) -> Retained<View> {
        let (tx, rx) = mpsc::channel::<(Arc<Engine>, Loc, bool)>();
        // Draws neighbouring pages ahead of time so that a turn only has to show them.
        std::thread::spawn(move || while let Ok(mut m) = rx.recv() {
            while let Ok(n) = rx.try_recv() { m = n }
            let (e, l, double) = m;
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for s in [spread_after(&e, l, double), spread_before(&e, l, double)].into_iter().flatten() { spread(&e, s, double, None); }
            }));
        });
        let app = App {
            st, book: None, path: String::new(), eng: None, loc: Loc { sec: 0, page: 0 }, anchor: (0, 0), back: vec![], toc: vec![],
            hit: None, query: String::new(), asking: Asking::Find, worker: tx, turned: None, turns: 0, loads: 0,
        };
        let label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        label.setAlignment(NSTextAlignment::Center);
        label.setFont(Some(&NSFont::systemFontOfSize(15.0)));
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
        label.setMaximumNumberOfLines(6);
        let field = NSSearchField::initWithFrame(NSSearchField::alloc(mtm), rect(0.0, 0.0, 260.0, 28.0));
        field.setHidden(true);
        field.setSendsWholeSearchString(true);
        let bar = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, BAR.width, BAR.height));
        let holder = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, BAR.width, BAR.height));
        let buttons: Vec<_> = [("folder", "Books", sel!(bookstackerBooks:)), ("list.bullet", "Contents", sel!(bookstackerContents:)), ("magnifyingglass", "Find", sel!(bookstackerFind:)), ("textformat.size", "Appearance", sel!(bookstackerLooks:))]
            .into_iter().enumerate().map(|(i, (icon, name, act))| {
                let b = NSButton::initWithFrame(NSButton::alloc(mtm), rect(i as f64 * 32.0, 0.0, 32.0, BAR.height));
                let name = NSString::from_str(name);
                b.setTitle(&name);
                if let Some(m) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(icon), Some(&name)) { b.setImage(Some(&m)); b.setImagePosition(NSCellImagePosition::ImageOnly) }
                b.setBordered(false);
                b.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                b.setToolTip(Some(&name));
                // Keys must keep turning pages after a click here.
                b.setRefusesFirstResponder(true);
                unsafe { b.setAction(Some(act)) };
                bar.addSubview(&b);
                b
            }).collect();
        holder.addSubview(&bar);
        let this = View::alloc(mtm).set_ivars(Ivars {
            bar, buttons, holder,
            app: RefCell::new(app), stage: CALayer::new(), left: CALayer::new(), right: CALayer::new(), spine: CAGradientLayer::new(),
            leaves: RefCell::default(), flight: Cell::new(0), label, field, swipe: Cell::new((0.0, false)), wheel: Cell::new(None),
            size: Cell::new(frame.size),
        });
        let v: Retained<View> = unsafe { msg_send![super(this), initWithFrame: frame] };
        v.setWantsLayer(true);
        let iv = v.ivars();
        let mut persp = CATransform3D::new_scale(1.0, 1.0, 1.0);
        persp.m34 = -1.0 / 2600.0;
        iv.stage.setSublayerTransform(persp);
        iv.stage.setMasksToBounds(true);
        iv.stage.addSublayer(&iv.left);
        iv.stage.addSublayer(&iv.right);
        iv.stage.addSublayer(&iv.spine);
        v.layer().unwrap().addSublayer(&iv.stage);
        v.addSubview(&iv.label);
        v.addSubview(&iv.field);
        unsafe {
            iv.field.setTarget(Some(&v));
            iv.field.setAction(Some(sel!(bookstackerField:)));
            iv.field.setDelegate(Some(ProtocolObject::from_ref(&*v)));
            for b in &iv.buttons { b.setTarget(Some(&v)) }
            v.registerForDraggedTypes(&NSArray::from_slice(&[NSPasteboardTypeFileURL]));
        }
        v
    }

    /// Puts the buttons in the window's title bar.
    fn attach(&self, win: &NSWindow) {
        let c = NSTitlebarAccessoryViewController::new(self.mtm());
        c.setView(&self.ivars().holder);
        c.setLayoutAttribute(NSLayoutAttribute::Right);
        win.addTitlebarAccessoryViewController(&c);
        let n = NSNotificationCenter::defaultCenter();
        unsafe {
            n.addObserver_selector_name_object(self, sel!(bookstackerFull:), Some(NSWindowDidEnterFullScreenNotification), Some(win));
            n.addObserver_selector_name_object(self, sel!(bookstackerWindowed:), Some(NSWindowWillExitFullScreenNotification), Some(win));
        }
    }

    /// Full screen hides the title bar, so there the buttons go in the page's top margin.
    fn place_bar(&self, full: bool) {
        let (iv, s) = (self.ivars(), self.ivars().size.get());
        iv.bar.setAutoresizingMask(if full { NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMinYMargin } else { NSAutoresizingMaskOptions::empty() });
        if full { self.addSubview(&iv.bar); iv.bar.setFrameOrigin(NSPoint::new(s.width - BAR.width - 12.0, s.height - BAR.height - 8.0)) }
        else { iv.holder.addSubview(&iv.bar); iv.bar.setFrameOrigin(NSPoint::new(0.0, 0.0)) }
    }

    /// Opens a menu below one of the buttons.
    fn drop_down(&self, m: &NSMenu, at: Option<&NSMenuItem>, button: usize) {
        let b = &self.ivars().buttons[button];
        m.popUpMenuPositioningItem_atLocation_inView(at, NSPoint::new(0.0, if b.isFlipped() { BAR.height + 4.0 } else { -4.0 }), Some(b));
    }

    fn show_books(&self) {
        let mtm = self.mtm();
        let m = NSMenu::new(mtm);
        m.addItem(&item(mtm, "Open\u{2026}", Some(sel!(bookstackerOpen:)), "o", 0));
        m.addItem(&NSMenuItem::separatorItem(mtm));
        self.list_recents(&m);
        self.drop_down(&m, None, BOOKS);
    }

    /// Whether a menu item applies now; also sets its check mark.
    fn allowed(&self, i: &NSMenuItem) -> bool {
        let a = self.ivars().app.borrow();
        let (t, on) = (i.tag() as usize, |b: bool| i.setState(if b { 1 } else { 0 }));
        let open = a.eng.is_some();
        let Some(act) = i.action() else { return true };
        if act == sel!(bookstackerFont:) { on(a.st.font == FONTS[t]) }
        else if act == sel!(bookstackerLeading:) { on(a.st.leading == LEADINGS[t].1) }
        else if act == sel!(bookstackerTheme:) { on(a.st.theme == t) }
        else if act == sel!(bookstackerTurn:) { on(a.st.turn as usize == t) }
        else if act == sel!(bookstackerSpread:) { on(a.st.spread) }
        else if act == sel!(bookstackerJustify:) { on(a.st.justify) }
        else if act == sel!(bookstackerBack:) { return !a.back.is_empty() }
        else if act == sel!(bookstackerFindNext:) || act == sel!(bookstackerFindPrevious:) { return open && !a.query.is_empty() }
        else if act == sel!(bookstackerFind:) { return a.book.as_ref().is_some_and(|b| !b.fixed()) }
        else if [sel!(bookstackerContents:), sel!(bookstackerNext:), sel!(bookstackerPrevious:), sel!(bookstackerNextChapter:), sel!(bookstackerPreviousChapter:), sel!(bookstackerPosition:)].contains(&act) { return open }
        true
    }

    fn dark(&self) -> bool {
        unsafe { self.effectiveAppearance().bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua])) }
            .is_some_and(|n| n.to_string().contains("Dark"))
    }
    fn double(&self) -> bool {
        let s = self.ivars().size.get();
        self.ivars().app.borrow().st.spread && s.width >= 980.0 && s.width > s.height * 1.15
    }

    /// Recreates the engine for the current size, font and theme, holding the reading position.
    fn rebuild(&self) {
        let Some(win) = self.window() else { return };
        let iv = self.ivars();
        self.settle();
        let (s, double) = (iv.size.get(), self.double());
        let mut a = iv.app.borrow_mut();
        let th = theme(a.st.theme, self.dark());
        let bg = th.bg;
        win.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(bg[0], bg[1], bg[2], 1.0)));
        let pw = if double { (s.width / 2.0).floor() } else { s.width };
        still(|| {
            iv.stage.setFrame(rect(0.0, 0.0, s.width, s.height));
            iv.left.setFrame(rect(0.0, 0.0, pw, s.height));
            iv.right.setFrame(rect(pw, 0.0, s.width - pw, s.height));
            iv.right.setHidden(!double);
            iv.spine.setHidden(!double || a.book.is_none());
            iv.spine.setFrame(rect(pw - 26.0, 0.0, 52.0, s.height));
            iv.spine.setStartPoint(NSPoint::new(0.0, 0.5));
            iv.spine.setEndPoint(NSPoint::new(1.0, 0.5));
            let c = |v: f64| CGColor::new_srgb(0.0, 0.0, 0.0, v);
            let k = if th.dark { 0.35 } else { 0.09 };
            let cs = [c(0.0), c(k), c(0.0)];
            let objs: Vec<&AnyObject> = cs.iter().map(|c| unsafe { &*(&**c as *const CGColor as *const AnyObject) }).collect();
            unsafe { iv.spine.setColors(Some(&NSArray::from_slice(&objs))) }
        });
        iv.field.setFrame(rect(s.width - 280.0, s.height - 66.0, 260.0, 28.0));
        iv.label.setFrame(rect(40.0, s.height / 2.0 - 60.0, (s.width - 80.0).max(10.0), 120.0));
        iv.buttons[CONTENTS].setEnabled(a.book.is_some());
        iv.buttons[FIND].setEnabled(a.book.as_ref().is_some_and(|b| !b.fixed()));
        let Some(book) = a.book.clone() else { return };
        let cfg = Cfg { font: a.st.font.clone(), size: a.st.size, leading: a.st.leading, justify: a.st.justify, theme: th, w: pw, h: s.height, scale: win.backingScaleFactor(), top: Cfg::TOP, bottom: Cfg::BOTTOM };
        if a.eng.as_ref().is_none_or(|e| e.cfg != cfg || !Arc::ptr_eq(&e.book, &book)) { a.eng = Some(Arc::new(Engine::new(book, cfg))) }
        let e = a.eng.clone().unwrap();
        let (sec, off) = a.anchor;
        if let Some(l) = e.locate(sec, off) { a.loc = l }
        drop(a);
        self.show();
        if !self.inLiveResize() { self.prefetch() }
    }

    fn show(&self) {
        let iv = self.ivars();
        let double = self.double();
        let (e, loc, hit) = { let a = iv.app.borrow(); let Some(e) = a.eng.clone() else { return }; (e, a.loc, a.hit) };
        let (l, r) = spread(&e, loc, double, hit);
        still(|| { set_image(&iv.left, l.as_ref()); set_image(&iv.right, r.as_ref()) });
    }

    fn prefetch(&self) {
        let double = self.double();
        let a = self.ivars().app.borrow();
        if let Some(e) = &a.eng { let _ = a.worker.send((e.clone(), a.loc, double)); }
    }

    /// Drops any animation in flight. The base layers already hold (or are given) the final pages.
    fn settle(&self) {
        let iv = self.ivars();
        iv.flight.set(iv.flight.get() + 1);
        let leaves = std::mem::take(&mut *iv.leaves.borrow_mut());
        if leaves.is_empty() { return }
        self.show();
        still(|| for l in leaves { l.removeFromSuperlayer() });
    }

    pub fn turn(&self, forward: bool, calm: bool) {
        let iv = self.ivars();
        let double = self.double();
        self.settle();
        let (e, from, style, rushed) = {
            let mut a = iv.app.borrow_mut();
            let Some(e) = a.eng.clone() else { return };
            // Rapid page turning skips the animation so the pages keep up with the keys.
            let rushed = a.turned.replace(Instant::now()).is_some_and(|t| t.elapsed().as_millis() < 220);
            (e, a.loc, a.st.turn, rushed)
        };
        let Some(to) = (if forward { spread_after(&e, from, double) } else { spread_before(&e, from, double) }) else { return };
        let animate = !calm && !rushed && style != Turn::None && !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        let old = if animate { spread(&e, from, double, None) } else { (None, None) };
        {
            let mut a = iv.app.borrow_mut();
            a.loc = to;
            a.hit = None;
            a.anchor = (to.sec, e.off(to));
            a.turns += 1;
        }
        let new = spread(&e, to, double, None);
        let toward_left = forward != e.book.rtl;
        still(|| { set_image(&iv.left, new.0.as_ref()); set_image(&iv.right, new.1.as_ref()) });
        if animate { match style { Turn::Flip => self.flip(old, new, toward_left, double), _ => self.slide(old, new, toward_left, double) } }
        self.prefetch();
        let n = iv.app.borrow().turns;
        if n % 10 == 0 { self.save() }
    }

    fn leaf(&self, img: Option<&Pic>, frame: NSRect, anchor_x: f64) -> Retained<CALayer> {
        let l = CALayer::new();
        let bg = self.ivars().app.borrow().eng.as_ref().unwrap().cfg.theme.bg;
        l.setBackgroundColor(Some(&CGColor::new_srgb(bg[0], bg[1], bg[2], 1.0)));
        l.setAnchorPoint(NSPoint::new(anchor_x, 0.5));
        l.setFrame(frame);
        l.setZPosition(0.5);
        set_image(&l, img);
        l
    }

    fn animate(l: &CALayer, key: &str, from: f64, to: f64) {
        let k = NSString::from_str(key);
        let a = CABasicAnimation::animationWithKeyPath(Some(&k));
        unsafe { a.setFromValue(Some(&NSNumber::new_f64(from))); a.setToValue(Some(&NSNumber::new_f64(to))); }
        l.addAnimation_forKey(&a, Some(&k));
        // The resting value must match, or the layer snaps back when the animation ends.
        unsafe { let _: () = msg_send![l, setValue: &*NSNumber::new_f64(to), forKeyPath: &*k]; }
    }

    fn shade(&self, on: &CALayer, from: f64, to: f64) -> Retained<CALayer> {
        let s = CALayer::new();
        s.setBackgroundColor(Some(&CGColor::new_srgb(0.0, 0.0, 0.0, 1.0)));
        s.setFrame(on.bounds());
        on.addSublayer(&s);
        Self::animate(&s, "opacity", from, to);
        s
    }

    fn launch(&self, secs: f64, layers: Vec<Retained<CALayer>>, run: impl FnOnce()) {
        let iv = self.ivars();
        let id = iv.flight.get();
        let me = self.retain();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        CATransaction::setAnimationDuration(secs);
        CATransaction::setAnimationTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(0.35, 0.05, 0.25, 1.0)));
        let done = RcBlock::new(move || if me.ivars().flight.get() == id { me.settle() });
        unsafe { CATransaction::setCompletionBlock(Some(&done)) }
        run();
        CATransaction::commit();
        iv.leaves.borrow_mut().extend(layers);
    }

    /// A sheet hinged at the spine turns over, showing its other side.
    fn flip(&self, old: (Option<Pic>, Option<Pic>), new: (Option<Pic>, Option<Pic>), toward_left: bool, double: bool) {
        use std::f64::consts::PI;
        let iv = self.ivars();
        let (l, r) = (iv.left.frame(), iv.right.frame());
        // Single pages hinge at the window's left edge, so the back of the sheet is never seen.
        let (hinge_right, front, back) = if double { (r, if toward_left { &old.1 } else { &new.1 }, if toward_left { &new.0 } else { &old.0 }) }
            else { (l, if toward_left { &old.0 } else { &new.0 }, &None) };
        // Until the sheet lands, the page beneath it must still show what was there.
        still(|| if double { if toward_left { set_image(&iv.left, old.0.as_ref()) } else { set_image(&iv.right, old.1.as_ref()) } }
            else if !toward_left { set_image(&iv.left, old.0.as_ref()) });
        let f = self.leaf(front.as_ref(), hinge_right, 0.0);
        f.setDoubleSided(false);
        let b = double.then(|| { let b = self.leaf(back.as_ref(), l, 1.0); b.setDoubleSided(false); b });
        let mut layers = vec![f.clone()];
        still(|| { iv.stage.addSublayer(&f); if let Some(b) = &b { iv.stage.addSublayer(b) } });
        layers.extend(b.clone());
        self.launch(if double { 0.42 } else { 0.36 }, layers, || {
            let (a0, a1) = if toward_left { (0.0, -PI) } else { (-PI, 0.0) };
            Self::animate(&f, "transform.rotation.y", a0, a1);
            self.shade(&f, if toward_left { 0.0 } else { 0.4 }, if toward_left { 0.4 } else { 0.0 });
            if let Some(b) = &b {
                Self::animate(b, "transform.rotation.y", a0 + PI, a1 + PI);
                self.shade(b, if toward_left { 0.4 } else { 0.0 }, if toward_left { 0.0 } else { 0.4 });
            }
        });
    }

    /// The top sheet slides away sideways over the next one.
    fn slide(&self, old: (Option<Pic>, Option<Pic>), new: (Option<Pic>, Option<Pic>), toward_left: bool, double: bool) {
        let iv = self.ivars();
        let s = iv.size.get();
        let sheet = CALayer::new();
        sheet.setFrame(rect(0.0, 0.0, s.width, s.height));
        sheet.setShadowOpacity(0.35);
        sheet.setShadowRadius(14.0);
        sheet.setZPosition(0.5);
        let top = if toward_left { &old } else { &new };
        sheet.addSublayer(&self.leaf(top.0.as_ref(), iv.left.frame(), 0.5));
        if double { sheet.addSublayer(&self.leaf(top.1.as_ref(), iv.right.frame(), 0.5)) }
        still(|| {
            if !toward_left { set_image(&iv.left, old.0.as_ref()); set_image(&iv.right, old.1.as_ref()) }
            iv.stage.addSublayer(&sheet);
        });
        let (mid, off) = (s.width / 2.0, -s.width / 2.0 - 30.0);
        self.launch(0.28, vec![sheet.clone()], || Self::animate(&sheet, "position.x", if toward_left { mid } else { off }, if toward_left { off } else { mid }));
    }

    fn click(&self, p: NSPoint) {
        let iv = self.ivars();
        let s = iv.size.get();
        let double = self.double();
        let (e, loc) = { let a = iv.app.borrow(); let Some(e) = a.eng.clone() else { drop(a); return self.choose() }; (e, a.loc) };
        let half = iv.left.frame().size.width;
        let on_right = double && p.x >= half;
        let page = if on_right != (double && e.book.rtl) { e.next(loc).filter(|_| double) } else { Some(loc) };
        if let Some(pg) = page && let Some(h) = e.link_at(pg, if on_right { p.x - half } else { p.x }, s.height - p.y) {
            if let crate::book::Content::Reflow(src) = &e.book.content && let Some((sec, f)) = src.resolve(pg.sec, &h) { return self.follow(sec, &f) }
            if (h.starts_with("http://") || h.starts_with("https://")) && let Some(u) = NSURL::URLWithString(&NSString::from_str(&h)) {
                NSWorkspace::sharedWorkspace().openURL(&u);
            }
            return;
        }
        let forward = p.x > s.width * if double { 0.5 } else { 0.35 };
        self.turn(forward != e.book.rtl, false)
    }

    fn wheel(&self, e: &NSEvent) {
        let iv = self.ivars();
        let (dx, dy) = (e.scrollingDeltaX(), e.scrollingDeltaY());
        let d = if dx.abs() > dy.abs() { dx } else { dy };
        let rtl_x = dx.abs() > dy.abs() && iv.app.borrow().book.as_ref().is_some_and(|b| b.rtl);
        if e.phase() == NSEventPhase::None && e.momentumPhase() == NSEventPhase::None {
            // A mouse wheel: one page per notch, at a readable pace.
            if d == 0.0 || iv.wheel.get().is_some_and(|t| t.elapsed().as_millis() < 140) { return }
            iv.wheel.set(Some(Instant::now()));
            return self.turn((d < 0.0) != rtl_x, false);
        }
        // A trackpad: one page per swipe, ignoring the glide afterwards.
        if e.phase().contains(NSEventPhase::Began) { iv.swipe.set((0.0, false)) }
        if e.momentumPhase() != NSEventPhase::None { return }
        let (sum, done) = iv.swipe.get();
        let sum = sum + d;
        if !done && sum.abs() > 30.0 { iv.swipe.set((sum, true)); return self.turn((sum < 0.0) != rtl_x, false) }
        iv.swipe.set((sum, done));
    }

    /// Moves without recording history.
    fn go(&self, sec: usize, off: u32) {
        self.settle();
        {
            let mut a = self.ivars().app.borrow_mut();
            let Some(e) = a.eng.clone() else { return };
            let Some(l) = e.locate(sec, off) else { return };
            a.loc = l;
            a.anchor = (l.sec, if l.sec == sec { off.min(e.off(l).max(off)) } else { e.off(l) });
        }
        self.show();
        self.prefetch();
        self.save();
    }
    fn jump(&self, sec: usize, off: u32) {
        { let mut a = self.ivars().app.borrow_mut(); let at = a.anchor; a.back.push(at); if a.back.len() > 100 { a.back.remove(0); } a.hit = None; }
        self.go(sec, off)
    }
    fn follow(&self, sec: usize, f: &Frag) {
        let e = self.ivars().app.borrow().eng.clone();
        if let Some(e) = e { self.jump(sec, e.frag_off(sec, f)) }
    }

    fn fill_toc(&self) {
        let mut a = self.ivars().app.borrow_mut();
        let Some(b) = a.book.clone() else { return };
        if a.toc.is_empty() { a.toc = if b.toc.len() < 3 && !b.fixed() { b.guess_toc() } else { vec![] }; if a.toc.len() < b.toc.len() { a.toc = b.toc.clone() } }
    }

    fn here(&self) -> Option<usize> {
        let a = self.ivars().app.borrow();
        let e = a.eng.as_ref()?;
        if a.toc.len() == e.book.toc.len() { return e.chapter(a.loc) }
        let at = (a.loc.sec, e.off(a.loc));
        a.toc.iter().rposition(|t| (t.sec, e.frag_off(t.sec, &t.frag)) <= at)
    }

    fn chapter(&self, forward: bool) {
        self.fill_toc();
        let here = self.here();
        let to = {
            let a = self.ivars().app.borrow();
            if a.toc.is_empty() { None } else {
                match here { Some(i) => if forward { i.checked_add(1) } else { i.checked_sub(1) }, None => Some(0) }.and_then(|i| a.toc.get(i).cloned())
            }
        };
        if let Some(t) = to { self.follow(t.sec, &t.frag) }
    }

    fn show_contents(&self) {
        self.fill_toc();
        let mtm = self.mtm();
        let here = self.here();
        let menu = NSMenu::new(mtm);
        let mut current = None;
        {
            let a = self.ivars().app.borrow();
            if a.eng.is_none() { return }
            for (i, t) in a.toc.iter().enumerate() {
                let title: String = if t.title.chars().count() > 90 { t.title.chars().take(88).chain("\u{2026}".chars()).collect() } else { t.title.clone() };
                let it = item(mtm, &title, Some(sel!(bookstackerGo:)), "", i);
                it.setIndentationLevel(t.depth.min(6) as isize);
                unsafe { it.setTarget(Some(self)) };
                if Some(i) == here { it.setState(1); current = Some(it.clone()) }
                menu.addItem(&it);
            }
            if a.toc.is_empty() { menu.addItem(&item(mtm, "This book has no contents list", None, "", 0)) }
        }
        // A long list opens at the current chapter; a short one shows from the top.
        self.drop_down(&menu, current.as_deref().filter(|_| here > Some(20)), CONTENTS);
    }

    fn ask(&self, what: Asking) {
        let iv = self.ivars();
        let q = { let mut a = iv.app.borrow_mut(); if a.eng.is_none() { return } a.asking = what; if what == Asking::Find { a.query.clone() } else { String::new() } };
        iv.field.setPlaceholderString(Some(&NSString::from_str(if what == Asking::Find { "Find in book" } else { "Go to: 45% or a page number" })));
        iv.field.setStringValue(&NSString::from_str(&q));
        iv.field.setHidden(false);
        if let Some(w) = self.window() { w.makeFirstResponder(Some(&iv.field)); }
    }
    fn hide_field(&self) {
        self.ivars().field.setHidden(true);
        if let Some(w) = self.window() { w.makeFirstResponder(Some(self)); }
    }
    fn answered(&self) {
        let iv = self.ivars();
        if iv.field.isHidden() { return }
        let text = iv.field.stringValue().to_string();
        let what = iv.app.borrow().asking;
        if text.trim().is_empty() { return if what == Asking::Position { self.hide_field() } }
        if what == Asking::Find { iv.app.borrow_mut().query = text; return self.find(true) }
        self.hide_field();
        let e = iv.app.borrow().eng.clone();
        let Some(e) = e else { return };
        let t = text.trim();
        let Ok(n) = t.trim_end_matches('%').trim().parse::<f64>() else { return NSBeep() };
        let to = if e.book.fixed() && !t.ends_with('%') { e.locate((n.max(1.0) - 1.0) as usize, 0) }
            else if t.ends_with('%') { e.at_progress(n / 100.0) }
            else { let sec = iv.app.borrow().loc.sec; Some(Loc { sec, page: ((n.max(1.0) - 1.0) as usize).min(e.pages(sec).saturating_sub(1)) }) };
        if let Some(l) = to { self.jump(l.sec, e.off(l)) }
    }

    fn find(&self, forward: bool) {
        let (e, q, from) = {
            let a = self.ivars().app.borrow();
            let Some(e) = a.eng.clone() else { return };
            // Start from the last match, or just before this page so matches on it count.
            let from = a.hit.map_or((a.loc.sec, e.off(a.loc).wrapping_sub(1)), |h| (h.sec, h.off));
            (e, a.query.clone(), from)
        };
        // Offset 0 has nothing before it; search from the end of the previous section instead.
        let from = if from.1 == u32::MAX && forward { if from.0 == 0 { (e.book.weights.len() - 1, u32::MAX) } else { (from.0 - 1, u32::MAX) } }
            else if from.1 == u32::MAX { (from.0, 0) } else { from };
        match e.find(&q, from, forward) {
            Some(h) => {
                { let mut a = self.ivars().app.borrow_mut(); let first = a.hit.is_none(); let at = a.anchor; if first { a.back.push(at) } a.hit = Some(h); }
                // Skip the jump when the match is already in view on the facing page.
                let seen = { let a = self.ivars().app.borrow(); self.double() && e.next(a.loc) == e.locate(h.sec, h.off) };
                if seen { self.settle(); self.show() } else { self.go(h.sec, h.off) }
            }
            None => NSBeep(),
        }
    }
    fn clear_hit(&self) { if self.ivars().app.borrow_mut().hit.take().is_some() { self.show() } }

    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.ivars().app.borrow_mut().st);
        self.dress();
        self.rebuild();
        self.save();
    }

    /// Title bar controls follow a fixed theme, or the system.
    fn dress(&self) {
        let name = match self.ivars().app.borrow().st.theme { 0 => None, 4 => Some(unsafe { NSAppearanceNameDarkAqua }), _ => Some(unsafe { NSAppearanceNameAqua }) };
        if let Some(w) = self.window() { w.setAppearance(name.and_then(NSAppearance::appearanceNamed).as_deref()) }
    }

    pub fn save(&self) {
        let mut a = self.ivars().app.borrow_mut();
        if let Some(b) = a.book.clone() { let (p, (s, o)) = (a.path.clone(), a.anchor); a.st.remember(&p, &b.title, s, o) }
        a.st.save();
    }

    fn choose(&self) {
        let p = NSOpenPanel::openPanel(self.mtm());
        // Apple Books stores some EPUBs as folders.
        p.setCanChooseDirectories(true);
        p.setMessage(Some(&NSString::from_str("Choose a book")));
        if p.runModal() == NSModalResponseOK && let Some(f) = p.URL().and_then(|u| u.path()) { self.open(Path::new(&f.to_string())) }
    }

    fn message(&self, s: &str) { self.ivars().label.setStringValue(&NSString::from_str(s)); self.ivars().label.setHidden(s.is_empty()) }

    pub fn open(&self, path: &Path) {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let id = { let mut a = self.ivars().app.borrow_mut(); a.loads += 1; a.loads };
        use std::os::macos::fs::MetadataExt;
        const DATALESS: u32 = 0x4000_0000; // still in iCloud, not on this disk
        let cloud = path.metadata().is_ok_and(|m| m.st_flags() & DATALESS != 0);
        let slow = path.extension().is_some_and(|e| ["cbr", "cb7", "cbt", "rtf", "rtfd", "doc", "docx", "odt"].contains(&&e.to_string_lossy().to_lowercase()[..]));
        if !cloud && !slow { return self.loaded(&path, Book::open(&path)) }
        // Slow to read: keep the window alive meanwhile.
        if self.ivars().app.borrow().book.is_none() { self.message(if cloud { "Downloading from iCloud\u{2026}" } else { "Opening\u{2026}" }) }
        let me = self as *const View as usize;
        std::thread::spawn(move || {
            let r = Book::open(&path);
            DispatchQueue::main().exec_async(move || {
                // Safety: the view lives until the app quits, and this block runs on the main thread.
                let v = unsafe { &*(me as *const View) };
                if v.ivars().app.borrow().loads == id { v.loaded(&path, r) }
            });
        });
    }

    fn loaded(&self, path: &Path, r: Result<Book, String>) {
        let b = match r {
            Ok(b) => Arc::new(b),
            Err(e) => {
                if self.ivars().app.borrow().book.is_none() { self.message(&format!("{e}\n\nPress \u{2318}O to open another book.")) }
                else {
                    let a = NSAlert::new(self.mtm());
                    a.setMessageText(&NSString::from_str("This book did not open"));
                    a.setInformativeText(&NSString::from_str(&e));
                    a.runModal();
                }
                return;
            }
        };
        self.settle();
        if self.ivars().app.borrow().book.is_some() { self.save() }
        self.message("");
        self.hide_field();
        {
            let mut a = self.ivars().app.borrow_mut();
            a.path = path.to_string_lossy().into_owned();
            a.anchor = a.st.place(&a.path).map_or((0, 0), |p| (p.sec, p.off));
            (a.toc, a.back, a.hit, a.eng) = (vec![], vec![], None, None);
            a.book = Some(b.clone());
        }
        if let Some(w) = self.window() {
            w.setTitle(&NSString::from_str(&b.title));
            w.setRepresentedURL(None);
        }
        self.rebuild();
        self.save();
        self.recents();
    }

    fn recents(&self) {
        let mtm = self.mtm();
        let Some(m) = NSApplication::sharedApplication(mtm).mainMenu().and_then(|m| m.itemWithTag(7)).and_then(|i| i.submenu())
            .and_then(|m| m.itemWithTag(8)).and_then(|i| i.submenu()) else { return };
        m.removeAllItems();
        self.list_recents(&m);
    }
    fn list_recents(&self, m: &NSMenu) {
        for (i, p) in self.ivars().app.borrow().st.places.iter().take(15).enumerate() { m.addItem(&item(self.mtm(), &p.title, Some(sel!(bookstackerRecent:)), "", i)) }
    }
}

fn spread_after(e: &Engine, l: Loc, double: bool) -> Option<Loc> { let n = e.next(l)?; if double { e.next(n) } else { Some(n) } }
fn spread_before(e: &Engine, l: Loc, double: bool) -> Option<Loc> { let p = e.prev(l)?; if double { e.prev(p).or(Some(p)) } else { Some(p) } }

/// Images for the left and right of the window.
fn spread(e: &Engine, l: Loc, double: bool, hit: Option<Hit>) -> (Option<Pic>, Option<Pic>) {
    if !double { return (e.shot(l, Side::Single, hit), None) }
    let (first, second) = if e.book.rtl { (Side::Right, Side::Left) } else { (Side::Left, Side::Right) };
    let a = e.shot(l, first, hit);
    let b = e.next(l).and_then(|n| e.shot(n, second, hit));
    if e.book.rtl { (b, a) } else { (a, b) }
}

fn item(mtm: MainThreadMarker, title: &str, a: Option<Sel>, key: &str, tag: usize) -> Retained<NSMenuItem> {
    let i = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), a, &NSString::from_str(key)) };
    i.setTag(tag as isize);
    i
}

fn sub(mtm: MainThreadMarker, parent: &NSMenu, title: &str, tag: usize) -> Retained<NSMenu> {
    let i = item(mtm, title, None, "", tag);
    let m = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
    i.setSubmenu(Some(&m));
    parent.addItem(&i);
    m
}

/// How pages look: in the View menu and under the appearance button.
fn looks(mtm: MainThreadMarker, m: &NSMenu) {
    let add = |title: &str, a: Sel, key: &str| { let i = item(mtm, title, Some(a), key, 0); m.addItem(&i); i };
    let line = || m.addItem(&NSMenuItem::separatorItem(mtm));
    let choice = |title: &str, a: Sel, names: &mut dyn Iterator<Item = &str>| {
        let s = sub(mtm, m, title, 0);
        for (i, n) in names.enumerate() { s.addItem(&item(mtm, n, Some(a), "", i)) }
    };
    add("Bigger Text", sel!(bookstackerBigger:), "+");
    // The same key without Shift.
    let i = add("Bigger Text", sel!(bookstackerBigger:), "=");
    i.setHidden(true);
    i.setAllowsKeyEquivalentWhenHidden(true);
    add("Smaller Text", sel!(bookstackerSmaller:), "-");
    add("Default Size", sel!(bookstackerActual:), "0");
    line();
    choice("Font", sel!(bookstackerFont:), &mut FONTS.iter().copied());
    choice("Line Spacing", sel!(bookstackerLeading:), &mut LEADINGS.iter().map(|l| l.0));
    choice("Theme", sel!(bookstackerTheme:), &mut THEMES.iter().copied());
    choice("Page Turn", sel!(bookstackerTurn:), &mut TURNS.iter().copied());
    line();
    add("Two Pages in Wide Windows", sel!(bookstackerSpread:), "2");
    add("Justify Text", sel!(bookstackerJustify:), "j");
}

fn menus(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let bar = NSMenu::new(mtm);
    let sub = |parent: &NSMenu, title: &str, tag: usize| sub(mtm, parent, title, tag);
    let add = |m: &NSMenu, title: &str, a: Sel, key: &str| { let i = item(mtm, title, Some(a), key, 0); m.addItem(&i); i };
    let line = |m: &NSMenu| m.addItem(&NSMenuItem::separatorItem(mtm));
    let (cmd, opt, shift) = (NSEventModifierFlags::Command, NSEventModifierFlags::Option, NSEventModifierFlags::Shift);

    let m = sub(&bar, "Bookstacker", 0);
    add(&m, "About Bookstacker", sel!(orderFrontStandardAboutPanel:), "");
    line(&m);
    add(&m, "Settings\u{2026}", sel!(bookstackerLooks:), ",");
    line(&m);
    add(&m, "Hide Bookstacker", sel!(hide:), "h");
    add(&m, "Hide Others", sel!(hideOtherApplications:), "h").setKeyEquivalentModifierMask(cmd | opt);
    line(&m);
    add(&m, "Quit Bookstacker", sel!(terminate:), "q");

    let m = sub(&bar, "File", 7);
    add(&m, "Open\u{2026}", sel!(bookstackerOpen:), "o");
    sub(&m, "Open Recent", 8);
    line(&m);
    add(&m, "Close", sel!(performClose:), "w");

    let m = sub(&bar, "Edit", 0);
    add(&m, "Cut", sel!(cut:), "x");
    add(&m, "Copy", sel!(copy:), "c");
    add(&m, "Paste", sel!(paste:), "v");
    add(&m, "Select All", sel!(selectAll:), "a");
    line(&m);
    add(&m, "Find\u{2026}", sel!(bookstackerFind:), "f");
    add(&m, "Find Next", sel!(bookstackerFindNext:), "g");
    add(&m, "Find Previous", sel!(bookstackerFindPrevious:), "g").setKeyEquivalentModifierMask(cmd | shift);

    let m = sub(&bar, "View", 0);
    looks(mtm, &m);
    line(&m);
    add(&m, "Enter Full Screen", sel!(toggleFullScreen:), "f").setKeyEquivalentModifierMask(cmd | NSEventModifierFlags::Control);

    let m = sub(&bar, "Go", 0);
    add(&m, "Contents\u{2026}", sel!(bookstackerContents:), "t");
    add(&m, "Go to Position\u{2026}", sel!(bookstackerPosition:), "l");
    line(&m);
    add(&m, "Next Page", sel!(bookstackerNext:), "");
    add(&m, "Previous Page", sel!(bookstackerPrevious:), "");
    add(&m, "Next Chapter", sel!(bookstackerNextChapter:), "\u{F703}");
    add(&m, "Previous Chapter", sel!(bookstackerPreviousChapter:), "\u{F702}");
    line(&m);
    add(&m, "Back", sel!(bookstackerBack:), "[");

    let m = sub(&bar, "Window", 0);
    add(&m, "Minimize", sel!(performMiniaturize:), "m");
    add(&m, "Zoom", sel!(performZoom:), "");
    bar
}

pub struct DelegateIvars { view: RefCell<Option<Retained<View>>>, asked: RefCell<Option<PathBuf>>, window: RefCell<Option<Retained<NSWindow>>> }

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "BookstackerDelegate"]
    #[ivars = DelegateIvars]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationWillFinishLaunching:))]
        fn will_finish(&self, _: &NSNotification) { NSApplication::sharedApplication(self.mtm()).setMainMenu(Some(&menus(self.mtm()))) }

        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish(&self, _: &NSNotification) { self.start() }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            let Some(p) = urls.firstObject().and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string())) else { return };
            // Finder's request can arrive before the window exists.
            let v = self.ivars().view.borrow().clone();
            match v { Some(v) => v.open(&p), None => *self.ivars().asked.borrow_mut() = Some(p) }
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))] fn last_closed(&self, _: &NSApplication) -> bool { true }
        #[unsafe(method(applicationSupportsSecureRestorableState:))] fn secure(&self, _: &NSApplication) -> bool { true }
        #[unsafe(method(applicationWillTerminate:))] fn will_quit(&self, _: &NSNotification) { self.save() }
        #[unsafe(method(applicationDidResignActive:))] fn resigned(&self, _: &NSNotification) { self.save() }
    }
);

impl Delegate {
    fn save(&self) { if let Some(v) = &*self.ivars().view.borrow() { v.save() } }

    fn start(&self) {
        mark("start");
        let mtm = self.mtm();
        let app = NSApplication::sharedApplication(mtm);
        let st = State::load();
        let last = st.places.first().map(|p| PathBuf::from(&p.path));
        let screen = NSScreen::mainScreen(mtm).map_or(rect(0.0, 0.0, 1440.0, 900.0), |s| s.visibleFrame());
        let (w, h) = ((screen.size.width * 0.82).min(1280.0), (screen.size.height * 0.92).min(880.0));
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::Resizable | NSWindowStyleMask::FullSizeContentView;
        let win = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), rect(0.0, 0.0, w, h), style, NSBackingStoreType::Buffered, false) };
        unsafe { win.setReleasedWhenClosed(false) };
        win.setTitlebarAppearsTransparent(true);
        win.setTitle(&NSString::from_str("Bookstacker"));
        win.setMinSize(NSSize::new(340.0, 360.0));
        win.setRestorable(false);
        win.setTabbingMode(NSWindowTabbingMode::Disallowed);
        win.center();
        win.setFrameAutosaveName(&NSString::from_str("Main"));
        let view = View::new(mtm, win.contentRectForFrameRect(win.frame()), st);
        // Replacing the window's own content view would put the page over the title bar and its buttons.
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        if let Some(c) = win.contentView() { view.setFrame(c.bounds()); c.addSubview(&view) }
        win.makeFirstResponder(Some(&view));
        view.attach(&win);
        mark("window");
        view.dress();
        view.message("Drop a book here, or press \u{2318}O");
        view.rebuild();
        view.recents();
        let asked = self.ivars().asked.borrow_mut().take()
            .or_else(|| std::env::args().nth(1).filter(|a| !a.starts_with('-')).map(PathBuf::from));
        // With nothing asked for, carry on with the last book.
        if let Some(p) = asked.or_else(|| last.filter(|p| p.exists())) { view.open(&p) }
        mark("book");
        win.makeKeyAndOrderFront(None);
        mark("front");
        app.activate();
        *self.ivars().view.borrow_mut() = Some(view);
        *self.ivars().window.borrow_mut() = Some(win);
        if std::env::var_os("BOOKSTACKER_BENCH").is_some() {
            CATransaction::flush();
            println!("{}", std::time::UNIX_EPOCH.elapsed().unwrap().as_micros());
            app.terminate(None);
        }
    }
}

/// Prints elapsed time at launch milestones when BOOKSTACKER_BENCH is set.
fn mark(what: &str) {
    if std::env::var_os("BOOKSTACKER_BENCH").is_some() { eprintln!("{} {what}", std::time::UNIX_EPOCH.elapsed().unwrap().as_micros()) }
}

pub fn run() {
    mark("main");
    let mtm = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let d = Delegate::alloc(mtm).set_ivars(DelegateIvars { view: RefCell::default(), asked: RefCell::default(), window: RefCell::default() });
    let d: Retained<Delegate> = unsafe { msg_send![super(d), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*d)));
    app.run();
}
