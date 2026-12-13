import AppKit

let target = URL(fileURLWithPath: CommandLine.arguments[1])
let pixels = 1024
let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels,
                              bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                              colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
let side = CGFloat(pixels)
let box = NSBezierPath(roundedRect: NSRect(x: side * 0.07, y: side * 0.07, width: side * 0.86, height: side * 0.86),
                       xRadius: side * 0.205, yRadius: side * 0.205)
NSGradient(starting: NSColor(srgbRed: 0.15, green: 0.25, blue: 0.40, alpha: 1),
           ending: NSColor(srgbRed: 0.05, green: 0.08, blue: 0.13, alpha: 1))!.draw(in: box, angle: -90)
NSColor.white.withAlphaComponent(0.19).setStroke()
box.lineWidth = side * 0.007
box.stroke()
let mark = NSBezierPath()
mark.lineWidth = side * 0.048
mark.lineCapStyle = .round
mark.lineJoinStyle = .round
let edges: [(CGFloat, CGFloat, CGFloat, CGFloat)] = [
    (0.41, 0.69, 0.30, 0.58), (0.59, 0.69, 0.70, 0.58),
    (0.41, 0.31, 0.30, 0.42), (0.59, 0.31, 0.70, 0.42),
]
for (x, y, endX, endY) in edges {
    mark.move(to: NSPoint(x: side * x, y: side * y))
    mark.line(to: NSPoint(x: side * endX, y: side * y))
    mark.line(to: NSPoint(x: side * endX, y: side * endY))
}
NSColor(srgbRed: 0.38, green: 0.73, blue: 1, alpha: 1).setStroke()
mark.stroke()
NSColor.white.setFill()
NSBezierPath(ovalIn: NSRect(x: side * 0.466, y: side * 0.466, width: side * 0.068, height: side * 0.068)).fill()
NSGraphicsContext.restoreGraphicsState()
try bitmap.representation(using: .png, properties: [:])!.write(to: target)
