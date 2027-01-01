//! Running command-line programs directly (no shell, so no quoting problems), without a console
//! window flashing up, and stopping them when the user cancels.

use crate::{Ctx, Result, ToolError};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub status: i32,
}

impl Output {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

#[derive(Default)]
pub struct Options<'a> {
    pub dir: Option<&'a Path>,
    /// Return the output even when the program exits with an error.
    pub allow_failure: bool,
    /// Called with each line of stdout as it arrives.
    pub on_line: Option<&'a (dyn Fn(&str) + Sync)>,
    /// Called with each line of stderr as it arrives (yt-dlp and FFmpeg report there).
    pub on_err_line: Option<&'a (dyn Fn(&str) + Sync)>,
    pub env: Vec<(&'a str, &'a str)>,
}

/// A `Command` that doesn't open a console window.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Runs a program and returns its stdout. Fails with the last lines of stderr if it exits non-zero.
pub fn run(ctx: &Ctx, program: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> Result<Vec<u8>> {
    Ok(capture(ctx, program, args, Options::default())?.stdout)
}

/// Like [`run`], returning text.
pub fn run_text(ctx: &Ctx, program: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> Result<String> {
    Ok(capture(ctx, program, args, Options::default())?.text())
}

/// Runs a program to the end, collecting stdout and stderr. Cancelling `ctx` kills it.
pub fn capture(ctx: &Ctx, program: impl AsRef<std::ffi::OsStr>, args: &[&str], options: Options) -> Result<Output> {
    ctx.check()?;
    let name = Path::new(program.as_ref()).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut cmd = command(program.as_ref());
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(dir) = options.dir {
        cmd.current_dir(dir);
    }
    for (k, v) in &options.env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().map_err(|e| ToolError::msg(format!("Couldn't start {name}: {e}")))?;
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let on_line = options.on_line;
    let on_err_line = options.on_err_line;

    let (out, err, status, cancelled) = std::thread::scope(|scope| {
        // Drain stderr concurrently so a chatty program can't fill the pipe and stall.
        let err_thread = scope.spawn(move || {
            let mut text = String::new();
            match on_err_line {
                Some(f) => {
                    // FFmpeg and yt-dlp redraw a status line with carriage returns.
                    let mut reader = BufReader::new(stderr);
                    let mut buf = Vec::new();
                    loop {
                        buf.clear();
                        match read_until_any(&mut reader, &mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                let line = String::from_utf8_lossy(&buf);
                                let line = line.trim_end_matches(['\r', '\n']);
                                f(line);
                                text.push_str(line);
                                text.push('\n');
                            }
                        }
                    }
                }
                None => {
                    let mut bytes = Vec::new();
                    let _ = stderr.read_to_end(&mut bytes);
                    text = String::from_utf8_lossy(&bytes).into_owned();
                }
            }
            text
        });
        let out_thread = scope.spawn(move || {
            let mut data = Vec::new();
            match on_line {
                Some(f) => {
                    let mut reader = BufReader::new(stdout);
                    let mut buf = Vec::new();
                    loop {
                        buf.clear();
                        match reader.read_until(b'\n', &mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                data.extend_from_slice(&buf);
                                f(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']));
                            }
                        }
                    }
                }
                None => {
                    let _ = stdout.read_to_end(&mut data);
                }
            }
            data
        });

        let mut cancelled = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.code().unwrap_or(-1),
                Ok(None) => {
                    if ctx.is_cancelled() {
                        cancelled = true;
                        let _ = child.kill();
                        let _ = child.wait();
                        break -1;
                    }
                    std::thread::sleep(Duration::from_millis(40));
                }
                Err(_) => break -1,
            }
        };
        (out_thread.join().unwrap_or_default(), err_thread.join().unwrap_or_default(), status, cancelled)
    });

    if cancelled {
        return Err(ToolError::cancelled());
    }
    if status != 0 && !options.allow_failure {
        let lines: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
        let tail = lines[lines.len().saturating_sub(4)..].join("\n");
        return Err(ToolError::msg(if tail.is_empty() { format!("{name} failed.") } else { tail }));
    }
    Ok(Output { stdout: out, stderr: err, status })
}

/// Reads up to and including the next `\n` or `\r`.
fn read_until_any(reader: &mut impl BufRead, buf: &mut Vec<u8>) -> std::io::Result<usize> {
    let mut read = 0;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(read);
        }
        match available.iter().position(|b| *b == b'\n' || *b == b'\r') {
            Some(i) => {
                buf.extend_from_slice(&available[..=i]);
                reader.consume(i + 1);
                return Ok(read + i + 1);
            }
            None => {
                let n = available.len();
                buf.extend_from_slice(available);
                reader.consume(n);
                read += n;
            }
        }
    }
}

/// Runs a PowerShell script (Windows PowerShell 5.1, always present) and returns its output.
/// For the few things with no direct API. The script is passed encoded, so it needs no quoting.
pub fn powershell(ctx: &Ctx, script: &str) -> Result<String> {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let encoded = base64(&utf16);
    let out = capture(
        ctx,
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded],
        Options::default(),
    )?;
    Ok(out.text())
}

/// Runs a program with administrator rights. Windows shows its own UAC prompt. Waits for it to
/// finish; the program's output isn't available.
pub fn run_as_admin(ctx: &Ctx, program: &str, args: &[&str]) -> Result<()> {
    // Start-Process joins the list with spaces and adds no quotes of its own.
    let quoted: Vec<String> = args.iter().map(|a| format!("'{}'", command_line_arg(a).replace('\'', "''"))).collect();
    let arg_list = if quoted.is_empty() { String::new() } else { format!(" -ArgumentList {}", quoted.join(",")) };
    let script = format!(
        "$p = Start-Process -FilePath '{}'{arg_list} -Verb RunAs -Wait -PassThru -WindowStyle Hidden; exit $p.ExitCode",
        program.replace('\'', "''")
    );
    powershell(ctx, &script).map(|_| ()).map_err(|e| {
        if e.cancelled {
            e
        } else {
            ToolError::msg("That needs administrator rights, and the request was declined or failed.")
        }
    })
}

/// One argument as it has to appear on a Windows command line for the program to read it back
/// whole: in quotes when it has a space, with any quote inside escaped. One that already comes
/// in quotes is left as it is.
fn command_line_arg(arg: &str) -> String {
    let wrapped = arg.len() >= 2 && arg.starts_with('"') && arg.ends_with('"');
    if wrapped || (!arg.is_empty() && !arg.contains([' ', '\t', '"'])) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            backslashes += 1;
            continue;
        }
        // Backslashes only need doubling in front of a quote.
        out.push_str(&"\\".repeat(if c == '"' { backslashes * 2 + 1 } else { backslashes }));
        backslashes = 0;
        out.push(c);
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

pub fn base64(bytes: &[u8]) -> String {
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

#[cfg(test)]
mod tests {
    use super::command_line_arg;

    #[test]
    fn arguments_with_spaces_are_quoted() {
        assert_eq!(command_line_arg("plain"), "plain");
        assert_eq!(command_line_arg(r"C:\Program Files\x"), r#""C:\Program Files\x""#);
        assert_eq!(command_line_arg(r"C:\My Folder\"), r#""C:\My Folder\\""#);
        assert_eq!(command_line_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(command_line_arg(r#""already quoted""#), r#""already quoted""#);
        assert_eq!(command_line_arg(""), r#""""#);
    }
}
