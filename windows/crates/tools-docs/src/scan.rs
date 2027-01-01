//! Scan Document. The Mac borrows an iPhone's camera; Windows has no such thing, so pages come
//! from a scanner (WIA: flatbed or document feeder) or from photos of pages, which are found,
//! flattened and cleaned here. Either way they become one PDF, searchable if asked.
//!
//! Custom page. `enhance` is "color" (default), "gray", "bw" or "original". A page in a result is
//! `{ id, path, width, height, original, original_width, original_height, corners, angle, enhance }`:
//! `path` is the picture to show, `original` the capture before cropping (as a JPEG when the page
//! can't show the file itself), `corners` (4 × [x, y] on `original`) is where a photo was
//! cropped, `angle` how far a scan was straightened. Actions:
//! * `devices` → `{ scanners: [{ id, name }] }`
//! * `scan` `{ device, source: "auto"|"flatbed"|"feeder", color: "color"|"gray"|"bw", dpi,
//!   enhance }` → `{ pages }`. Emits `page` (one page object) as each sheet arrives.
//! * `import` `{ paths, enhance }` → `{ pages }`. Emits `page` too.
//! * `adjust` `{ id, enhance, corners?: 4 × [x, y] | null, rotate?: quarter turns }` → `{ page }`.
//!   Leaving `corners` out keeps them; `null` uses the whole picture.
//! * `save` `{ ids, searchable, folder? }` → `{ path, pages }`. `folder` defaults to Documents.
//! * `clear` → forgets every page.

use crate::pdfwrite::{self, Image, Line};
use crate::picture::{self, Cleanup, Picture, Quad};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use toolshed_kit::{bail, err, json, opt_bool, opt_i64, paths, shell, Ctx, CustomUi, Result, Ui, Value};

pub fn ui() -> Ui {
    CustomUi::new("scan-document").accepts(&["jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "bmp", "webp"]).ui()
}

// MARK: Pages

#[derive(Clone)]
struct Page {
    /// The capture as it arrived; every adjustment starts again from it.
    original: PathBuf,
    /// A JPEG of the original, for formats the window can't show (HEIC, TIFF).
    preview: Option<PathBuf>,
    original_size: (usize, usize),
    /// The picture shown and saved.
    shown: PathBuf,
    size: (usize, usize),
    /// Dots per inch of a scan; `None` for a photo.
    dpi: Option<f64>,
    corners: Option<Quad>,
    angle: f64,
    turns: i64,
    cleanup: Cleanup,
}

#[derive(Default)]
struct Session {
    folder: Option<PathBuf>,
    pages: HashMap<u64, Page>,
    next: u64,
}

fn session() -> &'static Mutex<Session> {
    static SESSION: OnceLock<Mutex<Session>> = OnceLock::new();
    SESSION.get_or_init(Default::default)
}

fn lock() -> std::sync::MutexGuard<'static, Session> {
    session().lock().unwrap_or_else(|e| e.into_inner())
}

fn folder() -> Result<PathBuf> {
    let mut s = lock();
    if let Some(dir) = &s.folder {
        if dir.is_dir() {
            return Ok(dir.clone());
        }
    }
    let dir = paths::temp_dir()?;
    s.folder = Some(dir.clone());
    Ok(dir)
}

/// The longest side kept, in pixels: a Letter page at a little over 300 dpi.
const LONGEST_PHOTO: u32 = 3400;
const LONGEST_SCAN: u32 = 10_000;

/// Crops or straightens, turns and cleans the original, and writes the picture to show.
fn render(id: u64, page: &mut Page) -> Result<()> {
    let longest = if page.dpi.is_some() { LONGEST_SCAN } else { LONGEST_PHOTO };
    let mut picture = Picture::load(&page.original, longest)?;
    if let Some(corners) = &page.corners {
        picture = picture.straightened(corners)?;
    }
    if page.angle != 0.0 {
        picture = picture.turned(-page.angle);
    }
    picture = picture.rotated(page.turns);
    picture = picture::clean(&picture, page.cleanup);
    let gray = matches!(page.cleanup, Cleanup::Gray | Cleanup::BlackAndWhite);
    let data = picture.jpeg(gray, 90)?;
    // A new name each time, so the view reloads it.
    let name = paths::unique(&folder()?.join(format!("page {id}.jpg")));
    std::fs::write(&name, data)?;
    let old = std::mem::replace(&mut page.shown, name);
    if old.is_file() {
        let _ = std::fs::remove_file(old);
    }
    page.size = (picture.width, picture.height);
    Ok(())
}

fn describe(id: u64, page: &Page) -> Value {
    json!({
        "id": id,
        "path": page.shown.to_string_lossy(),
        "width": page.size.0,
        "height": page.size.1,
        "original": page.preview.as_ref().unwrap_or(&page.original).to_string_lossy(),
        "enhance": page.cleanup.name(),
        "original_width": page.original_size.0,
        "original_height": page.original_size.1,
        "corners": page.corners.map(|q| q.iter().map(|p| json!([p.0.round(), p.1.round()])).collect::<Vec<_>>()),
        "angle": page.angle,
    })
}

/// Takes in one capture: a scan is straightened, a photo has its page found and flattened.
fn add(original: PathBuf, dpi: Option<f64>, cleanup: Cleanup) -> Result<Value> {
    let longest = if dpi.is_some() { LONGEST_SCAN } else { LONGEST_PHOTO };
    let picture = Picture::load(&original, longest)?;
    let (corners, angle) = match dpi {
        Some(_) => (None, picture::skew(&picture)),
        None => match picture::find_page(&picture) {
            Some(quad) => (Some(quad), 0.0),
            None => (None, picture::skew(&picture)),
        },
    };
    let id = {
        let mut s = lock();
        s.next += 1;
        s.next
    };
    let shows = matches!(paths::extension(&original).as_str(), "jpg" | "jpeg" | "png" | "bmp" | "webp");
    let preview = if shows {
        None
    } else {
        let file = folder()?.join(format!("original {id}.jpg"));
        std::fs::write(&file, picture.jpeg(false, 85)?)?;
        Some(file)
    };
    let mut page = Page {
        original,
        preview,
        original_size: (picture.width, picture.height),
        shown: PathBuf::new(),
        size: (0, 0),
        dpi,
        corners,
        angle,
        turns: 0,
        cleanup,
    };
    render(id, &mut page)?;
    let value = describe(id, &page);
    lock().pages.insert(id, page);
    Ok(value)
}

// MARK: Scanners

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace(['\'', '\u{2018}', '\u{2019}'], "''"))
}

/// Runs a PowerShell script, handing each line it prints to `line` as it arrives.
fn script(ctx: &Ctx, text: &str, line: &(dyn Fn(&str) + Sync)) -> Result<()> {
    let full = format!("$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.Encoding]::UTF8\n{text}");
    let utf16: Vec<u8> = full.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = base64(&utf16);
    shell::capture(
        ctx,
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded],
        shell::Options { on_line: Some(line), ..Default::default() },
    )?;
    Ok(())
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Scanners Windows knows about, as (id, name).
pub fn scanners(ctx: &Ctx) -> Result<Vec<(String, String)>> {
    let found = Mutex::new(Vec::new());
    script(
        ctx,
        "$m = New-Object -ComObject WIA.DeviceManager
foreach ($d in $m.DeviceInfos) { if ($d.Type -eq 1) { \"SCANNER`t$($d.DeviceID)`t$($d.Properties.Item('Name').Value)\" } }",
        &|line| {
            if let ["SCANNER", id, name] = line.split('\t').collect::<Vec<_>>()[..] {
                if let Ok(mut found) = found.lock() {
                    found.push((id.to_string(), name.to_string()));
                }
            }
        },
    )
    .map_err(|e| if e.cancelled { e } else { err!("Couldn't look for scanners. Is the Windows Image Acquisition service running?") })?;
    Ok(found.into_inner().unwrap_or_default())
}

/// The script that scans into `dir`, printing each page's file as it lands.
fn scan_script(device: &str, source: &str, color: &str, dpi: i64, dir: &Path) -> String {
    let intent = match color {
        "gray" => 2,
        "bw" => 4,
        _ => 1,
    };
    format!(
        "try {{
$m = New-Object -ComObject WIA.DeviceManager
$info = $null
foreach ($d in $m.DeviceInfos) {{ if ($d.Type -eq 1 -and ({device} -eq '' -or $d.DeviceID -eq {device})) {{ $info = $d; break }} }}
if (-not $info) {{ 'ERROR`tnone'; exit 0 }}
$dev = $info.Connect()
function Find($props, $id) {{ foreach ($p in $props) {{ if ($p.PropertyID -eq $id) {{ return $p }} }} return $null }}
function Set-Value($props, $id, $value) {{ $p = Find $props $id; if ($p) {{ try {{ $p.Value = $value }} catch {{}} }} }}
$caps = Find $dev.Properties 3086
$hasFeeder = $caps -and ($caps.Value -band 1)
$want = {source}
$feeder = ($want -eq 'feeder') -or ($want -eq 'auto' -and $hasFeeder -and ((Find $dev.Properties 3087).Value -band 1))
if ($want -eq 'feeder' -and -not $hasFeeder) {{ 'ERROR`tnofeeder'; exit 0 }}
Set-Value $dev.Properties 3088 $(if ($feeder) {{ 1 }} else {{ 2 }})
$count = 0
while ($count -lt 200) {{
  $item = $dev.Items.Item(1)
  Set-Value $item.Properties 6146 {intent}
  Set-Value $item.Properties 6147 {dpi}
  Set-Value $item.Properties 6148 {dpi}
  Set-Value $item.Properties 6149 0
  Set-Value $item.Properties 6150 0
  $wide = Find $dev.Properties $(if ($feeder) {{ 3076 }} else {{ 3074 }})
  $tall = Find $dev.Properties $(if ($feeder) {{ 3077 }} else {{ 3075 }})
  if ($wide) {{ Set-Value $item.Properties 6151 ([int][math]::Floor($wide.Value * {dpi} / 1000)) }}
  if ($tall) {{ Set-Value $item.Properties 6152 ([int][math]::Floor($tall.Value * {dpi} / 1000)) }}
  try {{ $image = $item.Transfer('{{B96B3CAB-0728-11D3-9D7B-0000F81EF32E}}') }}
  catch {{ if ($feeder -and $count -gt 0 -and $_.Exception.HResult -eq -2145320957) {{ break }}; throw }}
  $count++
  $path = Join-Path {dir} \"scan-$count-$([guid]::NewGuid().ToString('N')).bmp\"
  $image.SaveFile($path)
  \"PAGE`t$path\"
  if (-not $feeder) {{ break }}
}}
}} catch {{ \"ERROR`t$($_.Exception.HResult)`t$($_.Exception.Message)\" }}",
        device = quoted(device),
        source = quoted(source),
        dir = quoted(&dir.to_string_lossy()),
    )
}

fn scanner_error(code: &str, message: &str) -> String {
    match code {
        "none" => "No scanner found. Connect one (or add it in Settings › Bluetooth & devices › Printers & scanners), or import photos of the pages instead.".into(),
        "nofeeder" => "This scanner has no document feeder. Choose the flatbed.".into(),
        "-2145320957" => "The document feeder is empty. Put the pages in and try again.".into(),
        "-2145320958" => "Paper is jammed in the scanner.".into(),
        "-2145320954" => "The scanner is busy. Wait for it to finish and try again.".into(),
        "-2145320955" => "The scanner is offline. Check that it's on and connected.".into(),
        "-2145320952" => "The scanner's cover is open.".into(),
        _ => format!("The scanner reported a problem: {}", message.trim()),
    }
}

fn scan(ctx: &Ctx, args: &Value) -> Result<Value> {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("");
    let source = match text("source") {
        "flatbed" => "flatbed",
        "feeder" => "feeder",
        _ => "auto",
    };
    let dpi = opt_i64(args, "dpi", 300).clamp(75, 1200);
    let cleanup = Cleanup::parse(text("enhance"));
    let dir = folder()?;
    let pages = Mutex::new(Vec::new());
    let problem: Mutex<Option<String>> = Mutex::new(None);
    let run = script(ctx, &scan_script(text("device"), source, text("color"), dpi, &dir), &|line| {
        let mut parts = line.splitn(3, '\t');
        match (parts.next(), parts.next()) {
            (Some("PAGE"), Some(path)) => match add(PathBuf::from(path), Some(dpi as f64), cleanup) {
                Ok(page) => {
                    ctx.emit("page", page.clone());
                    if let Ok(mut pages) = pages.lock() {
                        pages.push(page);
                    }
                }
                Err(e) => {
                    if let Ok(mut p) = problem.lock() {
                        *p = Some(e.message);
                    }
                }
            },
            (Some("ERROR"), Some(code)) => {
                if let Ok(mut p) = problem.lock() {
                    *p = Some(scanner_error(code, parts.next().unwrap_or("")));
                }
            }
            _ => {}
        }
    });
    run?;
    let pages = pages.into_inner().unwrap_or_default();
    match problem.into_inner().unwrap_or_default() {
        // Pages already scanned stay; the problem is reported only if there are none.
        Some(message) if pages.is_empty() => bail!("{message}"),
        message => Ok(json!({ "pages": pages, "message": message })),
    }
}

// MARK: Text recognition

/// The lines of text Windows can read in a picture.
pub fn recognize(picture: &Picture) -> Result<Vec<Line>> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    picture::start_winrt();
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| err!("Windows has no text recognition for your languages. Add one in Settings › Time & language › Language & region."))?;
    let limit = OcrEngine::MaxImageDimension().unwrap_or(2600).max(100) as usize;
    let step = picture.width.max(picture.height).div_ceil(limit).max(1);
    let (w, h) = (picture.width / step, picture.height / step);
    if w == 0 || h == 0 {
        return Ok(Vec::new());
    }
    let mut bgra = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let i = (y * step * picture.width + x * step) * 3;
            bgra.extend_from_slice(&[picture.rgb[i + 2], picture.rgb[i + 1], picture.rgb[i], 255]);
        }
    }
    let read = || -> windows::core::Result<Vec<Line>> {
        let writer = DataWriter::new()?;
        writer.WriteBytes(&bgra)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, w as i32, h as i32)?;
        let result = engine.RecognizeAsync(&bitmap)?.get()?;
        let mut lines = Vec::new();
        for line in result.Lines()? {
            let (mut left, mut top, mut right, mut bottom) = (f64::MAX, f64::MAX, 0.0f64, 0.0f64);
            for word in line.Words()? {
                let r = word.BoundingRect()?;
                left = left.min(r.X as f64);
                top = top.min(r.Y as f64);
                right = right.max((r.X + r.Width) as f64);
                bottom = bottom.max((r.Y + r.Height) as f64);
            }
            if right > left {
                let s = step as f64;
                lines.push(Line { text: line.Text()?.to_string(), x: left * s, y: top * s, width: (right - left) * s, height: (bottom - top) * s });
            }
        }
        Ok(lines)
    };
    read().map_err(|e| err!("Text recognition failed: {}", e.message()))
}

// MARK: Saving

fn today() -> String {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay)
}

/// Width, height and whether it's gray, from a JPEG's frame header.
fn jpeg_gray(data: &[u8]) -> bool {
    let mut i = 2;
    while i + 9 < data.len() && data[i] == 0xff {
        let marker = data[i + 1];
        if (0xc0..=0xc3).contains(&marker) {
            return data[i + 9] == 1;
        }
        i += 2 + u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
    }
    false
}

fn pdf_page(page: &Page, searchable: bool) -> Result<pdfwrite::Page> {
    let (w, h) = page.size;
    // A scan keeps its real size; a photo becomes a page 8.5 inches on its short side.
    let (width_pt, height_pt) = match page.dpi {
        Some(dpi) => (w as f64 / dpi * 72.0, h as f64 / dpi * 72.0),
        None => {
            let scale = 612.0 / w.min(h) as f64;
            (w as f64 * scale, h as f64 * scale)
        }
    };
    let text = if searchable { recognize(&Picture::load(&page.shown, LONGEST_SCAN)?)? } else { Vec::new() };
    let image = if page.cleanup == Cleanup::BlackAndWhite {
        let gray = Picture::load(&page.shown, LONGEST_SCAN)?.luma();
        let stride = w.div_ceil(8);
        let mut bits = vec![0u8; stride * h];
        for y in 0..h {
            for x in 0..w {
                if gray[y * w + x] > 127 {
                    bits[y * stride + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        Image::Bits(bits)
    } else {
        let data = std::fs::read(&page.shown)?;
        let gray = jpeg_gray(&data);
        Image::Jpeg { data, gray }
    };
    Ok(pdfwrite::Page { image, width_px: w, height_px: h, width_pt, height_pt, text })
}

fn save(ctx: &Ctx, args: &Value) -> Result<Value> {
    let ids: Vec<u64> = args.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    let searchable = opt_bool(args, "searchable");
    let pages: Vec<Page> = {
        let s = lock();
        ids.iter().filter_map(|id| s.pages.get(id).cloned()).collect()
    };
    if pages.is_empty() {
        bail!("Scan or import a page first.");
    }
    let mut written = Vec::with_capacity(pages.len());
    for (i, page) in pages.iter().enumerate() {
        ctx.check()?;
        written.push(pdf_page(page, searchable)?);
        ctx.progress((i + 1) as f64 / (pages.len() + 1) as f64);
    }
    let dir = args.get("folder").and_then(Value::as_str).filter(|f| !f.is_empty()).map(PathBuf::from).unwrap_or_else(|| paths::user_folder("Documents"));
    std::fs::create_dir_all(&dir)?;
    let data = pdfwrite::write(&written)?;
    let out = paths::named(&format!("Scan {}", today()), &dir, "pdf");
    std::fs::write(&out, data).map_err(|e| err!("Couldn't save the PDF: {e}"))?;
    Ok(json!({ "path": out.to_string_lossy(), "pages": written.len() }))
}

// MARK: Actions

fn corners(value: &Value) -> Option<Quad> {
    let points = value.as_array()?;
    if points.len() != 4 {
        return None;
    }
    let mut quad = [(0.0, 0.0); 4];
    for (slot, point) in quad.iter_mut().zip(points) {
        *slot = (point.get(0)?.as_f64()?, point.get(1)?.as_f64()?);
    }
    Some(quad)
}

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "devices" => {
            let list: Vec<Value> = scanners(ctx)?.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
            Ok(json!({ "scanners": list }))
        }
        "scan" => scan(ctx, args),
        "import" => {
            let files: Vec<PathBuf> = args.get("paths").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(PathBuf::from).collect()).unwrap_or_default();
            if files.is_empty() {
                bail!("Choose photos of your pages.");
            }
            let cleanup = Cleanup::parse(args.get("enhance").and_then(Value::as_str).unwrap_or(""));
            let mut pages = Vec::new();
            for (i, file) in files.iter().enumerate() {
                ctx.check()?;
                let page = add(file.clone(), None, cleanup)?;
                ctx.emit("page", page.clone());
                pages.push(page);
                ctx.progress((i + 1) as f64 / files.len() as f64);
            }
            Ok(json!({ "pages": pages }))
        }
        "adjust" => {
            let id = args.get("id").and_then(Value::as_u64).unwrap_or(0);
            let Some(mut page) = lock().pages.get(&id).cloned() else { bail!("That page isn't here any more.") };
            if let Some(value) = args.get("enhance").and_then(Value::as_str) {
                page.cleanup = Cleanup::parse(value);
            }
            match args.get("corners") {
                Some(Value::Null) => page.corners = None,
                Some(value) => page.corners = Some(corners(value).ok_or_else(|| err!("Those corners don't make a page."))?),
                None => {}
            }
            page.turns = (page.turns + opt_i64(args, "rotate", 0)).rem_euclid(4);
            render(id, &mut page)?;
            let value = describe(id, &page);
            lock().pages.insert(id, page);
            Ok(json!({ "page": value }))
        }
        "save" => save(ctx, args),
        "clear" => {
            let mut s = lock();
            s.pages.clear();
            if let Some(dir) = s.folder.take() {
                let _ = std::fs::remove_dir_all(dir);
            }
            Ok(json!({}))
        }
        other => bail!("Scan Document has no action called {other}."),
    }
}
