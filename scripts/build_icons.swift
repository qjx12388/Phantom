#!/usr/bin/env swift
import AppKit
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let root = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
let iconsDir = root.appendingPathComponent("assets/icons", isDirectory: true)
let rawUrl = iconsDir.appendingPathComponent("phantom-raw.png")

guard let srcProvider = CGDataProvider(url: rawUrl as CFURL),
      let rawImage = CGImage(
          pngDataProviderSource: srcProvider,
          decode: nil,
          shouldInterpolate: true,
          intent: .defaultIntent
      ) else {
    fputs("Failed to read master icon at \(rawUrl.path)\n", stderr)
    exit(1)
}

let srgb = CGColorSpace(name: CGColorSpace.sRGB)!

func makeBitmapContext(width: Int, height: Int, alphaInfo: CGImageAlphaInfo = .premultipliedLast) -> CGContext {
    let info = CGBitmapInfo.byteOrder32Big.rawValue | alphaInfo.rawValue
    guard let ctx = CGContext(
        data: nil,
        width: width,
        height: height,
        bitsPerComponent: 8,
        bytesPerRow: width * 4,
        space: srgb,
        bitmapInfo: info
    ) else {
        fputs("Failed to create CGContext \(width)x\(height)\n", stderr)
        exit(1)
    }
    ctx.interpolationQuality = .high
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)
    return ctx
}

func writePng(_ image: CGImage, to url: URL) {
    try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    guard let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil) else {
        fputs("Failed to create PNG destination \(url.path)\n", stderr)
        exit(1)
    }
    CGImageDestinationAddImage(dest, image, nil)
    if !CGImageDestinationFinalize(dest) {
        fputs("Failed to write PNG \(url.path)\n", stderr)
        exit(1)
    }
}

func pngData(for image: CGImage) -> Data {
    let data = NSMutableData()
    guard let dest = CGImageDestinationCreateWithData(data as CFMutableData, UTType.png.identifier as CFString, 1, nil) else {
        fputs("Failed to encode in-memory PNG\n", stderr)
        exit(1)
    }
    CGImageDestinationAddImage(dest, image, nil)
    guard CGImageDestinationFinalize(dest) else {
        fputs("Failed to finalize in-memory PNG\n", stderr)
        exit(1)
    }
    return data as Data
}

func continuousSquirclePath(rect: CGRect, radius: CGFloat) -> CGPath {
    return NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).cgPath
}

func renderMasterSquircle(size: Int = 1024) -> CGImage {
    let s = CGFloat(size)
    let ctx = makeBitmapContext(width: size, height: size)
    ctx.clear(CGRect(x: 0, y: 0, width: s, height: s))

    // Apple macOS HIG icon canvas: 824x824 centered inside 1024x1024 with ~185px corner radius
    let inset = s * (100.0 / 1024.0)
    let box = CGRect(x: inset, y: inset, width: s - 2.0 * inset, height: s - 2.0 * inset)
    let radius = s * (185.0 / 1024.0)
    let squircle = continuousSquirclePath(rect: box, radius: radius)

    // Soft downward Dock drop shadow
    ctx.saveGState()
    ctx.setShadow(
        offset: CGSize(width: 0, height: -s * (18.0 / 1024.0)),
        blur: s * (28.0 / 1024.0),
        color: CGColor(colorSpace: srgb, components: [0.0, 0.0, 0.0, 0.45])!
    )
    ctx.addPath(squircle)
    ctx.setFillColor(CGColor(colorSpace: srgb, components: [0.09, 0.11, 0.15, 1.0])!)
    ctx.fillPath()
    ctx.restoreGState()

    // Clip to squircle and draw master artwork slightly overscanned to ensure crisp edges
    ctx.saveGState()
    ctx.addPath(squircle)
    ctx.clip()
    let overscan = box.insetBy(dx: -s * 0.01, dy: -s * 0.01)
    ctx.draw(rawImage, in: overscan)

    // Subtle top specular highlight & 1px inner glass edge bevel
    let topGlow = CGGradient(
        colorsSpace: srgb,
        colors: [
            CGColor(colorSpace: srgb, components: [1.0, 1.0, 1.0, 0.14])!,
            CGColor(colorSpace: srgb, components: [1.0, 1.0, 1.0, 0.0])!,
        ] as CFArray,
        locations: [0.0, 1.0]
    )!
    ctx.drawLinearGradient(
        topGlow,
        start: CGPoint(x: s * 0.5, y: box.maxY),
        end: CGPoint(x: s * 0.5, y: box.maxY - box.height * 0.14),
        options: []
    )
    ctx.restoreGState()

    ctx.saveGState()
    let bevelRect = box.insetBy(dx: 0.75, dy: 0.75)
    ctx.addPath(continuousSquirclePath(rect: bevelRect, radius: max(1.0, radius - 0.75)))
    ctx.setStrokeColor(CGColor(colorSpace: srgb, components: [0.65, 0.78, 1.0, 0.22])!)
    ctx.setLineWidth(1.5)
    ctx.strokePath()
    ctx.restoreGState()

    return ctx.makeImage()!
}

func resizeImage(_ image: CGImage, width: Int, height: Int, opaque: Bool = false) -> CGImage {
    let ctx = makeBitmapContext(
        width: width,
        height: height,
        alphaInfo: opaque ? .noneSkipLast : .premultipliedLast
    )
    if opaque {
        ctx.setFillColor(CGColor(colorSpace: srgb, components: [0.09, 0.11, 0.15, 1.0])!)
        ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))
    } else {
        ctx.clear(CGRect(x: 0, y: 0, width: width, height: height))
    }
    ctx.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    return ctx.makeImage()!
}

// 1. Desktop squircle master PNG (1024x1024)
let macIcon1024 = renderMasterSquircle(size: 1024)
writePng(macIcon1024, to: iconsDir.appendingPathComponent("phantom.png"))

// 2. macOS .icns via iconutil
let iconsetUrl = URL(fileURLWithPath: NSTemporaryDirectory())
    .appendingPathComponent("Phantom-\(ProcessInfo.processInfo.processIdentifier).iconset", isDirectory: true)
try? FileManager.default.removeItem(at: iconsetUrl)
try FileManager.default.createDirectory(at: iconsetUrl, withIntermediateDirectories: true)

let icnsSpecs: [(String, Int)] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]
for (name, px) in icnsSpecs {
    let resized = px == 1024 ? macIcon1024 : resizeImage(macIcon1024, width: px, height: px)
    writePng(resized, to: iconsetUrl.appendingPathComponent(name))
}

let icnsOut = iconsDir.appendingPathComponent("Phantom.icns")
let iconutil = Process()
iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
iconutil.arguments = ["-c", "icns", iconsetUrl.path, "-o", icnsOut.path]
try iconutil.run()
iconutil.waitUntilExit()
try? FileManager.default.removeItem(at: iconsetUrl)
if iconutil.terminationStatus != 0 {
    fputs("iconutil failed with status \(iconutil.terminationStatus)\n", stderr)
    exit(1)
}

// 3. Multi-resolution Windows .ico (PNG frames)
let icoSizes = [16, 32, 48, 64, 128, 256]
let frames = icoSizes.map { sz in pngData(for: resizeImage(macIcon1024, width: sz, height: sz)) }
var icoData = Data()
func appendU16(_ d: inout Data, _ v: UInt16) {
    var le = v.littleEndian
    d.append(Data(bytes: &le, count: 2))
}
func appendU32(_ d: inout Data, _ v: UInt32) {
    var le = v.littleEndian
    d.append(Data(bytes: &le, count: 4))
}
appendU16(&icoData, 0)
appendU16(&icoData, 1)
appendU16(&icoData, UInt16(frames.count))
var offset = UInt32(6 + 16 * frames.count)
for (idx, sz) in icoSizes.enumerated() {
    let dimByte: UInt8 = sz >= 256 ? 0 : UInt8(sz)
    icoData.append(dimByte)
    icoData.append(dimByte)
    icoData.append(0)
    icoData.append(0)
    appendU16(&icoData, 1)
    appendU16(&icoData, 32)
    let len = UInt32(frames[idx].count)
    appendU32(&icoData, len)
    appendU32(&icoData, offset)
    offset += len
}
for frame in frames {
    icoData.append(frame)
}
try icoData.write(to: iconsDir.appendingPathComponent("phantom.ico"))

// 4. Linux desktop PNGs
writePng(resizeImage(macIcon1024, width: 512, height: 512), to: iconsDir.appendingPathComponent("phantom-512.png"))
writePng(resizeImage(macIcon1024, width: 256, height: 256), to: iconsDir.appendingPathComponent("phantom-256.png"))

// 5. Embedded 64x64 unpremultiplied RGBA for winit runtime window icon (16,384 bytes)
let winCtx = makeBitmapContext(width: 64, height: 64, alphaInfo: .premultipliedLast)
winCtx.clear(CGRect(x: 0, y: 0, width: 64, height: 64))
winCtx.draw(macIcon1024, in: CGRect(x: 0, y: 0, width: 64, height: 64))
let premulPtr = winCtx.data!.bindMemory(to: UInt8.self, capacity: 64 * 64 * 4)
var straightRgba = Data(count: 64 * 64 * 4)
straightRgba.withUnsafeMutableBytes { outBuf in
    let dst = outBuf.bindMemory(to: UInt8.self)
    for i in stride(from: 0, to: 64 * 64 * 4, by: 4) {
        let a = Int(premulPtr[i + 3])
        if a == 0 {
            dst[i] = 0
            dst[i + 1] = 0
            dst[i + 2] = 0
            dst[i + 3] = 0
        } else if a == 255 {
            dst[i] = premulPtr[i]
            dst[i + 1] = premulPtr[i + 1]
            dst[i + 2] = premulPtr[i + 2]
            dst[i + 3] = 255
        } else {
            dst[i] = UInt8(min(255, (Int(premulPtr[i]) * 255 + a / 2) / a))
            dst[i + 1] = UInt8(min(255, (Int(premulPtr[i + 1]) * 255 + a / 2) / a))
            dst[i + 2] = UInt8(min(255, (Int(premulPtr[i + 2]) * 255 + a / 2) / a))
            dst[i + 3] = UInt8(a)
        }
    }
}
try straightRgba.write(to: iconsDir.appendingPathComponent("window_icon_64.rgba"))

// 6. iOS opaque 1024x1024 AppIcon
let iosIcon = resizeImage(rawImage, width: 1024, height: 1024, opaque: true)
writePng(
    iosIcon,
    to: root.appendingPathComponent("apps/ios/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png")
)

// 7. Android launcher mipmaps
writePng(
    resizeImage(macIcon1024, width: 192, height: 192),
    to: root.appendingPathComponent("apps/android/app/src/main/res/mipmap-xxxhdpi/ic_launcher.png")
)
writePng(
    resizeImage(macIcon1024, width: 96, height: 96),
    to: root.appendingPathComponent("apps/android/app/src/main/res/mipmap-xhdpi/ic_launcher.png")
)

print("Generated all Phantom icon assets successfully.")
