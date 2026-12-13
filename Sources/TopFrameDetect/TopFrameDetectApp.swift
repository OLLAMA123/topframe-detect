import AppKit
import SwiftUI
import UniformTypeIdentifiers

@main
struct TopFrameDetectApp {
    @MainActor static func main() {
        let app = NSApplication.shared
        let delegate = AppDelegate()
        app.delegate = delegate
        app.setActivationPolicy(.accessory)
        withExtendedLifetime(delegate) { app.run() }
    }
}

@MainActor
private final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate, NSMenuDelegate {
    private let state = DetectState()
    private var dashboard: NSWindow?
    private var status: NSStatusItem?

    func applicationDidFinishLaunching(_ notification: Notification) {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.image = NSImage(systemSymbolName: "viewfinder.circle", accessibilityDescription: "Top Frame Detect")
        item.button?.toolTip = "Top Frame Detect"
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        status = item
        if !CommandLine.arguments.contains("--menu-only") { showDashboard() }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        showDashboard()
        return true
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        guard let url = urls.first(where: \.isFileURL) else { return }
        showDashboard()
        state.submitFile(url)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    func windowWillClose(_ notification: Notification) {
        dashboard = nil
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        add("Open Top Frame Detect", #selector(showDashboard), "o", to: menu)
        add("Scan Clipboard", #selector(scanClipboard), "", to: menu)
        add("Open Workbench", #selector(showWorkbench), "", to: menu)
        add(state.paused ? "Resume Background Scanning" : "Pause Background Scanning", #selector(togglePause), "", to: menu)
        menu.addItem(.separator())
        let watch = add("Watch Clipboard", #selector(toggleClipboard), "", to: menu)
        watch.state = state.clipboardEnabled ? .on : .off
        if let item = state.activity.first {
            menu.addItem(withTitle: "Latest · " + item.result.title, action: nil, keyEquivalent: "")
        }
        menu.addItem(.separator())
        add("Quit", #selector(quit), "q", to: menu)
    }

    @discardableResult
    private func add(_ title: String, _ action: Selector, _ key: String, to menu: NSMenu) -> NSMenuItem {
        let item = menu.addItem(withTitle: title, action: action, keyEquivalent: key)
        item.target = self
        return item
    }

    @objc private func showDashboard() {
        if dashboard == nil {
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 740, height: 535),
                                  styleMask: [.titled, .closable, .miniaturizable, .resizable],
                                  backing: .buffered, defer: false)
            window.title = "Top Frame Detect"
            window.isReleasedWhenClosed = false
            window.contentMinSize = NSSize(width: 640, height: 500)
            window.contentView = NSHostingView(rootView: Dashboard(state: state)
                .tint(Color(red: 0.04, green: 0.52, blue: 1)))
            window.delegate = self
            window.center()
            dashboard = window
        }
        NSApp.activate(ignoringOtherApps: true)
        dashboard?.makeKeyAndOrderFront(nil)
    }

    @objc private func scanClipboard() {
        showDashboard()
        state.submitClipboard()
    }

    @objc private func showWorkbench() { state.openWorkbench() }
    @objc private func togglePause() { state.togglePause() }
    @objc private func toggleClipboard() { state.toggleClipboard(!state.clipboardEnabled) }
    @objc private func quit() { NSApp.terminate(nil) }
}

private enum Section: String, CaseIterable {
    case scan = "Scan", activity = "Activity", sources = "Sources"
    var symbol: String {
        switch self {
        case .scan: return "viewfinder"
        case .activity: return "clock"
        case .sources: return "slider.horizontal.3"
        }
    }
}

struct Dashboard: View {
    @ObservedObject var state: DetectState
    @Environment(\.colorScheme) private var colorScheme
    @State private var section = Section.scan
    @State private var draft = ""
    @State private var dropping = false
    @State private var activityFilter = "All"

    private var base: Color {
        colorScheme == .dark ? Color(red: 0.105, green: 0.107, blue: 0.125) : Color(red: 0.94, green: 0.945, blue: 0.96)
    }
    private var watching: Bool { state.clipboardEnabled || state.folder != nil }
    private var filtered: [ActivityItem] {
        guard activityFilter != "All" else { return state.activity }
        return state.activity.filter { $0.result.kind == activityFilter }
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            navigation
                .padding(.horizontal, 22)
                .padding(.bottom, 13)
            ScrollView {
                Group {
                    switch section {
                    case .scan: scanPage
                    case .activity: activityPage
                    case .sources: sourcesPage
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 22)
                .padding(.vertical, 5)
            }
            Divider().padding(.horizontal, 22)
            footer
        }
        .background {
            base.overlay(alignment: .topTrailing) {
                RadialGradient(colors: [Color.accentColor.opacity(colorScheme == .dark ? 0.19 : 0.11), .clear],
                               center: .topTrailing, startRadius: 8, endRadius: 460)
            }
            .ignoresSafeArea()
        }

    }

    private var header: some View {
        HStack(spacing: 12) {
            Image(systemName: "viewfinder")
                .font(.system(size: 21, weight: .semibold))
                .foregroundStyle(Color.accentColor)
                .frame(width: 40, height: 40)
                .background(Color.accentColor.opacity(0.13), in: RoundedRectangle(cornerRadius: 12))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text("Top Frame Detect").font(.system(size: 18, weight: .semibold))
                Text("AI text & image detection").font(.system(size: 12)).foregroundStyle(.secondary)
            }
            Spacer()
            Label("On device", systemImage: "lock.shield")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.secondary)
                .padding(.horizontal, 11)
                .padding(.vertical, 7)
                .background(.regularMaterial, in: Capsule())
                .overlay(Capsule().strokeBorder(.primary.opacity(0.08), lineWidth: 1))
        }
        .padding(.horizontal, 22)
        .padding(.vertical, 16)
    }

    private var navigation: some View {
        HStack(spacing: 4) {
            ForEach(Section.allCases, id: \.self) { item in
                Button {
                    section = item
                } label: {
                    Label(item.rawValue, systemImage: item.symbol)
                        .font(.system(size: 12, weight: section == item ? .semibold : .medium))
                        .foregroundStyle(section == item ? Color.primary : Color.secondary)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                        .background {
                            if section == item {
                                Capsule().fill(.regularMaterial)
                                    .overlay(Capsule().strokeBorder(.primary.opacity(0.09), lineWidth: 1))
                            }
                        }
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(section == item ? .isSelected : [])
                .accessibilityIdentifier("nav." + item.rawValue.lowercased())
            }
        }
        .padding(4)
        .background(.primary.opacity(0.055), in: Capsule())
    }

    private var scanPage: some View {
        HStack(alignment: .top, spacing: 12) {
            card {
                Text("New scan").font(.system(size: 17, weight: .semibold))
                HStack(alignment: .firstTextBaseline) {
                    Text("Paste English prose or choose files.")
                        .font(.system(size: 12)).foregroundStyle(.secondary)
                    Spacer()
                    Picker("Scan profile", selection: $state.profile) {
                        ForEach(ScanProfile.allCases) { profile in Text(profile.title).tag(profile) }
                    }
                    .labelsHidden()
                    .frame(width: 113)
                    .accessibilityLabel("Scan profile")
                }

                ZStack(alignment: .topLeading) {
                    if draft.isEmpty {
                        Text("Paste text here…")
                            .foregroundStyle(.secondary)
                            .padding(.top, 11).padding(.leading, 11)
                            .allowsHitTesting(false)
                    }
                    TextEditor(text: $draft)
                        .font(.system(size: 13))
                        .scrollContentBackground(.hidden)
                        .padding(7)
                        .accessibilityLabel("Text to scan")
                        .accessibilityIdentifier("scan.text")
                }
                .frame(minHeight: 126)
                .background(.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(.primary.opacity(0.09), lineWidth: 1))

                HStack {
                    Button("Scan Text") { state.submitText(draft) }
                        .buttonStyle(.borderedProminent)
                        .keyboardShortcut(.return, modifiers: .command)
                        .disabled(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || draft.utf16.count > 24_000)
                        .accessibilityIdentifier("scan.submit")
                    Button("Scan Clipboard", action: state.submitClipboard)
                    Spacer(minLength: 0)
                    if draft.utf16.count > 24_000 {
                        Text("24,000 max").font(.caption).foregroundStyle(.red)
                    }
                }

                Button {
                    state.chooseFiles()
                } label: {
                    HStack(spacing: 10) {
                        Image(systemName: "doc.badge.plus").font(.system(size: 17, weight: .medium))
                        VStack(alignment: .leading, spacing: 3) {
                            Text("Choose or drop files").font(.system(size: 12, weight: .semibold))
                            Text("Images, text, PDF, Word, and ebooks").font(.system(size: 11)).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Image(systemName: "chevron.right").font(.system(size: 10, weight: .semibold)).foregroundStyle(.secondary)
                    }
                    .padding(11)
                    .background(Color.accentColor.opacity(dropping ? 0.18 : 0.045), in: RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Color.accentColor.opacity(0.27), style: StrokeStyle(lineWidth: 1, dash: [4, 4])))
                }
                .buttonStyle(.plain)
                .dropDestination(for: URL.self) { urls, _ in
                    let files = urls.filter(\.isFileURL).prefix(8)
                    guard !files.isEmpty else { return false }
                    for url in files.reversed() { state.submitFile(url) }
                    return true
                } isTargeted: { dropping = $0 }
            }
            .frame(maxWidth: .infinity)

            card {
                Text("Result").font(.system(size: 17, weight: .semibold))
                if let error = state.error {
                    Label(error, systemImage: "exclamationmark.circle").font(.system(size: 12)).foregroundStyle(.orange)
                } else if let item = state.latest {
                    resultView(item.result)
                    Button("Copy Result") { state.copyResult(item.result) }
                } else {
                    VStack(alignment: .leading, spacing: 8) {
                        Image(systemName: "scope").font(.system(size: 23, weight: .medium)).foregroundStyle(Color.accentColor)
                        Text("Ready to scan").font(.system(size: 14, weight: .semibold))
                        Text("Results and evidence appear here.").font(.system(size: 12)).foregroundStyle(.secondary)
                    }
                    .padding(.vertical, 22)
                }
                Divider().padding(.top, 3)
                Text("Scores are estimates. Short text, edits, and low-quality images can change the result.")
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(width: 235)
        }
    }

    private func resultView(_ result: ScanResult) -> some View {
        let color: Color = result.verdict == "likely_ai" || result.verdict == "declared_ai" ? .orange :
            result.verdict == "low_signal" ? .green : result.verdict == "mixed" ? .purple : .secondary
        return VStack(alignment: .leading, spacing: 10) {
            Label(result.title, systemImage: result.kind == "image" ? "photo" : "text.alignleft")
                .font(.system(size: 13, weight: .semibold)).foregroundStyle(color)
            if let score = result.score {
                ZStack {
                    Circle().stroke(.primary.opacity(0.09), lineWidth: 7)
                    Circle().trim(from: 0, to: max(0.01, min(score, 1)))
                        .stroke(AngularGradient(colors: [color.opacity(0.43), color, color], center: .center),
                                style: StrokeStyle(lineWidth: 7, lineCap: .round))
                        .rotationEffect(.degrees(-90))
                    VStack(spacing: 2) {
                        Text(score.formatted(.percent.precision(.fractionLength(0))))
                            .font(.system(size: 25, weight: .semibold, design: .rounded)).monospacedDigit()
                        Text("AI score").font(.system(size: 10)).foregroundStyle(.secondary)
                    }
                }
                .frame(width: 94, height: 94)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 3)
                .accessibilityElement(children: .combine)
            }
            if let passages = result.passages, passages.count > 1 {
                HStack(spacing: 4) {
                    ForEach(Array(passages.enumerated()), id: \.offset) { _, point in
                        Text(point.formatted(.percent.precision(.fractionLength(0))))
                            .font(.system(size: 10, weight: .medium, design: .monospaced))
                            .padding(.vertical, 3)
                            .padding(.horizontal, 4)
                            .background(.primary.opacity(0.06), in: Capsule())
                    }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Individual AI passage scores")
                .accessibilityValue(passages.map { $0.formatted(.percent.precision(.fractionLength(0))) }.joined(separator: ", "))
            }
            ForEach(Array(result.evidence.enumerated()), id: \.offset) { _, item in
                Text(item).font(.system(size: 11)).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityIdentifier("scan.result")
    }

    private var activityPage: some View {
        card {
            HStack {
                Text("Recent scans").font(.system(size: 17, weight: .semibold))
                Spacer()
                Picker("Filter", selection: $activityFilter) {
                    Text("All").tag("All")
                    Text("Text").tag("text")
                    Text("Images").tag("image")
                }.labelsHidden().frame(width: 92)
                Button("Clear", action: state.clear).disabled(state.activity.isEmpty)
            }
            if filtered.isEmpty {
                Text("Scans from this session appear here.").foregroundStyle(.secondary).padding(.vertical, 20)
            }
            ForEach(filtered) { item in
                Divider()
                HStack(spacing: 10) {
                    Image(systemName: item.result.kind == "text" ? "text.alignleft" : "photo")
                        .foregroundStyle(Color.accentColor)
                        .frame(width: 22)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(item.result.title).font(.system(size: 13, weight: .semibold))
                        Text(item.source).font(.system(size: 11)).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if let score = item.result.score {
                        Text(score.formatted(.percent.precision(.fractionLength(0))))
                            .font(.system(size: 13, weight: .medium, design: .monospaced))
                    }
                    Text(item.date, style: .time).font(.system(size: 11)).foregroundStyle(.secondary)
                }
                .padding(.vertical, 4)
            }
        }
    }

    private var sourcesPage: some View {
        card {
            HStack {
                Text("Background sources").font(.system(size: 17, weight: .semibold))
                Spacer()
                Button(state.paused ? "Resume" : "Pause", action: state.togglePause)
            }
            Text("Choose what to scan. Activity stays in memory for this session.")
                .font(.system(size: 12)).foregroundStyle(.secondary)
            Divider().padding(.vertical, 3)
            Toggle(isOn: Binding(get: { state.clipboardEnabled }, set: state.toggleClipboard)) {
                VStack(alignment: .leading, spacing: 4) {
                    Label("Clipboard", systemImage: "clipboard").font(.system(size: 13, weight: .semibold))
                    Text("Scans new copies. Skips clipboard items marked private.").font(.system(size: 11)).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .toggleStyle(.switch)
            .accessibilityIdentifier("source.clipboard")
            Divider().padding(.vertical, 3)
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Label("Watched folder", systemImage: "folder").font(.system(size: 13, weight: .semibold))
                    Text(state.folder?.path ?? "Scan new files added to one folder.")
                        .font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                }
                Spacer()
                if state.folder != nil { Button("Stop") { state.watchFolder(nil) } }
                Button(state.folder == nil ? "Choose Folder" : "Change Folder", action: state.chooseFolder)
            }
            Divider().padding(.vertical, 3)
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 4) {
                    Label("Chrome", systemImage: "globe").font(.system(size: 13, weight: .semibold))
                    Text("Automatic webpage scans on sites you enable.")
                        .font(.system(size: 11)).foregroundStyle(.secondary)
                }
                Spacer()
                Button("Set Up Chrome", action: state.installBrowserConnector)
            }
            if let browserStatus = state.browserStatus {
                Text(browserStatus).font(.system(size: 11)).foregroundStyle(.secondary)
            }
            Divider().padding(.vertical, 3)
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Label("Workbench", systemImage: "rectangle.and.pencil.and.ellipsis").font(.system(size: 13, weight: .semibold))
                    Text("Batch scans, reports, and advanced settings.").font(.system(size: 11)).foregroundStyle(.secondary)
                }
                Spacer()
                Button("Open Workbench", action: state.openWorkbench)
            }
            if let note = state.monitorNotice {
                Text(note).font(.system(size: 11)).foregroundStyle(.orange)
            }
        }
    }

    private var footer: some View {
        HStack(spacing: 7) {
            if state.busy {
                ProgressView().controlSize(.small).scaleEffect(0.76)
            } else {
                Circle().fill(watching && !state.paused ? .green : .secondary).frame(width: 6, height: 6)
            }
            Text(state.busy ? "Scanning locally…" : state.paused ? "Background scans paused" : watching ? "Background scanning active" : "Idle · background sources off")
            Spacer()
            if let item = state.latest { Text("\(item.result.milliseconds) ms").monospacedDigit() }
        }
        .font(.system(size: 11, weight: .medium))
        .foregroundStyle(.secondary)
        .padding(.horizontal, 23)
        .padding(.vertical, 11)
    }

    private func card<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 11, content: content)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(16)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 18))
            .overlay(RoundedRectangle(cornerRadius: 18).strokeBorder(.primary.opacity(0.085), lineWidth: 1))
    }
}
