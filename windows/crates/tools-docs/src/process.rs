//! Running a program that starts programs of its own (LibreOffice, Edge): a job object holds the
//! whole family, so cancelling leaves none of them behind.

use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

/// Closing this ends every process in it.
struct Job(HANDLE);

// A job handle may be used and closed from any thread.
unsafe impl Send for Job {}

impl Job {
    fn new() -> std::io::Result<Job> {
        unsafe {
            let job = Job(CreateJobObjectW(None, None)?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const core::ffi::c_void,
                std::mem::size_of_val(&limits) as u32,
            )?;
            Ok(job)
        }
    }
}

impl Job {
    /// Ends every process and waits (a few seconds at most) until they have let go of their files.
    fn end(&self) {
        unsafe {
            let _ = TerminateJobObject(self.0, 1);
            for _ in 0..200 {
                let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
                let size = std::mem::size_of_val(&info) as u32;
                let asked = QueryInformationJobObject(Some(self.0), JobObjectBasicAccountingInformation, &mut info as *mut _ as *mut core::ffi::c_void, size, None);
                if asked.is_err() || info.ActiveProcesses == 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// A running program and its children. Dropping it ends them all.
pub struct Tree {
    job: Option<Job>,
    child: Child,
    errors: Option<JoinHandle<String>>,
}

impl Tree {
    /// Starts `command` with no input and its error output collected.
    pub fn spawn(command: &mut Command) -> std::io::Result<Tree> {
        let job = Job::new()?;
        let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
        unsafe {
            // If this fails the program still runs; only its children might outlive a cancel.
            let _ = AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle()));
        }
        let errors = child.stderr.take().map(|mut stream| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = stream.read_to_end(&mut bytes);
                String::from_utf8_lossy(&bytes).into_owned()
            })
        });
        Ok(Tree { job: Some(job), child, errors })
    }

    /// `Some(success)` once the program has exited.
    pub fn finished(&mut self) -> Option<bool> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.success()),
            Ok(None) => None,
            Err(_) => Some(false),
        }
    }

    /// The last lines of what it printed as errors. Ends the program if it is still running.
    pub fn error_tail(mut self) -> String {
        self.stop();
        let text = self.errors.take().and_then(|t| t.join().ok()).unwrap_or_default();
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        lines[lines.len().saturating_sub(4)..].join("\n")
    }

    fn stop(&mut self) {
        if let Some(job) = self.job.take() {
            job.end();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.stop();
    }
}
