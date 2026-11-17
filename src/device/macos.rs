use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::io::AsRawFd;
use std::process::Command;

/// UID of the logged-in (console) GUI user, if any.
fn console_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/dev/console").ok().map(|m| m.uid())
}

/// Build a `diskutil` command. When running as root (the app self-elevates via
/// osascript), the process lives in a launchd context that cannot reach the
/// user's DiskArbitration/DiskManagement session, so `diskutil` fails with
/// "unable to use the DiskManagement framework" and volumes never unmount —
/// which then makes opening /dev/rdiskN fail with permission denied. Running
/// diskutil via `launchctl asuser <uid>` places it in the user's GUI session
/// where DiskArbitration is reachable.
fn diskutil_cmd() -> Command {
    if unsafe { libc::geteuid() } == 0 {
        if let Some(uid) = console_uid() {
            if uid != 0 {
                let mut cmd = Command::new("launchctl");
                cmd.arg("asuser").arg(uid.to_string()).arg("diskutil");
                return cmd;
            }
        }
    }
    Command::new("diskutil")
}

#[derive(Debug, Clone)]
pub struct DiskInfo {
    pub number: u32,
    pub path: String,
    pub size_bytes: u64,
    pub is_usb: bool,
    pub bus_type: i32,
    pub vendor: String,
    pub product: String,
    pub serial: String,
}

pub fn enumerate_disks(_max: u32) -> Vec<DiskInfo> {
    let mut result = Vec::new();

    // Query external disks via diskutil
    let output = match diskutil_cmd()
        .args(["list", "-plist", "external"])
        .output()
    {
        Ok(o) if o.status.success() => o,
        _ => return result,
    };

    let plist_val: plist::Value = match plist::from_bytes(&output.stdout) {
        Ok(v) => v,
        Err(_) => return result,
    };

    let root_dict = match plist_val.as_dictionary() {
        Some(d) => d,
        None => return result,
    };

    // Extract WholeDisks array (e.g. ["disk2", "disk3"])
    let whole_disks = match root_dict.get("WholeDisks").and_then(|v| v.as_array()) {
        Some(arr) => arr,
        None => return result,
    };

    for item in whole_disks {
        let disk_id = match item.as_string() {
            Some(s) => s,
            None => continue,
        };

        // Safety: disk0 is always the primary internal APFS container / boot SSD on macOS
        if disk_id == "disk0" {
            continue;
        }

        let disk_num = match disk_id.strip_prefix("disk").and_then(|s| s.parse::<u32>().ok()) {
            Some(n) => n,
            None => continue,
        };

        // Query detailed info for this disk
        if let Some(info) = query_disk_info(disk_id, disk_num) {
            result.push(info);
        }
    }

    result.sort_by_key(|d| d.number);
    result
}

fn query_disk_info(disk_id: &str, disk_number: u32) -> Option<DiskInfo> {
    let output = diskutil_cmd()
        .args(["info", "-plist", disk_id])
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let val: plist::Value = plist::from_bytes(&output.stdout).ok()?;
    let dict = val.as_dictionary()?;

    // Safety checks: skip internal drives and APFS system stores
    let is_internal = dict.get("Internal").and_then(|v| v.as_boolean()).unwrap_or(false);
    if is_internal {
        return None;
    }

    // Total size in bytes
    let size_bytes = dict
        .get("TotalSize")
        .or_else(|| dict.get("Size"))
        .and_then(|v| v.as_unsigned_integer().or_else(|| v.as_signed_integer().map(|i| i as u64)))
        .unwrap_or(0);

    let bus_protocol = dict
        .get("BusProtocol")
        .and_then(|v| v.as_string())
        .unwrap_or("");

    let is_usb = bus_protocol.eq_ignore_ascii_case("USB")
        || bus_protocol.to_ascii_uppercase().contains("USB");

    let media_name = dict
        .get("MediaName")
        .and_then(|v| v.as_string())
        .or_else(|| dict.get("IORegistryEntryName").and_then(|v| v.as_string()))
        .unwrap_or("")
        .trim();

    // Split media_name into vendor & product if possible
    let (vendor, product) = if let Some((v, p)) = media_name.split_once(' ') {
        (v.to_string(), p.to_string())
    } else if !media_name.is_empty() {
        (media_name.to_string(), media_name.to_string())
    } else {
        ("USB Disk".to_string(), format!("Disk {}", disk_number))
    };

    let serial = dict
        .get("Serial")
        .or_else(|| dict.get("DiskUUID"))
        .and_then(|v| v.as_string())
        .unwrap_or("")
        .to_string();

    Some(DiskInfo {
        number: disk_number,
        path: number_to_device_name(disk_number),
        size_bytes,
        is_usb,
        bus_type: if is_usb { 7 } else { 0 },
        vendor,
        product,
        serial,
    })
}

pub fn number_to_device_name(number: u32) -> String {
    format!("/dev/rdisk{}", number)
}

pub fn unmount_all_volumes_on_disk(disk_number: u32) -> io::Result<usize> {
    let disk_dev = format!("/dev/disk{}", disk_number);
    let output = diskutil_cmd()
        .args(["unmountDisk", "force", &disk_dev])
        .output()?;

    if output.status.success() {
        std::thread::sleep(std::time::Duration::from_millis(300));
        Ok(1)
    } else {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stdout.contains("successful")
            || stdout.contains("no volumes")
            || stderr.contains("no volumes")
        {
            Ok(0)
        } else {
            Err(io::Error::new(
                io::ErrorKind::Other,
                format!("diskutil unmountDisk failed: {} {}", stdout, stderr),
            ))
        }
    }
}

pub fn open_drive_write(disk_number: u32) -> io::Result<File> {
    let path = number_to_device_name(disk_number);
    let mut last_err = None;
    for attempt in 0..5 {
        match OpenOptions::new().read(true).write(true).open(&path) {
            Ok(f) => return Ok(f),
            Err(e) => {
                last_err = Some(e);
                if attempt < 4 {
                    // Re-attempt unmount in case DiskArbitration re-claimed the disk.
                    let _ = unmount_all_volumes_on_disk(disk_number);
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
            }
        }
    }
    let e = last_err
        .unwrap_or_else(|| io::Error::new(io::ErrorKind::Other, "Failed to open drive for writing"));
    Err(io::Error::new(
        e.kind(),
        format!("open {} failed: {} (euid={})", path, e, unsafe { libc::geteuid() }),
    ))
}

pub fn open_drive_read(disk_number: u32) -> io::Result<File> {
    let path = number_to_device_name(disk_number);
    let mut last_err = None;
    for attempt in 0..5 {
        match OpenOptions::new().read(true).open(&path) {
            Ok(f) => return Ok(f),
            Err(e) => {
                last_err = Some(e);
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| {
        io::Error::new(io::ErrorKind::Other, "Failed to open drive for reading")
    }))
}

pub fn update_disk_properties(file: &File) {
    let fd = file.as_raw_fd();
    unsafe {
        // DKIOCSYNCHRONIZECACHE on macOS (_IO('d', 22) = 0x20006416)
        let _ = libc::ioctl(fd, 0x20006416);
        let _ = libc::fcntl(fd, libc::F_FULLFSYNC);
    }
}

pub fn flush_file(file: &File) -> io::Result<()> {
    let fd = file.as_raw_fd();
    unsafe {
        let _ = libc::ioctl(fd, 0x20006416);
        let ret = libc::fcntl(fd, libc::F_FULLFSYNC);
        if ret == -1 {
            return file.sync_all();
        }
    }
    Ok(())
}

pub fn set_current_thread_max_priority() -> io::Result<()> {
    unsafe {
        let _ = libc::setpriority(libc::PRIO_PROCESS, 0, -10);
    }
    Ok(())
}

pub fn set_disk_offline(disk_number: u32, _offline: bool) -> io::Result<()> {
    let _ = unmount_all_volumes_on_disk(disk_number);
    Ok(())
}

pub fn sync_all() {
    unsafe {
        libc::sync();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_number_to_device_name() {
        assert_eq!(number_to_device_name(0), "/dev/rdisk0");
        assert_eq!(number_to_device_name(2), "/dev/rdisk2");
        assert_eq!(number_to_device_name(15), "/dev/rdisk15");
    }

    #[test]
    fn test_enumerate_disks_excludes_internal_boot_disk() {
        let disks = enumerate_disks(16);
        for d in &disks {
            assert_ne!(d.number, 0, "disk0 must never be enumerated");
            assert_ne!(d.path, "/dev/rdisk0", "/dev/rdisk0 must never be enumerated");
        }
    }
}

