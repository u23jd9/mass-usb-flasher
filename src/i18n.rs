//! Локализация интерфейса.
//! Английский — по умолчанию, русский — переключается клавишей L.

macro_rules! i18n {
    (
        $(
            $name:ident = $en:literal / $ru:literal
        ),* $(,)?
    ) => {
        pub struct T {
            $(pub $name: &'static str,)*
        }
        pub const EN: T = T { $($name: $en,)* };
        pub const RU: T = T { $($name: $ru,)* };
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Ru,
}

impl Default for Lang {
    fn default() -> Self {
        Lang::En
    }
}

impl Lang {
    pub fn toggle(self) -> Self {
        match self {
            Lang::En => Lang::Ru,
            Lang::Ru => Lang::En,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "EN",
            Lang::Ru => "RU",
        }
    }

    pub fn t(self) -> &'static T {
        match self {
            Lang::En => &EN,
            Lang::Ru => &RU,
        }
    }

    /// Detect the initial language from the OS locale. The user can still switch
    /// manually afterwards (L key / 🌐 button). macOS GUI apps usually don't get
    /// LANG set, so we read `AppleLocale` via `defaults`; Linux uses LANG/LC_*.
    pub fn from_system() -> Self {
        let locale = std::env::var("LC_ALL")
            .or_else(|_| std::env::var("LC_MESSAGES"))
            .or_else(|_| std::env::var("LANG"))
            .ok()
            .filter(|s| !s.is_empty() && s != "C" && s != "POSIX")
            .or_else(|| {
                #[cfg(target_os = "macos")]
                {
                    std::process::Command::new("defaults")
                        .args(["read", "-g", "AppleLocale"])
                        .output()
                        .ok()
                        .filter(|o| o.status.success())
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                }
                #[cfg(not(target_os = "macos"))]
                {
                    None
                }
            })
            .unwrap_or_default();
        let code = locale
            .split(['_', '-', '.'])
            .next()
            .unwrap_or("")
            .to_lowercase();
        match code.as_str() {
            "ru" => Lang::Ru,
            _ => Lang::En,
        }
    }
}

i18n! {
    // Статусы (верхний заголовок)
    status_idle = "Idle" / "Ожидание",
    status_waiting = "Waiting for devices" / "Ожидание устройств",
    status_ready = "Ready" / "Готов",
    status_running = "Running" / "Работа",
    status_finished = "Finished" / "Завершено",

    // Статусы слотов
    slot_waiting = "Waiting" / "Ожидание",
    slot_ready = "Ready" / "Готов",
    slot_writing = "Writing" / "Запись",
    slot_verifying = "Verifying" / "Проверка",
    slot_formatting = "Formatting" / "Формат",
    slot_done = "Done" / "Готово",
    slot_failed = "FAILED" / "ОШИБКА",
    slot_retrying = "Retrying" / "Повтор",

    // Лейблы header
    lbl_status = "Status:" / "Статус:",
    lbl_target = "Target:" / "Цель:",
    lbl_min = "Min:" / "Мин:",
    lbl_max = "Max:" / "Макс:",
    lbl_image = "Image:" / "Образ:",
    lbl_sha256 = "SHA256:" / "SHA256:",
    lbl_elapsed = "Elapsed:" / "Время:",
    lbl_speed = "Speed:" / "Скорость:",
    lbl_written = "Written:" / "Записано:",
    lbl_offline = "Offline:" / "Офлайн:",
    offline_on = "ON" / "ВКЛ",
    offline_off = "OFF" / "ВЫКЛ",
    speed_total = "MB/s total" / "МБ/с суммарно",
    speed_per_device = "MB/s per device" / "МБ/с на устройство",

    // Строка образа
    image_none = "--- not selected (press I) ---" / "--- не выбран (нажми I) ---",
    image_no_name = "(unnamed)" / "(без названия)",
    sha_computing = "computing…" / "вычисляется…",
    sha_starting = "starting…" / "запускается…",
    target_extras_fmt = " (found {}, extras untouched)" / " (найдено {}, лишние не трогаем)",

    // Footer & Actions
    fk_open = "Open" / "Образ",
    fk_start = "Start" / "Старт",
    fk_help = "Help" / "Справка",
    fk_target = "Target" / "Цель",
    fk_lang = "Lang" / "Язык",
    fk_quit = "Quit" / "Выход",
    fk_reset = "Ready" / "Сброс",
    fk_offline = "Offline" / "Офлайн",
    status_finished_hint = "Batch finished! Press [R/Enter] to switch back to Ready/Idle" / "Партия завершена! Нажмите [R/Enter] для сброса в Готово/Ожидание",

    // Заголовки таблицы
    th_id = "ID" / "ID",
    th_path = "Path" / "Путь",
    th_size = "Size (GB)" / "Размер (ГБ)",
    th_product = "Product" / "Модель",
    th_serial = "Serial" / "Серийный",
    th_status = "Status" / "Статус",
    th_progress = "Progress" / "Прогресс",
    th_actions = "Actions" / "Действия",

    // Заголовки блоков
    title_app = "Mass USB Flasher" / "Mass USB Flasher",
    title_devices_fmt = " Devices: {} (ready: {}, need: {}) " / " Устройства: {} (готово: {}, нужно: {}) ",
    title_catalog_fmt = " Image Catalog ({}) " / " Каталог образов ({}) ",
    title_new_image = " New Image " / " Новый образ ",
    title_rename = " Rename " / " Переименование ",
    title_help = " Help " / " Справка ",

    // Каталог
    catalog_empty = "Catalog is empty. [A] add, [F] import folder." / "Каталог пуст. [A] добавить, [F] импорт папки.",
    cat_hint_enter = "Select" / "Выбрать",
    cat_hint_a = "Add" / "Добавить",
    cat_hint_o = "Open once" / "Открыть разово",
    cat_hint_f = "Import folder" / "Импорт папки",
    cat_hint_r = "Rename" / "Переименовать",
    cat_hint_d = "Delete" / "Удалить",
    cat_hint_esc = "Back" / "Назад",
    cat_col_workname = "Work Name" / "Рабочее имя",
    cat_col_size = "Size" / "Размер",
    cat_col_actions = "Actions" / "Действия",
    gui_sidebar_empty = "No images in library.\nClick 'Add' or drag-and-drop a file here." / "В библиотеке нет образов.\nНажмите «Добавить» или перетащите файл сюда.",

    // Help modal
    help_subtitle = "Mass USB Flash Drive Imaging Utility" / "Утилита массовой записи USB-накопителей",
    help_workflow = "Workflow:" / "Порядок работы:",
    help_step1 = "1. Connect target USB drives (they will appear in the table)." / "1. Подключите целевые USB-накопители (они появятся в таблице).",
    help_step2 = "2. Select an image file (Open Image or Catalog)." / "2. Выберите файл образа (Выбрать образ или Каталог).",
    help_step3 = "3. Wait for SHA-256 computation to finish." / "3. Дождитесь вычисления SHA-256.",
    help_step4 = "4. Adjust target count if needed (+/- buttons)." / "4. При необходимости измените число целей (кнопки +/-).",
    help_step5 = "5. Click [Start Flashing]." / "5. Нажмите [Запустить запись].",
    help_step6 = "6. Once write is complete, click [Ready for Next Batch] to flash the next batch!" / "6. После записи нажмите [Готово к новой партии] для следующей партии!",
    help_features = "Key Features:" / "Ключевые возможности:",
    help_feat1 = "• Zero-overhead broadcast writer using lock-free bus_writer" / "• Широковещательная запись без накладных расходов (lock-free bus_writer)",
    help_feat2 = "• Windows raw disk offline bypass (IOCTL_DISK_SET_DISK_ATTRIBUTES)" / "• Обход блокировок диска в Windows (IOCTL_DISK_SET_DISK_ATTRIBUTES)",
    help_feat3 = "• Taskbar and window progress integration" / "• Индикация прогресса в панели задач и заголовке окна",
    help_feat4 = "• Multi-language interface (EN / RU)" / "• Многоязычный интерфейс (EN / RU)",
    help_feat5 = "• Keep drives offline after flash by default (Windows: no automount, no GPT edits)" / "• Флешки остаются отмонтированными после записи по умолчанию (Windows: без автомонтирования и правки GPT)",

    // Модалки
    prompt_work_name = "Work name" / "Рабочее имя",
    prompt_new_name = "New name" / "Новое имя",
    prompt_hint = "Enter — ok, Esc — cancel" / "Enter — ок, Esc — отмена",
    modal_size = "Size:" / "Размер:",

    // Импорт
    imp_scanning_fmt = "scanning, files: {}" / "сканирование, файлов: {}",
    imp_hashing_fmt = "[{}/{}]" / "[{}/{}]",
    imp_ready = "ready:" / "готов:",
    imp_done_fmt = "import complete: {}" / "импорт завершён: {}",
    imp_error_fmt = "error: {}" / "ошибка: {}",

    // Хоткеи в футере
    hotkeys_target_hint = "[+/-]" / "[+/-]",

    // GUI специфичные
    gui_btn_start = "▶ Start Flashing" / "▶ Запустить запись",
    gui_btn_reset = "🔄 Ready for Next Batch" / "🔄 Готово к новой партии (Сброс)",
    gui_btn_select = "📂 Select Image..." / "📂 Выбрать образ...",
    gui_btn_catalog = "📚 Catalog" / "📚 Каталог образов",
    gui_btn_open_once = "⚡ Open Once..." / "⚡ Открыть разово...",
    gui_title_devices = "Connected USB Drives" / "Подключённые USB-накопители",
    gui_title_log = "Activity Log" / "Журнал событий",
    gui_no_devices = "No USB devices detected. Insert USB drives to start." / "USB-накопители не обнаружены. Вставьте флешки для записи.",
    gui_waiting_devices = "Waiting for required number of drives" / "Ожидание достаточного количества устройств",
    gui_all_done = "🎉 All target flash drives written successfully!" / "🎉 Все целевые флешки успешно записаны!",
    gui_theme_dark = "🌙 Dark" / "🌙 Тёмная",
    gui_theme_light = "☀️ Light" / "☀️ Светлая",
    gui_theme_catppuccin = "🎨 Catppuccin" / "🎨 Catppuccin",
    gui_file_picker_title = "Browse Files" / "Обзор файлов",
    gui_btn_select_dir = "✔ Select This Folder" / "✔ Выбрать эту папку",
    gui_up_dir = "⬆ Up" / "⬆ Вверх",
    gui_btn_retry = "🔄 Retry" / "🔄 Повторить",
    gui_log_clear = "🗑 Clear" / "🗑 Очистить",
    gui_log_autoscroll = "Auto-scroll" / "Автопрокрутка",
    gui_sidebar_title = "Image Library" / "Библиотека образов",
    gui_sidebar_toggle = "📁 Library" / "📁 Библиотека",
    gui_sidebar_add = "➕ Add…" / "➕ Добавить…",
    gui_sidebar_folder = "📂 Folder…" / "📂 Папка…",
    gui_sidebar_search = "🔍 Search images…" / "🔍 Поиск образов…",
    gui_sidebar_active = "✔ Active" / "✔ Активен",
    gui_sidebar_hide = "Hide sidebar" / "Скрыть панель",
    gui_btn_flash_single = "⚡ Flash" / "⚡ Записать",
    gui_menu_flash_single = "⚡ Flash only this drive" / "⚡ Прошить только эту флешку",
    gui_btn_stop_beacon = "⏹ Stop Beacon" / "⏹ Стоп маяк",
    gui_autotarget_btn = "Auto" / "Авто",
    gui_overall_progress = "Overall Progress" / "Общий прогресс",
    gui_keep_offline = "Keep drives offline after flash (Windows: no automount / GPT edits)" / "Оставлять флешки отмонтированными после записи (Windows: без автомонтирования и правки GPT)",
    gui_keep_offline_hover = "Keeps flashed drives in Offline state and disables Windows automount so Windows cannot mount Linux image partitions or edit GPT. Enabled by default." / "Оставляет записанные флешки в состоянии Offline и отключает автомонтирование Windows, чтобы система не монтировала разделы Linux-образа и не правила GPT. Включено по умолчанию.",
    gui_btn_bring_online = "🔌 Bring drives online" / "🔌 Подключить флешки",
    gui_bring_online_hover = "Explicitly return drives online and allow Windows to mount them" / "Явно вернуть флешки в онлайн и разрешить Windows их монтировать",
    gui_log_btn = "📜 Log" / "📜 Журнал",
    gui_log_hide = "📜 Hide Log" / "📜 Скрыть журнал",
    gui_help_btn = "❓ Help" / "❓ Справка",
    gui_log_close = "✕ Close" / "✕ Закрыть",
    gui_log_entries_fmt = "({} entries)" / "({} записей)",
    bench_banner_running = "⚡ FLASH DRIVE BENCHMARK IN PROGRESS… TESTING WRITE & READ STABILITY" / "⚡ ИДЁТ БЕНЧМАРК ФЛЕШЕК… ТЕСТ СТАБИЛЬНОСТИ ЗАПИСИ И ЧТЕНИЯ",
    flash_banner_done = "🎉 FLASHING COMPLETE! ALL TARGET FLASH DRIVES READY ✔" / "🎉 ЗАПИСЬ ЗАВЕРШЕНА! ВСЕ ЦЕЛЕВЫЕ ФЛЕШКИ ГОТОВЫ ✔",
    lbl_eta = "ETA:" / "Осталось:",
    speed_per_drive_fmt = "{:.1} MB/s/drive" / "{:.1} МБ/с на флешку",
    calculating = "calculating…" / "вычисление…",
    elapsed_fmt = "Elapsed: {}" / "Время: {}",

    // Benchmark Tab
    tab_flashing = "Flashing" / "Запись",
    tab_benchmark = "Benchmark" / "Бенчмарк",
    bench_title = "USB Flash Drive Benchmark & Stability Tester" / "Бенчмарк и проверка стабильности флешек",
    bench_subtitle = "Tests sequential write & read, measures speed stability over time, and wipes partition table before testing" / "Тестирует запись и чтение, измеряет стабильность скорости и затирает таблицу разделов перед стартом",
    bench_btn_run_all = "▶ Run Benchmark" / "▶ Запустить бенчмарк",
    bench_btn_stop = "⏹ Stop Benchmark" / "⏹ Остановить бенчмарк",
    bench_btn_stop_short = "⏹ Stop" / "⏹ Стоп",
    bench_btn_single = "⚡ Benchmark" / "⚡ Бенчмарк",
    bench_btn_single_short = "⚡ Test" / "⚡ Тест",
    bench_single_hover = "Wipes partition table and runs benchmark on this drive" / "Затирает таблицу разделов и запускает бенчмарк этого диска",
    bench_test_size = "Test Size:" / "Объём теста:",
    bench_lbl_mode = "Mode:" / "Режим:",
    bench_mode_standard = "Standard (Continuous)" / "Обычный (Сплошной)",
    bench_mode_detailed = "Detailed (Thermal Stress & Recovery)" / "Детальный (Стресс-тест и перегрев)",
    bench_lbl_concurrency = "Queue:" / "Очередь:",
    bench_concurrency_seq = "Sequential (Safe for USB Hubs)" / "Последовательно (Безопасно для хабов)",
    bench_concurrency_par = "Parallel (Simultaneous)" / "Параллельно (Все сразу)",
    bench_wipe_partitions = "Wipe partition table before test (MBR/GPT)" / "Затереть таблицу разделов перед тестом (MBR/GPT)",
    bench_status_idle = "Ready to Benchmark" / "Готово к бенчмарку",
    bench_badge_idle = "Ready" / "Готов",
    bench_badge_running = "Benchmarking…" / "Тестирование…",
    bench_badge_no_devices = "No USB drives" / "Нет флешек",
    bench_status_wiping = "Wiping partition table…" / "Затирание разделов…",
    bench_status_writing = "Writing test…" / "Тест записи…",
    bench_status_flushing = "Flushing buffer…" / "Сброс буфера…",
    bench_status_reading = "Reading & verifying…" / "Тест чтения и проверка…",
    bench_status_done = "Benchmark Finished" / "Бенчмарк завершён",
    bench_status_failed = "Benchmark Failed" / "Ошибка бенчмарка",
    bench_status_cancelled = "Cancelled" / "Отменено",
    bench_col_device = "Device / Model" / "Устройство / Модель",
    bench_col_status = "Status / Progress" / "Статус / Прогресс",
    bench_col_write = "Write Performance" / "Скорость записи",
    bench_col_read = "Read Performance" / "Скорость чтения",
    bench_col_stability = "Speed Stability & Graph" / "Стабильность и график",
    bench_col_integrity = "Integrity" / "Целостность",
    bench_integrity_ok = "✔ 100% OK" / "✔ 100% ОК",
    bench_col_actions = "Actions" / "Действия",
    bench_col_graph = "Stability Graph" / "График стабильности",
    bench_connected_fmt = "({} connected, {} testing)" / "({} подключено, {} тестируется)",
    bench_lbl_avg = "Avg:" / "Сред:",
    bench_lbl_min = "Min:" / "Мин:",
    bench_lbl_max = "Max:" / "Макс:",
    bench_lbl_stability = "Stability:" / "Стабильность:",
    bench_minmax_fmt = "min {:.1} | max {:.1}" / "мин {:.1} | макс {:.1}",
    bench_minmax_stab_fmt = "min {:.1} | max {:.1} · stab {:.0}%" / "мин {:.1} | макс {:.1} · стаб {:.0}%",
    bench_errors_fmt = "❌ {} ERRORS" / "❌ {} ОШИБОК",
    bench_wiped = "MBR/GPT wiped ✔" / "MBR/GPT затёрто ✔",
    bench_legend_write = "■ Write" / "■ Запись",
    bench_legend_read = "■ Read" / "■ Чтение",
    bench_no_data = "No data" / "Нет данных",
    bench_no_devices = "No USB flash drives found to benchmark. Insert USB drives." / "Нет обнаруженных флешек для бенчмарка. Подключите USB-накопители.",
    bench_summary_finished = "🎉 Benchmark completed for all drives!" / "🎉 Бенчмарк всех флешек успешно завершён!",
    bench_summary_running = "⚡ Benchmarking drives in progress…" / "⚡ Выполняется тестирование флешек…",
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const WATERMARK: &str = "Vibe-coded by TG:@delyoself";
pub const WATERMARK_URL: &str = "https://t.me/delyoself";
