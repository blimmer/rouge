import ApplicationServices
import CoreGraphics
import CoreImage
import CoreMedia
import CoreVideo
import Foundation
import ScreenCaptureKit

enum Failure: Error, CustomStringConvertible {
    case usage
    case noWindow(pid_t)
    case noAccess

    var description: String {
        switch self {
        case .usage:
            return "usage: resize-proof <pid> <seconds> <bench|drag> <points per step> <evidence dir>"
        case .noWindow(let pid):
            return "process \(pid) has no window on screen; is Screen Recording allowed for this terminal?"
        case .noAccess:
            return "resizing the window needs Accessibility access for this terminal (System Settings, Privacy & Security)"
        }
    }
}

enum Verdict: String, CaseIterable {
    case matched, scaled, misfit
}

struct Pixel {
    let red: UInt8, green: UInt8, blue: UInt8

    var isGreen: Bool { green > 160 && red < 110 && blue < 110 }
    var isDark: Bool { red < 55 && green < 55 && blue < 55 }
    var isLight: Bool { red > 200 && green > 200 && blue > 200 }
}

final class Checker: NSObject, SCStreamOutput, SCStreamDelegate {
    private let evidence: URL
    private lazy var renderer = CIContext()
    private var last: Double?
    private(set) var counts = [Verdict: Int]()
    private(set) var sizes = Set<String>()
    private(set) var skipped = 0
    private(set) var seconds = 0.0
    private(set) var longestGap = 0.0
    private(set) var failure: Error?

    init(evidence: URL) {
        self.evidence = evidence
    }

    var frames: Int { counts.values.reduce(0, +) }
    var proven: Bool { sizes.count > 1 && counts[.matched] == frames }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        failure = error
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sample.isValid,
            let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
                as? [[SCStreamFrameInfo: Any]],
            let info = attachments.first,
            let status = info[.status] as? Int, SCFrameStatus(rawValue: status) == .complete,
            let rect = info[.contentRect], let content = CGRect(dictionaryRepresentation: rect as! CFDictionary),
            let scale = info[.scaleFactor] as? CGFloat,
            let fit = info[.contentScale] as? CGFloat, fit == 1,
            let buffer = sample.imageBuffer
        else {
            skipped += 1
            return
        }
        CVPixelBufferLockBaseAddress(buffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        let x = Int((content.minX * scale).rounded()), y = Int((content.minY * scale).rounded())
        let width = min(Int((content.width * scale).rounded()), CVPixelBufferGetWidth(buffer) - x)
        let height = min(Int((content.height * scale).rounded()), CVPixelBufferGetHeight(buffer) - y)
        let edge = Int((4 * scale).rounded())
        guard let base = CVPixelBufferGetBaseAddress(buffer), width > 16 * edge, height > 16 * edge else {
            skipped += 1
            return
        }
        let stride = CVPixelBufferGetBytesPerRow(buffer)
        func pixel(_ column: Int, _ row: Int) -> Pixel {
            let bgra = base.advanced(by: (y + row) * stride + (x + column) * 4).assumingMemoryBound(to: UInt8.self)
            return Pixel(red: bgra[2], green: bgra[1], blue: bgra[0])
        }
        let right = [height / 2, height * 2 / 3].allSatisfy {
            pixel(width - edge, $0).isGreen && pixel(width - edge - 1, $0).isDark
        }
        let bottom = [width / 4, width * 3 / 4].allSatisfy {
            pixel($0, height - edge).isGreen && pixel($0, height - edge - 1).isDark
        }
        func hairline(_ at: (Int) -> Pixel) -> Bool {
            at(0).isLight && at(-1).isDark && at(1).isDark
        }
        let crisp = (width < 1280 || hairline { pixel(width - 1024 + $0, height - 3 * edge + edge / 2) })
            && (height < 768 || hairline { pixel(width - 3 * edge + edge / 2, height - 512 + $0) })
        let verdict: Verdict = !(right && bottom) ? .misfit : crisp ? .matched : .scaled
        let time = sample.presentationTimeStamp.seconds
        if let last {
            seconds += time - last
            longestGap = max(longestGap, time - last)
        }
        last = time
        if frames == 0 {
            print("first frame: content \(content) scale \(scale) -> \(width)x\(height) pixels")
        }
        counts[verdict, default: 0] += 1
        sizes.insert("\(width)x\(height)")
        let failures = frames - (counts[.matched] ?? 0)
        guard verdict != .matched, failures <= 20 else { return }
        print("frame \(frames - 1) at \(String(format: "%.3f", time)) s, \(width)x\(height): \(verdict.rawValue)")
        guard failures <= 5 else { return }
        let image = CIImage(cvPixelBuffer: buffer).cropped(to: CGRect(
            x: x, y: CVPixelBufferGetHeight(buffer) - y - height, width: width, height: height))
        let file = evidence.appendingPathComponent("frame-\(frames - 1).png")
        try? FileManager.default.createDirectory(at: evidence, withIntermediateDirectories: true)
        try? renderer.writePNGRepresentation(
            of: image, to: file, format: .BGRA8, colorSpace: CGColorSpace(name: CGColorSpace.sRGB)!)
    }
}

func window(of pid: pid_t) async throws -> SCWindow {
    for _ in 0..<50 {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        let owned = content.windows.filter {
            $0.owningApplication?.processID == pid && $0.windowLayer == 0 && $0.frame.width > 100
        }
        if let largest = owned.max(by: { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }) {
            return largest
        }
        try await Task.sleep(nanoseconds: 100_000_000)
    }
    throw Failure.noWindow(pid)
}

func configuration() -> SCStreamConfiguration {
    var displays = [CGDirectDisplayID](repeating: 0, count: 16)
    var count: UInt32 = 0
    CGGetActiveDisplayList(16, &displays, &count)
    let modes = displays.prefix(Int(count)).compactMap { CGDisplayCopyDisplayMode($0) }
    let config = SCStreamConfiguration()
    config.width = modes.map(\.pixelWidth).max() ?? 3840
    config.height = modes.map(\.pixelHeight).max() ?? 2160
    config.scalesToFit = false
    config.pixelFormat = kCVPixelFormatType_32BGRA
    config.colorSpaceName = CGColorSpace.sRGB
    config.minimumFrameInterval = CMTime(value: 1, timescale: 240)
    config.queueDepth = 8
    config.showsCursor = false
    config.capturesAudio = false
    if #available(macOS 14.0, *) {
        config.ignoreShadowsSingleWindow = true
    }
    return config
}

func sweep(seconds: Double, step: Double, resize: (Double) -> Void) {
    let (span, end) = (40, Date().addingTimeInterval(seconds))
    var index = 0
    while Date() < end {
        let phase = index % (2 * span)
        resize(Double(min(phase, 2 * span - phase)) * step)
        usleep(8_333)
        index += 1
    }
}

func drag(_ window: SCWindow, seconds: Double, step: Double) throws {
    guard CGPreflightPostEventAccess() || CGRequestPostEventAccess() else { throw Failure.noAccess }
    let corner = CGPoint(x: window.frame.maxX - 2, y: window.frame.maxY - 2)
    func post(_ type: CGEventType, _ point: CGPoint) {
        CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left)?
            .post(tap: .cghidEventTap)
    }
    post(.mouseMoved, corner)
    usleep(100_000)
    post(.leftMouseDown, corner)
    sweep(seconds: seconds, step: step) {
        post(.leftMouseDragged, CGPoint(x: corner.x + $0, y: corner.y + $0))
    }
    post(.leftMouseUp, corner)
}

func bench(_ pid: pid_t, seconds: Double, step: Double) throws {
    guard AXIsProcessTrusted() else { throw Failure.noAccess }
    func size(of window: AXUIElement) -> CGSize {
        var (value, size): (CFTypeRef?, CGSize) = (nil, .zero)
        if AXUIElementCopyAttributeValue(window, kAXSizeAttribute as CFString, &value) == .success {
            AXValueGetValue(value as! AXValue, .cgSize, &size)
        }
        return size
    }
    var windows: CFTypeRef?
    AXUIElementCopyAttributeValue(AXUIElementCreateApplication(pid), kAXWindowsAttribute as CFString, &windows)
    let largest = (windows as? [AXUIElement])?.max { size(of: $0).width < size(of: $1).width }
    guard let window = largest else { throw Failure.noWindow(pid) }
    let base = size(of: window)
    sweep(seconds: seconds, step: step) {
        var size = CGSize(width: base.width + $0, height: base.height + $0)
        if let boxed = AXValueCreate(.cgSize, &size) {
            AXUIElementSetAttributeValue(window, kAXSizeAttribute as CFString, boxed)
        }
    }
}

func run() async throws -> Bool {
    let arguments = CommandLine.arguments
    guard arguments.count == 6, let pid = pid_t(arguments[1]), let seconds = Double(arguments[2]),
        let step = Double(arguments[4]), seconds > 0, ["bench", "drag"].contains(arguments[3])
    else { throw Failure.usage }
    let target = try await window(of: pid)
    let checker = Checker(evidence: URL(fileURLWithPath: arguments[5]))
    let filter = SCContentFilter(desktopIndependentWindow: target)
    let stream = SCStream(filter: filter, configuration: configuration(), delegate: checker)
    try stream.addStreamOutput(checker, type: .screen, sampleHandlerQueue: DispatchQueue(label: "resize-proof"))
    try await stream.startCapture()
    if arguments[3] == "drag" {
        try drag(target, seconds: seconds, step: step)
    } else {
        try await MainActor.run { try bench(pid, seconds: seconds, step: step) }
    }
    try? await stream.stopCapture()
    if let failure = checker.failure, checker.frames == 0 {
        throw failure
    }
    let gap = String(format: "%.1f", checker.longestGap * 1000)
    let length = String(format: "%.2f", checker.seconds)
    print("\(checker.frames) frames over \(length) s at \(checker.sizes.count) sizes, longest gap \(gap) ms")
    for verdict in Verdict.allCases {
        print("  \(verdict.rawValue.padding(toLength: 10, withPad: " ", startingAt: 0)) \(checker.counts[verdict] ?? 0)")
    }
    print("  skipped    \(checker.skipped)")
    return checker.proven
}

_ = CGMainDisplayID()
Task {
    do {
        exit(try await run() ? 0 : 1)
    } catch {
        let denied = (error as NSError).code == SCStreamError.userDeclined.rawValue
        let hint = denied ? "\nallow Screen Recording for this terminal in System Settings, Privacy & Security" : ""
        FileHandle.standardError.write(Data("resize-proof: \(error)\(hint)\n".utf8))
        exit(2)
    }
}
dispatchMain()
