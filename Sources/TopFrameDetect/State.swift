import AppKit
import Foundation
import SwiftUI
import UniformTypeIdentifiers

struct ActivityItem: Identifiable {
    let id = UUID()
    let date = Date()
    let source: String
    let result: ScanResult
}

@MainActor
final class DetectState: ObservableObject {
    @Published var activity: [ActivityItem] = []
    @Published var latest: ActivityItem?
    @Published var busy = false
    @Published var error: String?
    @Published var monitorNotice: String?
    @Published var clipboardEnabled = false
    @Published var folder: URL?
    @Published var browserStatus: String?

    private let worker = DetectorWorker()
    private let clipboard = ClipboardMonitor()
    private var folderMonitor: FolderMonitor?
    private var pending: [(ScanRequest, String, Bool)] = []
    private var lastClipboardDigest: String?
    private var activityGeneration = 0

    init() {
        if UserDefaults.standard.bool(forKey: "watchClipboard") { toggleClipboard(true) }
        if let path = UserDefaults.standard.string(forKey: "watchFolder") {
            watchFolder(URL(fileURLWithPath: path, isDirectory: true))
        }
    }

    func enqueue(_ request: ScanRequest, source: String, manual: Bool = false) {
        if manual {
            error = nil
            if pending.count >= 8 { pending.removeLast() }
            pending.insert((request, source, true), at: 0)
        } else {
            guard pending.count < 8 else { return }
            pending.append((request, source, false))
        }
        next()
    }

    private func next() {
        guard !busy, !pending.isEmpty else { return }
        let (request, source, manual) = pending.removeFirst()
        let generation = activityGeneration
        busy = true
        worker.scan(request) { [weak self] response in
            guard let self else { return }
            self.busy = false
            if generation == self.activityGeneration {
                switch response {
                case .success(let res):
                    let item = ActivityItem(source: source, result: res)
                    self.activity.insert(item, at: 0)
                    if self.activity.count > 32 { self.activity.removeLast() }
                    if manual { self.latest = item }
                case .failure(let error):
                    if manual { self.error = error.localizedDescription }
                    else { self.monitorNotice = "\(source) scan skipped · \(error.localizedDescription)" }
                }
            }
            self.next()
        }
    }

    func submitText(_ text: String) {
        let value = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return }
        enqueue(ScanRequest(kind: "text", data: value), source: "Manual text", manual: true)
    }

    func submitClipboard() {
        guard let (request, _) = clipboard.read() else {
            error = "Clipboard contains no supported text or image."
            return
        }
        enqueue(request, source: "Clipboard", manual: true)
    }

    func submitFile(_ url: URL, manual: Bool = true) {
        enqueue(ScanRequest(kind: "file", data: url.path), source: manual ? "Selected file" : "Watched folder", manual: manual)
    }

    func toggleClipboard(_ enabled: Bool) {
        clipboardEnabled = enabled
        UserDefaults.standard.set(enabled, forKey: "watchClipboard")
        lastClipboardDigest = nil
        if enabled {
            clipboard.start { [weak self] request, digest in
                guard let self, self.lastClipboardDigest != digest else { return }
                self.lastClipboardDigest = digest
                self.enqueue(request, source: "Clipboard")
            }
        } else {
            clipboard.stop()
            pending.removeAll { $0.1 == "Clipboard" && !$0.2 }
        }
    }

    func chooseFolder() {
        let picker = NSOpenPanel()
        picker.canChooseFiles = false
        picker.canChooseDirectories = true
        picker.canCreateDirectories = false
        picker.message = "Only new or changed text and images in this folder will be scanned."
        picker.begin { [weak self] response in
            if response == .OK, let url = picker.url { self?.watchFolder(url) }
        }
    }

    func watchFolder(_ url: URL?) {
        folderMonitor = nil
        folder = nil
        monitorNotice = nil
        pending.removeAll { $0.1 == "Watched folder" }
        if let url {
            folderMonitor = FolderMonitor(directory: url, onFile: { [weak self] in self?.submitFile($0, manual: false) }, onLost: { [weak self] in
                self?.watchFolder(nil)
                self?.monitorNotice = "Watched folder moved or became unavailable."
            })
            if folderMonitor != nil { folder = url }
            else { monitorNotice = "This folder could not be watched." }
        }
        UserDefaults.standard.set(folder?.path, forKey: "watchFolder")
    }

    func clear() {
        activityGeneration += 1
        pending.removeAll()
        activity.removeAll()
        latest = nil
        error = nil
        monitorNotice = nil
    }

    func installBrowserConnector() {
        do {
            let worker = try DetectorWorker.executable()
            let home = FileManager.default.homeDirectoryForCurrentUser
            let path = home.appendingPathComponent("Library/Application Support/Google/Chrome/NativeMessagingHosts")
            try FileManager.default.createDirectory(at: path, withIntermediateDirectories: true)
            let config: [String: Any] = [
                "name": "io.github.ollama123.topframe_detect",
                "description": "Top Frame Detect local model worker",
                "path": worker.path,
                "type": "stdio",
                "allowed_origins": ["chrome-extension://igkcgpaneompppgaefdiflblleafgopc/"],
            ]
            let data = try JSONSerialization.data(withJSONObject: config, options: [.prettyPrinted, .sortedKeys])
            try data.write(to: path.appendingPathComponent("io.github.ollama123.topframe_detect.json"), options: .atomic)
            if let url = Bundle.main.resourceURL?.appendingPathComponent("BrowserExtension") {
                NSWorkspace.shared.activateFileViewerSelecting([url])
            }
            browserStatus = "Connector ready. In chrome://extensions, enable Developer mode, then load the highlighted BrowserExtension folder."
        } catch {
            browserStatus = error.localizedDescription
        }
    }
}
