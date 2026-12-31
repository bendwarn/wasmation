import AppKit
import CoreGraphics

final class Fixture: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let role = CommandLine.arguments[1]
    let stateURL = URL(fileURLWithPath: CommandLine.arguments[2])
    let input = NSTextView(frame: NSRect(x: 20, y: 20, width: 360, height: 100))
    let window = NSWindow(
        contentRect: NSRect(x: 80, y: 200, width: 400, height: 200),
        styleMask: [.titled, .closable],
        backing: .buffered,
        defer: false
    )
    var clicks = 0
    var sent = 0
    var lostFocus = false
    var hadFocus = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        window.title = role == "foreground"
            ? "Rustomation Parallel Foreground"
            : "Rustomation Parallel Background"
        window.delegate = self
        let button = NSButton(
            title: "Parallel button", target: self, action: #selector(clicked)
        )
        button.frame = NSRect(x: 20, y: 145, width: 160, height: 30)
        window.contentView?.addSubview(button)
        window.contentView?.addSubview(input)
        window.initialFirstResponder = input
        if role == "foreground" {
            // Cover the background target so a global click cannot pass the test.
            window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
        } else {
            window.orderFrontRegardless()
        }
        window.makeFirstResponder(input)
        Timer.scheduledTimer(
            timeInterval: 0.03, target: self, selector: #selector(tick),
            userInfo: nil, repeats: true
        )
    }

    func windowDidResignKey(_ notification: Notification) {
        if hadFocus {
            lostFocus = true
        }
    }

    @objc func clicked() {
        clicks += 1
        window.makeFirstResponder(input)
    }

    @objc func tick() {
        if role == "foreground" {
            let focused = NSApp.isActive && window.isKeyWindow
            if hadFocus && !focused {
                lostFocus = true
            }
            hadFocus = hadFocus || focused
            if focused, CGPreflightPostEventAccess(),
               let down = CGEvent(keyboardEventSource: nil, virtualKey: 3, keyDown: true),
               let up = CGEvent(keyboardEventSource: nil, virtualKey: 3, keyDown: false) {
                let letter: [UniChar] = [102]
                down.flags = []
                up.flags = []
                down.keyboardSetUnicodeString(stringLength: letter.count, unicodeString: letter)
                down.post(tap: .cghidEventTap)
                up.post(tap: .cghidEventTap)
                sent += 1
            }
        }
        let state: [String: Any] = [
            "text": input.string, "clicks": clicks, "sent": sent, "lost_focus": lostFocus
        ]
        do {
            try JSONSerialization.data(withJSONObject: state).write(to: stateURL, options: .atomic)
        } catch {
            fputs("Writing fixture state failed: \(error)\n", stderr)
            exit(1)
        }
    }
}

guard CommandLine.arguments.count == 3 else { exit(2) }
let app = NSApplication.shared
let fixture = Fixture()
app.setActivationPolicy(.regular)
app.delegate = fixture
app.run()
