//! Cross-OS single-instance process guard (`D-08`).
//!
//! Guarantees only ONE Jarvis process runs at a time on Windows and Linux so two
//! instances can never simultaneously capture the microphone, show duplicate
//! floating HUD orbs, or talk over each other in a speaker-to-mic feedback loop.
//!
//! Implementation:
//! - Binds a loopback-only TCP listener on `127.0.0.1:47893` (blocking accept -> 0% idle CPU).
//! - A second launch connects, sends `"JARVIS_SHOW\n"`, receives `"JARVIS_OK\n"`,
//!   focuses the already-running main window, and exits immediately with code 0.
//! - During `shutdown()` and `Update & Restart`, `release()` wakes and joins the
//!   accept thread synchronously, freeing the port in `< 2 ms` before the new
//!   updated binary starts.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tauri::AppHandle;
use tracing::{debug, info, warn};

/// Dedicated loopback control port (adjacent to Browser Bridge on 47892).
pub const SINGLE_INSTANCE_PORT: u16 = 47893;

const CMD_SHOW: &str = "JARVIS_SHOW\n";
const CMD_RELEASE: &str = "JARVIS_RELEASE\n";
const RESP_OK: &str = "JARVIS_OK\n";
const RESP_RESTARTING: &str = "JARVIS_RESTARTING\n";

/// Result of attempting to acquire the process-wide single-instance guard.
pub enum SingleInstanceOutcome {
    /// This process owns the lock and may continue starting normally.
    Acquired(SingleInstanceGuard),
    /// Another healthy Jarvis process is already running (and was asked to focus its window).
    AlreadyRunning,
    /// Port is held by an unrelated third-party process; proceed without false-exiting.
    Unavailable,
}

type FocusCallback = Arc<dyn Fn() + Send + Sync>;

/// Active single-instance lock handle held by `AppRuntime` until shutdown/restart.
pub struct SingleInstanceGuard {
    port: u16,
    released: Arc<AtomicBool>,
    on_focus: Arc<Mutex<Option<FocusCallback>>>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl SingleInstanceGuard {
    /// Acquires the default Jarvis single-instance guard on `127.0.0.1:47893`.
    pub fn acquire() -> SingleInstanceOutcome {
        Self::acquire_on_port(SINGLE_INSTANCE_PORT)
    }

    /// Acquires the single-instance guard on a specific loopback port (used by tests and default).
    pub fn acquire_on_port(port: u16) -> SingleInstanceOutcome {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));

        // Retry briefly to handle the tiny handover window during `Update & Restart`.
        for attempt in 0..8u8 {
            match TcpListener::bind(addr) {
                Ok(listener) => {
                    let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
                    let released = Arc::new(AtomicBool::new(false));
                    let on_focus: Arc<Mutex<Option<FocusCallback>>> = Arc::new(Mutex::new(None));

                    let thread_released = Arc::clone(&released);
                    let thread_focus = Arc::clone(&on_focus);

                    let mut builder =
                        thread::Builder::new().name("jarvis-single-instance".to_string());
                    // Keep the full OS default stack on Windows so Winsock/AV hooks never overflow (`D-09`).
                    #[cfg(not(target_os = "windows"))]
                    {
                        builder = builder.stack_size(256 * 1024);
                    }
                    let join = builder
                        .spawn(move || {
                            run_accept_loop(listener, thread_released, thread_focus);
                        })
                        .ok();

                    info!(
                        target: "jarvis::lifecycle",
                        port = actual_port,
                        "acquired single-instance lock"
                    );

                    return SingleInstanceOutcome::Acquired(Self {
                        port: actual_port,
                        released,
                        on_focus,
                        join: Mutex::new(join),
                    });
                }
                Err(err) if err.kind() == ErrorKind::AddrInUse => {
                    match probe_existing_instance(addr) {
                        ProbeResult::FocusedExisting => {
                            info!(
                                target: "jarvis::lifecycle",
                                port,
                                "another Jarvis instance is already running; focused it and exiting"
                            );
                            return SingleInstanceOutcome::AlreadyRunning;
                        }
                        ProbeResult::RestartingOrClosing => {
                            debug!(
                                target: "jarvis::lifecycle",
                                attempt,
                                "previous Jarvis instance is restarting; waiting to take over"
                            );
                            thread::sleep(Duration::from_millis(120));
                            continue;
                        }
                        ProbeResult::ForeignProcess => {
                            warn!(
                                target: "jarvis::lifecycle",
                                port,
                                "port is occupied by a non-Jarvis process; continuing without port lock"
                            );
                            return SingleInstanceOutcome::Unavailable;
                        }
                    }
                }
                Err(err) => {
                    warn!(
                        target: "jarvis::lifecycle",
                        port,
                        error = %err,
                        "could not bind single-instance loopback listener"
                    );
                    return SingleInstanceOutcome::Unavailable;
                }
            }
        }

        warn!(
            target: "jarvis::lifecycle",
            port,
            "timed out waiting for previous Jarvis instance to release lock"
        );
        SingleInstanceOutcome::AlreadyRunning
    }

    /// Returns the actual bound loopback port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Attaches the Tauri `AppHandle` so subsequent launches focus the existing main window.
    pub fn attach_app(&self, app: AppHandle) {
        self.set_focus_callback(move || {
            crate::window::show_main_window(&app);
        });
    }

    /// Registers a custom focus callback (also used by unit tests).
    pub fn set_focus_callback<F>(&self, cb: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        if let Ok(mut guard) = self.on_focus.lock() {
            *guard = Some(Arc::new(cb));
        }
    }

    /// Synchronously releases the loopback listener (called before `app.restart()` and on quit).
    pub fn release(&self) {
        if self.released.swap(true, Ordering::SeqCst) {
            return;
        }
        // Wake the blocking `accept()` loop cleanly so the `TcpListener` drops immediately.
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
            let _ = stream.write_all(CMD_RELEASE.as_bytes());
            let _ = stream.flush();
        }
        if let Ok(mut guard) = self.join.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
        debug!(target: "jarvis::lifecycle", port = self.port, "released single-instance lock");
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.release();
    }
}

enum ProbeResult {
    FocusedExisting,
    RestartingOrClosing,
    ForeignProcess,
}

fn probe_existing_instance(addr: SocketAddr) -> ProbeResult {
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(350)) else {
        return ProbeResult::RestartingOrClosing;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(350)));

    if stream.write_all(CMD_SHOW.as_bytes()).is_err() || stream.flush().is_err() {
        return ProbeResult::RestartingOrClosing;
    }

    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    if reader.read_line(&mut line).is_err() {
        return ProbeResult::RestartingOrClosing;
    }

    if line.starts_with("JARVIS_OK") {
        ProbeResult::FocusedExisting
    } else if line.starts_with("JARVIS_RESTARTING") {
        ProbeResult::RestartingOrClosing
    } else {
        ProbeResult::ForeignProcess
    }
}

fn run_accept_loop(
    listener: TcpListener,
    released: Arc<AtomicBool>,
    on_focus: Arc<Mutex<Option<FocusCallback>>>,
) {
    for incoming in listener.incoming() {
        let Ok(mut stream) = incoming else {
            if released.load(Ordering::SeqCst) {
                break;
            }
            continue;
        };

        let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));

        let mut line = String::new();
        let read_ok = {
            let mut reader = BufReader::new(&stream);
            reader.read_line(&mut line).is_ok()
        };

        if released.load(Ordering::SeqCst) || line.starts_with("JARVIS_RELEASE") {
            let _ = stream.write_all(RESP_RESTARTING.as_bytes());
            let _ = stream.flush();
            break;
        }

        if read_ok && line.starts_with("JARVIS_SHOW") {
            let cb = on_focus.lock().ok().and_then(|g| g.clone());
            if let Some(focus) = cb {
                focus();
            }
            let _ = stream.write_all(RESP_OK.as_bytes());
            let _ = stream.flush();
        }
    }
    // Dropping `listener` here frees the OS socket immediately.
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn single_instance_focuses_existing_and_releases_cleanly_for_restart() {
        // Bind ephemeral port 0 so this test never collides with a live Jarvis process.
        let guard = match SingleInstanceGuard::acquire_on_port(0) {
            SingleInstanceOutcome::Acquired(g) => g,
            _ => panic!("expected first acquire to succeed"),
        };
        let port = guard.port();
        assert!(port > 0);

        let focused_count = Arc::new(AtomicUsize::new(0));
        let counter_clone = Arc::clone(&focused_count);
        guard.set_focus_callback(move || {
            counter_clone.fetch_add(1, Ordering::SeqCst);
        });

        // Second launch must detect the running instance and fire its focus callback.
        match SingleInstanceGuard::acquire_on_port(port) {
            SingleInstanceOutcome::AlreadyRunning => {}
            _ => panic!("expected second acquire on same port to report AlreadyRunning"),
        }
        assert_eq!(focused_count.load(Ordering::SeqCst), 1);

        // Releasing for Update & Restart must free the port immediately so the next launch binds it.
        guard.release();
        match SingleInstanceGuard::acquire_on_port(port) {
            SingleInstanceOutcome::Acquired(new_guard) => {
                assert_eq!(new_guard.port(), port);
                new_guard.release();
            }
            _ => panic!("expected acquire after release() to succeed cleanly"),
        }
    }
}
