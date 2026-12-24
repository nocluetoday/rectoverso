// Draws the app icon: swift mac/icon.swift <out.iconset>, or swift mac/icon.swift <out.png> ios
import AppKit
let out = CommandLine.arguments[1]
let ios = CommandLine.arguments.count > 2 // iOS rounds the corners itself and allows no transparency
if !ios { try! FileManager.default.createDirectory(atPath: out, withIntermediateDirectories: true) }
func draw(_ px: Int) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: ios ? 3 : 4, hasAlpha: !ios, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 32)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let c = NSGraphicsContext.current!.cgContext
    c.scaleBy(x: CGFloat(px) / 1024, y: CGFloat(px) / 1024)
    if ios { c.translateBy(x: -124, y: -124); c.scaleBy(x: 1.242, y: 1.242) }
    let plate = ios ? NSBezierPath(rect: NSRect(x: 0, y: 0, width: 1024, height: 1024)) : NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 186, yRadius: 186)
    NSGradient(starting: NSColor(srgbRed: 0.10, green: 0.27, blue: 0.33, alpha: 1), ending: NSColor(srgbRed: 0.06, green: 0.16, blue: 0.22, alpha: 1))!.draw(in: plate, angle: -90)
    func page(_ s: CGFloat, _ lift: CGFloat, _ color: NSColor) {
        let p = NSBezierPath(), m: CGFloat = 512
        p.move(to: NSPoint(x: m, y: 330))
        p.curve(to: NSPoint(x: m + s * 290, y: 350 + lift), controlPoint1: NSPoint(x: m + s * 90, y: 385), controlPoint2: NSPoint(x: m + s * 200, y: 385 + lift))
        p.line(to: NSPoint(x: m + s * 290, y: 690 + lift))
        p.curve(to: NSPoint(x: m, y: 670), controlPoint1: NSPoint(x: m + s * 200, y: 725 + lift), controlPoint2: NSPoint(x: m + s * 90, y: 725))
        p.close(); color.setFill(); p.fill()
    }
    let cream = NSColor(srgbRed: 0.98, green: 0.96, blue: 0.91, alpha: 1), shade = NSColor(srgbRed: 0.87, green: 0.84, blue: 0.77, alpha: 1)
    page(-1, -26, shade); page(1, -26, shade); page(-1, 0, cream); page(1, 0, NSColor(srgbRed: 0.94, green: 0.915, blue: 0.86, alpha: 1))
    // One leaf lifting off the right side.
    let leaf = NSBezierPath()
    leaf.move(to: NSPoint(x: 512, y: 330))
    leaf.curve(to: NSPoint(x: 700, y: 455), controlPoint1: NSPoint(x: 560, y: 395), controlPoint2: NSPoint(x: 630, y: 440))
    leaf.line(to: NSPoint(x: 700, y: 800))
    leaf.curve(to: NSPoint(x: 512, y: 670), controlPoint1: NSPoint(x: 630, y: 785), controlPoint2: NSPoint(x: 560, y: 735))
    leaf.close()
    c.setShadow(offset: CGSize(width: 14, height: -10), blur: 36, color: NSColor.black.withAlphaComponent(0.35).cgColor)
    cream.setFill(); leaf.fill()
    return rep.representation(using: .png, properties: [:])!
}
if ios { try! draw(1024).write(to: URL(fileURLWithPath: out)) } else { for s in [16, 32, 128, 256, 512] { for k in [1, 2] {
    try! draw(s * k).write(to: URL(fileURLWithPath: "\(out)/icon_\(s)x\(s)\(k == 2 ? "@2x" : "").png"))
} } }
