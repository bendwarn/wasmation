import AppKit
import ApplicationServices
import CoreGraphics
import ScreenCaptureKit
import Vision
import Darwin
import UserNotifications

struct CapturedWindow {
    let image: CGImage
    let contentRect: CGRect
    let windowID: CGWindowID
    let processID: pid_t
    let title: String
}

struct InventoryScan {
    let weaponAnchor: GridAnchor?
}

struct GridCell {
    let row: Int
    let column: Int
    let point: CGPoint
}

struct GridAnchor {
    let x: CGFloat
    let y: CGFloat
}

let resultFilePath: String? = {
    guard let index = CommandLine.arguments.firstIndex(of: "--result-file"),
          CommandLine.arguments.indices.contains(index + 1) else {
        return nil
    }
    return CommandLine.arguments[index + 1]
}()

let errorLogURL = Bundle.main.bundleURL
    .deletingLastPathComponent()
    .appendingPathComponent("WeaponGridClicker-error.log")

func clearPreviousResults() {
    try? FileManager.default.removeItem(at: errorLogURL)
    if let resultFilePath {
        try? FileManager.default.removeItem(at: URL(fileURLWithPath: resultFilePath))
    }
}

func writeShortcutResult(_ message: String) {
    guard let resultFilePath else { return }
    try? "\(message)\n".write(
        to: URL(fileURLWithPath: resultFilePath),
        atomically: true,
        encoding: .utf8
    )
}

func writeError(_ message: String, relayToShortcut: Bool = true) {
    let formatter = ISO8601DateFormatter()
    let result = "\(formatter.string(from: Date()))\nERROR: \(message)\n"
    try? result.write(to: errorLogURL, atomically: true, encoding: .utf8)
    if relayToShortcut {
        writeShortcutResult(result)
    }
}

final class NotificationRequestResult: @unchecked Sendable {
    private let lock = NSLock()
    private var didSchedule = false

    func setScheduled(_ value: Bool) {
        lock.lock()
        didSchedule = value
        lock.unlock()
    }

    func isScheduled() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return didSchedule
    }
}

func permissionSettingsURL(for message: String) -> String? {
    if message.contains("螢幕錄製") {
        return "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
    }
    if message.contains("控制滑鼠") {
        return "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
    }
    return nil
}

func postPermissionNotification(for message: String) -> Bool {
    guard let settingsURL = permissionSettingsURL(for: message) else { return false }

    let openSettings = UNNotificationAction(
        identifier: "OPEN_SETTINGS",
        title: "開啟設定",
        options: [.foreground]
    )
    let category = UNNotificationCategory(
        identifier: "WEAPON_GRID_PERMISSION",
        actions: [openSettings],
        intentIdentifiers: [],
        options: []
    )
    let center = UNUserNotificationCenter.current()
    center.setNotificationCategories([category])

    let completion = DispatchSemaphore(value: 0)
    let result = NotificationRequestResult()
    DispatchQueue.global(qos: .userInitiated).async {
        center.requestAuthorization(options: [.alert]) { granted, _ in
            guard granted else {
                completion.signal()
                return
            }

            let content = UNMutableNotificationContent()
            content.title = message.contains("螢幕錄製") ? "需要螢幕錄製權限" : "需要滑鼠控制權限"
            content.body = "點此通知或按「開啟設定」前往相關權限設定。"
            content.categoryIdentifier = category.identifier
            content.userInfo = ["settingsURL": settingsURL]

            let request = UNNotificationRequest(
                identifier: "weapon-grid-permission-error",
                content: content,
                trigger: nil
            )
            center.add(request) { error in
                result.setScheduled(error == nil)
                completion.signal()
            }
        }
    }
    completion.wait()
    return result.isScheduled()
}

final class SettingsNotificationRouter: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    private var handledNotification = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) { [weak self] in
            guard let self, !self.handledNotification else { return }
            NSApp.terminate(nil)
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        guard response.actionIdentifier != UNNotificationDismissActionIdentifier else {
            completionHandler()
            DispatchQueue.main.async { NSApp.terminate(nil) }
            return
        }

        handledNotification = true
        let settingsURL = response.notification.request.content.userInfo["settingsURL"] as? String
        completionHandler()
        DispatchQueue.main.async {
            if let settingsURL, let url = URL(string: settingsURL) {
                NSWorkspace.shared.open(url)
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
                NSApp.terminate(nil)
            }
        }
    }
}

let settingsNotificationRouter = SettingsNotificationRouter()

func fail(_ message: String) -> Never {
    let isPermissionError = permissionSettingsURL(for: message) != nil
    writeError(message, relayToShortcut: !isPermissionError)
    if isPermissionError, postPermissionNotification(for: message) {
        if let resultFilePath {
            try? Data().write(to: URL(fileURLWithPath: resultFilePath), options: .atomic)
        }
        exit(0)
    }
    if isPermissionError {
        writeError(message)
    }
    fputs("點擊武器 18 格：\(message)\n", stderr)
    exit(1)
}

let diagnosticInvocation = CommandLine.arguments.contains("--dry-run") ||
    CommandLine.arguments.contains("--ocr-diagnostic")
if resultFilePath == nil && !diagnosticInvocation {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    app.delegate = settingsNotificationRouter
    UNUserNotificationCenter.current().delegate = settingsNotificationRouter
    app.run()
    exit(0)
}

clearPreviousResults()

func captureInventoryWindows() async throws -> [CapturedWindow] {
    guard CGPreflightScreenCaptureAccess() else {
        throw NSError(domain: "ClickWeaponGrid", code: 10, userInfo: [
            NSLocalizedDescriptionKey: "螢幕錄製權限尚未授予捷徑。"
        ])
    }

    let content = try await SCShareableContent.excludingDesktopWindows(
        false,
        onScreenWindowsOnly: true
    )

    let frontmostApp = NSWorkspace.shared.frontmostApplication
    guard let braveApp = frontmostApp?.bundleIdentifier == "com.brave.Browser"
        ? frontmostApp
        : NSWorkspace.shared.runningApplications.first(where: {
            $0.bundleIdentifier == "com.brave.Browser"
        }) else {
        throw NSError(domain: "ClickWeaponGrid", code: 1, userInfo: [
            NSLocalizedDescriptionKey: "Brave 尚未執行。"
        ])
    }
    let windowInfo = CGWindowListCopyWindowInfo(
        [.optionOnScreenOnly, .excludeDesktopElements],
        kCGNullWindowID
    ) as? [[String: Any]] ?? []

    let activeWindow: SCWindow
    let processID: pid_t
    let windowNumber: CGWindowID
    processID = braveApp.processIdentifier
    let braveWindows = windowInfo.filter {
        ($0[kCGWindowOwnerPID as String] as? pid_t) == processID &&
        ($0[kCGWindowLayer as String] as? Int) == 0
    }
    let targetWindowInfo: [String: Any]?
    if frontmostApp?.processIdentifier == processID {
        targetWindowInfo = braveWindows.first
    } else {
        // macOS Services hands execution to Shortcuts before launching this
        // helper, so Brave is often no longer the frontmost app here. Select
        // its visible game window by title, then activate it before clicking.
        targetWindowInfo = braveWindows.first(where: {
            (($0[kCGWindowName as String] as? String) ?? "")
                .localizedCaseInsensitiveContains("神姬計劃X")
        })
    }
    guard let targetWindowInfo,
          let id = targetWindowInfo[kCGWindowNumber as String] as? CGWindowID,
          let window = content.windows.first(where: {
              $0.isOnScreen && $0.windowID == id &&
              $0.owningApplication?.processID == processID
          }) else {
        throw NSError(domain: "ClickWeaponGrid", code: 2, userInfo: [
            NSLocalizedDescriptionKey: "找不到 Brave 的遊戲視窗。請確認遊戲分頁已開啟，並保持視窗顯示在桌面上。"
        ])
    }
    activeWindow = window
    windowNumber = id

    func overlapArea(_ display: SCDisplay) -> CGFloat {
        let intersection = activeWindow.frame.intersection(display.frame)
        return intersection.isNull ? 0 : intersection.width * intersection.height
    }
    guard let display = content.displays.max(by: {
        overlapArea($0) < overlapArea($1)
    }), overlapArea(display) > 0 else {
        throw NSError(domain: "ClickWeaponGrid", code: 4, userInfo: [
            NSLocalizedDescriptionKey: "找不到 Brave 視窗所在的螢幕。"
        ])
    }

    // Use a display-backed filter. A desktop-independent window filter
    // can abort command-line Shortcuts runs inside SkyLight initialization.
    let filter = SCContentFilter(display: display, including: [activeWindow])
    let configuration = SCStreamConfiguration()
    let scale = CGFloat(filter.pointPixelScale)
    configuration.width = max(1, Int(filter.contentRect.width * scale))
    configuration.height = max(1, Int(filter.contentRect.height * scale))
    let image = try await SCScreenshotManager.captureImage(
        contentFilter: filter,
        configuration: configuration
    )
    return [CapturedWindow(
        image: image,
        contentRect: filter.contentRect,
        windowID: windowNumber,
        processID: processID,
        title: activeWindow.title ?? "未命名視窗"
    )]
}

func scanInventory(in image: CGImage) throws -> InventoryScan {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = false
    let supported = try request.supportedRecognitionLanguages()
    request.recognitionLanguages = ["zh-Hant", "en-US"].filter(supported.contains)
    try VNImageRequestHandler(cgImage: image).perform([request])

    let observations = request.results ?? []
    // "武器" is a visual anchor for this screen. The selected inventory tab
    // may be another category; the 18-card grid should still be clicked.
    let anchor = observations.compactMap { observation -> GridAnchor? in
        guard let text = observation.topCandidates(1).first?.string,
              text.contains("武器") else { return nil }
        return GridAnchor(
            x: observation.boundingBox.midX * CGFloat(image.width),
            y: (1 - observation.boundingBox.midY) * CGFloat(image.height)
        )
    }.min { $0.y < $1.y }

    return InventoryScan(weaponAnchor: anchor)
}

struct InferredGrid {
    let rows: [[CGPoint]]
}

func inferGrid(from anchor: GridAnchor, image: CGImage) -> InferredGrid? {
    // Both supplied screenshots show about 249 px between card centers. In
    // the original screenshot, the first card center is 60 px left and 245 px
    // below the center of the "武器" label. Use those measured offsets directly
    // instead of estimating layout from OCR glyph height.
    let columnPitch: CGFloat = 249
    let rowPitch: CGFloat = 249
    let firstCenter = CGPoint(
        x: anchor.x - 60,
        y: anchor.y + 245
    )
    guard firstCenter.x >= 0,
          firstCenter.y >= 0,
          firstCenter.x + 5 * columnPitch < CGFloat(image.width),
          firstCenter.y + 2 * rowPitch < CGFloat(image.height) else {
        return nil
    }

    let rows = (0..<3).map { row in
        (0..<6).map { column in
            CGPoint(
                x: firstCenter.x + CGFloat(column) * columnPitch,
                y: firstCenter.y + CGFloat(row) * rowPitch
            )
        }
    }
    return InferredGrid(rows: rows)
}

let captures: [CapturedWindow]
let inspectionMode = CommandLine.arguments.contains("--dry-run") ||
    CommandLine.arguments.contains("--ocr-diagnostic")
do {
    captures = try await captureInventoryWindows()
} catch {
    let captureError = error as NSError
    if captureError.domain == "ClickWeaponGrid", captureError.code == 10 {
        let granted = CGRequestScreenCaptureAccess()
        fail(granted
            ? "已完成螢幕錄製權限檢查；本次沒有點擊。請再執行捷徑一次。"
            : "權限問題：點擊武器 18 格 App 沒有螢幕錄製權限，尚未開始辨識文字。請到「系統設定 > 隱私權與安全性 > 螢幕錄製」允許「點擊武器 18 格」，再執行捷徑。")
    }
    fail("畫面擷取問題：螢幕錄製權限檢查已通過，但無法擷取 Brave 遊戲視窗。\(error.localizedDescription)（\(captureError.domain) \(captureError.code)）")
}

if inspectionMode, let capture = captures.first {
    let debugURL = URL(fileURLWithPath: "/Users/bendwarn/Documents/Codex/2026-10-22/new-chat/work/weapon-latest.png")
    let bitmap = NSBitmapImageRep(cgImage: capture.image)
    if let png = bitmap.representation(using: .png, properties: [:]) {
        try? png.write(to: debugURL)
    }
}

if CommandLine.arguments.contains("--ocr-diagnostic"), let capture = captures.first {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = false
    do {
        let supported = try request.supportedRecognitionLanguages()
        let preferred = ["zh-Hant", "ja-JP", "en-US"]
        request.recognitionLanguages = preferred.filter(supported.contains)
        try VNImageRequestHandler(cgImage: capture.image).perform([request])
        let lines = (request.results ?? []).compactMap { observation -> (String, CGFloat, CGFloat)? in
            guard let text = observation.topCandidates(1).first?.string else { return nil }
            return (
                text,
                observation.boundingBox.midX * CGFloat(capture.image.width),
                (1 - observation.boundingBox.midY) * CGFloat(capture.image.height)
            )
        }.sorted { lhs, rhs in
            abs(lhs.2 - rhs.2) > 20 ? lhs.2 < rhs.2 : lhs.1 < rhs.1
        }
        guard !lines.isEmpty else {
            fail("文字辨識結果：已成功擷取 Brave 遊戲畫面，但 OCR 沒有找到任何文字。這表示目前不是螢幕錄製權限錯誤。")
        }
        print("OCR診斷：視窗「\(capture.title)」，可用語言：\(request.recognitionLanguages.joined(separator: ", "))，共辨識 \(lines.count) 段文字。")
        for (index, line) in lines.prefix(80).enumerated() {
            print("\(index + 1). (\(Int(line.1)),\(Int(line.2))) \(line.0)")
        }
        exit(0)
    } catch {
        fail("OCR 診斷失敗：\(error.localizedDescription)")
    }
}

let scans: [(capture: CapturedWindow, result: InventoryScan)]
do {
    scans = try captures.map { capture in
        (capture, try scanInventory(in: capture.image))
    }
} catch {
    fail("畫面辨識失敗：\(error.localizedDescription)")
}

let weaponWindows = scans.filter { $0.result.weaponAnchor != nil }
guard !weaponWindows.isEmpty else {
    fail("定位武器失敗：目前畫面找不到「武器」定位文字。請先切到遊戲格子畫面再執行捷徑。")
}
guard weaponWindows.count == 1, let selected = weaponWindows.first else {
    fail("目前有多個 Brave 視窗包含「武器」定位文字，無法判斷要點擊哪個遊戲視窗。")
}

let capture = selected.capture
let image = capture.image
guard let weaponAnchor = selected.result.weaponAnchor,
      let grid = inferGrid(from: weaponAnchor, image: image) else {
    fail("定位到「武器」文字，但依照目前畫面比例計算出的 6×3 格子超出視窗範圍，沒有送出點擊。請確認遊戲視窗完整顯示，且沒有改變遊戲縮放比例。")
}

let scaleX = capture.contentRect.width / CGFloat(image.width)
let scaleY = capture.contentRect.height / CGFloat(image.height)

// The total label sits near the card's lower-left corner. These proportions
// place the click at the card center and scale with the detected grid spacing.
let targets: [GridCell] = grid.rows.enumerated().flatMap { rowIndex, row in
    row.enumerated().map { columnIndex, center in
        let point = CGPoint(
            x: capture.contentRect.minX + center.x * scaleX,
            y: capture.contentRect.minY + center.y * scaleY
        )
        return GridCell(row: rowIndex + 1, column: columnIndex + 1, point: point)
    }
}

guard targets.count == 18 else {
    fail("點擊座標數量不正確。")
}

if !CommandLine.arguments.contains("--dry-run") {
    guard let brave = NSRunningApplication(processIdentifier: capture.processID) else {
        fail("無法啟用 Brave 遊戲視窗；尚未開始點擊。")
    }
    brave.activate(options: [])
    for _ in 0..<30 {
        if NSWorkspace.shared.frontmostApplication?.processIdentifier == capture.processID {
            break
        }
        usleep(100_000)
    }
    guard NSWorkspace.shared.frontmostApplication?.bundleIdentifier == "com.brave.Browser",
          let currentBraveWindowInfo = (CGWindowListCopyWindowInfo(
              [.optionOnScreenOnly, .excludeDesktopElements],
              kCGNullWindowID
          ) as? [[String: Any]])?.first(where: {
              ($0[kCGWindowOwnerPID as String] as? pid_t) == capture.processID &&
              ($0[kCGWindowLayer as String] as? Int) == 0
          }),
          (currentBraveWindowInfo[kCGWindowNumber as String] as? CGWindowID) == capture.windowID else {
        fail("執行期間前景視窗已改變；為避免點到其他視窗，已停止。請留在 Brave 遊戲視窗並重試。")
    }
}

if CommandLine.arguments.contains("--dry-run") {
    print("辨識成功：\(capture.title) 中有 18 格武器；乾跑模式，未送出點擊。")
    for cell in targets {
        print("第 \(cell.row) 行、第 \(cell.column) 列：x=\(Int(cell.point.x))，y=\(Int(cell.point.y))")
    }
    exit(0)
}

guard CGPreflightPostEventAccess() else {
    let granted = CGRequestPostEventAccess()
    fail(granted
        ? "已完成控制滑鼠權限檢查；本次沒有點擊。請再執行捷徑一次。"
        : "權限問題：點擊武器 18 格 App 尚未取得控制滑鼠權限。請到「系統設定 > 隱私權與安全性 > 裝置控制和資料取用」允許「點擊武器 18 格」，再執行捷徑。")
}

for (index, cell) in targets.enumerated() {
    let point = cell.point
    guard let down = CGEvent(
        mouseEventSource: nil,
        mouseType: .leftMouseDown,
        mouseCursorPosition: point,
        mouseButton: .left
    ), let up = CGEvent(
        mouseEventSource: nil,
        mouseType: .leftMouseUp,
        mouseCursorPosition: point,
        mouseButton: .left
    ) else {
        fail("無法建立第 \(index + 1) 格的點擊事件。")
    }

    // Route through the system HID event stream so Brave receives a normal
    // foreground mouse click and the pointer follows the detected position.
    down.post(tap: .cghidEventTap)
    usleep(100_000)
    up.post(tap: .cghidEventTap)
    usleep(100_000)
}

let success = "OK: 已依照畫面格子位置點擊 18 格。"
writeShortcutResult(success)
print(success)
