//! File types. The catalog says what a tool accepts with Apple's Uniform Type Identifiers
//! ("public.movie", "com.adobe.pdf"). Windows has no such tree, so this maps file extensions onto it.

use std::path::Path;

/// (identifier, what it conforms to, extensions)
const TYPES: &[(&str, &[&str], &[&str])] = &[
    ("public.movie", &[], &["mp4", "mov", "m4v", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "mts", "m2ts", "3gp", "ogv"]),
    ("public.audio", &[], &["mp3", "m4a", "wav", "flac", "aac", "ogg", "opus", "aiff", "aif", "wma", "caf", "m4b", "oga"]),
    ("public.image", &[], &["jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "webp", "gif", "bmp", "avif", "ico", "jxr"]),
    ("com.adobe.pdf", &[], &["pdf"]),
    ("public.json", &["public.text"], &["json"]),
    ("public.comma-separated-values-text", &["public.text"], &["csv"]),
    ("net.daringfireball.markdown", &["public.plain-text", "public.text"], &["md", "markdown"]),
    ("public.plain-text", &["public.text"], &["txt", "text", "log"]),
    ("public.rtf", &["public.text"], &["rtf"]),
    ("public.html", &["public.text"], &["html", "htm"]),
    ("public.xml", &["public.text"], &["xml"]),
    ("public.source-code", &["public.plain-text", "public.text"], &[
        "rs", "swift", "py", "js", "ts", "tsx", "jsx", "c", "h", "cpp", "hpp", "cs", "java", "go", "rb", "php", "sh",
        "ps1", "bat", "cmd", "css", "scss", "sql", "yaml", "yml", "toml", "ini", "cfg", "conf", "srt", "vtt", "tex",
    ]),
    ("org.openxmlformats.wordprocessingml.document", &[], &["docx"]),
    ("com.microsoft.word.doc", &[], &["doc"]),
    ("org.oasis-open.opendocument.text", &[], &["odt"]),
    ("org.openxmlformats.presentationml.presentation", &[], &["pptx"]),
    ("com.microsoft.powerpoint.ppt", &[], &["ppt"]),
    ("org.openxmlformats.spreadsheetml.sheet", &[], &["xlsx"]),
    ("com.microsoft.excel.xls", &[], &["xls"]),
    ("public.zip-archive", &["public.archive"], &["zip"]),
    ("public.archive", &[], &["rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "iso", "cab", "zst"]),
    // Windows-only: what the "Windows" category's tools take.
    ("com.microsoft.windows-executable", &[], &["exe", "msi", "lnk", "appx", "msix"]),
];

/// Types that mean "any file": tools that accept only these aren't suggested for a file.
pub const GENERIC: &[&str] = &["public.item", "public.data", "public.content"];

/// Every identifier a file conforms to, most specific first. Folders are `public.folder`.
pub fn types_of(path: &Path) -> Vec<&'static str> {
    if path.is_dir() {
        return vec!["public.folder", "public.directory", "public.item"];
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut out = types_of_extension(&ext);
    out.extend_from_slice(&["public.data", "public.item", "public.content"]);
    out
}

pub fn types_of_extension(ext: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (id, parents, exts) in TYPES {
        if exts.contains(&ext) {
            out.push(*id);
            out.extend_from_slice(parents);
        }
    }
    out
}

/// Whether a file with these types can be given to something that accepts `accept`.
pub fn conforms(file_types: &[&str], accept: &str) -> bool {
    file_types.contains(&accept)
}

/// The extensions that conform to an identifier ("public.text" includes json, md, csv…).
/// Empty for the generic types and for folders.
pub fn extensions_of(uti: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (id, parents, exts) in TYPES {
        if *id == uti || parents.contains(&uti) {
            out.extend_from_slice(exts);
        }
    }
    out
}
