import AppKit
import UniformTypeIdentifiers

// Every tool that works from files and a few settings can be a step. A step runs the same code as the
// tool's own screen; options it doesn't offer are left at the tool's defaults.

extension Recipe {
    struct Step: Codable, Identifiable, Equatable {
        var id = UUID()
        var kind: Kind
        /// The step's settings, where it has them (see `Kind`).
        var number: Double
        var choice: String
        var text: String?
        var text2: String?
        var number2: Double?

        init(_ kind: Kind) {
            self.kind = kind
            number = kind.number?.initial ?? 0
            number2 = kind.number2?.initial
            choice = kind.choices.first ?? ""
            text = kind.fields.first?.initial
            text2 = kind.fields.count > 1 ? kind.fields[1].initial : nil
        }
    }

    /// What a step takes and makes.
    enum FileKind: String, CaseIterable {
        case image, pdf, video, audio, document, text, archive, other, any

        func accepts(_ url: URL) -> Bool {
            let type = UTType(filenameExtension: url.pathExtension)
            let ext = url.pathExtension.lowercased()
            return switch self {
            case .image: type?.conforms(to: .image) == true
            case .pdf: type?.conforms(to: .pdf) == true
            case .video: type?.conforms(to: .movie) == true
            case .audio: type?.conforms(to: .audio) == true
            case .document: ["docx", "doc", "rtf", "odt", "pages", "pptx", "ppt", "odp", "key",
                             "xlsx", "xls", "csv", "ods", "numbers", "txt", "html", "md"].contains(ext)
            case .text: type?.conforms(to: .plainText) == true || ext == "md" || ext == "markdown"
            case .archive: ZipUnzipTool.isArchive(url)
            case .other: false
            case .any: true
            }
        }

        /// “an image”, “a PDF”: for saying why a file was refused.
        var described: String {
            switch self {
            case .image: "an image"
            case .pdf: "a PDF"
            case .video: "a video"
            case .audio: "an audio file"
            case .document: "a document"
            case .text: "a text file"
            case .archive: "an archive"
            case .other, .any: "a file"
            }
        }
    }

    typealias Number = (label: String, initial: Double, range: ClosedRange<Double>)

    enum Kind: String, Codable, CaseIterable {
        case convertImage, resizeImage, compressImage, rotateImage, cropImage, upscaleImage, removeMetadata,
             removeBackground, blurFaces, watermark, beautify, appIcon, stitchImages, imagesToPDF
        case mergePDFs, splitPDF, deletePages, extractPages, cropPDF, numberPages, watermarkPDF, makeSearchable,
             compressPDF, pdfToImages, pdfToCSV
        case convertDocuments, wordToPDF, powerpointToPDF, excelToPDF, markdownToPDF, extractText
        case compressVideo, convertVideo, resizeVideo, cropRotateVideo, trimVideo, changeSpeed, reverseVideo,
             stabilizeVideo, muteVideo, addSubtitles, extractFrames, videoToGIF, mergeVideos, extractAudio
        case convertAudio, cleanAudio, evenLoudness, tempoPitch, trimAudio, splitMedia, mergeAudio, tagTempo, transcribe
        case batchRename, findReplace, zip, unzip

        private var info: (title: String, tool: String, inputs: [FileKind], output: FileKind?) {
            // An output of nil keeps the files the kind they were.
            switch self {
            case .convertImage: ("Convert Images", "convert-images", [.image], .image)
            case .resizeImage: ("Resize Images", "resize-images", [.image], .image)
            case .compressImage: ("Compress Images", "compress-images", [.image], .image)
            case .rotateImage: ("Rotate Images", "rotate-images", [.image], .image)
            case .cropImage: ("Crop Images", "crop-images", [.image], .image)
            case .upscaleImage: ("Upscale Image", "upscale-image", [.image], .image)
            case .removeMetadata: ("Remove Metadata", "remove-metadata", [.image], .image)
            case .removeBackground: ("Remove Background", "remove-background", [.image], .image)
            case .blurFaces: ("Hide Faces", "blur-faces", [.image], .image)
            case .watermark: ("Watermark", "watermark", [.image, .pdf], nil)
            case .beautify: ("Beautify Screenshot", "beautify-screenshot", [.image], .image)
            case .appIcon: ("App Icon Maker", "app-icon", [.image], .any)
            case .stitchImages: ("Stitch Images", "stitch-images", [.image], .image)
            case .imagesToPDF: ("Images to PDF", "images-to-pdf", [.image], .pdf)
            case .mergePDFs: ("Merge PDFs", "merge-pdfs", [.pdf], .pdf)
            case .splitPDF: ("Split PDF", "split-pdf", [.pdf], .pdf)
            case .deletePages: ("Delete Pages", "delete-pages", [.pdf], .pdf)
            case .extractPages: ("Extract Pages", "extract-pages", [.pdf], .pdf)
            case .cropPDF: ("Crop PDF", "crop-pdf", [.pdf], .pdf)
            case .numberPages: ("Add Page Numbers", "page-numbers", [.pdf], .pdf)
            case .watermarkPDF: ("Watermark PDF", "watermark-pdf", [.pdf], .pdf)
            case .makeSearchable: ("Make PDF Searchable", "ocr-pdf", [.pdf], .pdf)
            case .compressPDF: ("Compress PDF", "compress-pdf", [.pdf], .pdf)
            case .pdfToImages: ("PDF to Images", "pdf-to-images", [.pdf], .image)
            case .pdfToCSV: ("PDF to CSV", "pdf-to-csv", [.pdf], .document)
            case .convertDocuments: ("Convert Documents", "convert-documents", [.document, .text], .document)
            case .wordToPDF: ("Word to PDF", "word-to-pdf", [.document], .pdf)
            case .powerpointToPDF: ("PowerPoint to PDF", "powerpoint-to-pdf", [.document], .pdf)
            case .excelToPDF: ("Excel to PDF", "excel-to-pdf", [.document], .pdf)
            case .markdownToPDF: ("Markdown to PDF", "markdown-to-pdf", [.text], .pdf)
            case .extractText: ("Extract Text", "extract-text", [.image, .pdf], .text)
            case .compressVideo: ("Compress Video", "compress-video", [.video], .video)
            case .convertVideo: ("Convert Video", "convert-video", [.video], .video)
            case .resizeVideo: ("Resize Video", "resize-video", [.video], .video)
            case .cropRotateVideo: ("Crop & Rotate Video", "crop-rotate-video", [.video], .video)
            case .trimVideo: ("Trim Video", "trim-video", [.video], .video)
            case .changeSpeed: ("Change Speed", "change-speed", [.video], .video)
            case .reverseVideo: ("Reverse Video", "reverse-video", [.video], .video)
            case .stabilizeVideo: ("Stabilize Video", "stabilize-video", [.video], .video)
            case .muteVideo: ("Mute Video", "mute-video", [.video], .video)
            case .addSubtitles: ("Add Subtitles", "add-subtitles", [.video], .video)
            case .extractFrames: ("Extract Frames", "extract-frames", [.video], .image)
            case .videoToGIF: ("Video to GIF", "video-to-gif", [.video], .other)
            case .mergeVideos: ("Merge Videos", "merge-videos", [.video], .video)
            case .extractAudio: ("Extract Audio", "extract-audio", [.video], .audio)
            case .convertAudio: ("Convert Audio", "convert-audio", [.audio, .video], .audio)
            case .cleanAudio: ("Clean Up Audio", "clean-audio", [.audio, .video], nil)
            case .evenLoudness: ("Even Out Loudness", "even-loudness", [.audio, .video], nil)
            case .tempoPitch: ("Tempo & Pitch", "tempo-pitch", [.audio], .audio)
            case .trimAudio: ("Trim Audio", "trim-audio", [.audio], .audio)
            case .splitMedia: ("Split Audio or Video", "split-media", [.audio, .video], nil)
            case .mergeAudio: ("Merge Audio", "merge-audio", [.audio], .audio)
            case .tagTempo: ("Tag BPM and Key", "bpm-finder", [.audio], .audio)
            case .transcribe: ("Transcribe", "transcribe", [.audio, .video], .text)
            case .batchRename: ("Batch Rename", "batch-rename", [.any], nil)
            case .findReplace: ("Find & Replace", "find-replace-files", [.text], .text)
            case .zip: ("Zip", "zip-unzip", [.any], .archive)
            case .unzip: ("Unzip", "zip-unzip", [.archive], .any)
            }
        }

        var title: String { info.title }
        var toolID: String { info.tool }
        var inputs: [FileKind] { info.inputs }

        /// What files of these kinds become, or nil if the step can't take any of them.
        func output(after made: Set<FileKind>) -> Set<FileKind>? {
            let taken: Set<FileKind> = if inputs.contains(.any) { made }
                else if made.contains(.any) { Set(inputs) }
                else { made.intersection(inputs) }
            if taken.isEmpty { return nil }
            return info.output.map { [$0] } ?? taken
        }

        /// Whether it turns all the files into one.
        var combines: Bool {
            [.mergePDFs, .imagesToPDF, .zip, .mergeVideos, .mergeAudio, .stitchImages].contains(self)
        }

        var number: Number? {
            switch self {
            case .resizeImage: ("Longest side, pixels", 2000, 1...30_000)
            case .compressImage: ("Quality, %", 70, 20...95)
            case .splitPDF: ("Pages per file", 1, 1...500)
            case .cropPDF: ("Space to keep, points", 12, 0...200)
            case .compressVideo: ("Target size, MB", 25, 1...100_000)
            case .changeSpeed: ("Speed, ×", 2, 0.25...8)
            case .extractFrames: ("Seconds between frames", 1, 0.1...600)
            case .videoToGIF: ("Width, pixels", 480, 100...1920)
            case .splitMedia: ("Number of parts", 2, 2...100)
            case .tempoPitch: ("Tempo, %", 100, 50...150)
            default: nil
            }
        }

        var number2: Number? {
            self == .tempoPitch ? ("Pitch, semitones", 0, -12...12) : nil
        }

        var fields: [(label: String, initial: String)] {
            switch self {
            case .watermark, .watermarkPDF: [("Text", "CONFIDENTIAL")]
            case .deletePages: [("Pages to delete", "1")]
            case .extractPages: [("Pages to keep", "1")]
            case .trimVideo, .trimAudio: [("Keep from", "0:00"), ("to", "0:30")]
            case .batchRename: [("Add before name", ""), ("Add after name", "")]
            case .findReplace: [("Find", ""), ("Replace with", "")]
            default: []
            }
        }

        var choices: [String] {
            switch self {
            case .convertImage: ImageFormat.allCases.map(\.rawValue)
            case .pdfToImages: [ImageFormat.png.rawValue, ImageFormat.jpeg.rawValue]
            case .compressPDF: ["Balanced", "Smallest", "Light"]
            case .rotateImage: RotateImagesTool.Turn.allCases.map(\.rawValue)
            case .cropImage: CropImagesTool.Ratio.allCases.map(\.rawValue) + [CropImagesTool.Mode.trim.rawValue]
            case .upscaleImage: ["2×", "4×"]
            case .blurFaces: ["Blur", "Pixelate", "Solid"]
            case .beautify: BeautifyScreenshotTool.backgrounds.map(\.0)
            case .appIcon: ["Rounded", "Square"]
            case .stitchImages: StitchImagesTool.Layout.allCases.map(\.rawValue)
            case .convertDocuments: ["docx", "odt", "rtf", "txt", "html", "epub"]
            case .markdownToPDF: ["Clean", "Serif", "GitHub"]
            case .convertVideo: ConvertVideoTool.Target.allCases.map(\.rawValue)
            case .resizeVideo: ["1080p", "2160p", "1440p", "720p", "480p", "360p"]
            case .cropRotateVideo: CropRotateVideoTool.Turn.allCases.dropFirst().map(\.rawValue)
                + CropRotateVideoTool.Crop.allCases.dropFirst().map(\.rawValue)
            case .reverseVideo: ["Reverse sound too", "Remove sound", "Boomerang"]
            case .stabilizeVideo: ["Medium", "Gentle", "Strong"]
            case .addSubtitles: AddSubtitlesTool.Style.allCases.map(\.rawValue)
            case .convertAudio: ["mp3", "m4a", "wav", "flac", "aiff", "opus"]
            case .cleanAudio: ["Medium", "Light", "Strong"]
            case .evenLoudness: EvenLoudnessTool.Target.allCases.map(\.rawValue)
            case .tempoPitch: TempoPitchTool.Format.allCases.map(\.rawValue)
            default: []
            }
        }
    }
}

extension Recipe.Step {
    /// The settings, kept inside what the tool allows.
    private var value: Double { Self.clamp(number, kind.number) }
    private var value2: Double { Self.clamp(number2 ?? 0, kind.number2) }
    private static func clamp(_ n: Double, _ allowed: Recipe.Number?) -> Double {
        guard let range = allowed?.range else { return n }
        return min(range.upperBound, max(range.lowerBound, n))
    }

    /// Like the kind's, except where the setting changes what comes out.
    func output(after made: Set<Recipe.FileKind>) -> Set<Recipe.FileKind>? {
        let output = kind.output(after: made)
        let subtitlesOnly = kind == .addSubtitles && choice == AddSubtitlesTool.Style.srt.rawValue
        return output != nil && subtitlesOnly ? [.other] : output
    }

    func process(_ url: URL) async throws -> URL {
        let value = value, value2 = value2, choice = choice, text = text ?? "", text2 = text2 ?? ""
        /// The case of a tool's setting that was chosen, or the given one for a recipe saved without it.
        func picked<T: RawRepresentable>(_ fallback: T) -> T where T.RawValue == String { T(rawValue: choice) ?? fallback }

        switch kind {
        case .convertImage:
            let format = picked(ImageFormat.jpeg)
            return try await offMain { try ConvertImagesTool.convert(url, to: format, quality: 0.85, keepMetadata: true) }
        case .resizeImage:
            return try await offMain { try ResizeImagesTool.resize(url, mode: .longest, pixels: Int(value), percent: 100) }
        case .compressImage:
            return try await offMain { try CompressImagesTool.compress(url, quality: value / 100, format: .jpeg, maxSide: nil) }
        case .rotateImage: return try await RotateImagesTool.rotate(url, turn: picked(.right))
        case .cropImage:
            return try await CropImagesTool.crop(url, mode: choice == CropImagesTool.Mode.trim.rawValue ? .trim : .ratio,
                                                 ratio: picked(.square), anchor: .smart, exactWidth: 0, tolerance: 12)
        case .upscaleImage:
            return try await offMain { try UpscaleImageTool.upscale(url, factor: choice == "4×" ? 4 : 2) }
        case .removeMetadata: return try await offMain { try RemoveMetadataTool.clean(url) }
        case .removeBackground: return try await offMain { try RemoveBackgroundTool.cutOut(url) }
        case .blurFaces: return try await BlurFacesTool.hideFaces(url, style: picked(.blur), strength: 0.6, feather: 0.6)
        case .watermark, .watermarkPDF:
            guard !text.trimmingCharacters(in: .whitespaces).isEmpty else { throw ToolError("Type the watermark text first.") }
            let spec = WatermarkSpec(text: text, logo: nil, position: .diagonal, size: 0.5,
                                     opacity: kind == .watermark ? 0.25 : 0.2, dark: true)
            return try await offMain {
                try kind == .watermark ? WatermarkTool.watermark(url, spec: spec) : WatermarkPDFTool.apply(url, spec: spec)
            }
        case .beautify:
            let background = BeautifyScreenshotTool.backgrounds.firstIndex { $0.0 == choice } ?? 0
            return try await BeautifyScreenshotTool.beautify(url, background: background, padding: 0.08, radius: 14, shadow: true)
        case .appIcon:
            return try await AppIconTool.make(url, rounded: choice != "Square", background: NSColor.white.cgColor)
        case .splitPDF: return try await offMain { try SplitPDFTool.split(url, every: Int(value)) }
        case .deletePages, .extractPages:
            let mode: PageRangeTool.Mode = kind == .deletePages ? .delete : .extract
            return try await offMain { try PageRangeTool.pages(url, ranges: text, mode: mode) }
        case .cropPDF:
            return try await offMain {
                try CropPDFTool.crop(try PDFFile.open(url), url: url, mode: .auto, padding: value, margin: 36)
            }
        case .numberPages: return try await offMain { try PageNumbersTool.apply(url, spec: .init()) }
        case .makeSearchable: return try await offMain { try OCRPDFTool.makeSearchable(url) }
        case .compressPDF:
            let level: CompressPDFTool.Level = choice == "Smallest" ? .strong : choice == "Light" ? .light : .balanced
            return try await CompressPDFTool.compress(url, level: level)
        case .pdfToImages: return try await PDFToImagesTool.export(url, format: picked(.png), dpi: 150)
        case .pdfToCSV: return try await PDFToCSVTool.export(url)
        case .convertDocuments, .wordToPDF, .powerpointToPDF, .excelToPDF:
            guard LibreOffice.path != nil else { throw ToolError("Needs LibreOffice. The tool's page says how to install it.") }
            let ext = kind == .convertDocuments ? choice : "pdf"
            let filter = ext == "txt" ? "txt:Text (encoded):UTF8" : ext
            return try await LibreOffice.convert(url, to: filter, ext: ext)
        case .markdownToPDF: return try await MarkdownToPDFTool.make(url, style: choice)
        case .extractText:
            return try await Self.write(try await OCR.text(in: url), beside: url)
        case .compressVideo:
            return try await CompressVideoTool.compress(url, mode: .size, targetMB: value, quality: .medium, hevc: false)
        case .convertVideo: return try await ConvertVideoTool.convert(url, target: picked(.mp4), fast: false)
        case .resizeVideo:
            return try await ResizeVideoTool.resize(url, height: Int(choice.dropLast()) ?? 1080)
        case .cropRotateVideo:
            return try await CropRotateVideoTool.apply(url, turn: CropRotateVideoTool.Turn(rawValue: choice) ?? .none,
                                                       crop: CropRotateVideoTool.Crop(rawValue: choice) ?? .none)
        case .trimVideo, .trimAudio:
            return try await TrimTool.trim(url, start: Timecode.parse(text) ?? 0, end: Timecode.parse(text2), mode: .keep,
                                           fast: false, kind: kind == .trimVideo ? .video : .audio)
        case .changeSpeed: return try await ChangeSpeedTool.change(url, speed: value, dropAudio: false)
        case .reverseVideo:
            return try await ReverseVideoTool.flip(url, audio: choice == "Remove sound" ? .remove : .reverse,
                                                   boomerang: choice == "Boomerang")
        case .stabilizeVideo: return try await StabilizeVideoTool.steady(url, strength: picked(.medium))
        case .muteVideo: return try await MuteVideoTool.mute(url)
        case .addSubtitles:
            return try await AddSubtitlesTool.subtitle(url, source: .speech, style: picked(.burned), size: .medium,
                                                       localeID: Speech.supported(Locale.current.identifier), subtitleFile: nil)
        case .extractFrames:
            return try await ExtractFramesTool.frames(url, mode: .interval, seconds: value, count: 10, at: "0:00", jpeg: false)
        case .videoToGIF: return try await VideoToGIFTool.gif(url, fps: 15, width: value, start: "", length: "")
        case .extractAudio: return try await ExtractAudioTool.extract(url)
        case .convertAudio: return try await ConvertAudioTool.convert(url, format: choice, kbps: 192)
        case .cleanAudio:
            return try await CleanAudioTool.clean(url, strength: picked(.medium), normalize: true, cutRumble: true)
        case .evenLoudness:
            return try await EvenLoudnessTool.level(url, target: picked(.voice), evenOut: false)
        case .tempoPitch:
            return try await TempoPitchTool.change(url, percent: value, semitones: value2, format: picked(.wav))
        case .splitMedia: return try await SplitMediaTool.split(url, mode: .parts, parts: Int(value), minutes: 10)
        case .tagTempo:
            guard AudioTags.keepsBPMAndKey(url.pathExtension) else { throw ToolError("This format can't hold BPM and key.") }
            let track = try await TrackAnalysis.make(url)
            var tags = AudioTags()
            tags.bpm = BPMFinderTool.tempo(track.bpm)
            tags.key = track.camelot
            return try await AudioTags.write(tags, artwork: nil, to: url)
        case .transcribe:
            let spoken = try await Speech.transcribe(url, localeID: Speech.supported(Locale.current.identifier))
            return try await Self.write(spoken.formattedString, beside: url)
        case .batchRename:
            guard !(text + text2).isEmpty else { throw ToolError("Type what to add to the name.") }
            guard !(text + text2).contains("/") else { throw ToolError("A name can't contain “/”.") }
            let ext = url.pathExtension
            let name = text + url.deletingPathExtension().lastPathComponent + text2
            let to = OutputPath.unique(url.deletingLastPathComponent()
                .appendingPathComponent(ext.isEmpty ? name : "\(name).\(ext)"))
            try FileManager.default.moveItem(at: url, to: to)
            return to
        case .findReplace:
            guard !text.isEmpty else { throw ToolError("Type what to find.") }
            // A recipe works on its own copy, so the original file keeps its text.
            let query = FindReplace.Query(find: text, replace: text2)
            let old = try String(contentsOf: url, encoding: .utf8)
            let new = try FindReplace.expression(query).stringByReplacingMatches(
                in: old, range: NSRange(old.startIndex..., in: old), withTemplate: FindReplace.template(query))
            try new.write(to: url, atomically: true, encoding: .utf8)
            return url
        case .unzip: return try await ZipUnzipTool.extract(url)
        case .imagesToPDF, .mergePDFs, .zip, .mergeVideos, .mergeAudio, .stitchImages: return try await combine([url])
        }
    }

    func combine(_ urls: [URL]) async throws -> URL {
        switch kind {
        case .imagesToPDF: try await offMain { try ImagesToPDFTool.make(urls) }
        case .mergePDFs: try await offMain { try MergePDFsTool.merge(urls) }
        case .mergeVideos: try await MergeVideosTool.merge(urls)
        case .mergeAudio: try await MergeAudioTool.merge(urls)
        case .stitchImages:
            try await offMain { try StitchImagesTool.stitch(urls, layout: .init(rawValue: choice) ?? .column, gap: 0) }
        case .zip: try await ZipUnzipTool.zip(urls)
        default: try await process(urls[0])
        }
    }

    private static func write(_ text: String, beside url: URL) async throws -> URL {
        guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { throw ToolError("No text found.") }
        let out = OutputPath.beside(url, suffix: "", ext: "txt")
        try text.write(to: out, atomically: true, encoding: .utf8)
        return out
    }
}
