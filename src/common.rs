use std::path::PathBuf;
#[cfg(windows)]
use std::process::Command;

use crate::app::{AppState, AppStatus};
use crate::i18n::VERSION;

#[cfg(windows)]
pub fn is_admin() -> bool {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(r"\\.\PhysicalDrive0")
        .is_ok()
}

#[cfg(not(windows))]
pub fn is_admin() -> bool {
    unsafe { libc::geteuid() == 0 }
}

/// Applies environment variables passed during self-elevation.
pub fn handle_elevation_args() {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--env-wayland-display" && i + 1 < args.len() {
            std::env::set_var("WAYLAND_DISPLAY", &args[i + 1]);
            i += 1;
        } else if args[i] == "--env-xdg-runtime-dir" && i + 1 < args.len() {
            std::env::set_var("XDG_RUNTIME_DIR", &args[i + 1]);
            i += 1;
        } else if args[i] == "--env-display" && i + 1 < args.len() {
            std::env::set_var("DISPLAY", &args[i + 1]);
            i += 1;
        } else if args[i] == "--env-xauthority" && i + 1 < args.len() {
            std::env::set_var("XAUTHORITY", &args[i + 1]);
            i += 1;
        } else if args[i] == "--env-user" && i + 1 < args.len() {
            std::env::set_var("SUDO_USER", &args[i + 1]);
            i += 1;
        } else if args[i] == "--env-dbus-session" && i + 1 < args.len() {
            std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &args[i + 1]);
            i += 1;
        }
        i += 1;
    }
}

/// Ensures the current process runs with administrative / root privileges on Linux.
/// If not, it requests elevation (via Polkit / pkexec in GUI or sudo in terminal).
#[cfg(target_os = "linux")]
pub fn ensure_elevated(is_gui: bool) -> bool {
    handle_elevation_args();

    if is_admin() {
        return true;
    }

    if std::env::args().any(|a| a == "--elevated-attempt") {
        eprintln!("[!] Administrator/root rights are required to access disk devices.");
        return false;
    }

    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("[!] Failed to determine current executable: {}", e);
            return false;
        }
    };

    // Allow root to access X11 / Xwayland display if DISPLAY is set
    if std::env::var_os("DISPLAY").is_some() {
        let _ = std::process::Command::new("xhost")
            .arg("+SI:localuser:root")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    let mut child_args = Vec::new();
    child_args.push("--elevated-attempt".to_string());

    if let Ok(w) = std::env::var("WAYLAND_DISPLAY") {
        child_args.push("--env-wayland-display".to_string());
        child_args.push(w);
    }
    if let Ok(r) = std::env::var("XDG_RUNTIME_DIR") {
        child_args.push("--env-xdg-runtime-dir".to_string());
        child_args.push(r);
    }
    if let Ok(d) = std::env::var("DISPLAY") {
        child_args.push("--env-display".to_string());
        child_args.push(d);
    }
    if let Ok(x) = std::env::var("XAUTHORITY") {
        child_args.push("--env-xauthority".to_string());
        child_args.push(x);
    }
    if let Ok(b) = std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        child_args.push("--env-dbus-session".to_string());
        child_args.push(b);
    }
    if let Ok(u) = std::env::var("USER") {
        child_args.push("--env-user".to_string());
        child_args.push(u);
    }

    for arg in std::env::args().skip(1) {
        if !arg.starts_with("--env-") && arg != "--elevated-attempt" {
            child_args.push(arg);
        }
    }

    let is_terminal = unsafe { libc::isatty(libc::STDIN_FILENO) == 1 };
    let has_pkexec = std::process::Command::new("which")
        .arg("pkexec")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);

    let status = if has_pkexec && (is_gui || !is_terminal) {
        std::process::Command::new("pkexec")
            .arg(&exe)
            .args(&child_args)
            .status()
    } else {
        std::process::Command::new("sudo")
            .arg("-E")
            .arg(&exe)
            .args(&child_args)
            .status()
            .or_else(|_| {
                std::process::Command::new("sudo")
                    .arg(&exe)
                    .args(&child_args)
                    .status()
            })
    };

    match status {
        Ok(s) => {
            std::process::exit(s.code().unwrap_or(1));
        }
        Err(e) => {
            eprintln!("[!] Elevation failed: {}", e);
            false
        }
    }
}

/// Hide this (launcher) process's Dock icon so that only the elevated app
/// shows a single, working Dock icon instead of two. Uses the raw ObjC runtime
/// (NSApplicationActivationPolicyProhibited = 2) to avoid extra framework deps.
#[cfg(target_os = "macos")]
fn hide_dock_icon() {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    unsafe {
        if let Some(cls) = AnyClass::get(c"NSApplication") {
            let app: *mut AnyObject = msg_send![cls, sharedApplication];
            if !app.is_null() {
                let _: () = msg_send![app, setActivationPolicy: 2isize];
            }
        }
    }
}

/// UID of the logged-in (console) GUI user.
#[cfg(target_os = "macos")]
fn console_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/dev/console").ok().map(|m| m.uid()).filter(|u| *u != 0)
}

/// Ensures the current process runs with administrative / root privileges on macOS.
///
/// Authentication uses the NATIVE system dialog (SecurityAgent, supports Touch ID
/// / password) via `osascript ... with administrator privileges` — never a custom
/// password text field. The privileged command is wrapped in `launchctl asuser
/// <uid>`, which adopts the user's Aqua Mach bootstrap namespace and audit session
/// WITHOUT changing credentials (still root). This matters because the
/// authtrampoline alone launches the app in a non-Aqua context where
/// DiskArbitration is unreachable (diskutil fails -> volumes never unmount -> raw
/// disk open returns permission denied) and window minimize misbehaves. Placing
/// the root app in the user's Aqua session keeps DiskArbitration and normal window
/// management working.
#[cfg(target_os = "macos")]
pub fn ensure_elevated(is_gui: bool) -> bool {
    handle_elevation_args();

    if is_admin() {
        return true;
    }

    if std::env::args().any(|a| a == "--elevated-attempt") {
        eprintln!("[!] Administrator/root rights are required to access disk devices.");
        return false;
    }

    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("[!] Failed to determine current executable: {}", e);
            return false;
        }
    };

    let is_terminal = unsafe { libc::isatty(libc::STDIN_FILENO) == 1 };

    let mut child_args = Vec::new();
    child_args.push("--elevated-attempt".to_string());
    for arg in std::env::args().skip(1) {
        if !arg.starts_with("--env-") && arg != "--elevated-attempt" {
            child_args.push(arg);
        }
    }

    // Only the elevated app should own a Dock icon.
    if is_gui {
        hide_dock_icon();
    }

    let status = if is_gui && !is_terminal {
        // Build: launchctl asuser <uid> "<exe>" "<arg>"...  (root kept, Aqua session)
        let prefix = match console_uid() {
            Some(uid) => format!("launchctl asuser {} ", uid),
            None => String::new(),
        };
        let mut script_cmd = format!("{}\"{}\"", prefix, exe.display());
        for arg in &child_args {
            script_cmd.push_str(&format!(" \"{}\"", arg.replace('\"', "\\\"")));
        }
        let script = format!(
            "do shell script \"{}\" with administrator privileges",
            script_cmd.replace('\"', "\\\"")
        );
        std::process::Command::new("osascript")
            .arg("-e")
            .arg(script)
            .status()
    } else {
        std::process::Command::new("sudo")
            .arg("-E")
            .arg(&exe)
            .args(&child_args)
            .status()
            .or_else(|_| {
                std::process::Command::new("sudo")
                    .arg(&exe)
                    .args(&child_args)
                    .status()
            })
    };

    match status {
        Ok(s) => {
            std::process::exit(s.code().unwrap_or(1));
        }
        Err(e) => {
            eprintln!("[!] Elevation failed: {}", e);
            false
        }
    }
}

#[cfg(windows)]
pub fn ensure_elevated(_is_gui: bool) -> bool {
    handle_elevation_args();
    is_admin()
}

/// Applies the Windows authoring policy while MUF is running.
///
/// When `keep_drives_offline` is enabled we disable automatic mounting of new
/// basic volumes (`mountvol /n`). Together with leaving flashed disks in the
/// Offline state this prevents Windows Mount Manager from mounting Linux image
/// partitions, assigning drive letters, or touching the GPT layout.
///
/// The previous Windows setting is restored automatically when the guard is
/// dropped (normal application exit). On non-Windows platforms this is a no-op.
pub struct AutomountGuard {
    #[cfg(windows)]
    previous_disabled: bool,
    #[cfg(windows)]
    changed: bool,
}

impl AutomountGuard {
    pub fn apply(keep_drives_offline: bool) -> Result<Self, String> {
        #[cfg(windows)]
        {
            let previous_disabled = windows_automount_disabled();
            let changed = previous_disabled != keep_drives_offline;
            if changed {
                set_windows_automount_disabled(keep_drives_offline)?;
            }
            Ok(Self {
                previous_disabled,
                changed,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = keep_drives_offline;
            Ok(Self {})
        }
    }

    pub fn summary(&self, keep_drives_offline: bool) -> String {
        if cfg!(windows) {
            if keep_drives_offline {
                "Windows automount disabled (drives stay offline, GPT untouched)".to_string()
            } else {
                "Windows automount enabled (drives returned online after batch)".to_string()
            }
        } else {
            "Drive offline policy applies to Windows only".to_string()
        }
    }
}

impl Drop for AutomountGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            if self.changed {
                let _ = set_windows_automount_disabled(self.previous_disabled);
            }
        }
    }
}

#[cfg(windows)]
fn windows_automount_disabled() -> bool {
    let output = Command::new("reg")
        .args([
            "query",
            r"HKLM\SYSTEM\CurrentControlSet\Services\mountmgr",
            "/v",
            "NoAutoMount",
        ])
        .output();
    match output {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout);
            text.lines().any(|line| {
                line.contains("NoAutoMount")
                    && (line.to_ascii_lowercase().contains("0x1")
                        || line.trim_end().ends_with(" 1"))
            })
        }
        Err(_) => false,
    }
}

#[cfg(windows)]
fn set_windows_automount_disabled(disabled: bool) -> Result<(), String> {
    let flag = if disabled { "/n" } else { "/e" };
    let output = Command::new("mountvol")
        .arg(flag)
        .output()
        .map_err(|e| format!("failed to run mountvol {}: {}", flag, e))?;
    if !output.status.success() {
        return Err(format!(
            "mountvol {} failed: code {:?}, stderr: {}",
            flag,
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

pub fn normalize_key(c: char) -> char {
    let lower = c.to_lowercase().next().unwrap_or(c);
    match lower {
        'й' => 'q', 'ц' => 'w', 'у' => 'e', 'к' => 'r', 'е' => 't', 'н' => 'y',
        'г' => 'u', 'ш' => 'i', 'щ' => 'o', 'з' => 'p', 'х' => '[', 'ъ' => ']',
        'ф' => 'a', 'ы' => 's', 'в' => 'd', 'а' => 'f', 'п' => 'g', 'р' => 'h',
        'о' => 'j', 'л' => 'k', 'д' => 'l', 'ж' => ';', 'э' => '\'',
        'я' => 'z', 'ч' => 'x', 'с' => 'c', 'м' => 'v', 'и' => 'b', 'т' => 'n',
        'ь' => 'm', 'б' => ',', 'ю' => '.',
        _ => lower,
    }
}

pub fn parse_args() -> Option<PathBuf> {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--image" || args[i] == "-i" {
            if i + 1 < args.len() {
                return Some(PathBuf::from(&args[i + 1]));
            }
            eprintln!("[!] --image requires a file path");
            std::process::exit(1);
        }
        i += 1;
    }
    None
}

pub fn parse_target_count_arg() -> Option<usize> {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--target" || args[i] == "-t" {
            if i + 1 < args.len() {
                if let Ok(n) = args[i + 1].parse::<usize>() {
                    return Some(n);
                }
                eprintln!("[!] --target requires a number");
                std::process::exit(1);
            }
            eprintln!("[!] --target requires a value");
            std::process::exit(1);
        }
        i += 1;
    }
    None
}

pub fn compute_window_title(state: &AppState) -> String {
    let status = match state.status {
        AppStatus::Idle => "Idle",
        AppStatus::WaitingForDevices => "Waiting",
        AppStatus::Ready => "Ready",
        AppStatus::Running => "Running",
        AppStatus::Finished => "Finished",
    };
    let target = state.target_count;
    let active = state.active_or_ready_count();

    if state.status == AppStatus::Running && state.write_total_bytes > 0 {
        let done = state.slowest_bytes_written();
        let total = state.write_total_bytes;
        let pct = ((done as f64 / total as f64) * 100.0).clamp(0.0, 100.0).round() as u32;
        format!("Mass USB Flasher v{} — {} {}%", VERSION, status, pct)
    } else {
        format!(
            "Mass USB Flasher v{} — {} [{}/{}]",
            VERSION, status, active, target
        )
    }
}

pub fn format_elapsed(secs: f64) -> String {
    let s = secs.round() as u64;
    let m = s / 60;
    let s = s % 60;
    if m > 0 {
        format!("{}m {:02}s", m, s)
    } else {
        format!("{}s", s)
    }
}
