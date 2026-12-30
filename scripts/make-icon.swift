// make-icon.swift: draws the app icon for the menu bar app.
//
// WHAT IT DOES
//   Draws a 1024×1024 picture: a rounded square in dark plum, a terminal
//   prompt ">_" in dusty rose, and a small orange dot (a "busy" light), then
//   saves it as a PNG. scripts/make-icon.sh turns that into AppIcon.icns,
//   the icon file macOS uses in Finder, the Dock and Applications.
//
//   It's drawn with code (Apple's own drawing library) rather than in an
//   image editor, so anyone can change the colours and rebuild it.
//
// WHAT YOU NEED FIRST
//   A Mac with Xcode Command Line Tools (`xcode-select --install`).
//
// HOW TO RUN IT
//   sh scripts/make-icon.sh        (runs this and builds assets/AppIcon.icns)
//
// WHAT IT PRODUCES
//   The PNG path given as the first argument.

import AppKit

let size: CGFloat = 1024
let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "icon-1024.png"

// Colours (red, green, blue from 0 to 255).
func rgb(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat) -> NSColor {
    NSColor(srgbRed: r / 255, green: g / 255, blue: b / 255, alpha: 1)
}
let plumTop = rgb(58, 40, 62)       // background, top
let plumBottom = rgb(29, 22, 33)    // background, bottom
let rose = rgb(231, 161, 193)       // #e7a1c1, the prompt
let orange = rgb(244, 164, 102)     // #f4a466, the busy light

let image = NSImage(size: NSSize(width: size, height: size))
image.lockFocus()

// macOS icons sit inside a rounded square with some empty space around it
// (Apple's template uses about 10% margin and a ~22% corner radius).
let inset: CGFloat = 100
let tile = NSRect(x: inset, y: inset, width: size - 2 * inset, height: size - 2 * inset)
let radius = tile.width * 0.225
let shape = NSBezierPath(roundedRect: tile, xRadius: radius, yRadius: radius)

// A soft shadow under the tile, like other Mac app icons.
NSGraphicsContext.saveGraphicsState()
let shadow = NSShadow()
shadow.shadowColor = NSColor.black.withAlphaComponent(0.35)
shadow.shadowBlurRadius = 28
shadow.shadowOffset = NSSize(width: 0, height: -12)
shadow.set()
plumBottom.setFill()
shape.fill()
NSGraphicsContext.restoreGraphicsState()

// The tile: a top-to-bottom gradient.
NSGradient(starting: plumTop, ending: plumBottom)!.draw(in: shape, angle: -90)

// The ">" chevron: two thick strokes with rounded ends.
let chevron = NSBezierPath()
chevron.lineWidth = 64
chevron.lineCapStyle = .round
chevron.lineJoinStyle = .round
chevron.move(to: NSPoint(x: 300, y: 650))
chevron.line(to: NSPoint(x: 470, y: 512))
chevron.line(to: NSPoint(x: 300, y: 374))
rose.setStroke()
chevron.stroke()

// The "_" cursor.
let cursor = NSBezierPath(roundedRect: NSRect(x: 520, y: 350, width: 210, height: 60), xRadius: 30, yRadius: 30)
rose.setFill()
cursor.fill()

// The busy light, top right of the tile.
let dot = NSBezierPath(ovalIn: NSRect(x: 680, y: 640, width: 92, height: 92))
orange.setFill()
dot.fill()

image.unlockFocus()

// Save as PNG.
guard let tiff = image.tiffRepresentation,
      let rep = NSBitmapImageRep(data: tiff),
      let png = rep.representation(using: .png, properties: [:]) else {
    fatalError("couldn't encode the PNG")
}
try png.write(to: URL(fileURLWithPath: out))
print("wrote \(out)")
