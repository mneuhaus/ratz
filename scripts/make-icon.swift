// Draws Ratz's app icon into an .iconset folder (all sizes iconutil expects).
// Usage: swift scripts/make-icon.swift <out.iconset>
//
// The subject is the window's own subject: a few hours of a night as stacked lanes. A dark
// body, four hairlines, a hypnogram band stepping down into deep sleep and one quiet curve
// over it. No face, no moon, no mascot.

import AppKit
import CoreGraphics
import Foundation

func draw(size: CGFloat) -> CGImage? {
    let pixels = Int(size)
    guard let context = CGContext(
        data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else { return nil }
    let s = size / 1024
    func rect(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) -> CGRect {
        CGRect(x: x * s, y: y * s, width: w * s, height: h * s)
    }
    func color(_ hex: UInt32, _ alpha: CGFloat = 1) -> CGColor {
        CGColor(
            srgbRed: CGFloat((hex >> 16) & 0xff) / 255, green: CGFloat((hex >> 8) & 0xff) / 255,
            blue: CGFloat(hex & 0xff) / 255, alpha: alpha)
    }

    // Body squircle (macOS icon grid: 824 px body with 100 px margins).
    let body = rect(100, 100, 824, 824)
    let bodyPath = CGPath(roundedRect: body, cornerWidth: 185 * s, cornerHeight: 185 * s, transform: nil)
    context.addPath(bodyPath)
    context.setFillColor(color(0x16171a))
    context.fillPath()
    context.saveGState()
    context.addPath(bodyPath)
    context.clip()

    // Four hairlines: the lane grid.
    context.setFillColor(color(0xffffff, 0.10))
    for row in 0..<4 {
        context.fill(rect(170, 300 + CGFloat(row) * 118, 684, 2))
    }

    // The hypnogram band, awake at the top stepping down into deep sleep.
    let tones: [UInt32] = [0x3b404b, 0x5a6584, 0x7c89b4, 0xa3b0dc]
    let plan: [(CGFloat, Int)] = [(0, 0), (96, 2), (182, 3), (268, 2), (344, 1), (430, 2), (520, 3), (610, 2), (700, 1)]
    let bandBottom: CGFloat = 300
    let rowHeight: CGFloat = 92
    for (index, step) in plan.enumerated() {
        let next = index + 1 < plan.count ? plan[index + 1].0 : 764
        let width = next - step.0
        if width <= 0 { continue }
        context.setFillColor(color(tones[step.1]))
        context.fill(rect(170 + step.0, bandBottom + CGFloat(3 - step.1) * rowHeight + 8, width - 10, rowHeight - 16))
    }

    // One quiet curve over the band: a night's pressure, drawn in the instrument's own ink.
    let curve = CGMutablePath()
    var first = true
    var x: CGFloat = 170
    while x <= 854 {
        let t = (x - 170) / 684
        let y = 232 + sin(t * .pi * 3.4) * 26 + sin(t * .pi * 9.0) * 8
        let point = CGPoint(x: x * s, y: y * s)
        if first {
            curve.move(to: point)
            first = false
        } else {
            curve.addLine(to: point)
        }
        x += 4
    }
    context.addPath(curve)
    context.setLineWidth(16 * s)
    context.setLineCap(.round)
    context.setLineJoin(.round)
    context.setStrokeColor(color(0xc9ced6))
    context.strokePath()
    context.restoreGState()
    return context.makeImage()
}

func writePNG(_ image: CGImage, to url: URL) throws {
    let rep = NSBitmapImageRep(cgImage: image)
    guard let data = rep.representation(using: .png, properties: [:]) else {
        throw NSError(domain: "icon", code: 1)
    }
    try data.write(to: url)
}

let arguments = CommandLine.arguments
guard arguments.count == 2 else {
    FileHandle.standardError.write("usage: make-icon.swift <out.iconset>\n".data(using: .utf8)!)
    exit(2)
}
let folder = URL(fileURLWithPath: arguments[1])
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
for base in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let pixels = CGFloat(base * scale)
        let name = scale == 1 ? "icon_\(base)x\(base).png" : "icon_\(base)x\(base)@2x.png"
        guard let image = draw(size: pixels) else { exit(1) }
        try writePNG(image, to: folder.appendingPathComponent(name))
    }
}
