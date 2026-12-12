// 0.3.39 macOS CI: renders tauri/ui-test/cjk-webkit.html in the system WKWebView (the same WebKit
// the app uses), saves a screenshot, prints the measured CJK widths and exits 1 when a character
// is more than 1 px off two cells.
// Usage: swift scripts/mac-cjk-check.swift <tauri dir> <out.png>
import Cocoa
import WebKit

let args = CommandLine.arguments
guard args.count >= 3 else { print("usage: mac-cjk-check.swift <tauri dir> <out.png>"); exit(2) }
let root = URL(fileURLWithPath: args[1]).standardizedFileURL
let page = root.appendingPathComponent("ui-test/cjk-webkit.html")
let outPng = URL(fileURLWithPath: args[2])

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let cfg = WKWebViewConfiguration()
let wv = WKWebView(frame: NSRect(x: 0, y: 0, width: 900, height: 240), configuration: cfg)
// On screen: WebKit throttles rendering (requestAnimationFrame) in an off-screen window, and xterm
// draws nothing then (0.3.39 first CI run: no rows).
let win = NSWindow(contentRect: NSRect(x: 40, y: 40, width: 900, height: 240), styleMask: [.borderless], backing: .buffered, defer: false)
win.contentView = wv
win.orderBack(nil)
wv.loadFileURL(page, allowingReadAccessTo: root)

var tries = 0
func poll() {
    tries += 1
    wv.evaluateJavaScript("window.cjkResult ? JSON.stringify(window.cjkResult) : ''") { v, _ in
        let s = (v as? String) ?? ""
        if s.isEmpty {
            if tries > 100 { print("cjk-webkit: no result (timeout)"); exit(1) }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { poll() }
            return
        }
        print("cjk-webkit: " + s)
        wv.takeSnapshot(with: nil) { img, _ in
            if let img = img, let tiff = img.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff), let png = rep.representation(using: .png, properties: [:]) {
                try? png.write(to: outPng)
            }
            exit(s.contains("\"ok\":true") ? 0 : 1)
        }
    }
}
DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { poll() }
app.run()
