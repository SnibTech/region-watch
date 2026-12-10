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
