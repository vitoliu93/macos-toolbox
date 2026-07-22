//! voice_key — press the virtual right_command key to trigger voice input
//! (Doubao IME listens for a REAL right⌘ at the HID level; synthetic CGEvents
//! are ignored, so we post through the Karabiner DriverKit virtual keyboard).
//!
//! Architecture: `voice_key daemon` runs as root (launchd), keeps a persistent
//! virtual keyboard alive, and serves one-line commands on a unix socket.
//! Client subcommands (`tap`/`down`/`up`/`hold <ms>`) just write to the socket,
//! so BTT / Keyboard Maestro / scripts can trigger voice with no sudo and no
//! per-invocation device churn (which flashed Keyboard Setup Assistant).

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;
use std::time::Duration;

use karabiner_driverkit as dk;

const SOCKET_PATH: &str = "/var/run/voice_key.sock";
/// HID usage: keyboard page / Right GUI (right command).
const PAGE_KEYBOARD: u32 = 0x07;
const CODE_RIGHT_GUI: u32 = 0xE7;

fn main() -> std::process::ExitCode {
    vito_bin::logging::run("voice_key", execute)
}

fn execute() -> i32 {
    let args: Vec<String> = vito_bin::logging::args().collect();
    let cmd = args.first().map(String::as_str).unwrap_or("tap");
    match cmd {
        "daemon" => daemon(),
        "tap" | "down" | "up" | "toggle" => client_send(cmd),
        "hold" => {
            let ms = args.get(1).and_then(|s| s.parse::<u64>().ok()).unwrap_or(3000);
            client_send(&format!("hold {ms}"))
        }
        _ => {
            eprintln!("usage: voice_key [toggle|tap|down|up|hold <ms>|daemon]");
            2
        }
    }
}

// ---------------- client ----------------

fn client_send(cmd: &str) -> i32 {
    let mut stream = match UnixStream::connect(SOCKET_PATH) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("voice_key daemon not reachable at {SOCKET_PATH}: {e}");
            eprintln!("install/start it: sudo launchctl load /Library/LaunchDaemons/vito.voice_key.plist");
            return 1;
        }
    };
    if let Err(e) = stream.write_all(cmd.as_bytes()).and_then(|()| stream.write_all(b"\n")) {
        eprintln!("write failed: {e}");
        return 1;
    }
    let mut reply = String::new();
    let _ = stream.read_to_string(&mut reply);
    let reply = reply.trim();
    if reply == "ok" {
        0
    } else {
        eprintln!("daemon replied: {reply}");
        1
    }
}

// ---------------- daemon ----------------

fn daemon() -> i32 {
    if !dk::driver_activated() {
        eprintln!("Karabiner DriverKit virtual HID driver is not activated");
        return 1;
    }
    // grab() insists on one registered device before it connects the virtual
    // keyboard sink; register a vid:pid that never exists so nothing real is
    // ever seized — we only want the output side.
    dk::register_device_vidpid(0x5A5A, 0x5A5A);
    if !dk::grab() {
        eprintln!("dk::grab() failed (needs root for the driver socket)");
        return 1;
    }
    for _ in 0..50 {
        if dk::is_sink_ready() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    if !dk::is_sink_ready() {
        eprintln!("virtual keyboard never became ready");
        dk::release();
        return 1;
    }

    let _ = std::fs::remove_file(SOCKET_PATH);
    let listener = match UnixListener::bind(SOCKET_PATH) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("bind {SOCKET_PATH} failed: {e}");
            dk::release();
            return 1;
        }
    };
    // ponytail: 0666 — any local user may tap right⌘; fine for a single-user
    // machine, tighten to a group if that ever changes.
    let _ = std::fs::set_permissions(
        SOCKET_PATH,
        std::os::unix::fs::PermissionsExt::from_mode(0o666),
    );
    vito_bin::logging::info("voice_key.daemon", "virtual keyboard ready, serving");

    let mut held = false;
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let mut buf = String::new();
        let _ = stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .and_then(|()| {
                let mut b = [0u8; 64];
                loop {
                    match stream.read(&mut b) {
                        Ok(0) => break,
                        Ok(n) => {
                            buf.push_str(&String::from_utf8_lossy(&b[..n]));
                            if buf.contains('\n') {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                Ok(())
            });
        let reply = handle(buf.trim(), &mut held);
        let _ = stream.write_all(reply.as_bytes());
    }
    dk::release();
    0
}

fn handle(cmd: &str, held: &mut bool) -> String {
    if !dk::is_sink_ready() {
        return "err sink not ready".into();
    }
    let result = match cmd {
        "tap" => send(1).max(send_after(Duration::from_millis(50), 0)),
        "down" => {
            *held = true;
            send(1)
        }
        "up" => {
            *held = false;
            send(0)
        }
        "toggle" => {
            *held = !*held;
            send(u64::from(*held))
        }
        _ if cmd.starts_with("hold") => {
            let ms = cmd
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(3000);
            send(1).max(send_after(Duration::from_millis(ms), 0))
        }
        other => return format!("err unknown command {other:?}"),
    };
    if result == 0 {
        "ok".into()
    } else {
        format!("err send_key -> {result}")
    }
}

fn send(value: u64) -> i32 {
    let mut e = dk::DKEvent {
        value,
        page: PAGE_KEYBOARD,
        code: CODE_RIGHT_GUI,
        device_hash: 0,
    };
    dk::send_key(&mut e)
}

fn send_after(delay: Duration, value: u64) -> i32 {
    thread::sleep(delay);
    send(value)
}
