use std::io::{self, Stdout};
use std::time::{Duration, Instant};

use ratatui::{
    backend::CrosstermBackend,
    crossterm::{
        event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
        execute,
        terminal::{
            disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen, SetTitle,
        },
    },
    Terminal,
};

use mass_usb_flasher::app::{AppState, AppStatus, FilePickerMode, Screen};
use mass_usb_flasher::catalog::Catalog;
use mass_usb_flasher::common::{
    compute_window_title, ensure_elevated, normalize_key, parse_args, parse_target_count_arg,
    AutomountGuard,
};
use mass_usb_flasher::device::watcher::{DeviceFilter, WatcherConfig, WatcherHandle};
use mass_usb_flasher::i18n::{VERSION, WATERMARK, WATERMARK_URL};
use mass_usb_flasher::taskbar::Taskbar;
use mass_usb_flasher::ui;

const WATCHER_POLL_INTERVAL: Duration = Duration::from_millis(500);
const MAX_DISKS: u32 = 16;
const USB_MIN_SIZE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const USB_MAX_SIZE_BYTES: u64 = 128 * 1024 * 1024 * 1024;
const EVENT_POLL_TIMEOUT: Duration = Duration::from_millis(100);
const TASKBAR_UPDATE_INTERVAL: Duration = Duration::from_millis(100);

fn main() -> io::Result<()> {
    install_panic_hook();

    if !ensure_elevated(false) {
        eprintln!("[!] Administrator rights required. Run as administrator.");
        std::process::exit(1);
    }

    let mut app = TuiRuntime::new();

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = app.run(&mut terminal);

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();

    if res.is_ok() {
        print_final_log(&app.state);
    }
    print_watermark_clickable();

    res
}

/// Owns the TUI event loop state and runtime resources (watcher, taskbar,
/// Windows automount guard). Keeping this out of free functions makes control
/// flow and teardown explicit.
struct TuiRuntime {
    state: AppState,
    watcher: WatcherHandle,
    taskbar: Taskbar,
    automount: Option<AutomountGuard>,
    last_title: String,
    last_taskbar_update: Instant,
    last_taskbar_pct: i32,
}

impl TuiRuntime {
    fn new() -> Self {
        let mut state = AppState::new();

        if let Some(n) = parse_target_count_arg() {
            state.set_target_count(n);
        }

        let keep_offline = state.keep_drives_offline;
        let automount = Self::apply_automount(&mut state, keep_offline);

        state.catalog = Catalog::load_or_default(&state.catalog_path);
        state.push_log(format!(
            "Catalog loaded: {} entries ({})",
            state.catalog.images.len(),
            state.catalog_path.display()
        ));

        let watcher = mass_usb_flasher::device::watcher::spawn(WatcherConfig {
            poll_interval: WATCHER_POLL_INTERVAL,
            max_disks: MAX_DISKS,
            filter: DeviceFilter {
                usb_only: true,
                min_size_bytes: USB_MIN_SIZE_BYTES,
                max_size_bytes: USB_MAX_SIZE_BYTES,
            },
        });

        if let Some(path) = parse_args() {
            state.load_image_from_cli(path);
        }

        Self {
            state,
            watcher,
            taskbar: Taskbar::new(),
            automount,
            last_title: String::new(),
            last_taskbar_update: Instant::now(),
            last_taskbar_pct: -1,
        }
    }

    fn apply_automount(state: &mut AppState, keep_offline: bool) -> Option<AutomountGuard> {
        match AutomountGuard::apply(keep_offline) {
            Ok(guard) => {
                if cfg!(windows) {
                    state.push_log(guard.summary(keep_offline));
                }
                Some(guard)
            }
            Err(e) => {
                state.push_log(format!("[!] Windows automount setup failed: {}", e));
                None
            }
        }
    }

    fn set_keep_offline(&mut self, keep: bool) {
        self.state.keep_drives_offline = keep;
        self.automount = None;
        self.automount = Self::apply_automount(&mut self.state, keep);
        let status = if keep { "ON" } else { "OFF" };
        self.state
            .push_log(format!("Keep drives offline: {}", status));
    }

    fn run(&mut self, terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> io::Result<()> {
        self.sync_window_title()?;

        loop {
            self.tick(terminal)?;

            if event::poll(EVENT_POLL_TIMEOUT)? {
                if let Event::Key(key) = event::read()? {
                    if self.handle_key(key) {
                        break;
                    }
                }
            }
        }

        self.taskbar.clear();
        Ok(())
    }

    fn tick(&mut self, terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> io::Result<()> {
        self.state.drain_device_events(&self.watcher);
        self.state.drain_hash_job();
        self.state.drain_import_job();
        self.state.drain_prepare();
        self.state.drain_write();
        self.state.drain_single_retries();
        self.state.auto_transition_finished();

        terminal.draw(|frame| ui::render(frame, &self.state))?;

        self.sync_window_title()?;
        self.update_taskbar();
        Ok(())
    }

    fn sync_window_title(&mut self) -> io::Result<()> {
        let title = compute_window_title(&self.state);
        if title == self.last_title {
            return Ok(());
        }
        self.last_title = title;
        let mut out = io::stdout();
        execute!(out, SetTitle(&self.last_title))?;
        Ok(())
    }

    fn update_taskbar(&mut self) {
        if self.last_taskbar_update.elapsed() < TASKBAR_UPDATE_INTERVAL {
            return;
        }

        let total = self.state.write_total_bytes;
        let done = self.state.slowest_bytes_written();
        if total > 0 && self.state.status == AppStatus::Running {
            let pct = ((done as f64 / total as f64) * 100.0)
                .clamp(0.0, 100.0)
                .round() as i32;
            if pct != self.last_taskbar_pct {
                self.taskbar.set(done, total);
                self.last_taskbar_pct = pct;
            }
        } else if self.last_taskbar_pct >= 0 {
            self.taskbar.clear();
            self.last_taskbar_pct = -1;
        }
        self.last_taskbar_update = Instant::now();
    }

    fn handle_key(&mut self, key: KeyEvent) -> bool {
        if key.kind != KeyEventKind::Press {
            return false;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(
                key.code,
                KeyCode::Char('c') | KeyCode::Char('C') | KeyCode::Char('с') | KeyCode::Char('С')
            )
        {
            return true;
        }

        match self.state.screen {
            Screen::Main => self.handle_key_main(key),
            Screen::ImageSelect => self.handle_key_image_select(key),
            Screen::AddImageName => self.handle_key_add_name(key),
            Screen::RenameImage => self.handle_key_rename(key),
            Screen::Help => self.handle_key_help(key),
            Screen::FilePicker => self.handle_key_file_picker(key),
        }
    }

    fn handle_key_main(&mut self, key: KeyEvent) -> bool {
        if self.state.status == AppStatus::Finished
            && matches!(key.code, KeyCode::Enter | KeyCode::Char(' '))
        {
            self.state.reset_to_idle();
            return false;
        }

        match key.code {
            KeyCode::Char('+') | KeyCode::Char('=') => {
                self.state.increase_target();
                self.state
                    .push_log(format!("Target: {}", self.state.target_count));
                return false;
            }
            KeyCode::Char('-') => {
                self.state.decrease_target();
                self.state
                    .push_log(format!("Target: {}", self.state.target_count));
                return false;
            }
            _ => {}
        }

        let KeyCode::Char(c) = key.code else {
            return false;
        };
        match normalize_key(c) {
            'q' => return true,
            's' => self.state.start_write_flow(),
            'r' => self.state.reset_to_idle(),
            'i' => {
                self.state.screen = Screen::ImageSelect;
                self.state.image_select_index = 0;
                self.state.pending_image_path = None;
                self.state.push_log("Image catalog opened");
            }
            'h' => self.state.screen = Screen::Help,
            'l' => {
                self.state.lang = self.state.lang.toggle();
                let msg = format!("Language: {}", self.state.lang.code());
                self.state.push_log(msg);
            }
            'k' => {
                let next = !self.state.keep_drives_offline;
                self.set_keep_offline(next);
            }
            'u' => self.state.bring_devices_online(),
            _ => {}
        }
        false
    }

    fn handle_key_image_select(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc => self.state.screen = Screen::Main,
            KeyCode::Up => {
                self.state.image_select_index = self.state.image_select_index.saturating_sub(1);
            }
            KeyCode::Down => {
                let count = self.state.catalog.images.len();
                if count > 0 && self.state.image_select_index + 1 < count {
                    self.state.image_select_index += 1;
                }
            }
            KeyCode::Enter => {
                let idx = self.state.image_select_index;
                if idx < self.state.catalog.images.len() {
                    match self.state.select_image_from_catalog(idx) {
                        Ok(()) => {
                            let name = self.state.image_work_name.clone().unwrap_or_default();
                            self.state.push_log(format!("Selected: {}", name));
                            self.state.screen = Screen::Main;
                        }
                        Err(e) => self.state.push_log(format!("[!] {}", e)),
                    }
                }
            }
            KeyCode::Char(c) => match normalize_key(c) {
                'a' => self.state.open_add_file_dialog(),
                'b' => self
                    .state
                    .open_builtin_file_picker(FilePickerMode::AddImage),
                'o' => self.state.open_ephemeral_file_dialog(),
                'd' => self.state.delete_selected_from_catalog(),
                'r' => self.state.start_rename_selected(),
                'f' => self.state.open_import_folder_dialog(),
                _ => {}
            },
            _ => {}
        }
        false
    }

    fn handle_key_file_picker(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Up => {
                self.state.file_picker_selected = self.state.file_picker_selected.saturating_sub(1);
            }
            KeyCode::Down => {
                if !self.state.file_picker_entries.is_empty()
                    && self.state.file_picker_selected + 1 < self.state.file_picker_entries.len()
                {
                    self.state.file_picker_selected += 1;
                }
            }
            KeyCode::PageUp => {
                self.state.file_picker_selected =
                    self.state.file_picker_selected.saturating_sub(10);
            }
            KeyCode::PageDown => {
                if !self.state.file_picker_entries.is_empty() {
                    self.state.file_picker_selected = (self.state.file_picker_selected + 10)
                        .min(self.state.file_picker_entries.len().saturating_sub(1));
                }
            }
            KeyCode::Backspace => {
                if let Some(parent) = self.state.file_picker_dir.parent() {
                    self.state.file_picker_dir = parent.to_path_buf();
                    self.state.file_picker_selected = 0;
                    self.state.refresh_file_picker_entries();
                }
            }
            KeyCode::Enter => {
                if let Some(item) = self
                    .state
                    .file_picker_entries
                    .get(self.state.file_picker_selected)
                    .cloned()
                {
                    if item.is_dir {
                        self.state.file_picker_dir = item.path;
                        self.state.file_picker_selected = 0;
                        self.state.refresh_file_picker_entries();
                    } else {
                        match self.state.file_picker_mode {
                            FilePickerMode::AddImage => self.state.apply_add_image_path(item.path),
                            FilePickerMode::OpenOnce => {
                                self.state.apply_ephemeral_image_path(item.path)
                            }
                            FilePickerMode::ImportFolder => {}
                        }
                    }
                }
            }
            KeyCode::Char(' ')
                if self.state.file_picker_mode == FilePickerMode::ImportFolder =>
            {
                let dir = self.state.file_picker_dir.clone();
                self.state.apply_import_folder(dir);
            }
            KeyCode::Esc => self.state.screen = Screen::ImageSelect,
            _ => {}
        }
        false
    }

    fn handle_key_help(&mut self, key: KeyEvent) -> bool {
        if matches!(key.code, KeyCode::Char(_) | KeyCode::Esc | KeyCode::Enter) {
            self.state.screen = Screen::Main;
        }
        false
    }

    fn handle_key_add_name(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc => {
                self.state.pending_image_path = None;
                self.state.input_buffer.clear();
                self.state.screen = Screen::ImageSelect;
            }
            KeyCode::Enter => self.state.commit_new_image(),
            KeyCode::Backspace => {
                self.state.input_buffer.pop();
            }
            KeyCode::Char(c) => push_name_char(&mut self.state, c),
            _ => {}
        }
        false
    }

    fn handle_key_rename(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc => {
                self.state.rename_target_index = None;
                self.state.input_buffer.clear();
                self.state.screen = Screen::ImageSelect;
            }
            KeyCode::Enter => self.state.commit_rename(),
            KeyCode::Backspace => {
                self.state.input_buffer.pop();
            }
            KeyCode::Char(c) => push_name_char(&mut self.state, c),
            _ => {}
        }
        false
    }
}

fn push_name_char(state: &mut AppState, c: char) {
    if (c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
        && state.input_buffer.len() < 64
    {
        state.input_buffer.push(c);
    }
}

fn print_final_log(state: &AppState) {
    println!(
        "\n=== Final log ({} lines, last 40) ===",
        state.log.len()
    );
    for line in state.log.iter().rev().take(40).collect::<Vec<_>>().iter().rev() {
        println!("{}", line);
    }
}

fn print_watermark_clickable() {
    println!();
    println!(
        "\x1b]8;;{}\x1b\\{}\x1b]8;;\x1b\\  ·  Mass USB Flasher v{}",
        WATERMARK_URL, WATERMARK, VERSION
    );
    println!(
        "Link: \x1b]8;;{}\x1b\\{}\x1b]8;;\x1b\\",
        WATERMARK_URL, WATERMARK_URL
    );
}

fn install_panic_hook() {
    let original = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        original(info);
    }));
}
