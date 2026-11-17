use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
#[cfg(target_os = "linux")]
use std::process::Command;

/// Valid disk-image extensions. NOTE: do not add a `"*"` "All files" filter —
/// on macOS `NSOpenPanel.allowedFileTypes` treats `"*"` as an invalid type and
/// can grey out every file, making images unselectable.
const IMAGE_EXTS: &[&str] = &["img", "iso", "raw", "bin", "gz", "xz", "zst"];

fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn file_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new()
        .set_title("Select image")
        .set_directory(home_dir())
        .add_filter("Disk Images", IMAGE_EXTS)
}

fn folder_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new()
        .set_title("Select folder with images")
        .set_directory(home_dir())
}

/// Attempts to pick a disk image file (.img, .iso, .raw) using native desktop dialogs.
/// On KDE: tries `kdialog` first. On GNOME/GTK: tries `zenity` first.
/// Fallback: `rfd::FileDialog`. Synchronous — used by the TUI.
pub fn pick_image_file() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .to_uppercase();

        if desktop.contains("KDE") {
            if let Some(path) = pick_file_kdialog() {
                return Some(path);
            }
            if let Some(path) = pick_file_zenity() {
                return Some(path);
            }
        } else {
            if let Some(path) = pick_file_zenity() {
                return Some(path);
            }
            if let Some(path) = pick_file_kdialog() {
                return Some(path);
            }
        }
    }

    file_dialog().pick_file()
}

/// Attempts to pick a folder using native desktop dialogs. Synchronous — used by the TUI.
pub fn pick_image_folder() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .to_uppercase();

        if desktop.contains("KDE") {
            if let Some(path) = pick_folder_kdialog() {
                return Some(path);
            }
            if let Some(path) = pick_folder_zenity() {
                return Some(path);
            }
        } else {
            if let Some(path) = pick_folder_zenity() {
                return Some(path);
            }
            if let Some(path) = pick_folder_kdialog() {
                return Some(path);
            }
        }
    }

    folder_dialog().pick_folder()
}

// --- Non-blocking pickers for the GUI ---
//
// The synchronous `rfd` dialog on macOS calls `NSOpenPanel.runModal()` from
// inside the winit/egui event loop. That blocks the whole UI and, when the app
// is not the active application, can return `None` immediately (the dialog
// never appears). The async API instead attaches the panel as a sheet to the
// app window (`beginSheetModalForWindow`) and does not block the run loop.
//
// We run the dialog on a background thread and hand the result back through a
// channel that the egui `update()` loop polls each frame.

/// Spawn a non-blocking image-file picker. Poll the returned receiver each frame.
pub fn spawn_pick_file() -> Receiver<Option<PathBuf>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(pick_file_background());
    });
    rx
}

/// Spawn a non-blocking folder picker. Poll the returned receiver each frame.
pub fn spawn_pick_folder() -> Receiver<Option<PathBuf>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(pick_folder_background());
    });
    rx
}

fn pick_file_background() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let dlg = rfd::AsyncFileDialog::new()
            .set_title("Select image")
            .set_directory(home_dir())
            .add_filter("Disk Images", IMAGE_EXTS);
        block_on(dlg.pick_file()).map(|h| h.path().to_path_buf())
    }
    #[cfg(not(target_os = "macos"))]
    {
        pick_image_file()
    }
}

fn pick_folder_background() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let dlg = rfd::AsyncFileDialog::new()
            .set_title("Select folder with images")
            .set_directory(home_dir());
        block_on(dlg.pick_folder()).map(|h| h.path().to_path_buf())
    }
    #[cfg(not(target_os = "macos"))]
    {
        pick_image_folder()
    }
}

/// Minimal `block_on` (park/unpark waker) so we don't need a futures executor
/// dependency. Used only on a background thread to await the async dialog.
#[cfg(target_os = "macos")]
fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    struct ThreadWaker(std::thread::Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = Box::pin(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::park(),
        }
    }
}

#[cfg(target_os = "linux")]
fn apply_desktop_env(cmd: &mut Command) {
    if let Ok(d) = std::env::var("DISPLAY") {
        cmd.env("DISPLAY", d);
    }
    if let Ok(w) = std::env::var("WAYLAND_DISPLAY") {
        cmd.env("WAYLAND_DISPLAY", w);
    }
    if let Ok(r) = std::env::var("XDG_RUNTIME_DIR") {
        cmd.env("XDG_RUNTIME_DIR", r);
    }
    if let Ok(b) = std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        cmd.env("DBUS_SESSION_BUS_ADDRESS", b);
    }
}

#[cfg(target_os = "linux")]
fn clean_picked_path(s: &str) -> Option<PathBuf> {
    let mut clean = s.trim();
    if let Some(stripped) = clean.strip_prefix("file://") {
        clean = stripped;
    }
    let p = PathBuf::from(clean);
    if p.exists() {
        return Some(p);
    }
    // Simple percent-decode in case kdialog returns percent-encoded URLs like %20
    let mut decoded = String::new();
    let mut chars = clean.chars();
    while let Some(c) = chars.next() {
        if c == '%' {
            let h1 = chars.next();
            let h2 = chars.next();
            if let (Some(h1), Some(h2)) = (h1, h2) {
                let hex_str = format!("{}{}", h1, h2);
                if let Ok(byte) = u8::from_str_radix(&hex_str, 16) {
                    decoded.push(byte as char);
                    continue;
                } else {
                    decoded.push('%');
                    decoded.push(h1);
                    decoded.push(h2);
                    continue;
                }
            }
        }
        decoded.push(c);
    }
    let p_dec = PathBuf::from(&decoded);
    if p_dec.exists() {
        return Some(p_dec);
    }
    None
}

#[cfg(target_os = "linux")]
fn pick_file_kdialog() -> Option<PathBuf> {
    let mut cmd = Command::new("kdialog");
    cmd.args(["--title", "Select Image", "--getopenfilename"]);

    let start_dir = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    cmd.arg(&start_dir);
    cmd.arg("*.img *.iso *.raw *.bin *.gz *.xz *.zst|Disk Images (*.img *.iso *.raw *.bin)\n*|All Files (*)");

    apply_desktop_env(&mut cmd);

    let output = cmd.output().ok()?;
    if output.status.success() {
        let path_str = String::from_utf8_lossy(&output.stdout);
        return clean_picked_path(&path_str);
    }
    None
}

#[cfg(target_os = "linux")]
fn pick_folder_kdialog() -> Option<PathBuf> {
    let mut cmd = Command::new("kdialog");
    cmd.args(["--title", "Select Folder", "--getexistingdirectory"]);

    let start_dir = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    cmd.arg(&start_dir);

    apply_desktop_env(&mut cmd);

    let output = cmd.output().ok()?;
    if output.status.success() {
        let path_str = String::from_utf8_lossy(&output.stdout);
        if let Some(clean) = clean_picked_path(&path_str) {
            if clean.is_dir() {
                return Some(clean);
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn pick_file_zenity() -> Option<PathBuf> {
    let mut cmd = Command::new("zenity");
    cmd.args([
        "--file-selection",
        "--title=Select Image",
        "--file-filter=Disk Images (*.img, *.iso, *.raw, *.bin) | *.img *.iso *.raw *.bin *.gz *.xz *.zst",
        "--file-filter=All files | *",
    ]);

    apply_desktop_env(&mut cmd);

    let output = cmd.output().ok()?;
    if output.status.success() {
        let path_str = String::from_utf8_lossy(&output.stdout);
        return clean_picked_path(&path_str);
    }
    None
}

#[cfg(target_os = "linux")]
fn pick_folder_zenity() -> Option<PathBuf> {
    let mut cmd = Command::new("zenity");
    cmd.args([
        "--file-selection",
        "--directory",
        "--title=Select Folder",
    ]);

    apply_desktop_env(&mut cmd);

    let output = cmd.output().ok()?;
    if output.status.success() {
        let path_str = String::from_utf8_lossy(&output.stdout);
        if let Some(clean) = clean_picked_path(&path_str) {
            if clean.is_dir() {
                return Some(clean);
            }
        }
    }
    None
}