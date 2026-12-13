import CoreGraphics
import CoreImage
import CoreVideo
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// A picture whose content can be checked by a program: four coloured quarters, one of which
/// can be lit up. Used to test the whole path from a host to a viewer without a screen.
public enum TestPattern {
    public struct Color: Equatable {
        public var red: Int, green: Int, blue: Int

        public func isClose(to other: Color, tolerance: Int = 48) -> Bool {
            abs(red - other.red) <= tolerance && abs(green - other.green) <= tolerance && abs(blue - other.blue) <= tolerance
        }
    }

    /// Top left, top right, bottom left, bottom right.
    public static let quarterColors = [
        Color(red: 200, green: 40, blue: 40), Color(red: 40, green: 180, blue: 60),
        Color(red: 40, green: 70, blue: 210), Color(red: 220, green: 190, blue: 40),
    ]
    public static let litColor = Color(red: 240, green: 240, blue: 240)

    /// The quarter (0–3) containing a point given as fractions of the picture.
    public static func quarter(atX x: Double, y: Double) -> Int {
        (y < 0.5 ? 0 : 2) + (x < 0.5 ? 0 : 1)
    }

    /// With `noise`, a band across the middle (clear of the quarters' centres) is filled with
    /// coloured blocks that differ for every value given: a picture that changes all the time, for testing what happens when there is more video than connection.
    public static func make(width: Int, height: Int, lit: Int? = nil, noise: UInt64? = nil) -> CVPixelBuffer? {
        let attributes: [CFString: Any] = [kCVPixelBufferIOSurfacePropertiesKey: [:] as [CFString: Any]]
        var buffer: CVPixelBuffer?
        guard
            CVPixelBufferCreate(nil, width, height, kCVPixelFormatType_32BGRA, attributes as CFDictionary, &buffer)
                == kCVReturnSuccess, let buffer
        else { return nil }
        CVPixelBufferLockBaseAddress(buffer, [])
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return nil }
        let rowBytes = CVPixelBufferGetBytesPerRow(buffer)
        for row in 0..<height {
            let line = base.advanced(by: row * rowBytes).assumingMemoryBound(to: UInt8.self)
            for column in 0..<width {
                let index = (row < height / 2 ? 0 : 2) + (column < width / 2 ? 0 : 1)
                let color = index == lit ? litColor : quarterColors[index]
                line[column * 4] = UInt8(color.blue)
                line[column * 4 + 1] = UInt8(color.green)
                line[column * 4 + 2] = UInt8(color.red)
                line[column * 4 + 3] = 255
            }
        }
        if let noise {
            // Blocks rather than single pixels: busy, but something an encoder can still
            // make smaller by being coarser, as it can with a real screen in motion.
            let block = 8
            var state = noise &* 0x9E37_79B9_7F4A_7C15 | 1
            var colors = [UInt64](repeating: 0, count: width / block + 1)
            for row in (height * 42 / 100)..<(height * 58 / 100) {
                if row % block == 0 || row == height * 42 / 100 {
                    for index in colors.indices {
                        state ^= state << 13
                        state ^= state >> 7
                        state ^= state << 17
                        colors[index] = state
                    }
                }
                let line = base.advanced(by: row * rowBytes).assumingMemoryBound(to: UInt8.self)
                for column in 0..<width {
                    let color = colors[column / block]
                    line[column * 4] = UInt8(truncatingIfNeeded: color)
                    line[column * 4 + 1] = UInt8(truncatingIfNeeded: color >> 8)
                    line[column * 4 + 2] = UInt8(truncatingIfNeeded: color >> 16)
                }
            }
        }
        return buffer
    }

    /// The colour in the middle of one quarter of a BGRA picture.
    public static func color(ofQuarter index: Int, in buffer: CVPixelBuffer) -> Color? {
        guard CVPixelBufferGetPixelFormatType(buffer) == kCVPixelFormatType_32BGRA else { return nil }
        CVPixelBufferLockBaseAddress(buffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return nil }
        let width = CVPixelBufferGetWidth(buffer), height = CVPixelBufferGetHeight(buffer)
        let column = width / 4 + (index % 2) * (width / 2)
        let row = height / 4 + (index / 2) * (height / 2)
        let pixel = base.advanced(by: row * CVPixelBufferGetBytesPerRow(buffer) + column * 4).assumingMemoryBound(to: UInt8.self)
        return Color(red: Int(pixel[2]), green: Int(pixel[1]), blue: Int(pixel[0]))
    }
}

/// Writes a picture as a PNG file.
public func writePNG(_ buffer: CVPixelBuffer, to path: String) -> Bool {
    let image = CIImage(cvPixelBuffer: buffer)
    guard let rendered = CIContext().createCGImage(image, from: image.extent),
        let destination = CGImageDestinationCreateWithURL(
            URL(fileURLWithPath: path) as CFURL, UTType.png.identifier as CFString, 1, nil)
    else { return false }
    CGImageDestinationAddImage(destination, rendered, nil)
    return CGImageDestinationFinalize(destination)
}
