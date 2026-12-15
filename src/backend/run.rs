//! Running package manager commands safely: a timeout, cancelling work
//! the user no longer wants (e.g. a search for an old query), and turning
//! failures into short messages the app can show.
//!
//! Cancellation and error collection are per thread: a worker thread runs
//! its backend calls inside [`within`], and every command started from
//! there is killed when its [`Job`] is cancelled.

use std::cell::RefCell;
#[cfg(windows)]
use std::ffi::c_void;
use std::ffi::OsStr;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Longest a single command may run (AUR / network lookups included).
const TIMEOUT: Duration = Duration::from_secs(90);

/// stderr lines that only mean "nothing found", not a failure.
const NOT_ERRORS: &[&str] = &[
    "no matching",
    "no matches",
    "no packages found",
    "nothing found",
    "all snaps up to date",
    // `snap find c++`: the store rejects some characters.
    "bad query",
    "there are no updates",
    // Owner queries for a file no package owns (pacman, dpkg, apk).
    "no package owns",
    "no path found matching pattern",
    "could not find owner package",
];

/// What [`kill_tree`] needs to stop a command and everything it started.
/// On Unix: the command's process group id (each command gets its own
/// group, whose id is the command's pid).
#[cfg(unix)]
type Group = u32;
/// On Windows: the command's pid, and the job object every process it
/// starts belongs to (0 when there is none).
#[cfg(windows)]
type Group = (u32, usize);

#[cfg(unix)]
extern "C" {
    /// libc `kill(2)`; a negative pid signals the whole process group.
    fn kill(pid: i32, sig: i32) -> i32;
}
#[cfg(unix)]
const SIGKILL: i32 = 9;

#[cfg(unix)]
fn group_of(child: &Child) -> Group {
    child.id()
}

/// Kill a command and everything it started (no-op if it is already gone).
#[cfg(unix)]
fn kill_tree(pgid: Group) {
    if let Ok(pid) = i32::try_from(pgid) {
        // SAFETY: plain syscall with integer arguments; pid > 0 so -pid
        // targets exactly the group we created for this command.
        unsafe {
            kill(-pid, SIGKILL);
        }
    }
}

#[cfg(unix)]
fn release(_: Group) {}

#[cfg(windows)]
extern "system" {
    fn CreateJobObjectW(attrs: *const c_void, name: *const u16) -> *mut c_void;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

/// Put the command in a job object of its own. Every process it starts
/// joins the job too, also when its parent is already gone (which
/// `taskkill /T` can't find), so a kill reaches all of them.
/// shortcut: a process the command starts in the microseconds before it
/// joins the job is left out; spawn it suspended (CreateProcessW) if that shows up.
#[cfg(windows)]
fn group_of(child: &Child) -> Group {
    use std::os::windows::io::AsRawHandle;
    // SAFETY: plain Win32 calls; the child's handle is valid while `child` lives.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return (child.id(), 0);
        }
        if AssignProcessToJobObject(job, child.as_raw_handle()) == 0 {
            CloseHandle(job);
            return (child.id(), 0);
        }
        (child.id(), job as usize)
    }
}

/// Kill a command and everything it started (no-op if it is already gone).
/// Without a job object, `taskkill /T` walks the tree (`npm.cmd` runs node
/// under cmd.exe, choco runs installers).
#[cfg(windows)]
fn kill_tree((pid, job): Group) {
    if job != 0 {
        // SAFETY: the handle stays open until `release`, which runs only
        // after the command is no longer tracked.
        unsafe { TerminateJobObject(job as *mut c_void, 1) };
        return;
    }
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(windows)]
fn release((_, job): Group) {
    if job != 0 {
        // SAFETY: closed once, after the command stopped being tracked.
        unsafe { CloseHandle(job as *mut c_void) };
    }
}

/// Set when the app quits: nothing new starts and running commands stop.
static SHUTDOWN: AtomicBool = AtomicBool::new(false);
/// The commands currently running.
static RUNNING: Mutex<Vec<Group>> = Mutex::new(Vec::new());

/// Stop every command still running (called when the app quits), so no
/// package manager is left running in the background.
pub fn shutdown() {
    SHUTDOWN.store(true, Ordering::SeqCst);
    // Killed under the lock: a command's thread releases its group only
    // after untracking it, so none of these is released yet.
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).drain(..).for_each(kill_tree);
}

fn track(group: Group, add: bool) {
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if add {
        running.push(group);
    } else {
        running.retain(|&g| g != group);
    }
}

/// A unit of background work that becomes cancelled as soon as the shared
/// counter moves past the value it was created with.
#[derive(Clone)]
pub struct Job {
    current: Arc<AtomicU64>,
    gen: u64,
}

impl Job {
    pub fn new(current: &Arc<AtomicU64>) -> Self {
        Job { current: current.clone(), gen: current.load(Ordering::SeqCst) }
    }

    fn cancelled(&self) -> bool {
        self.current.load(Ordering::SeqCst) != self.gen
    }
}

#[derive(Default)]
struct Ctx {
    job: Option<Job>,
    errors: Vec<String>,
}

thread_local! {
    static CTX: RefCell<Ctx> = RefCell::new(Ctx::default());
}

/// Run `f` as part of `job` and return its result together with the
/// errors reported by the commands it ran. A panic in `f` (a bug, e.g. on
/// output we didn't expect) becomes an error and an empty result, so the
/// app keeps going and nothing waits forever for the answer.
pub fn within<T: Default>(job: Option<Job>, f: impl FnOnce() -> T) -> (T, Vec<String>) {
    CTX.with(|c| *c.borrow_mut() = Ctx { job, errors: Vec::new() });
    let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|e| {
        let msg =
            e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned());
        report(format!("internal error: {}", msg.unwrap_or_default()));
        T::default()
    });
    let errors = CTX.with(|c| std::mem::take(&mut *c.borrow_mut()).errors);
    (value, errors)
}

fn cancelled() -> bool {
    SHUTDOWN.load(Ordering::SeqCst) || CTX.with(|c| c.borrow().job.as_ref().is_some_and(Job::cancelled))
}

/// Report a failure to the surrounding [`within`] call.
pub(crate) fn report(msg: String) {
    CTX.with(|c| {
        let errors = &mut c.borrow_mut().errors;
        if !errors.contains(&msg) {
            errors.push(msg);
        }
    });
}

fn read_all(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    })
}

/// Kill the command and anything it started.
fn kill_group(child: &mut Child, group: Group) {
    kill_tree(group);
    let _ = child.kill();
    let _ = child.wait();
}

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

/// Run a command quietly and return its stdout (terminal controls stripped,
/// see [`super::strip_controls`]).
/// Never blocks longer than [`TIMEOUT`]; failures are reported to the
/// surrounding [`within`] call instead of being returned.
pub(crate) fn output<I, S>(cmd: &str, args: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    if cancelled() {
        return String::new();
    }
    let mut command = Command::new(super::program(cmd));
    command.args(args).env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    command.process_group(0);
    // CREATE_NO_WINDOW: a hidden console of its own, so tools like npm
    // can't retitle (or otherwise change) the console the app draws in.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let spawned = command.spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            report(format!("{cmd}: {e}"));
            return String::new();
        }
    };
    let group = group_of(&child);
    track(group, true);
    let out = read_all(child.stdout.take());
    let err = read_all(child.stderr.take());

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {}
            Err(_) => break None,
        }
        if cancelled() || start.elapsed() > TIMEOUT {
            kill_group(&mut child, group);
            break None;
        }
        thread::sleep(Duration::from_millis(10));
    };
    track(group, false);
    release(group);

    let stdout = super::strip_controls(&String::from_utf8_lossy(&out.join().unwrap_or_default()), true);
    let stderr = super::strip_controls(&String::from_utf8_lossy(&err.join().unwrap_or_default()), true);
    match status {
        None if cancelled() => {}
        None => report(format!("{cmd} took too long and was stopped")),
        // Many tools exit non-zero for "no results"; only treat it as an
        // error when nothing came out and stderr says something real.
        Some(s) if !s.success() && stdout.trim().is_empty() => {
            let mut lines = stderr.lines().map(str::trim).filter(|l| !l.is_empty());
            let line = match lines.next() {
                // A Python traceback (pipx, pip) names the error on its last line.
                Some(first) if first.starts_with("Traceback (most recent call last)") => {
                    lines.next_back().or(Some(first))
                }
                first => first,
            };
            if let Some(line) = line {
                let lower = line.to_lowercase();
                if !NOT_ERRORS.iter().any(|n| lower.contains(n)) {
                    report(format!("{cmd}: {}", shorten(line, 100)));
                }
            }
        }
        _ => {}
    }
    stdout
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn captures_stdout() {
        let (out, errors) = within(None, || output("sh", ["-c", "echo hello"]));
        assert_eq!(out.trim(), "hello");
        assert!(errors.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn reports_real_failures() {
        let (_, errors) = within(None, || output("sh", ["-c", "echo 'error: database locked' >&2; exit 1"]));
        assert_eq!(errors, vec!["sh: error: database locked".to_string()]);
    }

    #[cfg(unix)]
    #[test]
    fn reports_the_error_of_a_python_traceback() {
        let script = "printf 'Traceback (most recent call last):\\n  File \"x.py\"\\nPermissionError: denied\\n' >&2; exit 1";
        let (_, errors) = within(None, || output("sh", ["-c", script]));
        assert_eq!(errors, vec!["sh: PermissionError: denied".to_string()]);
    }

    #[cfg(unix)]
    #[test]
    fn ignores_no_results_and_nonzero_with_output() {
        let (_, errors) = within(None, || output("sh", ["-c", "echo 'No matching snaps' >&2; exit 1"]));
        assert!(errors.is_empty());
        let (out, errors) = within(None, || output("sh", ["-c", "echo result; exit 100"]));
        assert_eq!(out.trim(), "result");
        assert!(errors.is_empty());
    }

    #[test]
    fn a_panic_becomes_an_error() {
        let (out, errors) = within(None, || -> Vec<String> { panic!("bad row") });
        assert!(out.is_empty());
        assert_eq!(errors, vec!["internal error: bad row".to_string()]);
        let (_, errors) = within(None, || -> String { panic!("{} not found", "vim") });
        assert_eq!(errors, vec!["internal error: vim not found".to_string()]);
    }

    #[test]
    fn missing_command_is_reported() {
        let (out, errors) = within(None, || output("no-such-command-zzqqxx", ["x"]));
        assert!(out.is_empty());
        assert_eq!(errors.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_job_kills_the_command_quickly() {
        let counter = Arc::new(AtomicU64::new(0));
        let job = Job::new(&counter);
        let c = counter.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            c.fetch_add(1, Ordering::SeqCst);
        });
        let start = Instant::now();
        let (_, errors) = within(Some(job), || output("sh", ["-c", "sleep 30"]));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(errors.is_empty(), "cancelling is not an error");
    }

    #[cfg(windows)]
    #[test]
    fn windows_captures_stdout_and_reports_failures() {
        let (out, errors) = within(None, || output("cmd", ["/C", "echo hello"]));
        assert_eq!(out.trim(), "hello");
        assert!(errors.is_empty());
        let (_, errors) = within(None, || output("cmd", ["/C", "echo error: locked 1>&2 & exit /b 1"]));
        assert_eq!(errors, vec!["cmd: error: locked".to_string()]);
    }

    #[cfg(windows)]
    #[test]
    fn windows_cancelled_job_kills_the_command_quickly() {
        let counter = Arc::new(AtomicU64::new(0));
        let job = Job::new(&counter);
        let c = counter.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            c.fetch_add(1, Ordering::SeqCst);
        });
        let start = Instant::now();
        // cmd starts ping as a child: the whole tree must go, or the pipe stays open.
        let (_, errors) = within(Some(job), || output("cmd", ["/C", "ping -n 30 127.0.0.1"]));
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(errors.is_empty(), "cancelling is not an error");
    }

    #[cfg(windows)]
    #[test]
    fn windows_cancel_kills_an_orphaned_grandchild() {
        // The middle cmd starts a ping and exits at once, so the ping has no
        // living parent: `taskkill /T` can't find it, and it holds our pipes.
        let counter = Arc::new(AtomicU64::new(0));
        let job = Job::new(&counter);
        let c = counter.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(1500));
            c.fetch_add(1, Ordering::SeqCst);
        });
        let start = Instant::now();
        let line = "start /b cmd /C start /b ping -n 30 127.0.0.1 & ping -n 30 127.0.0.1";
        let (_, errors) = within(Some(job), || output("cmd", ["/C", line]));
        assert!(start.elapsed() < Duration::from_secs(10), "took {:?}", start.elapsed());
        assert!(errors.is_empty(), "cancelling is not an error");
    }

    #[cfg(windows)]
    #[test]
    fn windows_runs_cmd_shims_with_quoted_args() {
        // npm and pipx are .cmd files that pass on %*; a search query must reach
        // them as one quoted argument, never as cmd.exe syntax.
        let dir = std::env::temp_dir().join(format!("run-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shim = dir.join("shim.cmd");
        std::fs::write(&shim, "@echo off\r\necho %*\r\n").unwrap();
        let shim = shim.to_string_lossy().into_owned();
        let (out, errors) = within(None, || output(&shim, ["a b&echo injected"]));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(out.trim(), "\"a b&echo injected\"");
    }
}
