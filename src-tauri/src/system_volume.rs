//! Follows the computer's own volume, for the bass and treble that «Sonido de Android» adds at a
//! low volume. A phone has only one volume and Android reads that one; here the music is turned
//! down in two places, Aura's slider and the system's, and the ear hears the sum of both.
//!
//! Always the default output, which is where Aura plays. An output that cannot say its volume
//! leaves things as they were: Aura's slider alone.

use std::sync::Arc;
use std::time::Duration;

use crate::state::AppState;

/// The bass moves this much at a time, so a jump of the system's volume does not click.
const STEP_DB: f64 = 1.0;
const STEP_EVERY: Duration = Duration::from_millis(40);
#[cfg(not(target_os = "linux"))]
const POLL: Duration = Duration::from_secs(1);

pub fn spawn(state: Arc<AppState>) {
    let spawned = std::thread::Builder::new().name("system-volume".into()).spawn(move || {
        let mut reader = os::Reader::new();
        loop {
            if let Some(db) = reader.read() {
                follow(&state, db.clamp(-60.0, 0.0));
            }
            reader.wait();
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "system volume thread spawn failed");
    }
}

fn follow(state: &AppState, target: f64) {
    for (i, db) in steps(state.player.system_volume(), target).enumerate() {
        if i > 0 {
            std::thread::sleep(STEP_EVERY);
        }
        state.player.set_system_volume(db);
    }
}

/// From one volume to the other, the last one exact.
fn steps(from: f64, to: f64) -> impl Iterator<Item = f64> {
    let n = ((to - from).abs() / STEP_DB).ceil() as usize;
    (1..=n).map(move |i| if i == n { to } else { from + (to - from) * i as f64 / n as f64 })
}

#[cfg(windows)]
mod os {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    pub struct Reader(Option<IMMDeviceEnumerator>);

    impl Reader {
        pub fn new() -> Self {
            let outputs = unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            };
            if let Err(e) = &outputs {
                tracing::warn!(error = %e, "system volume unavailable");
            }
            Self(outputs.ok())
        }

        /// Asks for the default output every time: it changes when headphones are plugged in.
        pub fn read(&mut self) -> Option<f64> {
            let outputs = self.0.as_ref()?;
            unsafe {
                let output = outputs.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
                let volume: IAudioEndpointVolume = output.Activate(CLSCTX_ALL, None).ok()?;
                volume.GetMasterVolumeLevel().ok().map(f64::from)
            }
        }

        pub fn wait(&mut self) {
            std::thread::sleep(super::POLL);
        }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::ffi::c_void;

    #[repr(C)]
    struct Address {
        selector: u32,
        scope: u32,
        element: u32,
    }

    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        fn AudioObjectGetPropertyData(
            object: u32,
            address: *const Address,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }

    const SYSTEM: u32 = 1;
    const DEFAULT_OUTPUT: u32 = u32::from_be_bytes(*b"dOut");
    const VOLUME_DB: u32 = u32::from_be_bytes(*b"vold");
    const GLOBAL: u32 = u32::from_be_bytes(*b"glob");
    const OUTPUT: u32 = u32::from_be_bytes(*b"outp");

    /// A property of four bytes, which both of the ones read here are.
    fn property(object: u32, selector: u32, scope: u32, element: u32) -> Option<[u8; 4]> {
        let address = Address { selector, scope, element };
        let mut data = [0u8; 4];
        let mut size = data.len() as u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                std::ptr::null(),
                &mut size,
                data.as_mut_ptr().cast(),
            )
        };
        (status == 0 && size == 4).then_some(data)
    }

    pub struct Reader;

    impl Reader {
        pub fn new() -> Self {
            Self
        }

        pub fn read(&mut self) -> Option<f64> {
            let output = u32::from_ne_bytes(property(SYSTEM, DEFAULT_OUTPUT, GLOBAL, 0)?);
            // Element 0 is the whole output; one without it has a volume per channel.
            [0, 1]
                .into_iter()
                .find_map(|channel| property(output, VOLUME_DB, OUTPUT, channel))
                .map(|db| f64::from(f32::from_ne_bytes(db)))
                .filter(|db| !db.is_nan())
        }

        pub fn wait(&mut self) {
            std::thread::sleep(super::POLL);
        }
    }
}

/// `pactl` talks to PulseAudio and to PipeWire alike. It says when something changes, so nothing
/// is asked over and over.
#[cfg(target_os = "linux")]
mod os {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    use std::process::{ChildStdout, Command, Stdio};
    use std::time::Duration;

    /// How long until `pactl` is tried again after it was missing or lost its server.
    const RETRY: Duration = Duration::from_secs(30);

    pub struct Reader(Option<BufReader<ChildStdout>>);

    fn pactl(args: &[&str]) -> Command {
        let mut cmd = Command::new("pactl");
        cmd.args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null());
        crate::lastfm::unappimage(&mut cmd);
        cmd
    }

    fn subscribe() -> Option<BufReader<ChildStdout>> {
        let mut cmd = pactl(&["subscribe"]);
        cmd.stdout(Stdio::piped());
        // It listens for as long as Aura runs, and not after, however Aura ends.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let mut child = cmd.spawn().ok()?;
        let out = child.stdout.take()?;
        std::thread::spawn(move || child.wait());
        Some(BufReader::new(out))
    }

    impl Reader {
        pub fn new() -> Self {
            Self(subscribe())
        }

        pub fn read(&mut self) -> Option<f64> {
            let out = pactl(&["get-sink-volume", "@DEFAULT_SINK@"]).output().ok()?;
            super::pactl_db(&String::from_utf8_lossy(&out.stdout))
        }

        /// Until an output or the choice of output changes. The songs' own streams say a lot more
        /// than that, and none of it matters here.
        pub fn wait(&mut self) {
            let mut line = String::new();
            while let Some(events) = &mut self.0 {
                line.clear();
                match events.read_line(&mut line) {
                    Ok(n) if n > 0 => {
                        if line.contains(" on sink #") || line.contains(" on server") {
                            return;
                        }
                    }
                    _ => self.0 = None,
                }
            }
            std::thread::sleep(RETRY);
            self.0 = subscribe();
        }
    }
}

/// `Volume: front-left: 32768 /  50% / -18.06 dB, …`, or `-inf dB` with the volume at zero.
#[cfg(any(target_os = "linux", test))]
fn pactl_db(text: &str) -> Option<f64> {
    let before = text.split(" dB").next().filter(|b| b.len() < text.len())?;
    before.rsplit(' ').next()?.parse().ok().filter(|db: &f64| !db.is_nan())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_pactl_says() {
        let half = "Volume: front-left: 32768 /  50% / -18.06 dB,   front-right: 32768 /  50% / -18.06 dB\n        balance 0.00\n";
        assert_eq!(pactl_db(half), Some(-18.06));
        assert_eq!(pactl_db("Volume: mono: 0 /   0% / -inf dB\n"), Some(f64::NEG_INFINITY));
        assert_eq!(pactl_db("Volume: mono: 65536 / 100% / 0.00 dB\n"), Some(0.0));
        assert_eq!(pactl_db(""), None);
    }

    #[test]
    fn the_volume_gets_there_in_small_steps() {
        let down: Vec<f64> = steps(0.0, -10.5).collect();
        assert_eq!(down.last(), Some(&-10.5));
        assert!(std::iter::once(&0.0).chain(&down).zip(&down).all(|(a, b)| a - b <= STEP_DB));
        assert_eq!(steps(-3.0, -3.0).count(), 0);
    }
}
