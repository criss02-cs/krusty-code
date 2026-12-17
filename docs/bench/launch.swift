// launch <seconds> <env KEY=VAL>... -- <program> <args>...
// Starts the program, prints when its window is on screen, when the text is
// visible and when the picture is the final one. Leaves it running.
import AppKit
import ScreenCaptureKit
setvbuf(stdout, nil, _IOLBF, 0)
let a = Array(CommandLine.arguments.dropFirst())
let secs = Double(a[0])!, sep = a.firstIndex(of: "--")!
let p = Process()
p.executableURL = URL(fileURLWithPath: a[sep+1]); p.arguments = Array(a[(sep+2)...])
var env: [String:String] = [:]
for kv in a[1..<sep] { let i = kv.firstIndex(of: "=")!; env[String(kv[..<i])] = String(kv[kv.index(after: i)...]) }
p.environment = env
let log = FileHandle(forWritingAtPath: "/dev/null")!
p.standardOutput = log; p.standardError = log
let t0 = DispatchTime.now().uptimeNanoseconds
func ms() -> Double { Double(DispatchTime.now().uptimeNanoseconds - t0)/1e6 }
try! p.run()
let pid = p.processIdentifier
func window() -> CGWindowID? {
  let l = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String:Any]]
  for w in l where (w[kCGWindowOwnerPID as String] as! Int32) == pid && (w[kCGWindowLayer as String] as! Int) == 0 {
    let b = w[kCGWindowBounds as String] as! [String:Any]
    if (b["Width"] as! Double) > 300 && (b["Height"] as! Double) > 300 { return (w[kCGWindowNumber as String] as! CGWindowID) }
  }
  return nil
}
var id: CGWindowID? = nil
while id == nil && ms() < secs*1000 { id = window(); usleep(3000) }
let shown = ms()
guard let id else { print("pid \(pid) nowindow"); exit(1) }
let W = 900, H = 600
func gray(_ img: CGImage) -> [UInt8] {
  var b = [UInt8](repeating: 0, count: W*H)
  let c = CGContext(data: &b, width: W, height: H, bitsPerComponent: 8, bytesPerRow: W, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0)!
  c.draw(img, in: CGRect(x: 0, y: 0, width: W, height: H)); return b
}
Task {
  let content = try! await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
  guard let w = content.windows.first(where: {$0.windowID == id}) else { print("pid \(pid) nosck"); exit(1) }
  let f = SCContentFilter(desktopIndependentWindow: w)
  let cfg = SCStreamConfiguration(); cfg.width = W; cfg.height = H; cfg.showsCursor = false; cfg.ignoreShadowsSingleWindow = true
  var shots: [(Double,[UInt8])] = []
  while ms() < secs*1000 {
    let t = ms()
    if let i = try? await SCScreenshotManager.captureImage(contentFilter: f, configuration: cfg) { 
      let g = gray(i); if shots.last?.1 != g { shots.append((t,g)) } }
    if ms() > 4000 { try? await Task.sleep(nanoseconds: 50_000_000) }
  }
  if let i = try? await SCScreenshotManager.captureImage(contentFilter: f, configuration: cfg) {
    let r = NSBitmapImageRep(cgImage: i); try? r.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: "last.png"))
  }
  // The editor's area: right of the side bar, below tabs, above the status bar.
  let last = shots.last!.1
  var area: [Int] = []
  for y in 110..<500 { for x in 330..<800 { area.append(y*W+x) } }
  var hist = [Int](repeating: 0, count: 256); for i in area { hist[Int(last[i])] += 1 }
  let bg = hist.firstIndex(of: hist.max()!)!
  let ink = area.filter { abs(Int(last[$0])-bg) > 40 }
  func share(_ g: [UInt8], _ ok: (Int,Int)->Bool) -> Double { Double(ink.filter { ok(Int(g[$0]), Int(last[$0])) }.count)/Double(max(ink.count,1)) }
  let text = shots.first { s in share(s.1) { g,_ in abs(g-bg) > 25 } > 0.85 && share(s.1) { g,_ in abs(g-bg) < 120+60 } > 0.5 }?.0 ?? -1
  // Final: from here on it never changes by more than 4%.
  var final = shots.last!.0
  for s in shots.reversed() { if share(s.1, { g,l in abs(g-l) < 25 }) > 0.96 { final = s.0 } else { break } }
  print("{\"pid\":\(pid),\"window\":\(shown),\"text\":\(text),\"final\":\(final),\"shots\":\(shots.count),\"ink\":\(ink.count),\"w\":\(w.frame.width),\"h\":\(w.frame.height)}")
  exit(0)
}
RunLoop.main.run()
