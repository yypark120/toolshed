//! Download Video with yt-dlp. Port of `DownloadVideoTool` in `FFmpegTools.swift`.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;
use toolshed_kit::{bail, ffmpeg, json, opt_bool, opt_path, opt_str, paths, pkg, shell, Ctx, Result, ToolError, Value};

/// yt-dlp starts FFmpeg to join video and sound. Putting both in one job means Cancel stops both.
mod job {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::*;

    pub struct Job(Option<HANDLE>);

    impl Job {
        pub fn new(child: &std::process::Child) -> Job {
            // SAFETY: plain Win32 calls on a handle owned here and the child's own handle.
            unsafe {
                let Ok(job) = CreateJobObjectW(None, windows::core::PCWSTR::null()) else { return Job(None) };
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let _ = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &limits as *const _ as *const _,
                    std::mem::size_of_val(&limits) as u32,
                );
                let _ = AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()));
                Job(Some(job))
            }
        }

        pub fn kill(&self) {
            if let Some(job) = self.0 {
                // SAFETY: the handle is open until drop.
                unsafe {
                    let _ = TerminateJobObject(job, 1);
                }
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            if let Some(job) = self.0.take() {
                // SAFETY: closing our own handle once.
                unsafe {
                    let _ = CloseHandle(job);
                }
            }
        }
    }
}

/// The yt-dlp arguments for a Format choice: "best", "1080p", "720p" or "audio".
pub fn format_args(format: &str) -> Vec<&'static str> {
    match format {
        "1080p" => vec!["-f", "bv*[height<=1080][ext=mp4]+ba[ext=m4a]/bv*[height<=1080]+ba/b[height<=1080]", "--merge-output-format", "mp4"],
        "720p" => vec!["-f", "bv*[height<=720][ext=mp4]+ba[ext=m4a]/bv*[height<=720]+ba/b[height<=720]", "--merge-output-format", "mp4"],
        "audio" => vec!["-x", "--audio-format", "mp3", "--audio-quality", "0"],
        _ => vec!["-f", "bv*[ext=mp4]+ba[ext=m4a]/bv*+ba/b", "--merge-output-format", "mp4"],
    }
}

#[derive(Default)]
struct State {
    /// Files finished, in order.
    done: Vec<PathBuf>,
    /// The names (without extension) yt-dlp said it was going to write.
    started: Vec<String>,
    /// Separate streams being fetched for the current item (video, then sound).
    streams: usize,
    stream: usize,
    last_fraction: f64,
    errors: Vec<String>,
}

fn number(s: &str) -> Option<f64> {
    s.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

fn read_line(ctx: &Ctx, state: &Mutex<State>, line: &str) {
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(rest) = line.strip_prefix("TSPROG|") {
        let f: Vec<&str> = rest.split('|').collect();
        if f.len() < 6 {
            return;
        }
        let Some((got, total)) = number(f[0]).zip(number(f[1])).filter(|(_, t)| *t > 0.0) else { return };
        let fraction = (got / total).clamp(0.0, 1.0);
        // A new stream starts again from nothing.
        if fraction + 0.5 < state.last_fraction {
            state.stream += 1;
        }
        state.last_fraction = fraction;
        let streams = state.streams.max(1);
        // The picture is nearly all of a video download; sound is the small remainder.
        let of_item = match (streams, state.stream) {
            (1, _) => fraction,
            (_, 0) => fraction * 0.9,
            _ => 0.9 + fraction * 0.09,
        };
        let items = number(f[3]).unwrap_or(1.0).max(1.0);
        let item = number(f[2]).unwrap_or(1.0).clamp(1.0, items);
        ctx.progress((item - 1.0 + of_item) / items);
        ctx.emit(
            "download-progress",
            json!({ "fraction": of_item, "item": item as u64, "items": items as u64, "speed": f[4].trim(), "eta": f[5].trim() }),
        );
    } else if let Some(rest) = line.strip_prefix("TSNAME|") {
        if let Some((formats, name)) = rest.split_once('|') {
            state.streams = formats.split('+').count();
            state.stream = 0;
            state.last_fraction = 0.0;
            if let Some(stem) = Path::new(name).file_stem() {
                state.started.push(stem.to_string_lossy().into_owned());
            }
            ctx.emit("download-item", json!({ "name": Path::new(name).file_name().map(|n| n.to_string_lossy()) }));
        }
    } else if let Some(path) = line.strip_prefix("TSDONE|") {
        state.done.push(PathBuf::from(path.trim_end()));
    } else if line.starts_with("ERROR:") {
        state.errors.push(line.to_string());
    }
}

fn names_in(folder: &Path) -> HashSet<String> {
    std::fs::read_dir(folder)
        .map(|e| e.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default()
}

/// Removes what an unfinished download left: new files named after an item that never finished.
fn remove_partials(folder: &Path, before: &HashSet<String>, state: &State) {
    let finished: HashSet<String> = state.done.iter().map(|p| paths::name(p)).collect();
    for name in names_in(folder) {
        if before.contains(&name) || finished.contains(&name) {
            continue;
        }
        if state.started.iter().any(|stem| name.starts_with(&format!("{stem}."))) {
            let _ = std::fs::remove_file(folder.join(name));
        }
    }
}

pub struct Download<'a> {
    pub url: &'a str,
    /// "best", "1080p", "720p" or "audio".
    pub format: &'a str,
    pub playlist: bool,
    pub folder: &'a Path,
}

pub struct Downloaded {
    pub files: Vec<PathBuf>,
    /// The ones that weren't in the folder before, so undo leaves older ones alone.
    pub new_files: Vec<PathBuf>,
}

pub fn download(ctx: &Ctx, request: &Download) -> Result<Downloaded> {
    let url = request.url.trim();
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        bail!("Paste a link that starts with http:// or https://.");
    }
    let Some(ytdlp) = pkg::find("yt-dlp") else {
        bail!("yt-dlp isn't installed: {}", pkg::install_command("yt-dlp"));
    };
    std::fs::create_dir_all(request.folder)?;
    // "%" starts a field in yt-dlp's output template, so ones in folder names are doubled.
    let template = format!("{}\\%(title).150B [%(id)s].%(ext)s", request.folder.to_string_lossy().trim_end_matches('\\').replace('%', "%%"));
    let mut args: Vec<String> = [
        "--ignore-config", "--encoding", "utf-8", "--newline", "--progress", "--progress-template",
        "download:TSPROG|%(progress.downloaded_bytes)s|%(progress.total_bytes,progress.total_bytes_estimate)s|%(info.playlist_index)s|%(info.n_entries)s|%(progress._speed_str)s|%(progress._eta_str)s",
        "--print", "before_dl:TSNAME|%(format_id)s|%(filename)s", "--print", "after_move:TSDONE|%(filepath)s", "-o",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(template);
    args.push(if request.playlist { "--yes-playlist" } else { "--no-playlist" }.into());
    if let Some(ff) = ffmpeg::path() {
        args.push("--ffmpeg-location".into());
        args.push(ff.to_string_lossy().into_owned());
    }
    // YouTube needs a JavaScript runtime; yt-dlp uses Deno. Does nothing until the kit knows "deno".
    if let Some(deno) = pkg::find("deno") {
        args.push("--js-runtimes".into());
        args.push(format!("deno:{}", deno.display()));
    }
    args.extend(format_args(request.format).iter().map(|s| s.to_string()));
    args.push("--".into());
    args.push(url.into());

    let before = names_in(request.folder);
    ctx.check()?;
    // yt-dlp unpacks itself into the temp folder and only tidies up if it gets to exit, so each run
    // gets a folder of its own.
    let unpack = paths::temp_dir()?;
    let mut child = shell::command(&ytdlp)
        .args(&args)
        .env("TMP", &unpack)
        .env("TEMP", &unpack)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| ToolError::msg(format!("Couldn't start yt-dlp: {e}")))?;
    let job = job::Job::new(&child);
    let state = Mutex::new(State::default());
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (status, cancelled) = std::thread::scope(|scope| {
        let read = |pipe: Option<Box<dyn Read + Send>>| {
            let Some(pipe) = pipe else { return };
            let mut reader = BufReader::new(pipe);
            let mut buf = Vec::new();
            while matches!(reader.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
                read_line(ctx, &state, String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']));
                buf.clear();
            }
        };
        scope.spawn(move || read(stdout.map(|p| Box::new(p) as Box<dyn Read + Send>)));
        scope.spawn(move || read(stderr.map(|p| Box::new(p) as Box<dyn Read + Send>)));
        loop {
            match child.try_wait() {
                Ok(Some(status)) => break (status.success(), false),
                Ok(None) if ctx.is_cancelled() => {
                    job.kill();
                    let _ = child.kill();
                    let _ = child.wait();
                    break (false, true);
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(40)),
                Err(_) => break (false, false),
            }
        }
    });
    drop(job);
    // Windows may take a moment to let go of a killed program's files.
    for _ in 0..20 {
        if std::fs::remove_dir_all(&unpack).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let state = state.into_inner().unwrap_or_else(|e| e.into_inner());
    if cancelled || !status {
        remove_partials(request.folder, &before, &state);
    }
    if cancelled {
        return Err(ToolError::cancelled());
    }
    let mut files: Vec<PathBuf> = Vec::new();
    for path in state.done.iter().filter(|p| p.is_file()) {
        if !files.contains(path) {
            files.push(path.clone());
        }
    }
    // A playlist with one bad item still delivers the rest.
    if files.is_empty() {
        if let Some(last) = state.errors.last() {
            bail!("{last}");
        }
        bail!("Nothing was downloaded.");
    }
    let new_files = files.iter().filter(|p| !before.contains(&paths::name(p))).cloned().collect();
    Ok(Downloaded { files, new_files })
}

fn strings(list: &[PathBuf]) -> Vec<String> {
    list.iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let default_folder = || paths::user_folder("Downloads");
    match action {
        "status" => Ok(json!({
            "ytdlp": pkg::is_installed("yt-dlp"),
            "ffmpeg": ffmpeg::path().is_some(),
            "install": pkg::install_command("yt-dlp"),
            "update": "winget upgrade --id yt-dlp.yt-dlp -e",
            "folder": default_folder().to_string_lossy(),
        })),
        "download" => {
            let folder = opt_path(args, "folder").unwrap_or_else(default_folder);
            let got = download(
                ctx,
                &Download { url: opt_str(args, "url"), format: opt_str(args, "format"), playlist: opt_bool(args, "playlist"), folder: &folder },
            )?;
            Ok(json!({ "files": strings(&got.files), "newFiles": strings(&got.new_files) }))
        }
        _ => bail!("Download Video can't do “{action}”."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_spans_streams_and_playlist_items() {
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let ctx = Ctx::new(move |f| log.lock().unwrap().push(f), |_, _| {}, Default::default(), Vec::new());
        let state = Mutex::new(State::default());
        for line in [
            "TSNAME|137+140|C:\\d\\A clip [x].mp4",
            "TSPROG|50|100|1|2| 1MiB/s|00:01",
            "TSPROG|100|100|1|2| 1MiB/s|00:00",
            "TSPROG|10|100|1|2| 1MiB/s|00:00",
            "TSPROG|NA|NA|1|2|x|y",
            "TSDONE|C:\\d\\A clip [x].mp4",
            "ERROR: nope",
        ] {
            read_line(&ctx, &state, line);
        }
        let seen = seen.lock().unwrap().clone();
        let want = [0.225, 0.45, 0.4545];
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(seen.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{seen:?}");
        let state = state.into_inner().unwrap();
        assert_eq!(state.started, vec!["A clip [x]".to_string()]);
        assert_eq!(state.errors, vec!["ERROR: nope".to_string()]);
    }

    #[test]
    fn only_new_unfinished_files_are_removed() {
        let dir = paths::temp_dir().unwrap();
        for n in ["keep [a].mp4", "keep [a].f1.part", "new [b].f137.mp4", "new [b].mp4.part", "other.crdownload", "done [c].mp4"] {
            std::fs::write(dir.join(n), "x").unwrap();
        }
        let before: HashSet<String> = ["keep [a].mp4", "keep [a].f1.part"].iter().map(|s| s.to_string()).collect();
        let state = State { started: vec!["keep [a]".into(), "new [b]".into(), "done [c]".into()], done: vec![dir.join("done [c].mp4")], ..Default::default() };
        remove_partials(&dir, &before, &state);
        let mut left: Vec<String> = names_in(&dir).into_iter().collect();
        left.sort();
        assert_eq!(left, ["done [c].mp4", "keep [a].f1.part", "keep [a].mp4", "other.crdownload"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
