import SwiftUI

/// Maps catalog tool ids to their implementations. A tool absent here shows "Not built yet".
@MainActor
enum ToolRegistry {
    private static let builders: [String: ([URL]) -> AnyView] = [
        // Images
        "convert-images": { AnyView(ConvertImagesTool(files: $0)) },
        "compress-images": { AnyView(CompressImagesTool(files: $0)) },
        "resize-images": { AnyView(ResizeImagesTool(files: $0)) },
        "rotate-images": { AnyView(RotateImagesTool(files: $0)) },
        "remove-metadata": { AnyView(RemoveMetadataTool(files: $0)) },
        "remove-background": { AnyView(RemoveBackgroundTool(files: $0)) },
        "blur-faces": { AnyView(BlurFacesTool(files: $0)) },
        "color-picker": { _ in AnyView(ColorPickerTool()) },
        "crop-images": { AnyView(CropImagesTool(files: $0)) },
        "watermark": { AnyView(WatermarkTool(files: $0)) },
        "beautify-screenshot": { AnyView(BeautifyScreenshotTool(files: $0)) },
        "record-screen": { _ in AnyView(RecordScreenTool()) },
        "record-audio": { _ in AnyView(RecordAudioTool()) },
        "transcribe": { AnyView(TranscribeTool(files: $0)) },
        "capture-text": { _ in AnyView(CaptureTextTool()) },
        "translate": { _ in AnyView(TranslateTool()) },
        "text-to-speech": { _ in AnyView(TextToSpeechTool()) },
        // Docs
        "merge-pdfs": { AnyView(MergePDFsTool(files: $0)) },
        "images-to-pdf": { AnyView(ImagesToPDFTool(files: $0)) },
        "pdf-to-images": { AnyView(PDFToImagesTool(files: $0)) },
        "split-pdf": { AnyView(SplitPDFTool(files: $0)) },
        "delete-pages": { AnyView(PageRangeTool(files: $0, mode: .delete)) },
        "extract-pages": { AnyView(PageRangeTool(files: $0, mode: .extract)) },
        "add-password": { AnyView(PDFPasswordTool(files: $0, mode: .add)) },
        "remove-password": { AnyView(PDFPasswordTool(files: $0, mode: .remove)) },
        "scan-document": { _ in AnyView(ScanDocumentTool()) },
        "fill-forms": { AnyView(FillFormsTool(files: $0)) },
        "sign-pdf": { AnyView(SignPDFTool(files: $0)) },
        "organize-pdf": { AnyView(OrganizePDFTool(files: $0)) },
        "crop-pdf": { AnyView(CropPDFTool(files: $0)) },
        "ocr-pdf": { AnyView(OCRPDFTool(files: $0)) },
        "compress-pdf": { AnyView(CompressPDFTool(files: $0)) },
        "convert-documents": { AnyView(ConvertDocumentsTool(files: $0)) },
        "word-to-pdf": { AnyView(OfficeToPDFTool(files: $0, kind: .word)) },
        "powerpoint-to-pdf": { AnyView(OfficeToPDFTool(files: $0, kind: .powerpoint)) },
        "excel-to-pdf": { AnyView(OfficeToPDFTool(files: $0, kind: .excel)) },
        "webpage-to-pdf": { _ in AnyView(WebPageToPDFTool()) },
        "markdown-to-pdf": { AnyView(MarkdownToPDFTool(files: $0)) },
        "page-numbers": { AnyView(PageNumbersTool(files: $0)) },
        "redact-pdf": { AnyView(RedactPDFTool(files: $0)) },
        // Video & audio (FFmpeg)
        "compress-video": { AnyView(CompressVideoTool(files: $0)) },
        "convert-video": { AnyView(ConvertVideoTool(files: $0)) },
        "resize-video": { AnyView(ResizeVideoTool(files: $0)) },
        "crop-rotate-video": { AnyView(CropRotateVideoTool(files: $0)) },
        "trim-video": { AnyView(TrimTool(files: $0, kind: .video)) },
        "trim-audio": { AnyView(TrimTool(files: $0, kind: .audio)) },
        "merge-videos": { AnyView(MergeVideosTool(files: $0)) },
        "replace-audio": { AnyView(ReplaceAudioTool(files: $0)) },
        "video-to-gif": { AnyView(VideoToGIFTool(files: $0)) },
        "change-speed": { AnyView(ChangeSpeedTool(files: $0)) },
        "extract-frames": { AnyView(ExtractFramesTool(files: $0)) },
        "convert-audio": { AnyView(ConvertAudioTool(files: $0)) },
        "clean-audio": { AnyView(CleanAudioTool(files: $0)) },
        "download-video": { _ in AnyView(DownloadVideoTool()) },
        "add-subtitles": { AnyView(AddSubtitlesTool(files: $0)) },
        "stabilize-video": { AnyView(StabilizeVideoTool(files: $0)) },
        "reverse-video": { AnyView(ReverseVideoTool(files: $0)) },
        "even-loudness": { AnyView(EvenLoudnessTool(files: $0)) },
        // Video & audio
        "media-info": { AnyView(MediaInfoTool(files: $0)) },
        "mute-video": { AnyView(MuteVideoTool(files: $0)) },
        "extract-audio": { AnyView(ExtractAudioTool(files: $0)) },
        // Text
        "extract-text": { AnyView(ExtractTextTool(files: $0)) },
        "word-counter": { _ in AnyView(WordCounterTool()) },
        "change-case": { _ in AnyView(ChangeCaseTool()) },
        "sort-lines": { _ in AnyView(SortLinesTool()) },
        "find-replace-files": { AnyView(FindReplaceFilesTool(files: $0)) },
        // Files
        "qr-code": { _ in AnyView(QRCodeTool()) },
        "batch-rename": { AnyView(BatchRenameTool(files: $0)) },
        "find-duplicates": { _ in AnyView(FindDuplicatesTool()) },
        "zip-unzip": { AnyView(ZipUnzipTool(files: $0)) },
        "organize-downloads": { _ in AnyView(OrganizeDownloadsTool()) },
        // Mac
        "keep-awake": { _ in AnyView(KeepAwakeTool()) },
        "speed-test": { _ in AnyView(SpeedTestTool()) },
        "battery-health": { _ in AnyView(BatteryHealthTool()) },
        "clipboard-history": { _ in AnyView(ClipboardHistoryTool()) },
        "storage-explorer": { _ in AnyView(StorageExplorerTool()) },
        "wifi-password": { _ in AnyView(WifiPasswordTool()) },
        "disk-speed": { _ in AnyView(DiskSpeedTool()) },
        "uninstall-app": { AnyView(UninstallAppTool(files: $0)) },
        "clean-keyboard": { _ in AnyView(CleanKeyboardTool()) },
        "eject-disks": { _ in AnyView(EjectDisksTool()) },
        "fix-damaged-app": { AnyView(FixDamagedAppTool(files: $0)) },
        "reset-permissions": { AnyView(ResetPermissionsTool(files: $0)) },
        "hidden-settings": { _ in AnyView(HiddenSettingsTool()) },
        "display-control": { _ in AnyView(DisplayControlTool()) },
        "mouse-fixes": { _ in AnyView(MouseFixesTool()) },
        // Developer
        "json-formatter": { _ in AnyView(JSONFormatterTool()) },
        "base64": { _ in AnyView(Base64Tool()) },
        "hash-generator": { _ in AnyView(HashTool()) },
        "uuid-generator": { _ in AnyView(UUIDTool()) },
        "jwt-decoder": { _ in AnyView(JWTTool()) },
        "timestamp-converter": { _ in AnyView(TimestampTool()) },
        "clean-links": { _ in AnyView(CleanLinksTool()) },
        "unicode-inspector": { _ in AnyView(UnicodeTool()) },
        "lorem-ipsum": { _ in AnyView(LoremTool()) },
        "password-generator": { _ in AnyView(PasswordTool()) },
        "csv-json": { _ in AnyView(CSVJSONTool()) },
        "diff-checker": { _ in AnyView(DiffCheckerTool()) },
        "regex-tester": { _ in AnyView(RegexTesterTool()) },
        "coordinate-picker": { _ in AnyView(CoordinatePickerTool()) },
        "color-converter": { _ in AnyView(ColorConverterTool()) },
        "url-encode": { _ in AnyView(URLCodingTool()) },
        "login-items": { _ in AnyView(LoginItemsTool()) },
    ]

    static func view(for id: String, files: [URL]) -> AnyView? { builders[id].map { $0(files) } }
    static func isBuilt(_ id: String) -> Bool { builders[id] != nil }

    /// Homebrew package a not-yet-built tool will rely on, shown on its placeholder page.
    static func dependency(for id: String) -> String? {
        switch id {
        case "download-video": "yt-dlp"
        case "change-speed", "extract-frames", "compress-video", "convert-video",
             "resize-video", "crop-rotate-video", "trim-video", "merge-videos", "replace-audio",
             "video-to-gif", "convert-audio", "trim-audio", "clean-audio": "ffmpeg"
        case "compress-pdf": "ghostscript"
        case "convert-documents", "word-to-pdf", "powerpoint-to-pdf", "excel-to-pdf": "--cask libreoffice"
        default: nil
        }
    }
}
