//! The Linux desktop asked to keep the display on, or not to sleep, over its session bus (M6.1092).
//!
//! The locks of logind (`awake.rs`) keep the computer from sleeping, but a desktop turns its display off by its own
//! clock. It is asked in two ways, the first one that answers is used:
//!
//! - `org.freedesktop.ScreenSaver`, `Inhibit(application, reason) -> cookie` and `UnInhibit(cookie)` (freedesktop.org,
//!   "Idle Inhibition Service Draft"): the display only.
//! - `org.freedesktop.portal.Inhibit`, `Inhibit(window, flags, options) -> request`, ended with the request's `Close` (the
//!   XDG Desktop Portal documentation; flags 4: suspend, 8: idle). A Flatpak reaches this one only, and has no
//!   `systemd-inhibit`.
//!
//! Both end with the connection too, however DiscCraft ends. A desktop with neither does as its settings say.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, Value};

/// How long the desktop may take to answer.
const PATIENCE: Duration = Duration::from_secs(5);
const WHO: &str = "DiscCraft";

const SCREEN_SAVER: &str = "org.freedesktop.ScreenSaver";
const SCREEN_SAVER_PATH: &str = "/org/freedesktop/ScreenSaver";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_INHIBIT: &str = "org.freedesktop.portal.Inhibit";
const PORTAL_REQUEST: &str = "org.freedesktop.portal.Request";

/// What the desktop is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wish {
    /// The display stays on (and the computer awake).
    Display,
    /// The computer does not sleep.
    NoSleep,
}

impl Wish {
    fn portal_flags(self) -> u32 {
        const SUSPEND: u32 = 4;
        const IDLE: u32 = 8;
        match self {
            Self::Display => SUSPEND | IDLE,
            Self::NoSleep => SUSPEND,
        }
    }

    fn why(self) -> &'static str {
        match self {
            Self::Display => "Playing a film",
            Self::NoSleep => "Making a disc",
        }
    }
}

/// The desktop's word, until it is dropped. A thread of its own waits for the desktop: nothing here does.
pub(crate) struct Asked {
    _until: Sender<()>,
}

/// Asks the desktop this program runs on.
pub(crate) fn ask(wish: Wish) -> Option<Asked> {
    ask_over(
        || {
            zbus::blocking::connection::Builder::session()?
                .method_timeout(PATIENCE)
                .build()
        },
        wish,
    )
}

fn ask_over(
    connect: impl FnOnce() -> zbus::Result<Connection> + Send + 'static,
    wish: Wish,
) -> Option<Asked> {
    let (until, ended) = channel();
    std::thread::Builder::new()
        .name("stay-awake".to_owned())
        .spawn(move || {
            if let Ok(bus) = connect() {
                hold(&bus, wish, &ended);
            }
        })
        .ok()
        .map(|_| Asked { _until: until })
}

/// Keeps the desktop's word until `ended` is.
fn hold(bus: &Connection, wish: Wish, ended: &Receiver<()>) {
    if wish == Wish::Display
        && let Ok(cookie) = screen_saver(bus, wish)
    {
        let _ = ended.recv();
        let _ = bus.call_method(
            Some(SCREEN_SAVER),
            SCREEN_SAVER_PATH,
            Some(SCREEN_SAVER),
            "UnInhibit",
            &cookie,
        );
    } else if let Ok(request) = portal(bus, wish) {
        let _ = ended.recv();
        let _ = bus.call_method(
            Some(PORTAL),
            request.as_ref(),
            Some(PORTAL_REQUEST),
            "Close",
            &(),
        );
    }
}

fn screen_saver(bus: &Connection, wish: Wish) -> zbus::Result<u32> {
    bus.call_method(
        Some(SCREEN_SAVER),
        SCREEN_SAVER_PATH,
        Some(SCREEN_SAVER),
        "Inhibit",
        &(WHO, wish.why()),
    )?
    .body()
    .deserialize()
}

fn portal(bus: &Connection, wish: Wish) -> zbus::Result<OwnedObjectPath> {
    let options = HashMap::from([("reason", Value::from(wish.why()))]);
    bus.call_method(
        Some(PORTAL),
        PORTAL_PATH,
        Some(PORTAL_INHIBIT),
        "Inhibit",
        &("", wish.portal_flags(), options),
    )?
    .body()
    .deserialize()
}

#[cfg(test)]
mod tests {
    use super::{
        Asked, PATIENCE, PORTAL, PORTAL_PATH, SCREEN_SAVER, SCREEN_SAVER_PATH, Wish, ask_over,
    };
    use std::collections::HashMap;
    use std::io::{BufRead as _, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex};
    use zbus::blocking::connection::Builder;
    use zbus::zvariant::{ObjectPath, OwnedValue};

    type Said = Arc<Mutex<Vec<String>>>;
    const REQUEST: &str = "/org/freedesktop/portal/desktop/request/1_1/disccraft";

    /// A bus of the test's own, with nobody on it; `None` where there is no `dbus-daemon`.
    struct Bus {
        daemon: Child,
        address: String,
        _dir: disccraft_test_support::TempDir,
    }

    impl Bus {
        fn start(name: &str) -> Option<Self> {
            let dir = disccraft_test_support::TempDir::new(name).ok()?;
            let configuration = dir.join("bus.conf");
            let listen = dir.display();
            std::fs::write(
                &configuration,
                format!(
                    r#"<busconfig><type>session</type><listen>unix:dir={listen}</listen><policy context="default">
                    <allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#
                ),
            )
            .ok()?;
            let mut daemon = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", configuration.display()))
                .args(["--nofork", "--print-address"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .ok()?;
            let mut address = String::new();
            let read = BufReader::new(daemon.stdout.take()?).read_line(&mut address);
            assert!(read.is_ok_and(|read| read > 0), "no address");
            Some(Self {
                daemon,
                address: address.trim().to_owned(),
                _dir: dir,
            })
        }

        fn connect(&self) -> Builder<'static> {
            Builder::address(self.address.as_str())
                .unwrap()
                .method_timeout(PATIENCE)
        }

        fn ask(&self, wish: Wish) -> Asked {
            let bus = self.connect();
            ask_over(move || bus.build(), wish).unwrap()
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    struct ScreenSaver(Said);

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl ScreenSaver {
        fn inhibit(&self, who: &str, why: &str) -> u32 {
            self.0.lock().unwrap().push(format!("{who}: {why}"));
            7
        }

        fn un_inhibit(&self, cookie: u32) {
            self.0.lock().unwrap().push(format!("let go of {cookie}"));
        }
    }

    struct Portal(Said);

    #[zbus::interface(name = "org.freedesktop.portal.Inhibit")]
    impl Portal {
        fn inhibit(
            &self,
            window: &str,
            flags: u32,
            options: HashMap<String, OwnedValue>,
        ) -> ObjectPath<'static> {
            assert_eq!(window, "");
            assert!(options.contains_key("reason"));
            self.0.lock().unwrap().push(format!("flags {flags}"));
            ObjectPath::from_static_str(REQUEST).unwrap()
        }
    }

    struct Request(Said);

    #[zbus::interface(name = "org.freedesktop.portal.Request")]
    impl Request {
        fn close(&self) {
            self.0.lock().unwrap().push("closed".to_owned());
        }
    }

    /// Waits until the desktop was told `wanted`.
    fn until(said: &Said, wanted: &[&str]) {
        for _ in 0..500 {
            if *said.lock().unwrap() == wanted {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("{:?} instead of {wanted:?}", said.lock().unwrap());
    }

    /// M6.1092: a film playing asks the desktop's screen saver, for as long as it plays.
    #[test]
    fn the_screen_saver_waits_while_a_film_plays() {
        let Some(bus) = Bus::start("bus-saver") else {
            eprintln!("skipped: no dbus-daemon");
            return;
        };
        let said = Said::default();
        let _desktop = bus
            .connect()
            .name(SCREEN_SAVER)
            .and_then(|builder| builder.serve_at(SCREEN_SAVER_PATH, ScreenSaver(said.clone())))
            .and_then(Builder::build)
            .unwrap();
        let asked = bus.ask(Wish::Display);
        until(&said, &["DiscCraft: Playing a film"]);
        drop(asked);
        until(&said, &["DiscCraft: Playing a film", "let go of 7"]);
    }

    /// M6.1092: where there is no screen saver to ask (in a Flatpak), the portal is; and a build there asks it not to
    /// sleep.
    #[test]
    fn the_portal_is_asked_where_nothing_else_is() {
        let Some(bus) = Bus::start("bus-portal") else {
            eprintln!("skipped: no dbus-daemon");
            return;
        };
        let said = Said::default();
        let _desktop = bus
            .connect()
            .name(PORTAL)
            .and_then(|builder| builder.serve_at(PORTAL_PATH, Portal(said.clone())))
            .and_then(|builder| builder.serve_at(REQUEST, Request(said.clone())))
            .and_then(Builder::build)
            .unwrap();
        for (wish, flags) in [(Wish::Display, "flags 12"), (Wish::NoSleep, "flags 4")] {
            said.lock().unwrap().clear();
            let asked = bus.ask(wish);
            until(&said, &[flags]);
            drop(asked);
            until(&said, &[flags, "closed"]);
        }
    }
}
