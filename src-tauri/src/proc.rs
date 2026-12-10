//! Runs another program and always comes back: with what it printed last, and whether it
//! ended by itself or had to be stopped.
//!
//! A program can start others that live on after it and keep its output open (a batch file
//! run by `cmd /c`, a script with `something &`). Two things follow. When the time is up, the
//! program is stopped together with everything it started, not alone. And what it printed is
//! read with a deadline of its own, so a leftover that holds the output open is never waited for.
//! A program that ends in time is left alone with whatever it started: "open this app" is a
//! fair thing to ask of a command.

use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Held as _;

/// How much of each of the two outputs is kept when only its end is wanted.
pub const KEPT: usize = 8192;
/// After the program is gone, how long its output may still take to arrive.
const READ_GRACE: Duration = Duration::from_secs(2);

pub struct Ended {
    /// None when it took too long and was stopped.
    pub status: Option<ExitStatus>,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
}

/// Starts `cmd` without a window and without input, and waits at most `limit` for it.
/// Of each output the last `keep` bytes are kept: `KEPT` for a program whose output is only
/// shown, more for one whose whole answer is read.
pub fn run(mut cmd: Command, limit: Duration, keep: usize) -> std::io::Result<Ended> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0); // a group of its own, so the whole group can be stopped
    }
    let mut child = cmd.spawn()?;
    let tree = Tree::of(&child);
    let out = tail(child.stdout.take(), keep);
    let err = tail(child.stderr.take(), keep);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() > limit => break None,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                tree.stop(&mut child);
                return Err(e);
            }
        }
    };
    if status.is_none() {
        tree.stop(&mut child);
    }
    let until = Instant::now() + READ_GRACE;
    Ok(Ended { status, out: out.take(until), err: err.take(until) })
}

/// The end of one output, filled by a thread of its own while the program runs.
struct Tail {
    kept: Arc<Mutex<Vec<u8>>>,
    done: Receiver<()>,
}

fn tail(pipe: Option<impl Read + Send + 'static>, keep: usize) -> Tail {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let (tell, done) = channel();
    if let Some(mut pipe) = pipe {
        let kept = kept.clone();
        // Reading while it runs: a long answer fills the pipe and the program would wait forever.
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(n @ 1..) = pipe.read(&mut chunk) {
                let mut kept = kept.held();
                kept.extend_from_slice(&chunk[..n]);
                if kept.len() > keep {
                    let extra = kept.len() - keep;
                    kept.drain(..extra);
                }
            }
            let _ = tell.send(());
        });
    }
    Tail { kept, done }
}

impl Tail {
    /// What has been read by `until` at the latest. Whoever still holds the output open is not waited for.
    fn take(self, until: Instant) -> Vec<u8> {
        let _ = self.done.recv_timeout(until.saturating_duration_since(Instant::now()));
        std::mem::take(&mut *self.kept.held())
    }
}

/// The program and everything it starts. On Windows that is a job object the program is put
/// in right after it started; elsewhere its process group.
struct Tree {
    #[cfg(windows)]
    job: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(unix)]
    group: i32,
}

impl Tree {
    #[cfg(windows)]
    fn of(child: &Child) -> Tree {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
        // SAFETY: plain calls with a handle that lives as long as `child`; a job that could not
        // be made or joined is a null handle and `stop` then only stops the program itself.
        unsafe {
            let mut job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if !job.is_null() && AssignProcessToJobObject(job, child.as_raw_handle() as _) == 0 {
                windows_sys::Win32::Foundation::CloseHandle(job);
                job = std::ptr::null_mut();
            }
            Tree { job }
        }
    }

    #[cfg(unix)]
    fn of(child: &Child) -> Tree {
        Tree { group: child.id() as i32 }
    }

    #[cfg(not(any(windows, unix)))]
    fn of(_: &Child) -> Tree {
        Tree {}
    }

    fn stop(&self, child: &mut Child) {
        #[cfg(windows)]
        if !self.job.is_null() {
            // SAFETY: the handle is ours and open until `drop`.
            unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(self.job, 1) };
        }
        #[cfg(unix)]
        // SAFETY: a signal to the group this program was started as the leader of.
        unsafe {
            libc::killpg(self.group, libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(windows)]
impl Drop for Tree {
    fn drop(&mut self) {
        if !self.job.is_null() {
            // SAFETY: closing our own handle once. The job has no "stop all when closed" limit,
            // so what a program that ended in time left running keeps running.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.job) };
        }
    }
}

/// A program that runs for as long as this app wants it and never longer than this app
/// lives: when the app ends, however it ends (closed, crashed, killed, the power cut), the
/// system or a small watcher ends the program too.
///
/// The program may be a script that starts the real one (the `tailscale` of the Mac app
/// is a two-line shell script), so it is always the program and everything it started
/// that is ended, never the one process alone.
///
/// Windows: a job object that kills what is in it when its last handle closes, and this
/// app holds the only one. Unix: the program gets a process group of its own, and a
/// one-line shell, also in a group of its own, waits for this app to be gone and then
/// kills that group, within a second. Linux, in addition and at once: the kernel sends
/// the program a kill when the thread that started it is gone, so it is started on a
/// thread that lives as long as the app.
pub struct Tied {
    child: Child,
    said: Arc<Mutex<Vec<u8>>>,
    #[cfg(windows)]
    job: usize,
    #[cfg(unix)]
    watcher: Option<Child>,
}

impl Tied {
    /// Starts `cmd` without a window and without input, tied to this app. When it cannot
    /// be tied it is not left running.
    pub fn spawn(mut cmd: Command) -> std::io::Result<Tied> {
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            cmd.process_group(0);
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt as _;
            let app = std::process::id() as i32;
            // SAFETY: only async-signal-safe calls between fork and exec. The second check
            // closes the gap in which the app could have ended before the first took hold.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::getppid() != app {
                        libc::_exit(1);
                    }
                    Ok(())
                });
            }
        }
        let mut child = start(cmd)?;
        #[cfg(windows)]
        let job = match kill_with_me(&child) {
            Ok(job) => job,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        #[cfg(unix)]
        let watcher = {
            use std::os::unix::process::CommandExt as _;
            let mut sh = Command::new("/bin/sh");
            // a group of its own: what ends this app's group (Ctrl+C in a terminal) must not end the watcher with it
            sh.arg("-c").arg(r#"while kill -0 "$0" 2>/dev/null; do sleep 1; done; kill -9 "-$1" 2>/dev/null"#).arg(std::process::id().to_string()).arg(child.id().to_string());
            sh.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
            match sh.spawn() {
                Ok(watcher) => Some(watcher),
                Err(e) => {
                    kill_group(&child);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(e);
                }
            }
        };
        // what it prints is read as it comes, so it never waits on a full pipe; the end is kept
        let said = Arc::new(Mutex::new(Vec::new()));
        let pipes: [Option<Box<dyn Read + Send>>; 2] = [child.stdout.take().map(|p| Box::new(p) as _), child.stderr.take().map(|p| Box::new(p) as _)];
        for mut pipe in pipes.into_iter().flatten() {
            let said = said.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 2048];
                while let Ok(n @ 1..) = pipe.read(&mut buf) {
                    let mut said = said.held();
                    said.extend_from_slice(&buf[..n]);
                    let extra = said.len().saturating_sub(KEPT);
                    said.drain(..extra);
                }
            });
        }
        Ok(Tied {
            child,
            said,
            #[cfg(windows)]
            job,
            #[cfg(unix)]
            watcher,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// When the program has ended by itself: what it printed last. None while it runs.
    pub fn ended(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(None) => None,
            _ => {
                std::thread::sleep(Duration::from_millis(100)); // its last words are on their way
                Some(String::from_utf8_lossy(&self.said.held()).trim().to_string())
            }
        }
    }

    /// Ends the program and everything it started, now, and waits until it is gone.
    pub fn stop(&mut self) {
        #[cfg(windows)]
        // SAFETY: the handle is ours and open until `drop`.
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.job as _, 1);
        }
        #[cfg(unix)]
        kill_group(&self.child);
        let _ = self.child.kill();
        let _ = self.child.wait();
        #[cfg(unix)]
        if let Some(mut watcher) = self.watcher.take() {
            let _ = watcher.kill();
            let _ = watcher.wait();
        }
    }
}

impl Drop for Tied {
    fn drop(&mut self) {
        self.stop();
        #[cfg(windows)]
        // SAFETY: closing our own handle, once.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.job as _);
        }
    }
}

/// Ends the group the program was started as the leader of. Asked before the program is
/// waited for, so the group's number is still its own.
#[cfg(unix)]
fn kill_group(child: &Child) {
    // SAFETY: a signal to a group this app made.
    unsafe {
        libc::killpg(child.id() as i32, libc::SIGKILL);
    }
}

/// Starts the program. On Linux on a thread of its own that never ends: the kernel ties
/// the program to the thread that started it, not to the whole app.
fn start(#[cfg_attr(target_os = "linux", allow(unused_mut))] mut cmd: Command) -> std::io::Result<Child> {
    #[cfg(target_os = "linux")]
    {
        type Ask = (Command, std::sync::mpsc::Sender<std::io::Result<Child>>);
        static STARTER: std::sync::OnceLock<Mutex<std::sync::mpsc::Sender<Ask>>> = std::sync::OnceLock::new();
        let starter = STARTER.get_or_init(|| {
            let (tx, rx) = channel::<Ask>();
            std::thread::spawn(move || {
                for (mut cmd, answer) in rx {
                    let _ = answer.send(cmd.spawn());
                }
            });
            Mutex::new(tx)
        });
        let (tx, rx) = channel();
        starter.held().send((cmd, tx)).map_err(|_| std::io::Error::other("the starting thread is gone"))?;
        return rx.recv().map_err(|_| std::io::Error::other("the starting thread is gone"))?;
    }
    #[cfg(not(target_os = "linux"))]
    cmd.spawn()
}

/// Puts the program in a job of its own that the system ends when this app's handle to it
/// closes, which it also does when the app is killed. Gives the handle back.
#[cfg(windows)]
fn kill_with_me(child: &Child) -> std::io::Result<usize> {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE};
    // SAFETY: plain calls with our own handles; the limits are a plain struct of numbers.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as _, std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
        if set == 0 || AssignProcessToJobObject(job, child.as_raw_handle() as _) == 0 {
            let why = std::io::Error::last_os_error();
            windows_sys::Win32::Foundation::CloseHandle(job);
            return Err(why);
        }
        Ok(job as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not a test of its own: the program that outlives its parent in the tests below. It keeps
    /// the output it was given open, and leaves a file behind if it is allowed to finish.
    #[test]
    #[ignore]
    fn lives_on_and_leaves_a_file() {
        if let Some(file) = std::env::var_os("REGION_WATCH_TEST_MARK") {
            std::thread::sleep(Duration::from_secs(6));
            std::fs::write(file, b"still here").unwrap();
        }
    }

    /// A command whose program starts the one above and then, with `wait`, sits there itself.
    fn parent(mark: &std::path::Path, wait: bool) -> Command {
        let me = std::env::current_exe().unwrap();
        let child = format!("\"{}\" --ignored --exact proc::tests::lives_on_and_leaves_a_file", me.display());
        let mut cmd;
        #[cfg(windows)]
        {
            // a batch file, as a user would name one: cmd.exe runs it and is the one that gets stopped
            let bat = mark.with_extension("bat");
            let rest = if wait { format!("{child}\r\n") } else { format!("start \"\" /b {child}\r\n") };
            std::fs::write(&bat, format!("@echo off\r\necho started\r\n{rest}")).unwrap();
            cmd = Command::new("cmd.exe");
            cmd.arg("/c").arg(bat);
        }
        #[cfg(not(windows))]
        {
            cmd = Command::new("/bin/sh");
            cmd.arg("-c").arg(if wait { format!("echo started; {child} & wait") } else { format!("echo started; {child} &") });
        }
        cmd.env("REGION_WATCH_TEST_MARK", mark);
        cmd
    }

    fn mark(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("region-watch-proc-{name}-{}.txt", crate::store::now_ms()))
    }

    /// Something that runs for minutes and does nothing.
    fn idle() -> Command {
        #[cfg(windows)]
        {
            let mut cmd = Command::new("ping.exe");
            cmd.args(["-n", "300", "127.0.0.1"]);
            cmd
        }
        #[cfg(not(windows))]
        {
            // a script that starts the real program and waits for it, as the `tailscale` of the
            // Mac app does; the real one says who it is in the file, when one is named
            let mut cmd = Command::new("/bin/sh");
            cmd.arg("-c").arg(r#"sleep 300 & [ -n "$REGION_WATCH_TEST_INNER" ] && echo $! > "$REGION_WATCH_TEST_INNER"; wait"#);
            cmd
        }
    }

    /// The program the script started, once it has said who it is.
    #[cfg(unix)]
    fn inner(file: &std::path::Path) -> u32 {
        (0..50).find_map(|_| { std::thread::sleep(Duration::from_millis(100)); std::fs::read_to_string(file).ok().and_then(|s| s.trim().parse().ok()) }).expect("the script started its program")
    }

    fn runs(pid: u32) -> bool {
        #[cfg(windows)]
        {
            let list = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]).output().unwrap();
            String::from_utf8_lossy(&list.stdout).contains(&format!("\"{pid}\""))
        }
        #[cfg(not(windows))]
        // SAFETY: signal 0 asks only whether the process is there.
        unsafe {
            libc::kill(pid as i32, 0) == 0
        }
    }

    /// Not a test of its own: an app that starts a tied program, says which, and then sits
    /// there until it is killed.
    #[test]
    #[ignore]
    fn holds_a_tied_program() {
        if let Some(file) = std::env::var_os("REGION_WATCH_TEST_TIED") {
            let mut cmd = idle();
            if let Some(inner) = std::env::var_os("REGION_WATCH_TEST_TIED_INNER") {
                cmd.env("REGION_WATCH_TEST_INNER", inner);
            }
            let tied = Tied::spawn(cmd).unwrap();
            std::fs::write(file, tied.id().to_string()).unwrap();
            std::thread::sleep(Duration::from_secs(120));
        }
    }

    #[test]
    fn a_tied_program_ends_when_it_is_stopped_and_when_the_app_is_killed() {
        // stopped by the app
        let mut tied = Tied::spawn(idle()).unwrap();
        let pid = tied.id();
        assert!(runs(pid) && tied.ended().is_none());
        tied.stop();
        assert!(!runs(pid));
        // a script's own program goes with the script
        #[cfg(unix)]
        {
            let file = mark("inner");
            let mut cmd = idle();
            cmd.env("REGION_WATCH_TEST_INNER", &file);
            let mut tied = Tied::spawn(cmd).unwrap();
            let real = inner(&file);
            assert!(runs(real));
            tied.stop();
            let gone = (0..20).any(|_| { std::thread::sleep(Duration::from_millis(50)); !runs(real) });
            assert!(gone, "the program a script started outlived the stop");
            let _ = std::fs::remove_file(file);
        }
        // dropped
        let tied = Tied::spawn(idle()).unwrap();
        let pid = tied.id();
        drop(tied);
        assert!(!runs(pid));
        // one that ends by itself says so, with its last words
        let mut quick = Tied::spawn({
            #[cfg(windows)]
            let cmd = { let mut c = Command::new("cmd.exe"); c.args(["/c", "echo gone already"]); c };
            #[cfg(not(windows))]
            let cmd = { let mut c = Command::new("/bin/sh"); c.args(["-c", "echo gone already"]); c };
            cmd
        })
        .unwrap();
        let said = (0..50).find_map(|_| { std::thread::sleep(Duration::from_millis(100)); quick.ended() });
        assert_eq!(said.as_deref(), Some("gone already"));
        // the app is killed, with no chance to tidy up: the program goes with it
        let file = mark("tied");
        let inner_file = mark("tied-inner");
        let mut app = Command::new(std::env::current_exe().unwrap()).args(["--ignored", "--exact", "proc::tests::holds_a_tied_program"]).env("REGION_WATCH_TEST_TIED", &file).env("REGION_WATCH_TEST_TIED_INNER", &inner_file).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let pid = (0..100).find_map(|_| { std::thread::sleep(Duration::from_millis(100)); std::fs::read_to_string(&file).ok().and_then(|s| s.parse::<u32>().ok()) }).expect("the app started its program");
        assert!(runs(pid));
        #[cfg(unix)]
        let real = inner(&inner_file);
        app.kill().unwrap();
        app.wait().unwrap();
        let gone = (0..50).any(|_| { std::thread::sleep(Duration::from_millis(100)); !runs(pid) });
        assert!(gone, "the program outlived the app that was killed");
        #[cfg(unix)]
        {
            let gone = (0..30).any(|_| { std::thread::sleep(Duration::from_millis(100)); !runs(real) });
            assert!(gone, "the program a script started outlived the app that was killed");
        }
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(inner_file);
    }

    #[test]
    fn a_program_that_takes_too_long_is_stopped_with_everything_it_started() {
        let mark = mark("stop");
        let started = Instant::now();
        let ended = run(parent(&mark, true), Duration::from_secs(1), KEPT).unwrap();
        assert!(ended.status.is_none(), "it was not stopped");
        assert!(started.elapsed() < Duration::from_secs(5), "waited {:?} for what the program left behind", started.elapsed());
        assert!(String::from_utf8_lossy(&ended.out).contains("started"));
        std::thread::sleep(Duration::from_secs(8).saturating_sub(started.elapsed()));
        assert!(!mark.exists(), "what the program started lived on after the stop");
        let _ = std::fs::remove_file(mark.with_extension("bat"));
    }

    #[test]
    fn a_program_that_ends_is_not_kept_waiting_by_what_it_left_running() {
        let mark = mark("leave");
        let started = Instant::now();
        let ended = run(parent(&mark, false), Duration::from_secs(30), KEPT).unwrap();
        assert!(ended.status.is_some_and(|s| s.success()));
        assert!(started.elapsed() < Duration::from_secs(5), "waited {:?} for what the program left behind", started.elapsed());
        assert!(String::from_utf8_lossy(&ended.out).contains("started"));
        // and it was left alone: it finishes by itself
        std::thread::sleep(Duration::from_secs(9).saturating_sub(started.elapsed()));
        assert!(mark.exists(), "what the program left running was stopped");
        let _ = std::fs::remove_file(&mark);
        let _ = std::fs::remove_file(mark.with_extension("bat"));
    }

    /// `sort` reads all of its input before it prints: with no input to wait for, it ends at once.
    #[test]
    fn a_program_gets_no_input_and_does_not_wait_for_any() {
        let began = Instant::now();
        let ended = run(Command::new("sort"), Duration::from_secs(20), KEPT).unwrap();
        assert!(ended.status.is_some_and(|s| s.success()), "it ended by itself");
        assert!(began.elapsed() < Duration::from_secs(5) && ended.out.is_empty());
    }

    #[test]
    fn only_the_end_of_a_long_output_is_kept() {
        let long: Vec<u8> = vec![b'a'; KEPT * 3 + 5].into_iter().chain(*b"the end").collect();
        let got = tail(Some(std::io::Cursor::new(long.clone())), KEPT).take(Instant::now() + Duration::from_secs(5));
        assert_eq!(got.len(), KEPT);
        assert!(got.ends_with(b"the end"));
        // an answer that is read as a whole (Tailscale's status is far longer than `KEPT`) is kept whole
        let whole = tail(Some(std::io::Cursor::new(long.clone())), 4 << 20).take(Instant::now() + Duration::from_secs(5));
        assert_eq!(whole, long);
    }
}
