// Turn a screen recording into a small looping GIF for the README, with no dependencies
// beyond macOS (AVFoundation reads the frames, ImageIO writes the GIF).
//
//   xcrun swift scripts/makegif.swift IN.mov OUT.gif START END FPS WIDTH X Y W H
//
// START/END in seconds; X Y W H is the crop rectangle as fractions of the frame.
// docs/media/quick-fix.gif: 2.0 16.5 8 900 0 0.035 0.845 0.25
import AVFoundation
import ImageIO
import UniformTypeIdentifiers
let a = CommandLine.arguments
let asset = AVURLAsset(url: URL(fileURLWithPath: a[1]))
let (start, end, fps, width) = (Double(a[3])!, Double(a[4])!, Double(a[5])!, Double(a[6])!)
let (cx, cy, cw, ch) = (Double(a[7])!, Double(a[8])!, Double(a[9])!, Double(a[10])!)
let gen = AVAssetImageGenerator(asset: asset)
gen.appliesPreferredTrackTransform = true
gen.requestedTimeToleranceBefore = .zero
gen.requestedTimeToleranceAfter = .zero
let frames = Int(((end - start) * fps).rounded())
let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: a[2]) as CFURL, UTType.gif.identifier as CFString, frames, nil)!
CGImageDestinationSetProperties(dest, [kCGImagePropertyGIFDictionary: [kCGImagePropertyGIFLoopCount: 0]] as CFDictionary)
let frameProps = [kCGImagePropertyGIFDictionary: [kCGImagePropertyGIFDelayTime: 1.0 / fps]] as CFDictionary
for i in 0..<frames {
    let t = CMTime(seconds: start + Double(i) / fps, preferredTimescale: 600)
    guard let img = try? gen.copyCGImage(at: t, actualTime: nil) else { continue }
    let (iw, ih) = (Double(img.width), Double(img.height))
    let cropped = img.cropping(to: CGRect(x: iw * cx, y: ih * cy, width: iw * cw, height: ih * ch))!
    let scale = width / Double(cropped.width)
    let (w, h) = (Int(width), Int(Double(cropped.height) * scale))
    let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                        space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    ctx.interpolationQuality = .high
    ctx.draw(cropped, in: CGRect(x: 0, y: 0, width: w, height: h))
    CGImageDestinationAddImage(dest, ctx.makeImage()!, frameProps)
}
print(CGImageDestinationFinalize(dest) ? "wrote \(frames) frames" : "failed")
