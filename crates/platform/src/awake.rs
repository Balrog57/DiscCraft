//! The computer stays awake while DiscCraft works by itself (M6.1064). Windows puts a computer to sleep after a time with
//! no key and no mouse, however busy its processor is: a build left running overnight stood still after half an hour.
//!
//! Windows: `SetThreadExecutionState` (kernel32) with `ES_CONTINUOUS` and `ES_SYSTEM_REQUIRED`, and for a film playing
//! `ES_DISPLAY_REQUIRED`, as the Windows API documentation describes them. The request is the calling thread's, and ends
//! with it: call it from one that stays. A lid closed or Sleep chosen by the user still puts the computer to sleep.
//!
//! Linux and macOS (M6.1065): the system's own program for it runs beside DiscCraft for as long, so that no foreign
//! function is called there. Linux: `systemd-inhibit` (or elogind's `elogind-inhibit`) holds logind's `sleep` and `idle`
//! locks around a `cat` that reads from a pipe of DiscCraft's: the pipe ends with DiscCraft, however that ends, and the
//! locks with it. macOS: `caffeinate -i` (and `-d` for a film playing), which `-w` ends with DiscCraft. Both as their
//! manual pages describe them. A system without the program (a Flatpak, a Linux without logind), and a user whom logind
//! does not let hold the locks (one who came over SSH), sleeps as its settings say; nothing is told of it.

/// What the computer stays awake for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Awake {
    /// Nothing: it may sleep as its settings say.
    #[default]
    No,
    /// A job (a build, a disc being written): the display may turn off.
    Working,
    /// A film playing: the display stays on too.
    Playing,
}

/// Asks the system to stay awake for `what` from now on, in place of what this thread (outside Windows: this program)
/// asked for before: whether it took the request (outside Windows: whether there was something to ask).
pub fn stay_awake(what: Awake) -> bool {
    imp::ask(what).is_some()
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use super::Awake;

    /// `ES_SYSTEM_REQUIRED`.
    pub(super) const SYSTEM: u32 = 0x0000_0001;
    /// `ES_DISPLAY_REQUIRED`.
    pub(super) const DISPLAY: u32 = 0x0000_0002;
    /// `ES_CONTINUOUS`: until the next call with it.
    pub(super) const CONTINUOUS: u32 = 0x8000_0000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }

    /// What the thread had asked for before; `None` when the system refused.
    pub(super) fn ask(what: Awake) -> Option<u32> {
        let flags = match what {
            Awake::No => CONTINUOUS,
            Awake::Working => CONTINUOUS | SYSTEM,
            Awake::Playing => CONTINUOUS | SYSTEM | DISPLAY,
        };
        // SAFETY: the function takes flags by value (documented ones here), and touches nothing of this program's.
        let before = unsafe { SetThreadExecutionState(flags) };
        (before != 0).then_some(before)
    }
}

#[cfg(unix)]
mod imp {
    use super::Awake;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Mutex, PoisonError};

    /// The program that keeps the computer awake, while one does.
    static HELD: Mutex<Option<Held>> = Mutex::new(None);

    /// A program running beside this one until it is dropped, or until this one ends.
    pub(super) struct Held(Child);

    impl Held {
        /// The first of `programs` (a name and its arguments) that is there, started.
        pub(super) fn start(programs: &[(&str, Vec<String>)]) -> Option<Self> {
            programs.iter().find_map(|(program, arguments)| {
                Command::new(program)
                    .args(arguments)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
                    .map(Self)
            })
        }

        #[cfg(test)]
        pub(super) fn process(&self) -> u32 {
            self.0.id()
        }
    }

    impl Drop for Held {
        fn drop(&mut self) {
            drop(self.0.stdin.take());
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    pub(super) fn ask(what: Awake) -> Option<()> {
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        // (The one before is let go after the new one began.)
        let before = held.take();
        *held = Held::start(&super::programs(
            what,
            cfg!(target_os = "macos"),
            std::process::id(),
        ));
        drop(before);
        (what == Awake::No || held.is_some()).then_some(())
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    pub(super) fn ask(_what: super::Awake) -> Option<()> {
        None
    }
}

/// The programs that keep a Mac, or a Linux computer, awake for `what` while they run, the first there is to be used,
/// each with its arguments; `process` is DiscCraft's own number.
#[cfg(any(unix, test))]
fn programs(what: Awake, mac: bool, process: u32) -> Vec<(&'static str, Vec<String>)> {
    let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
    match (what, mac) {
        (Awake::No, _) => Vec::new(),
        (_, true) => {
            let mut arguments: Vec<String> = words(&["-i"]);
            if what == Awake::Playing {
                arguments.push("-d".to_owned());
            }
            arguments.extend(["-w".to_owned(), process.to_string()]);
            vec![("/usr/bin/caffeinate", arguments)]
        }
        (_, false) => ["systemd-inhibit", "elogind-inhibit"]
            .map(|program| {
                let arguments = words(&[
                    "--what=sleep:idle",
                    "--who=DiscCraft",
                    "--why=Making a disc",
                    "--mode=block",
                    "cat",
                ]);
                (program, arguments)
            })
            .into(),
    }
}

#[cfg(test)]
mod program_tests {
    use super::{Awake, programs};

    /// M6.1065: a Mac and a Linux computer are asked through their own programs, with the arguments that end them with
    /// DiscCraft.
    #[test]
    fn each_system_is_asked_through_its_own_program() {
        assert!(programs(Awake::No, true, 7).is_empty());
        assert!(programs(Awake::No, false, 7).is_empty());
        let mac = |what| {
            programs(what, true, 7)
                .iter()
                .map(|(program, arguments)| format!("{program} {}", arguments.join(" ")))
                .collect::<Vec<_>>()
        };
        assert_eq!(mac(Awake::Working), ["/usr/bin/caffeinate -i -w 7"]);
        assert_eq!(mac(Awake::Playing), ["/usr/bin/caffeinate -i -d -w 7"]);
        let linux = programs(Awake::Working, false, 7);
        assert_eq!(linux.len(), 2);
        assert_eq!(linux[0].0, "systemd-inhibit");
        assert_eq!(linux[0].1.last().map(String::as_str), Some("cat"));
    }

    /// M6.1065: a program that keeps the computer awake runs until it is let go, and one that is not there is passed by.
    #[cfg(unix)]
    #[test]
    fn the_program_runs_until_it_is_let_go() {
        use super::imp::Held;
        let runs = |process: u32| {
            std::process::Command::new("sh")
                .args(["-c", &format!("kill -0 {process}")])
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };
        let none = ("disccraft-no-such-program", Vec::new());
        assert!(Held::start(std::slice::from_ref(&none)).is_none());
        let held = Held::start(&[none, ("cat", Vec::new())]).expect("cat");
        let process = held.process();
        assert!(runs(process));
        drop(held);
        assert!(!runs(process));
    }

    /// M6.1065: while DiscCraft works, logind lists its lock; not after. (Where this user may hold one: at the computer,
    /// with logind running.)
    #[cfg(target_os = "linux")]
    #[test]
    fn logind_lists_the_lock_while_disccraft_works() {
        let locks = || {
            let output = std::process::Command::new("systemd-inhibit")
                .args(["--list", "--no-pager"])
                .output()
                .ok()?;
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            let mine = std::process::Command::new("pgrep")
                .args(["-P", &std::process::id().to_string()])
                .output()
                .ok()?;
            let mine = String::from_utf8_lossy(&mine.stdout).into_owned();
            let held = mine
                .lines()
                .any(|process| text.split_whitespace().any(|word| word == process));
            output.status.success().then_some(held)
        };
        let may = std::process::Command::new("systemd-inhibit")
            .args(["--what=sleep:idle", "true"])
            .stdin(std::process::Stdio::null())
            .status();
        if !may.is_ok_and(|status| status.success()) || locks().is_none() {
            eprintln!("skipped: this user may not hold logind's locks here");
            return;
        }
        let until = |wanted: bool| {
            (0..100).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(50));
                locks() == Some(wanted)
            })
        };
        assert!(super::stay_awake(Awake::Working));
        assert!(until(true), "the lock is held");
        assert!(super::stay_awake(Awake::No));
        assert!(until(false), "the lock is let go");
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::{Awake, imp};

    /// M6.1064: each request takes the place of the thread's one before, as the system gives it back.
    #[test]
    fn the_system_is_asked_to_stay_awake_and_let_go_again() {
        let _ = imp::ask(Awake::No);
        assert_eq!(imp::ask(Awake::Working), Some(imp::CONTINUOUS));
        let working = imp::CONTINUOUS | imp::SYSTEM;
        assert_eq!(imp::ask(Awake::Playing), Some(working));
        assert_eq!(imp::ask(Awake::No), Some(working | imp::DISPLAY));
        assert_eq!(imp::ask(Awake::No), Some(imp::CONTINUOUS));
    }
}
