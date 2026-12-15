use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread;
use std::time::Instant;

use crate::catalog::{spawn_folder_import, unix_now, Catalog, ImageEntry, ImportProgress};
use crate::benchmark::{BenchmarkConfig, BenchmarkDriveState, BenchmarkEvent, BenchmarkPhase};
use crate::device::watcher::{DeviceEvent, WatcherHandle};
use crate::device::DiskInfo;
use crate::engine::writer::{start_write, WriteEvent};
use crate::i18n::{Lang, T};
use crate::image::{compute_sha256_async, HashProgress};

pub enum PrepareResult {
    Log(String),
    Ready {
        write_rx: Receiver<WriteEvent>,
        opened_numbers: Vec<u32>,
        files_count: usize,
    },
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotStatus {
    Waiting,
    Ready,
    Writing,
    Verifying,
    Formatting,
    Done,
    Failed,
    Retrying,
}

#[derive(Debug, Clone)]
pub struct DeviceSlot {
    pub info: DiskInfo,
    pub status: SlotStatus,
    pub progress: f32,
    pub bytes_written: u64,
    pub message: String,
    pub retry_count: u32,
    pub max_retries: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppStatus {
    Idle,
    WaitingForDevices,
    Ready,
    Running,
    Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Main,
    ImageSelect,
    AddImageName,
    RenameImage,
    Help,
    FilePicker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilePickerMode {
    AddImage,
    OpenOnce,
    ImportFolder,
}

#[derive(Debug, Clone)]
pub struct FilePickerItem {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
}

pub struct HashJob {
    pub rx: Receiver<HashProgress>,
    pub save_to_catalog: bool,
}

const TARGET_MIN: usize = 1;
const TARGET_MAX: usize = 64;

pub struct AppState {
    pub image_path: Option<PathBuf>,
    pub image_size: u64,
    pub image_sha256: Option<String>,
    pub image_hash_progress: Option<(u64, u64)>,
    pub image_work_name: Option<String>,
    pub hash_job: Option<HashJob>,

    pub catalog: Catalog,
    pub catalog_path: PathBuf,

    pub screen: Screen,
    pub image_select_index: usize,
    pub pending_image_path: Option<PathBuf>,
    pub pending_image_size: u64,
    pub input_buffer: String,
    pub rename_target_index: Option<usize>,

    pub import_job: Option<Receiver<ImportProgress>>,
    pub import_progress: Option<ImportProgress>,

    pub target_count: usize,
    pub autotarget: bool,
    pub min_size_bytes: u64,
    pub max_size_bytes: u64,
    /// Windows safety policy: after writing/benchmarking leave drives offline
    /// and avoid Windows automount touching their partitions/GPT. Enabled by default.
    pub keep_drives_offline: bool,

    pub devices: BTreeMap<u32, DeviceSlot>,
    pub status: AppStatus,

    pub active_write_disks: Vec<u32>,
    pub single_retry_rxs: Vec<Receiver<crate::engine::writer::SingleWriteEvent>>,
    pub retry_cancel_flags: std::collections::HashMap<u32, std::sync::Arc<std::sync::atomic::AtomicBool>>,

    pub prepare_rx: Option<Receiver<PrepareResult>>,
    pub write_rx: Option<Receiver<WriteEvent>>,
    pub write_total_bytes: u64,
    pub write_started_at: Option<Instant>,
    pub write_elapsed_final: Option<f64>,

    pub lang: Lang,

    pub file_picker_mode: FilePickerMode,
    pub file_picker_dir: PathBuf,
    pub file_picker_entries: Vec<FilePickerItem>,
    pub file_picker_selected: usize,

    pub log: Vec<String>,

    pub benchmark_drives: BTreeMap<u32, BenchmarkDriveState>,
    pub benchmark_config: BenchmarkConfig,
    pub benchmark_rx: Option<Receiver<BenchmarkEvent>>,
    pub benchmark_cancel_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub benchmark_drive_flags: std::collections::HashMap<u32, std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub benchmark_active: bool,
}

impl Default for AppState {
    fn default() -> Self {
        let initial_dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

        Self {
            image_path: None,
            image_size: 0,
            image_sha256: None,
            image_hash_progress: None,
            image_work_name: None,
            hash_job: None,

            catalog: Catalog::default(),
            catalog_path: crate::catalog::default_catalog_path(),

            screen: Screen::Main,
            image_select_index: 0,
            pending_image_path: None,
            pending_image_size: 0,
            input_buffer: String::new(),
            rename_target_index: None,

            import_job: None,
            import_progress: None,

            target_count: 2,
            autotarget: true,
            min_size_bytes: 4 * 1024 * 1024 * 1024,
            max_size_bytes: 128 * 1024 * 1024 * 1024,
            keep_drives_offline: true,

            devices: BTreeMap::new(),
            status: AppStatus::Idle,

            active_write_disks: Vec::new(),
            single_retry_rxs: Vec::new(),
            retry_cancel_flags: std::collections::HashMap::new(),

            prepare_rx: None,
            write_rx: None,
            write_total_bytes: 0,
            write_started_at: None,
            write_elapsed_final: None,

            lang: Lang::from_system(),

            file_picker_mode: FilePickerMode::AddImage,
            file_picker_dir: initial_dir,
            file_picker_entries: Vec::new(),
            file_picker_selected: 0,

            log: Vec::new(),

            benchmark_drives: BTreeMap::new(),
            benchmark_config: BenchmarkConfig::default(),
            benchmark_rx: None,
            benchmark_cancel_flag: None,
            benchmark_drive_flags: std::collections::HashMap::new(),
            benchmark_active: false,
        }
    }
}

impl AppState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn t(&self) -> &'static T {
        self.lang.t()
    }

    pub fn push_log(&mut self, line: impl Into<String>) {
        let line = line.into();
        let ts = timestamp();
        self.log.push(format!("{} {}", ts, line));
        if self.log.len() > 1000 {
            self.log.drain(0..self.log.len() - 1000);
        }
    }

    // --- Устройства ---

    pub fn apply_device_event(&mut self, ev: DeviceEvent) {
        match ev {
            DeviceEvent::Arrived(info) => self.on_device_arrived(info),
            DeviceEvent::Removed { number, path } => {
                self.push_log(format!("[-] #{} {}", number, path));
                if let Some(flag) = self.retry_cancel_flags.remove(&number) {
                    flag.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                let is_active = self.status == AppStatus::Running
                    || self
                        .devices
                        .get(&number)
                        .map(|s| matches!(s.status, SlotStatus::Writing | SlotStatus::Retrying))
                        .unwrap_or(false);

                if is_active {
                    if let Some(slot) = self.devices.get_mut(&number) {
                        slot.message = "Disconnected, waiting for reconnect…".to_string();
                    }
                } else {
                    self.devices.remove(&number);
                    if let Some(drive) = self.benchmark_drives.get_mut(&number) {
                        if !drive.is_active {
                            self.benchmark_drives.remove(&number);
                        }
                    }
                    self.recompute_status();
                }
            }
        }
    }

    fn on_device_arrived(&mut self, info: DiskInfo) {
        let n = info.number;
        let gb = info.size_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        self.push_log(format!(
            "[+] #{} {} ({:.2} GB) SN={}",
            n, info.product, gb, info.serial
        ));

        self.benchmark_drives
            .entry(n)
            .or_insert_with(|| BenchmarkDriveState::new(n));

        // Проверяем, было ли уже это устройство (по номеру или серийному номеру)
        let existing_number = if self.devices.contains_key(&n) {
            Some(n)
        } else if !info.serial.is_empty() {
            self.devices.iter().find_map(|(&num, slot)| {
                if slot.info.serial == info.serial {
                    Some(num)
                } else {
                    None
                }
            })
        } else {
            None
        };

        if let Some(old_n) = existing_number {
            if old_n != n {
                if let Some(mut slot) = self.devices.remove(&old_n) {
                    slot.info = info.clone();
                    self.devices.insert(n, slot);
                }
            } else if let Some(slot) = self.devices.get_mut(&n) {
                slot.info = info.clone();
            }

            // Если во время записи устройство отвалилось и вернулось — запускаем auto-retry
            if self.status == AppStatus::Running {
                if let Some(slot) = self.devices.get(&n) {
                    if matches!(slot.status, SlotStatus::Failed | SlotStatus::Retrying)
                        || slot.message.contains("Disconnected")
                    {
                        self.push_log(format!("[#{}] Reconnected during write. Triggering retry…", n));
                        self.start_single_drive_retry(n);
                        return;
                    }
                }
            }
        } else {
            self.devices.insert(
                n,
                DeviceSlot {
                    info,
                    status: SlotStatus::Waiting,
                    progress: 0.0,
                    bytes_written: 0,
                    message: String::new(),
                    retry_count: 0,
                    max_retries: 3,
                },
            );
        }
        self.recompute_status();
    }

    pub fn recompute_status(&mut self) {
        if matches!(self.status, AppStatus::Running | AppStatus::Finished) {
            return;
        }

        if self.autotarget {
            let have = self.devices.len();
            if have > 0 {
                self.target_count = have;
            }
        }

        let have = self.devices.len();
        let target = self.target_count;

        self.status = if have == 0 {
            AppStatus::Idle
        } else if have < target {
            AppStatus::WaitingForDevices
        } else {
            AppStatus::Ready
        };

        let mut sorted_numbers: Vec<u32> = self.devices.keys().copied().collect();
        sorted_numbers.sort_unstable();
        let ready_numbers: std::collections::BTreeSet<u32> =
            sorted_numbers.into_iter().take(target).collect();

        for (n, slot) in self.devices.iter_mut() {
            if matches!(slot.status, SlotStatus::Waiting | SlotStatus::Ready) {
                slot.status = if ready_numbers.contains(n) {
                    SlotStatus::Ready
                } else {
                    SlotStatus::Waiting
                };
            }
        }
    }

    pub fn ready_device_numbers(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .devices
            .iter()
            .filter(|(_, s)| s.status == SlotStatus::Ready)
            .map(|(n, _)| *n)
            .collect();
        v.sort_unstable();
        v
    }

    pub fn ready_count(&self) -> usize {
        self.devices
            .values()
            .filter(|s| s.status == SlotStatus::Ready)
            .count()
    }

    pub fn active_or_ready_count(&self) -> usize {
        self.devices
            .values()
            .filter(|s| {
                matches!(
                    s.status,
                    SlotStatus::Ready
                        | SlotStatus::Writing
                        | SlotStatus::Verifying
                        | SlotStatus::Formatting
                        | SlotStatus::Done
                        | SlotStatus::Failed
                        | SlotStatus::Retrying
                )
            })
            .count()
    }

    pub fn set_target_count(&mut self, n: usize) {
        self.target_count = n.clamp(TARGET_MIN, TARGET_MAX);
        self.autotarget = false;
        self.recompute_status();
    }

    pub fn enable_autotarget(&mut self) {
        self.autotarget = true;
        self.recompute_status();
    }

    pub fn increase_target(&mut self) {
        self.autotarget = false;
        self.set_target_count(self.target_count.saturating_add(1));
    }

    pub fn decrease_target(&mut self) {
        self.autotarget = false;
        self.set_target_count(self.target_count.saturating_sub(1));
    }

    pub fn update_progress_by_number(&mut self, disk_number: u32, bytes_written: u64, total: u64) {
        let Some(slot) = self.devices.get_mut(&disk_number) else {
            return;
        };
        slot.bytes_written = bytes_written;
        slot.progress = if total > 0 {
            (bytes_written as f32 / total as f32).min(1.0)
        } else {
            0.0
        };
    }

    pub fn mark_completed_by_number(&mut self, disk_number: u32) {
        let total = self.write_total_bytes;
        if let Some(slot) = self.devices.get_mut(&disk_number) {
            slot.status = SlotStatus::Done;
            slot.progress = 1.0;
            slot.bytes_written = total.max(slot.bytes_written);
            slot.message.clear();
        }
    }

    pub fn mark_failed_by_number(&mut self, disk_number: u32, message: String) {
        if let Some(slot) = self.devices.get_mut(&disk_number) {
            slot.status = SlotStatus::Failed;
            slot.message = message;
        }
    }

    pub fn update_progress_by_index(&mut self, index: usize, bytes_written: u64, total: u64) {
        if let Some(&num) = self.active_write_disks.get(index) {
            self.update_progress_by_number(num, bytes_written, total);
        } else if let Some((&num, _)) = self.devices.iter().nth(index) {
            self.update_progress_by_number(num, bytes_written, total);
        }
    }

    pub fn mark_completed_by_index(&mut self, index: usize) {
        if let Some(&num) = self.active_write_disks.get(index) {
            self.mark_completed_by_number(num);
        } else if let Some((&num, _)) = self.devices.iter().nth(index) {
            self.mark_completed_by_number(num);
        }
    }

    pub fn mark_failed_by_index(&mut self, index: usize, message: String) {
        if let Some(&num) = self.active_write_disks.get(index) {
            self.mark_failed_by_number(num, message);
        } else if let Some((&num, _)) = self.devices.iter().nth(index) {
            self.mark_failed_by_number(num, message);
        }
    }

    pub fn mark_slots_writing(&mut self, opened_numbers: &[u32]) {
        let opened: std::collections::BTreeSet<u32> = opened_numbers.iter().copied().collect();
        for (n, slot) in self.devices.iter_mut() {
            if opened.contains(n) {
                slot.status = SlotStatus::Writing;
                slot.progress = 0.0;
                slot.bytes_written = 0;
                slot.message.clear();
                slot.retry_count = 0;
            } else if slot.status != SlotStatus::Failed {
                slot.status = SlotStatus::Failed;
                slot.message = "not opened for write".to_string();
            }
        }
    }

    pub fn rollback_slots_to_ready(&mut self) {
        for slot in self.devices.values_mut() {
            if slot.status != SlotStatus::Failed {
                slot.status = SlotStatus::Ready;
            }
        }
    }

    /// Сброс после завершения записи обратно в состояние Idle/Ready.
    /// Очищает прогресс слотов, обнуляет счётчики записи и пересчитывает статус.
    pub fn reset_to_idle(&mut self) {
        self.status = AppStatus::Idle;
        self.write_total_bytes = 0;
        self.write_started_at = None;
        self.write_elapsed_final = None;
        self.write_rx = None;
        self.prepare_rx = None;
        self.active_write_disks.clear();
        self.single_retry_rxs.clear();

        for slot in self.devices.values_mut() {
            slot.status = SlotStatus::Waiting;
            slot.progress = 0.0;
            slot.bytes_written = 0;
            slot.message.clear();
            slot.retry_count = 0;
        }

        self.recompute_status();

        let state_name = match self.status {
            AppStatus::Ready => "Ready",
            AppStatus::WaitingForDevices => "Waiting",
            AppStatus::Idle => "Idle",
            _ => "Ready",
        };

        self.push_log(format!(
            "=== Reset to {} === Devices: {}, Target: {}",
            state_name,
            self.devices.len(),
            self.target_count
        ));
    }

    // --- Метрики ---

    pub fn elapsed_secs(&self) -> Option<f64> {
        // Freeze the elapsed time once the batch is finished (otherwise the
        // completion banner keeps ticking forever).
        if self.status == AppStatus::Finished {
            return self
                .write_elapsed_final
                .or_else(|| self.write_started_at.map(|t| t.elapsed().as_secs_f64()));
        }
        self.write_started_at.map(|t| t.elapsed().as_secs_f64())
    }

    pub fn active_slots(&self) -> Vec<&DeviceSlot> {
        self.devices
            .values()
            .filter(|s| matches!(s.status, SlotStatus::Writing | SlotStatus::Verifying | SlotStatus::Retrying))
            .collect()
    }

    pub fn average_bytes_written(&self) -> u64 {
        let active = self.active_slots();
        if active.is_empty() {
            return 0;
        }
        let sum: u64 = active.iter().map(|s| s.bytes_written).sum();
        sum / active.len() as u64
    }

    pub fn slowest_bytes_written(&self) -> u64 {
        self.active_slots()
            .iter()
            .map(|s| s.bytes_written)
            .min()
            .unwrap_or(0)
    }

    pub fn per_device_speed_mbps(&self) -> Option<f64> {
        let elapsed = self.elapsed_secs()?;
        if elapsed <= 0.5 {
            return None;
        }
        let avg = self.average_bytes_written();
        if avg == 0 {
            return None;
        }
        Some(avg as f64 / 1_048_576.0 / elapsed)
    }

    pub fn total_bytes_written(&self) -> u64 {
        self.devices.values().map(|s| s.bytes_written).sum()
    }

    pub fn total_target_bytes(&self) -> u64 {
        let count = self
            .devices
            .values()
            .filter(|s| {
                matches!(
                    s.status,
                    SlotStatus::Writing
                        | SlotStatus::Verifying
                        | SlotStatus::Formatting
                        | SlotStatus::Done
                        | SlotStatus::Retrying
                )
            })
            .count();
        if count > 0 {
            self.write_total_bytes * count as u64
        } else {
            self.write_total_bytes * self.target_count as u64
        }
    }

    pub fn overall_progress_fraction(&self) -> f32 {
        let total = self.total_target_bytes();
        if total > 0 {
            (self.total_bytes_written() as f32 / total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    pub fn select_image_from_catalog(&mut self, index: usize) -> Result<(), String> {
        let entry = self
            .catalog
            .images
            .get(index)
            .ok_or_else(|| "index out of range".to_string())?
            .clone();

        if !entry.path.exists() {
            return Err(format!("file not found: {}", entry.path.display()));
        }

        self.image_path = Some(entry.path);
        self.image_size = entry.size_bytes;
        self.image_work_name = Some(entry.work_name);
        self.image_sha256 = Some(entry.sha256);
        self.image_hash_progress = None;
        self.hash_job = None;
        Ok(())
    }

    pub fn find_catalog_entry_by_path(
        &self,
        path: &std::path::Path,
    ) -> Option<&crate::catalog::ImageEntry> {
        self.catalog.images.iter().find(|e| e.path == path)
    }

    pub fn rename_in_catalog(&mut self, old_name: &str, new_name: &str) -> Result<(), String> {
        self.catalog.rename(old_name, new_name)?;
        if self.image_work_name.as_deref() == Some(old_name) {
            self.image_work_name = Some(new_name.to_string());
        }
        Ok(())
    }

    // --- Обработка фоновых очередей (Drain) ---

    pub fn drain_device_events(&mut self, handle: &WatcherHandle) {
        while let Ok(ev) = handle.events.try_recv() {
            self.apply_device_event(ev);
        }
    }

    pub fn drain_hash_job(&mut self) {
        let Some(job) = self.hash_job.take() else {
            return;
        };
        let mut keep = true;

        loop {
            match job.rx.try_recv() {
                Ok(HashProgress::Progress {
                    bytes_done,
                    bytes_total,
                }) => {
                    self.image_hash_progress = Some((bytes_done, bytes_total));
                }
                Ok(HashProgress::Done { size_bytes, sha256 }) => {
                    self.image_sha256 = Some(sha256.clone());
                    self.image_hash_progress = None;
                    self.push_log(format!("SHA-256: {}", sha256));
                    if job.save_to_catalog {
                        self.save_current_image_to_catalog(size_bytes, sha256);
                    }
                    keep = false;
                    break;
                }
                Ok(HashProgress::Error(e)) => {
                    self.push_log(format!("[!] Image read error: {}", e));
                    self.image_hash_progress = None;
                    keep = false;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    keep = false;
                    break;
                }
            }
        }

        if keep {
            self.hash_job = Some(job);
        }
    }

    pub fn drain_import_job(&mut self) {
        let Some(rx) = self.import_job.take() else {
            return;
        };
        let mut keep = true;

        loop {
            match rx.try_recv() {
                Ok(p @ ImportProgress::Scanning { total }) => {
                    self.push_log(format!("[import] scanning, files: {}", total));
                    self.import_progress = Some(p);
                }
                Ok(p @ ImportProgress::HashingFile { .. }) => {
                    self.import_progress = Some(p);
                }
                Ok(ImportProgress::FileDone { name }) => {
                    self.push_log(format!("[import] {}", name));
                }
                Ok(ImportProgress::Done { imported, entries }) => {
                    self.push_log(format!("[import] done, imported: {}", imported));
                    for e in entries {
                        self.catalog.upsert(e);
                    }
                    match self.catalog.save(&self.catalog_path) {
                        Ok(()) => self.push_log("Catalog updated"),
                        Err(e) => self.push_log(format!("[!] Catalog: {}", e)),
                    }
                    self.import_progress = None;
                    keep = false;
                    break;
                }
                Ok(ImportProgress::Error(e)) => {
                    self.push_log(format!("[!] Import: {}", e));
                    self.import_progress = None;
                    keep = false;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.import_progress = None;
                    keep = false;
                    break;
                }
            }
        }

        if keep {
            self.import_job = Some(rx);
        }
    }

    pub fn drain_prepare(&mut self) {
        let Some(rx) = self.prepare_rx.take() else {
            return;
        };
        let mut keep = true;

        loop {
            match rx.try_recv() {
                Ok(PrepareResult::Log(msg)) => self.push_log(msg),
                Ok(PrepareResult::Ready {
                    write_rx,
                    opened_numbers,
                    files_count,
                }) => {
                    self.active_write_disks = opened_numbers.clone();
                    self.mark_slots_writing(&opened_numbers);
                    self.write_started_at = Some(Instant::now());
                    self.write_elapsed_final = None;
                    self.push_log(format!("=== Writing to {} devices ===", files_count));
                    self.write_rx = Some(write_rx);
                    keep = false;
                    break;
                }
                Ok(PrepareResult::Failed(e)) => {
                    self.push_log(format!("[!] Prepare failed: {}", e));
                    self.status = AppStatus::Ready;
                    self.write_started_at = None;
                    self.rollback_slots_to_ready();
                    keep = false;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    keep = false;
                    break;
                }
            }
        }

        if keep {
            self.prepare_rx = Some(rx);
        }
    }

    pub fn drain_write(&mut self) {
        let Some(rx) = self.write_rx.take() else {
            return;
        };
        let mut keep = true;

        loop {
            match rx.try_recv() {
                Ok(WriteEvent::Progress { id, bytes_written }) => {
                    if let Some(&num) = self.active_write_disks.get(id) {
                        self.update_progress_by_number(num, bytes_written, self.write_total_bytes);
                    } else {
                        self.update_progress_by_index(id, bytes_written, self.write_total_bytes);
                    }
                }
                Ok(WriteEvent::Completed { id }) => {
                    if let Some(&num) = self.active_write_disks.get(id) {
                        self.mark_completed_by_number(num);
                        self.push_log(format!("[#{}] write complete", num));
                    } else {
                        self.mark_completed_by_index(id);
                        self.push_log(format!("[{}] write complete", id));
                    }
                }
                Ok(WriteEvent::Errored { id, message }) => {
                    let disk_num = self.active_write_disks.get(id).copied();
                    if let Some(num) = disk_num {
                        self.push_log(format!("[!] [#{}] error: {}", num, message));
                        self.handle_write_error_for_device(num, message);
                    } else {
                        self.mark_failed_by_index(id, message.clone());
                        self.push_log(format!("[!] [{}] error: {}", id, message));
                    }
                }
                Ok(WriteEvent::Finished { result }) => {
                    match result {
                        Ok(()) => self.push_log("=== Main batch write complete ==="),
                        Err(e) => self.push_log(format!("[!] Main batch write error: {}", e)),
                    }
                    keep = false;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.push_log("[!] Main write channel closed");
                    keep = false;
                    break;
                }
            }
        }

        if keep {
            self.write_rx = Some(rx);
        } else {
            self.auto_transition_finished();
        }
    }

    pub fn has_active_retries(&self) -> bool {
        !self.single_retry_rxs.is_empty()
            || self.devices.values().any(|s| s.status == SlotStatus::Retrying)
    }

    pub fn drain_single_retries(&mut self) {
        if self.single_retry_rxs.is_empty() {
            return;
        }

        let rxs = std::mem::take(&mut self.single_retry_rxs);
        let mut events = Vec::new();
        let mut alive_rxs = Vec::new();

        for rx in rxs {
            let mut keep = true;
            loop {
                match rx.try_recv() {
                    Ok(ev) => {
                        let is_terminal = matches!(
                            ev,
                            crate::engine::writer::SingleWriteEvent::Completed { .. }
                                | crate::engine::writer::SingleWriteEvent::Failed { .. }
                        );
                        events.push(ev);
                        if is_terminal {
                            keep = false;
                            break;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        keep = false;
                        break;
                    }
                }
            }
            if keep {
                alive_rxs.push(rx);
            }
        }

        self.single_retry_rxs = alive_rxs;

        let mut to_retry = Vec::new();
        for ev in events {
            match ev {
                crate::engine::writer::SingleWriteEvent::Log(msg) => self.push_log(msg),
                crate::engine::writer::SingleWriteEvent::Status {
                    disk_number,
                    message,
                } => {
                    if let Some(slot) = self.devices.get_mut(&disk_number) {
                        slot.message = message;
                    }
                }
                crate::engine::writer::SingleWriteEvent::Progress {
                    disk_number,
                    bytes_written,
                } => {
                    self.update_progress_by_number(
                        disk_number,
                        bytes_written,
                        self.write_total_bytes,
                    );
                }
                crate::engine::writer::SingleWriteEvent::Completed { disk_number } => {
                    self.retry_cancel_flags.remove(&disk_number);
                    self.mark_completed_by_number(disk_number);
                }
                crate::engine::writer::SingleWriteEvent::BeaconStarted { disk_number } => {
                    if let Some(slot) = self.devices.get_mut(&disk_number) {
                        slot.status = SlotStatus::Failed;
                        slot.message = "🚨 Beacon active: LED blinking on card reader".to_string();
                    }
                }
                crate::engine::writer::SingleWriteEvent::Failed {
                    disk_number,
                    message,
                } => {
                    to_retry.push((disk_number, message));
                }
            }
        }

        for (num, err) in to_retry {
            self.handle_write_error_for_device(num, err);
        }

        self.auto_transition_finished();
    }

    pub fn drain_benchmark(&mut self) {
        let Some(rx) = self.benchmark_rx.take() else {
            return;
        };

        let mut keep = true;
        let mut any_active = false;

        loop {
            match rx.try_recv() {
                Ok(BenchmarkEvent::Log(msg)) => {
                    self.push_log(msg);
                }
                Ok(BenchmarkEvent::PhaseChanged { disk_number, phase }) => {
                    let entry = self
                        .benchmark_drives
                        .entry(disk_number)
                        .or_insert_with(|| BenchmarkDriveState::new(disk_number));
                    entry.phase = phase;
                }
                Ok(BenchmarkEvent::Progress {
                    disk_number,
                    phase,
                    overall_progress,
                    current_speed_mbps,
                    bytes_done,
                    total_bytes,
                }) => {
                    let entry = self
                        .benchmark_drives
                        .entry(disk_number)
                        .or_insert_with(|| BenchmarkDriveState::new(disk_number));
                    entry.phase = phase;
                    entry.progress = overall_progress;
                    entry.current_speed_mbps = current_speed_mbps;
                    entry.bytes_done = bytes_done;
                    entry.total_bytes = total_bytes;
                    entry.is_active = true;
                }
                Ok(BenchmarkEvent::SampleAdded {
                    disk_number,
                    is_write,
                    speed_mbps,
                }) => {
                    let entry = self
                        .benchmark_drives
                        .entry(disk_number)
                        .or_insert_with(|| BenchmarkDriveState::new(disk_number));
                    if is_write {
                        entry.live_write_samples.push(speed_mbps);
                    } else {
                        entry.live_read_samples.push(speed_mbps);
                    }
                }
                Ok(BenchmarkEvent::Finished { disk_number, result }) => {
                    let entry = self
                        .benchmark_drives
                        .entry(disk_number)
                        .or_insert_with(|| BenchmarkDriveState::new(disk_number));
                    entry.phase = BenchmarkPhase::Done;
                    entry.progress = 1.0;
                    entry.current_speed_mbps = 0.0;
                    entry.is_active = false;
                    entry.result = Some(result);
                }
                Err(TryRecvError::Empty) => {
                    any_active = self.benchmark_drives.values().any(|d| d.is_active);
                    break;
                }
                Err(TryRecvError::Disconnected) => {
                    keep = false;
                    for drive in self.benchmark_drives.values_mut() {
                        if drive.is_active {
                            drive.is_active = false;
                            if !matches!(drive.phase, BenchmarkPhase::Done | BenchmarkPhase::Failed(_)) {
                                drive.phase = BenchmarkPhase::Done;
                                drive.progress = 1.0;
                            }
                        }
                    }
                    break;
                }
            }
        }

        if keep && (any_active || self.benchmark_active) {
            self.benchmark_rx = Some(rx);
        } else {
            self.benchmark_active = false;
            self.benchmark_cancel_flag = None;
            self.benchmark_drive_flags.clear();
        }
    }

    pub fn start_benchmark_all(&mut self) {
        if self.status == AppStatus::Running {
            self.push_log("[!] Cannot start benchmark while flashing is running");
            return;
        }
        if self.benchmark_active {
            self.push_log("[!] Benchmark is already running");
            return;
        }

        let drives: Vec<(u32, u64)> = self
            .devices
            .iter()
            .map(|(&n, s)| (n, s.info.size_bytes))
            .collect();

        if drives.is_empty() {
            self.push_log("[!] No drives available to benchmark");
            return;
        }

        self.benchmark_active = true;
        for &(n, _) in &drives {
            let entry = self
                .benchmark_drives
                .entry(n)
                .or_insert_with(|| BenchmarkDriveState::new(n));
            entry.phase = if self.benchmark_config.wipe_partitions {
                BenchmarkPhase::WipingPartitions
            } else {
                BenchmarkPhase::Writing
            };
            entry.progress = 0.0;
            entry.current_speed_mbps = 0.0;
            entry.bytes_done = 0;
            entry.total_bytes = 0;
            entry.live_write_samples.clear();
            entry.live_read_samples.clear();
            entry.result = None;
            entry.is_active = true;
        }

        let (rx, cancel_flag, drive_flags) = crate::benchmark::start_benchmark_sessions(
            drives,
            self.benchmark_config.clone(),
            self.keep_drives_offline,
        );
        self.benchmark_rx = Some(rx);
        self.benchmark_cancel_flag = Some(cancel_flag);
        self.benchmark_drive_flags = drive_flags;
        self.push_log(format!(
            "=== Starting benchmark for {} flash drive(s) ===",
            self.devices.len()
        ));
    }

    pub fn start_benchmark_single(&mut self, disk_number: u32) {
        if self.status == AppStatus::Running {
            self.push_log("[!] Cannot start benchmark while flashing is running");
            return;
        }
        let Some(slot) = self.devices.get(&disk_number) else {
            self.push_log(format!("[!] Drive #{} not found", disk_number));
            return;
        };
        let size = slot.info.size_bytes;

        self.benchmark_active = true;
        let entry = self
            .benchmark_drives
            .entry(disk_number)
            .or_insert_with(|| BenchmarkDriveState::new(disk_number));
        entry.phase = if self.benchmark_config.wipe_partitions {
            BenchmarkPhase::WipingPartitions
        } else {
            BenchmarkPhase::Writing
        };
        entry.progress = 0.0;
        entry.current_speed_mbps = 0.0;
        entry.bytes_done = 0;
        entry.total_bytes = 0;
        entry.live_write_samples.clear();
        entry.live_read_samples.clear();
        entry.result = None;
        entry.is_active = true;

        let (rx, cancel_flag, drive_flags) = crate::benchmark::start_benchmark_sessions(
            vec![(disk_number, size)],
            self.benchmark_config.clone(),
            self.keep_drives_offline,
        );
        self.benchmark_rx = Some(rx);
        self.benchmark_cancel_flag = Some(cancel_flag);
        self.benchmark_drive_flags = drive_flags;
        self.push_log(format!("[#{}] Starting dedicated benchmark…", disk_number));
    }

    pub fn stop_benchmark(&mut self) {
        if let Some(flag) = &self.benchmark_cancel_flag {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        for flag in self.benchmark_drive_flags.values() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.benchmark_active = false;
        self.benchmark_rx = None;
        self.benchmark_cancel_flag = None;
        self.benchmark_drive_flags.clear();
        for drive in self.benchmark_drives.values_mut() {
            if drive.is_active {
                drive.is_active = false;
                drive.phase = BenchmarkPhase::Cancelled;
            }
        }
        self.return_devices_online();
        self.push_log("Benchmark cancelled by user");
    }

    /// Cancel the benchmark on a single drive without affecting the others
    /// (important in Sequential mode, where a shared flag used to abort everything).
    pub fn stop_benchmark_single(&mut self, disk_number: u32) {
        if let Some(flag) = self.benchmark_drive_flags.get(&disk_number) {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(drive) = self.benchmark_drives.get_mut(&disk_number) {
            drive.is_active = false;
            drive.phase = BenchmarkPhase::Cancelled;
        }
        self.release_drive_after_operation(disk_number);
        self.push_log(format!("[#{}] Benchmark cancelled by user", disk_number));
        if !self.benchmark_drives.values().any(|d| d.is_active) {
            self.benchmark_active = false;
        }
    }

    pub fn handle_write_error_for_device(&mut self, disk_number: u32, message: String) {
        let (should_retry, attempt, max) = if let Some(slot) = self.devices.get_mut(&disk_number) {
            slot.retry_count += 1;
            slot.bytes_written = 0;
            slot.progress = 0.0;
            if slot.retry_count <= slot.max_retries {
                slot.status = SlotStatus::Retrying;
                slot.message = format!("Auto-retry ({}/{})…", slot.retry_count, slot.max_retries);
                (true, slot.retry_count, slot.max_retries)
            } else {
                slot.status = SlotStatus::Failed;
                slot.message = format!("Failed ({} retries): {}", slot.max_retries, message);
                (true, slot.retry_count, slot.max_retries)
            }
        } else {
            (false, 0, 0)
        };

        if should_retry {
            self.push_log(format!(
                "[#{}] Error: {}. Starting isolated retry ({}/{})…",
                disk_number, message, attempt, max
            ));
            self.start_single_drive_retry(disk_number);
        } else {
            self.push_log(format!(
                "[!] [#{}] Permanently failed after {} retries: {}",
                disk_number, max, message
            ));
            self.auto_transition_finished();
        }
    }

    pub fn start_single_drive_retry(&mut self, disk_number: u32) {
        let Some(image_path) = self.image_path.as_ref().map(|p| p.display().to_string()) else {
            return;
        };
        let total = self.write_total_bytes;
        let attempt = self.devices.get(&disk_number).map(|s| s.retry_count).unwrap_or(1);
        let max = self.devices.get(&disk_number).map(|s| s.max_retries).unwrap_or(3);

        if let Some(slot) = self.devices.get_mut(&disk_number) {
            slot.status = SlotStatus::Retrying;
            slot.progress = 0.0;
            slot.bytes_written = 0;
            slot.message = format!("Retrying ({}/{})…", attempt, max);
        }

        let cancel_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.retry_cancel_flags.insert(disk_number, cancel_flag.clone());

        let rx = crate::engine::writer::start_single_drive_write(
            disk_number,
            image_path,
            total,
            attempt,
            max,
            cancel_flag,
        );
        self.single_retry_rxs.push(rx);
    }

    pub fn stop_beacon(&mut self, disk_number: u32) {
        if let Some(flag) = self.retry_cancel_flags.remove(&disk_number) {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(slot) = self.devices.get_mut(&disk_number) {
            slot.message = "Beacon stopped".to_string();
            slot.status = SlotStatus::Failed;
        }
        self.push_log(format!("[#{}] Beacon stopped by user", disk_number));
        self.auto_transition_finished();
    }

    pub fn flash_single_device(&mut self, disk_number: u32) {
        if self.image_path.is_none() {
            self.push_log("[!] Select an image first");
            return;
        }
        if self.image_sha256.is_none() {
            self.push_log("[!] SHA-256 not yet computed");
            return;
        }
        if self.status == AppStatus::Running {
            self.push_log("[!] An operation is already in progress");
            return;
        }

        let Some(slot) = self.devices.get_mut(&disk_number) else {
            return;
        };

        slot.status = SlotStatus::Writing;
        slot.progress = 0.0;
        slot.bytes_written = 0;
        slot.retry_count = 0;
        slot.message = "Flashing single drive…".to_string();

        self.status = AppStatus::Running;
        self.write_total_bytes = self.image_size;
        self.write_started_at = Some(Instant::now());
        self.write_elapsed_final = None;
        self.push_log(format!("[#{}] Starting dedicated flashing for single drive…", disk_number));

        self.start_single_drive_retry(disk_number);
    }

    pub fn manual_retry_device(&mut self, disk_number: u32) {
        if let Some(slot) = self.devices.get_mut(&disk_number) {
            slot.retry_count = 0;
            slot.status = SlotStatus::Retrying;
            slot.progress = 0.0;
            slot.bytes_written = 0;
            slot.message = "Manual retry started…".to_string();
        }
        if self.status == AppStatus::Finished {
            self.status = AppStatus::Running;
        }
        self.push_log(format!("[#{}] Manual retry initiated by user", disk_number));
        self.start_single_drive_retry(disk_number);
    }

    /// Applies the post-operation device policy. With `keep_drives_offline`
    /// (default) Windows drives remain in Offline state, partitions stay
    /// unmounted and Windows cannot modify GPT / mount Linux image volumes.
    pub fn release_drive_after_operation(&mut self, disk_number: u32) {
        if self.keep_drives_offline {
            let _ = crate::engine::unmount_all_volumes_on_disk(disk_number);
            match crate::engine::set_disk_offline(disk_number, true) {
                Ok(()) => self.push_log(format!(
                    "[#{}] kept offline & unmounted (Windows GPT protection)",
                    disk_number
                )),
                Err(e) => self.push_log(format!(
                    "[#{}] failed to keep offline: {}",
                    disk_number, e
                )),
            }
        } else {
            match crate::engine::set_disk_offline(disk_number, false) {
                Ok(()) => self.push_log(format!("[#{}] back online", disk_number)),
                Err(e) => self.push_log(format!(
                    "[#{}] failed to bring online: {}",
                    disk_number, e
                )),
            }
        }
    }

    /// Called at the end of a batch. Respects the "keep drives offline" policy.
    pub fn return_devices_online(&mut self) {
        let numbers: Vec<u32> = self.devices.keys().copied().collect();
        for n in numbers {
            if let Some(slot) = self.devices.get(&n) {
                if slot.status == SlotStatus::Retrying {
                    continue;
                }
            }
            self.release_drive_after_operation(n);
        }
    }

    /// Explicit operator action to bring drives back online (used by the
    /// GUI/TUI "Bring online" action when offline protection is enabled).
    pub fn bring_devices_online(&mut self) {
        let numbers: Vec<u32> = self.devices.keys().copied().collect();
        for n in numbers {
            match crate::engine::set_disk_offline(n, false) {
                Ok(()) => self.push_log(format!("[#{}] back online", n)),
                Err(e) => self.push_log(format!("[#{}] failed to bring online: {}", n, e)),
            }
        }
    }

    pub fn auto_transition_finished(&mut self) {
        if self.status != AppStatus::Running || self.devices.is_empty() {
            return;
        }
        if self.write_rx.is_some() || self.prepare_rx.is_some() || self.has_active_retries() {
            return;
        }
        let all_done = self
            .devices
            .values()
            .all(|s| matches!(s.status, SlotStatus::Done | SlotStatus::Failed));
        if all_done {
            self.return_devices_online();
            self.write_elapsed_final = self.write_started_at.map(|t| t.elapsed().as_secs_f64());
            self.status = AppStatus::Finished;
            self.push_log("=== Flashing batch finished ===");
        }
    }

    // --- Действия пользователя ---

    pub fn start_write_flow(&mut self) {
        if self.image_path.is_none() {
            self.push_log("[!] Select an image first (I)");
            return;
        }
        if self.image_sha256.is_none() {
            self.push_log("[!] SHA-256 not yet computed");
            return;
        }

        let device_numbers = self.ready_device_numbers();
        if device_numbers.is_empty() {
            self.push_log("[!] No devices in Ready state");
            return;
        }
        if device_numbers.len() < self.target_count {
            self.push_log(format!(
                "[!] Need {} devices, ready {}",
                self.target_count,
                device_numbers.len()
            ));
            return;
        }

        if self.status == AppStatus::Running || self.prepare_rx.is_some() {
            self.push_log("[!] Operation already in progress");
            return;
        }

        let image_path = self.image_path.as_ref().unwrap().display().to_string();
        let total = self.image_size;

        self.status = AppStatus::Running;
        self.write_total_bytes = total;
        self.write_started_at = None;
        self.push_log(format!("Preparing {} devices…", device_numbers.len()));

        let (tx, rx) = channel();
        self.prepare_rx = Some(rx);

        thread::spawn(move || prepare_and_start(tx, device_numbers, image_path, total));
    }

    pub fn save_current_image_to_catalog(&mut self, size_bytes: u64, sha256: String) {
        let (Some(work_name), Some(path)) =
            (self.image_work_name.clone(), self.image_path.clone())
        else {
            return;
        };

        self.catalog.upsert(ImageEntry {
            work_name,
            path,
            size_bytes,
            sha256,
            added_at_unix: unix_now(),
        });

        match self.catalog.save(&self.catalog_path) {
            Ok(()) => self.push_log("Image added to catalog"),
            Err(e) => self.push_log(format!("[!] Catalog save failed: {}", e)),
        }
    }

    pub fn refresh_file_picker_entries(&mut self) {
        let mut entries = Vec::new();
        if let Some(parent) = self.file_picker_dir.parent() {
            entries.push(FilePickerItem {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                is_dir: true,
                size: 0,
            });
        }

        if let Ok(rd) = std::fs::read_dir(&self.file_picker_dir) {
            let mut items = Vec::new();
            for entry in rd.flatten() {
                let path = entry.path();
                let file_name = entry.file_name().to_string_lossy().to_string();
                if file_name.starts_with('.') {
                    continue;
                }
                let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                let size = if is_dir {
                    0
                } else {
                    entry.metadata().map(|m| m.len()).unwrap_or(0)
                };

                if !is_dir && self.file_picker_mode != FilePickerMode::ImportFolder {
                    let ext = path
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    if !["img", "iso", "raw", "bin"].contains(&ext.as_str()) {
                        continue;
                    }
                }

                items.push(FilePickerItem {
                    name: file_name,
                    path,
                    is_dir,
                    size,
                });
            }

            items.sort_by(|a, b| match (a.is_dir, b.is_dir) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            });

            entries.extend(items);
        }

        self.file_picker_entries = entries;
        if self.file_picker_selected >= self.file_picker_entries.len() {
            self.file_picker_selected = 0;
        }
    }

    pub fn open_builtin_file_picker(&mut self, mode: FilePickerMode) {
        self.file_picker_mode = mode;
        self.refresh_file_picker_entries();
        self.screen = Screen::FilePicker;
    }

    pub fn select_image_path(&mut self, path: PathBuf, save_to_catalog: bool) {
        if !path.exists() {
            self.push_log(format!("[!] File not found: {}", path.display()));
            return;
        }

        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        self.image_path = Some(path.clone());
        self.image_size = size;

        let work_name = self
            .find_catalog_entry_by_path(&path)
            .map(|e| e.work_name.clone())
            .unwrap_or_else(|| {
                path.file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "image".to_string())
            });

        self.image_work_name = Some(work_name.clone());

        if let Some(entry) = self.find_catalog_entry_by_path(&path).cloned() {
            self.image_sha256 = Some(entry.sha256);
            self.image_hash_progress = None;
            self.hash_job = None;
            self.push_log(format!(
                "Loaded from catalog: {} ({:.2} GB, SHA-256 ready)",
                entry.work_name,
                size as f64 / 1e9
            ));
            self.screen = Screen::Main;
            return;
        }

        self.image_sha256 = None;
        self.image_hash_progress = None;
        self.push_log(format!(
            "Selected image: {} ({:.2} GB), computing SHA-256…",
            path.display(),
            size as f64 / 1e9
        ));
        self.hash_job = Some(HashJob {
            rx: compute_sha256_async(path.display().to_string()),
            save_to_catalog,
        });
        self.screen = Screen::Main;
    }

    pub fn apply_add_image_path(&mut self, path: PathBuf) {
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let default_name = self
            .find_catalog_entry_by_path(&path)
            .map(|e| e.work_name.clone())
            .unwrap_or_else(|| {
                path.file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            });

        self.pending_image_path = Some(path.clone());
        self.pending_image_size = size;
        self.input_buffer = default_name;
        self.screen = Screen::AddImageName;
        self.push_log(format!(
            "Adding image: {} ({:.2} GB)",
            path.display(),
            size as f64 / 1e9
        ));
    }

    pub fn apply_ephemeral_image_path(&mut self, path: PathBuf) {
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "image".to_string());

        self.image_path = Some(path.clone());
        self.image_size = size;
        self.image_work_name = Some(name.clone());
        self.image_sha256 = None;
        self.image_hash_progress = None;

        self.push_log(format!(
            "Opened once: {} ({:.2} GB)",
            path.display(),
            size as f64 / 1e9
        ));
        self.hash_job = Some(HashJob {
            rx: compute_sha256_async(path.display().to_string()),
            save_to_catalog: false,
        });

        self.screen = Screen::Main;
    }

    pub fn apply_import_folder(&mut self, folder: PathBuf) {
        self.push_log(format!("[import] folder: {}", folder.display()));
        self.import_job = Some(spawn_folder_import(folder));
        self.screen = Screen::Main;
    }

    pub fn open_add_file_dialog(&mut self) {
        if let Some(path) = crate::picker::pick_image_file() {
            self.apply_add_image_path(path);
        } else {
            self.open_builtin_file_picker(FilePickerMode::AddImage);
        }
    }

    pub fn open_ephemeral_file_dialog(&mut self) {
        if let Some(path) = crate::picker::pick_image_file() {
            self.apply_ephemeral_image_path(path);
        } else {
            self.open_builtin_file_picker(FilePickerMode::OpenOnce);
        }
    }

    pub fn open_import_folder_dialog(&mut self) {
        if self.import_job.is_some() {
            self.push_log("[!] Import already in progress");
            return;
        }
        if let Some(folder) = crate::picker::pick_image_folder() {
            self.apply_import_folder(folder);
        } else {
            self.open_builtin_file_picker(FilePickerMode::ImportFolder);
        }
    }

    pub fn delete_selected_from_catalog(&mut self) {
        let idx = self.image_select_index;
        let Some(entry) = self.catalog.images.get(idx) else {
            return;
        };
        let name = entry.work_name.clone();

        if self.catalog.remove_by_name(&name) {
            match self.catalog.save(&self.catalog_path) {
                Ok(()) => self.push_log(format!("Removed: {}", name)),
                Err(e) => self.push_log(format!("[!] Catalog: {}", e)),
            }
            if self.image_select_index >= self.catalog.images.len() && self.image_select_index > 0 {
                self.image_select_index -= 1;
            }
        }
    }

    pub fn start_rename_selected(&mut self) {
        let idx = self.image_select_index;
        let Some(entry) = self.catalog.images.get(idx) else {
            return;
        };
        self.input_buffer = entry.work_name.clone();
        self.rename_target_index = Some(idx);
        self.screen = Screen::RenameImage;
    }

    pub fn commit_rename(&mut self) {
        let new_name = self.input_buffer.trim().to_string();
        if new_name.is_empty() {
            return;
        }
        let Some(idx) = self.rename_target_index.take() else {
            return;
        };
        let Some(old_name) = self.catalog.images.get(idx).map(|e| e.work_name.clone()) else {
            self.screen = Screen::ImageSelect;
            return;
        };

        match self.rename_in_catalog(&old_name, &new_name) {
            Ok(()) => {
                match self.catalog.save(&self.catalog_path) {
                    Ok(()) => self.push_log(format!("Renamed '{}' → '{}'", old_name, new_name)),
                    Err(e) => self.push_log(format!("[!] Catalog: {}", e)),
                }
                self.screen = Screen::ImageSelect;
            }
            Err(e) => {
                self.push_log(format!("[!] {}", e));
                self.rename_target_index = Some(idx);
            }
        }
        self.input_buffer.clear();
    }

    pub fn commit_new_image(&mut self) {
        let work_name = self.input_buffer.trim().to_string();
        if work_name.is_empty() {
            return;
        }
        let Some(path) = self.pending_image_path.take() else {
            return;
        };

        self.image_path = Some(path.clone());
        self.image_size = self.pending_image_size;
        self.image_work_name = Some(work_name.clone());
        self.image_sha256 = None;
        self.image_hash_progress = None;

        self.push_log(format!("Computing SHA-256 for '{}'…", work_name));
        self.hash_job = Some(HashJob {
            rx: compute_sha256_async(path.display().to_string()),
            save_to_catalog: true,
        });

        self.screen = Screen::Main;
        self.input_buffer.clear();
    }

    pub fn load_image_from_cli(&mut self, path: PathBuf) {
        if !path.exists() {
            self.push_log(format!("[!] File not found: {}", path.display()));
            return;
        }
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        self.image_path = Some(path.clone());
        self.image_size = size;

        if let Some(entry) = self.find_catalog_entry_by_path(&path).cloned() {
            self.image_work_name = Some(entry.work_name.clone());
            self.image_sha256 = Some(entry.sha256);
            self.push_log(format!(
                "Found in catalog: {} (SHA-256 ready)",
                entry.work_name
            ));
            return;
        }

        self.push_log(format!(
            "Computing SHA-256: {} ({:.2} GB)…",
            path.display(),
            size as f64 / 1e9
        ));
        self.hash_job = Some(HashJob {
            rx: compute_sha256_async(path.display().to_string()),
            save_to_catalog: false,
        });
    }
}

fn prepare_and_start(
    tx: std::sync::mpsc::Sender<PrepareResult>,
    device_numbers: Vec<u32>,
    image_path: String,
    total: u64,
) {
    let mut opened: Vec<(u32, std::fs::File)> = Vec::new();

    for n in device_numbers {
        let _ = tx.send(PrepareResult::Log(format!("[#{}] unmounting volumes…", n)));
        match crate::engine::unmount_all_volumes_on_disk(n) {
            Ok(0) => {
                let _ = tx.send(PrepareResult::Log(format!("[#{}] no volumes", n)));
            }
            Ok(c) => {
                let _ = tx.send(PrepareResult::Log(format!(
                    "[#{}] volumes unmounted: {}",
                    n, c
                )));
            }
            Err(e) => {
                let _ = tx.send(PrepareResult::Log(format!(
                    "[#{}] unmount error: {}",
                    n, e
                )));
            }
        }

        let _ = tx.send(PrepareResult::Log(format!("[#{}] setting offline…", n)));
        if let Err(e) = crate::engine::set_disk_offline(n, true) {
            let _ = tx.send(PrepareResult::Log(format!(
                "[!] #{} offline failed: {}",
                n, e
            )));
        }

        match crate::engine::open_drive_write(n) {
            Ok(f) => {
                let _ = tx.send(PrepareResult::Log(format!("[#{}] opened for write", n)));
                opened.push((n, f));
            }
            Err(e) => {
                let _ = tx.send(PrepareResult::Log(format!(
                    "[!] #{} open failed: {}",
                    n, e
                )));
            }
        }
    }

    if opened.is_empty() {
        let _ = tx.send(PrepareResult::Failed("no devices opened".into()));
        return;
    }

    let opened_numbers: Vec<u32> = opened.iter().map(|(n, _)| *n).collect();
    let files_count = opened.len();
    let files: Vec<std::fs::File> = opened.into_iter().map(|(_, f)| f).collect();

    let write_rx = start_write(image_path, files, total);
    let _ = tx.send(PrepareResult::Ready {
        write_rx,
        opened_numbers,
        files_count,
    });
}

fn timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    format!("[{}s]", d.as_secs())
}
