import SwiftUI
import AppKit

struct ToolError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

/// A grouped box for a section of a tool, like the boxes in System Settings. It is content, so it
/// takes a standard fill; Liquid Glass is left to the sidebar, toolbar and controls.
struct GlassPanel<Content: View>: View {
    var title: String?
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let title { Text(title).font(.title3.weight(.semibold)) }
            content
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quinary, in: .rect(cornerRadius: 12, style: .continuous))
    }
}

extension View {
    /// Takes files dropped from Finder or another app, and says while one is held over the view.
    func dropFiles(isTargeted: @escaping (Bool) -> Void = { _ in }, _ action: @escaping ([URL]) -> Void) -> some View {
        dropDestination(for: URL.self) { urls, _ in action(urls) }
            .onDropSessionUpdated { session in
                switch session.phase {
                case .entering, .active: isTargeted(true)
                default: isTargeted(false)
                }
            }
    }
}

/// Input text on top, live output below. Used by most text and developer tools.
struct TextIOView<Options: View>: View {
    @Binding var input: String
    let output: String
    var inputLabel = "Input"
    var outputLabel = "Output"
    var isError = false
    @ViewBuilder var options: Options

    var body: some View {
        VStack(spacing: 16) {
            GlassPanel(title: inputLabel) {
                CodeEditor(text: $input)
                    .frame(minHeight: 140, maxHeight: 260)
            }
            if !(Options.self == EmptyView.self) {
                GlassPanel { options }
            }
            GlassPanel {
                HStack {
                    Text(outputLabel).font(.headline)
                    Spacer()
                    CopyButton(text: output).disabled(output.isEmpty || isError)
                }
                // SwiftUI's Text lays out the whole string on every change (seconds for thousands of
                // lines). Past this size the box is full height anyway, so an NSTextView, which
                // only lays out what's visible, takes its place.
                if output.utf8.count > 20_000 && !isError {
                    LargeTextView(text: output).frame(height: 320)
                } else {
                    ScrollView {
                        Text(output.isEmpty ? " " : output)
                            .font(.system(.body, design: .monospaced))
                            .foregroundStyle(isError ? .red : .primary)
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(minHeight: 120, maxHeight: 320)
                }
            }
        }
    }
}

extension TextIOView where Options == EmptyView {
    init(input: Binding<String>, output: String, inputLabel: String = "Input",
         outputLabel: String = "Output", isError: Bool = false) {
        self.init(input: input, output: output, inputLabel: inputLabel,
                  outputLabel: outputLabel, isError: isError) { EmptyView() }
    }
}

/// Read-only, selectable monospaced text that stays fast for huge strings.
struct LargeTextView: NSViewRepresentable {
    let text: String

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.drawsBackground = false
        scroll.autohidesScrollers = true
        let view = scroll.documentView as! NSTextView
        view.isEditable = false
        view.drawsBackground = false
        view.textContainerInset = .zero
        view.textContainer?.lineFragmentPadding = 0
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        let view = scroll.documentView as! NSTextView
        // Compared literally: != treats composed and decomposed characters as equal.
        guard !(view.string as NSString).isEqual(to: text) else { return }
        // Matches SwiftUI's Text, which hyphenates words too long for one line.
        let paragraph = NSMutableParagraphStyle()
        paragraph.hyphenationFactor = 1
        let size = NSFont.preferredFont(forTextStyle: .body).pointSize
        view.textStorage?.setAttributedString(NSAttributedString(string: text, attributes: [
            .font: NSFont.monospacedSystemFont(ofSize: size, weight: .regular),
            .foregroundColor: NSColor.textColor, .paragraphStyle: paragraph,
        ]))
    }
}

struct CodeEditor: View {
    @Binding var text: String
    var body: some View {
        TextEditor(text: $text)
            .font(.system(.body, design: .monospaced))
            .scrollContentBackground(.hidden)
            .padding(8)
            .background(.background.opacity(0.5), in: .rect(cornerRadius: 12))
    }
}

struct CopyButton: View {
    let text: String
    var label = "Copy"
    /// Passwords are marked concealed so clipboard histories, ours included, skip them.
    var secret = false
    @State private var copied = false

    var body: some View {
        Button {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
            if secret { NSPasteboard.general.setString("", forType: .init("org.nspasteboard.ConcealedType")) }
            copied = true
            Task { try? await Task.sleep(for: .seconds(1.2)); copied = false }
        } label: {
            Label(copied ? "Copied" : label, systemImage: copied ? "checkmark" : "doc.on.doc")
        }
        .buttonStyle(.bordered)
    }
}

/// A labelled value row with its own copy button (hashes, conversions, colors…).
struct ValueRow: View {
    let label: String
    let value: String
    var secret = false

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            Text(label).foregroundStyle(.secondary).frame(width: 120, alignment: .leading)
            Text(value).font(.system(.body, design: .monospaced)).textSelection(.enabled)
                .lineLimit(3).truncationMode(.middle)
            Spacer()
            CopyButton(text: value, label: "", secret: secret).labelStyle(.iconOnly)
        }
    }
}
