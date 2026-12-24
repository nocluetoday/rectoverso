// Shows pages and turns them. A turn follows the finger, or plays by itself after a tap.
import UIKit

final class PageView: UIView, UIGestureRecognizerDelegate {
    let book: Book
    var look: Look { didSet { if look != oldValue { rebuild() } } }
    private(set) var engine: Engine?
    private(set) var loc = RvLoc()
    /// The exact position being read. Survives rotation and font changes, unlike a page number.
    private(set) var anchor: (sec: Int, off: UInt32)
    private(set) var history: [(sec: Int, off: UInt32)] = []
    private(set) var hit: RvPos? { didSet { search += 1 } }
    /// Counts searches, and everything that makes a running one out of date.
    private var search = 0
    var moved: () -> Void = {}
    var tappedMiddle: () -> Void = {}

    private typealias Spread = (left: CGImage?, right: CGImage?)
    private let stage = CALayer(), left = CALayer(), right = CALayer(), spine = CAGradientLayer()
    private var laidOut = CGSize.zero
    private var lastTurn = Date.distantPast
    private let worker = DispatchQueue(label: "pages", qos: .userInitiated)
    private var wanted = 0
    /// PDF pages and comics can be enlarged; other books change their text size instead.
    private var zoom = 1.0, shift = CGPoint.zero

    private var make: ((Double) -> Engine)?

    /// A sheet of paper on its way over.
    private struct Flight { let to: RvLoc, toward: Bool, double: Bool, slide: Bool; var layers: [CALayer]; let shades: [CALayer]; var p = 0.0, landing = false }
    private var flight: Flight?

    init(_ book: Book, _ look: Look, at: (Int, UInt32)) {
        (self.book, self.look, anchor) = (book, look, at)
        super.init(frame: .zero)
        var persp = CATransform3DIdentity
        persp.m34 = -1 / 2600
        stage.sublayerTransform = persp
        stage.masksToBounds = true
        [left, right, spine].forEach(stage.addSublayer)
        layer.addSublayer(stage)
        let pan = UIPanGestureRecognizer(target: self, action: #selector(panned))
        pan.maximumNumberOfTouches = 1
        pan.allowedScrollTypesMask = .continuous
        pan.delegate = self
        addGestureRecognizer(pan)
        if book.fixed { addGestureRecognizer(UIPinchGestureRecognizer(target: self, action: #selector(pinched))) }
        addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped)))
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (v: PageView, _) in if v.look.theme == 0 { v.rebuild() } }
        isAccessibilityElement = true
        accessibilityTraits = [.staticText, .causesPageTurn]
    }
    required init?(coder: NSCoder) { fatalError() }

    // MARK: Layout

    private var double: Bool { bounds.width >= 900 && bounds.height >= 600 && bounds.width > bounds.height * 1.15 }

    override func layoutSubviews() {
        super.layoutSubviews()
        if bounds.size != laidOut, bounds.width > 100, window != nil { laidOut = bounds.size; rebuild() }
    }
    override func didMoveToWindow() { super.didMoveToWindow(); if window != nil { setNeedsLayout(); becomeFirstResponder() } }

    /// Lays the book out for the current size and style, holding the reading position.
    private func rebuild() {
        guard laidOut.width > 0, let window else { return }
        dropFlight()
        unzoom()
        let s = bounds.size, dark = traitCollection.userInterfaceStyle == .dark
        let pw = double ? (s.width / 2).rounded(.down) : s.width
        let phone = traitCollection.userInterfaceIdiom == .phone
        let top = phone ? max(20, window.safeAreaInsets.top) + 14 : 52, bottom = phone ? max(20, window.safeAreaInsets.bottom) + 30 : 56
        still {
            backgroundColor = Look.colors(look.theme, dark: dark).paper
            stage.frame = bounds
            left.frame = CGRect(x: 0, y: 0, width: pw, height: s.height)
            right.frame = CGRect(x: pw, y: 0, width: s.width - pw, height: s.height)
            right.isHidden = !double
            spine.isHidden = !double
            spine.frame = CGRect(x: pw - 26, y: 0, width: 52, height: s.height)
            (spine.startPoint, spine.endPoint) = (CGPoint(x: 0, y: 0.5), CGPoint(x: 1, y: 0.5))
            spine.colors = [0, dark || look.theme == 4 ? 0.35 : 0.09, 0].map { UIColor.black.withAlphaComponent($0).cgColor }
        }
        make = { [book, look] scale in Engine(book, look, dark: dark, page: CGSize(width: pw, height: s.height), scale: scale, top: top, bottom: bottom) }
        let e = make!(window.screen.scale)
        engine = e
        if let l = e.locate(anchor.sec, anchor.off) { loc = l }
        show()
        prefetch()
        moved()
    }

    private func still(_ f: () -> Void) { CATransaction.begin(); CATransaction.setDisableActions(true); f(); CATransaction.commit() }

    private func after(_ l: RvLoc) -> RvLoc? { engine?.next(l).flatMap { double ? engine?.next($0) : $0 } }
    private func before(_ l: RvLoc) -> RvLoc? { engine?.prev(l).flatMap { double ? engine?.prev($0) ?? $0 : $0 } }

    private nonisolated static func draw(_ e: Engine, _ l: RvLoc, _ double: Bool, _ hit: RvPos? = nil) -> Spread {
        if !double { return (e.shot(l, 0, hit), nil) }
        let rtl = e.book.rtl
        let a = e.shot(l, rtl ? 2 : 1, hit), b = e.next(l).flatMap { e.shot($0, rtl ? 1 : 2, hit) }
        return rtl ? (b, a) : (a, b)
    }

    private func show() {
        guard let engine else { return }
        let s = Self.draw(engine, loc, double, hit)
        still { left.contents = s.left; right.contents = s.right }
    }

    /// Draws neighbouring pages ahead of time so that a turn only has to show them.
    private func prefetch() {
        guard let engine else { return }
        wanted += 1
        let (id, two, near) = (wanted, double, [after(loc), before(loc)])
        for l in near.compactMap({ $0 }) {
            worker.async { [weak self] in
                guard DispatchQueue.main.sync(execute: { self?.wanted == id }) else { return }
                _ = Self.draw(engine, l, two)
            }
        }
    }

    // MARK: Turning

    private var animates: Bool { look.turn != .none && !UIAccessibility.isReduceMotionEnabled }

    /// The last page on screen: the right one of two.
    var last: RvLoc { double ? engine?.next(loc) ?? loc : loc }

    private func arrive(_ l: RvLoc) {
        loc = l
        hit = nil
        anchor = (l.sec, engine?.off(l) ?? 0)
        prefetch()
        moved()
    }

    func turn(_ forward: Bool) {
        dropFlight()
        unzoom()
        // Rapid page turning skips the animation so that pages keep up with the finger.
        let rushed = Date.now.timeIntervalSince(lastTurn) < 0.22
        lastTurn = .now
        if animates && !rushed { if lift(forward) { land(true) } }
        else if let to = forward ? after(loc) : before(loc) { arrive(to); show() }
    }

    private func leaf(_ img: CGImage?, _ frame: CGRect, hinge: CGFloat) -> CALayer {
        let l = CALayer()
        l.backgroundColor = backgroundColor?.cgColor
        l.anchorPoint = CGPoint(x: hinge, y: 0.5)
        l.frame = frame
        l.zPosition = 0.5
        l.contents = img
        l.isDoubleSided = false
        return l
    }
    private func shade(_ on: CALayer) -> CALayer {
        let s = CALayer()
        s.backgroundColor = UIColor.black.cgColor
        s.frame = on.bounds
        s.opacity = 0
        on.addSublayer(s)
        return s
    }

    /// Picks up the sheet that has to move. Returns false at either end of the book.
    private func lift(_ forward: Bool) -> Bool {
        guard let engine, let to = forward ? after(loc) : before(loc) else { return false }
        let two = double, toward = forward != book.rtl
        let old = Self.draw(engine, loc, two), new = Self.draw(engine, to, two)
        var layers: [CALayer] = [], shades: [CALayer] = []
        still {
            if look.turn == .slide {
                let top = toward ? old : new, under = toward ? new : old
                (left.contents, right.contents) = (under.left, under.right)
                let sheet = CALayer()
                sheet.frame = bounds
                (sheet.shadowOpacity, sheet.shadowRadius, sheet.zPosition) = (0.35, 14, 0.5)
                sheet.addSublayer(leaf(top.left, left.frame, hinge: 0.5))
                if two { sheet.addSublayer(leaf(top.right, right.frame, hinge: 0.5)) }
                layers = [sheet]
            } else if two {
                // The sheet is hinged at the spine and has a page on each side.
                (left.contents, right.contents) = toward ? (old.left, new.right) : (new.left, old.right)
                layers = [leaf(toward ? old.right : new.right, right.frame, hinge: 0), leaf(toward ? new.left : old.left, left.frame, hinge: 1)]
                shades = layers.map(shade)
            } else {
                left.contents = toward ? new.left : old.left
                layers = [leaf(toward ? old.left : new.left, left.frame, hinge: 0)]
                shades = layers.map(shade)
            }
            layers.forEach(stage.addSublayer)
        }
        flight = Flight(to: to, toward: toward, double: two, slide: look.turn == .slide, layers: layers, shades: shades)
        pose(0)
        return true
    }

    /// Every value that moves, for a turn that is `p` of the way over.
    private func values(_ f: Flight, _ p: Double) -> [(CALayer, String, Double)] {
        let q = f.toward ? p : 1 - p
        if f.slide { return [(f.layers[0], "position.x", bounds.width / 2 - q * (bounds.width + 30))] }
        if !f.double { return [(f.layers[0], "transform.rotation.y", -q * .pi / 2), (f.shades[0], "opacity", q * 0.4)] }
        return [(f.layers[0], "transform.rotation.y", -q * .pi), (f.layers[1], "transform.rotation.y", (1 - q) * .pi), (f.shades[0], "opacity", q * 0.4), (f.shades[1], "opacity", (1 - q) * 0.4)]
    }

    private func pose(_ p: Double) {
        guard var f = flight else { return }
        f.p = p
        flight = f
        still { for (l, k, v) in values(f, p) { l.setValue(v, forKeyPath: k) } }
    }

    /// Lets go: the sheet falls to the new page, or back.
    private func land(_ done: Bool) {
        guard var f = flight else { return }
        f.landing = true
        flight = f
        let end = done ? 1.0 : 0, far = abs(end - f.p)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        CATransaction.setAnimationDuration((f.slide ? 0.28 : f.double ? 0.42 : 0.36) * max(0.35, far))
        CATransaction.setAnimationTimingFunction(f.p == 0 ? CAMediaTimingFunction(controlPoints: 0.35, 0.05, 0.25, 1) : CAMediaTimingFunction(name: .easeOut))
        let sheet = f.layers[0]
        CATransaction.setCompletionBlock { [weak self] in if self?.flight?.layers.first === sheet { self?.dropFlight() } }
        for (now, then) in zip(values(f, f.p), values(f, end)) {
            let a = CABasicAnimation(keyPath: now.1)
            (a.fromValue, a.toValue) = (now.2, then.2)
            then.0.add(a, forKey: now.1)
            // The resting value must match, or the layer snaps back when the animation ends.
            then.0.setValue(then.2, forKeyPath: then.1)
        }
        CATransaction.commit()
        if done { arrive(f.to) }
    }

    /// Removes a moving sheet at once, leaving the page that `loc` names.
    private func dropFlight() {
        guard let f = flight else { return }
        flight = nil
        show()
        still { f.layers.forEach { $0.removeFromSuperlayer() } }
    }

    // MARK: Touch

    override func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
        guard let g = g as? UIPanGestureRecognizer, zoom == 1 else { return true }
        let v = g.velocity(in: self)
        return abs(v.x) > abs(v.y)
    }

    /// How far over the sheet is when the finger has moved by `dx`.
    private func way(_ f: Flight, _ dx: CGFloat) -> Double { min(max((f.toward ? -dx : dx) / (bounds.width * 0.85), 0), 1) }

    @objc private func panned(_ g: UIPanGestureRecognizer) {
        if zoom > 1 {
            let t = g.translation(in: self)
            g.setTranslation(.zero, in: self)
            return place(zoom, CGPoint(x: shift.x + t.x, y: shift.y + t.y))
        }
        let dx = g.translation(in: self).x, vx = g.velocity(in: self).x
        switch g.state {
        case .began:
            dropFlight()
            if animates { _ = lift((vx < 0) != book.rtl) }
        case .changed:
            guard let f = flight, !f.landing else { return }
            pose(way(f, dx))
        case .ended:
            guard let f = flight, !f.landing else {
                if !animates, abs(dx) > 30 || abs(vx) > 300 { turn((dx < 0) != book.rtl) }
                return
            }
            // A finger that came back to where it started means no, whatever its speed.
            let v = f.toward ? -vx : vx, p = way(f, dx)
            land(p > 0.03 && v > 250 || p > 0.35 && v > -250)
        default: if flight?.landing == false { land(false) }
        }
    }

    @objc private func tapped(_ g: UITapGestureRecognizer) {
        guard let engine else { return }
        dropFlight()
        let touch = g.location(in: self), half = left.bounds.width
        // The same spot on a page that is not enlarged.
        let p = CGPoint(x: (touch.x - bounds.midX - shift.x) / zoom + bounds.midX, y: (touch.y - bounds.midY - shift.y) / zoom + bounds.midY)
        let onRight = double && p.x >= half
        let page = double && onRight != book.rtl ? engine.next(loc) : loc
        if let page, let link = engine.link(page, CGPoint(x: onRight ? p.x - half : p.x, y: p.y)) {
            switch link {
            case .place(let to): jump(to.sec, to.off)
            case .web(let u): UIApplication.shared.open(u)
            case .dead: break
            }
            return
        }
        if touch.x < bounds.width * 0.28 { turn(book.rtl) } else if touch.x > bounds.width * 0.72 { turn(!book.rtl) } else { tappedMiddle() }
    }

    // MARK: Zoom

    /// Enlarges the page and moves it, never past its own edges.
    private func place(_ z: Double, _ to: CGPoint) {
        zoom = min(max(z, 1), 5)
        let (mx, my) = (bounds.width * (zoom - 1) / 2, bounds.height * (zoom - 1) / 2)
        shift = CGPoint(x: min(max(to.x, -mx), mx), y: min(max(to.y, -my), my))
        still { stage.setAffineTransform(CGAffineTransform(translationX: shift.x, y: shift.y).scaledBy(x: zoom, y: zoom)) }
    }
    private func unzoom() { if zoom != 1 { place(1, .zero); show() } }

    @objc private func pinched(_ g: UIPinchGestureRecognizer) {
        switch g.state {
        case .began: dropFlight()
        case .changed:
            // The point between the fingers stays between them.
            let c = g.location(in: self), f = CGPoint(x: c.x - bounds.midX, y: c.y - bounds.midY)
            let z = min(max(zoom * g.scale, 1), 5), k = z / zoom
            place(z, CGPoint(x: f.x - (f.x - shift.x) * k, y: f.y - (f.y - shift.y) * k))
            g.scale = 1
        case .ended, .cancelled:
            if zoom < 1.05 { return unzoom() }
            // Draw the page again, sharp at this size. The limit keeps memory use modest.
            guard let make, let window else { return }
            let (l, two, z) = (loc, double, zoom), e = make(min(window.screen.scale * z, 6))
            worker.async { [weak self] in
                let s = Self.draw(e, l, two)
                DispatchQueue.main.async {
                    guard let self, self.zoom == z, self.loc.sec == l.sec, self.loc.page == l.page else { return }
                    self.still { self.left.contents = s.left; self.right.contents = s.right }
                }
            }
        default: break
        }
    }

    // MARK: Moving about

    private func go(_ sec: Int, _ off: UInt32) {
        guard let engine, let l = engine.locate(sec, off) else { return }
        dropFlight()
        unzoom()
        loc = l
        anchor = (l.sec, l.sec == sec ? off : engine.off(l))
        show()
        prefetch()
        moved()
        UIAccessibility.post(notification: .layoutChanged, argument: self)
    }
    func jump(_ sec: Int, _ off: UInt32) {
        history.append(anchor)
        if history.count > 100 { history.removeFirst() }
        hit = nil
        go(sec, off)
    }
    func jump(progress: Double) { if let engine, let l = engine.at(progress) { jump(l.sec, engine.off(l)) } }
    func back() { if let p = history.popLast() { hit = nil; go(p.sec, p.off) } }

    /// Looks for the next match in the background. The answer is false when there is none.
    func find(_ query: String, forward: Bool, done: @escaping (Bool) -> Void) {
        guard let engine else { return done(false) }
        var from = hit.map { ($0.sec, $0.off) } ?? (loc.sec, engine.off(loc))
        // Start just before this page, so that matches at its very top count.
        if hit == nil, forward { from = from.1 > 0 ? (from.0, from.1 - 1) : ((from.0 > 0 ? from.0 : book.sections) - 1, .max) }
        search += 1
        let mine = search
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let h = engine.find(query, from.0, from.1, forward: forward)
            DispatchQueue.main.async {
                guard let self, self.engine === engine, self.search == mine else { return }
                guard let h else { return done(false) }
                if self.hit == nil { self.history.append(self.anchor) }
                self.hit = h
                if self.double, let n = engine.next(self.loc), let at = engine.locate(h.sec, h.off), n.sec == at.sec, n.page == at.page { self.show() } else { self.go(h.sec, h.off) }
                done(true)
            }
        }
    }
    func clearHit() {
        let had = hit != nil
        hit = nil
        if had { show() }
    }

    // MARK: Keyboard and VoiceOver

    override var canBecomeFirstResponder: Bool { true }
    override var keyCommands: [UIKeyCommand]? {
        [(UIKeyCommand.inputRightArrow, #selector(keyRight)), (UIKeyCommand.inputLeftArrow, #selector(keyLeft)), (" ", #selector(keyNext)),
         (UIKeyCommand.inputDownArrow, #selector(keyNext)), (UIKeyCommand.inputUpArrow, #selector(keyPrevious)), (UIKeyCommand.inputEscape, #selector(keyMenu))].map {
            let c = UIKeyCommand(input: $0.0, modifierFlags: [], action: $0.1)
            c.wantsPriorityOverSystemBehavior = true
            return c
        }
    }
    @objc private func keyRight() { turn(!book.rtl) }
    @objc private func keyLeft() { turn(book.rtl) }
    @objc private func keyNext() { turn(true) }
    @objc private func keyPrevious() { turn(false) }
    @objc private func keyMenu() { tappedMiddle() }

    override var accessibilityLabel: String? {
        get {
            guard let engine else { return nil }
            if book.fixed { return "Page \(loc.sec + 1) of \(book.sections)" }
            let t = ([loc] + (double ? [engine.next(loc)].compactMap { $0 } : [])).map(engine.text).joined(separator: "\n")
            return t.allSatisfy(\.isWhitespace) ? "Picture" : t
        }
        set {}
    }
    override var accessibilityHint: String? { get { "Double-tap for the menu." } set {} }
    override func accessibilityActivate() -> Bool { tappedMiddle(); return true }
    override func accessibilityScroll(_ d: UIAccessibilityScrollDirection) -> Bool {
        let forward: Bool
        switch d { case .next: forward = true; case .previous: forward = false; case .left: forward = !book.rtl; case .right: forward = book.rtl; default: return false }
        guard (forward ? after(loc) : before(loc)) != nil else { return false }
        turn(forward)
        UIAccessibility.post(notification: .pageScrolled, argument: nil)
        return true
    }
}
