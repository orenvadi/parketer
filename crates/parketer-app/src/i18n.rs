//! All interface texts in one place, keyed, with Russian and English.
//!
//! The language is chosen in the settings menu and switches at once.

use parketer_core::{ErrorKind, Lang};

#[cfg(not(test))]
mod current {
    use std::sync::atomic::{AtomicBool, Ordering};

    use parketer_core::Lang;

    static ENGLISH: AtomicBool = AtomicBool::new(false);

    pub fn get() -> Lang {
        if ENGLISH.load(Ordering::Relaxed) {
            Lang::En
        } else {
            Lang::Ru
        }
    }

    pub fn set(lang: Lang) {
        ENGLISH.store(lang == Lang::En, Ordering::Relaxed);
    }
}

/// In tests every test thread has its own language, so that tests that
/// switch to English do not disturb the others running in parallel (GPUI
/// tests run their "background" tasks on the test thread too).
#[cfg(test)]
mod current {
    use std::cell::Cell;

    use parketer_core::Lang;

    thread_local! {
        static LANG: Cell<Lang> = const { Cell::new(Lang::Ru) };
    }

    pub fn get() -> Lang {
        LANG.with(Cell::get)
    }

    pub fn set(lang: Lang) {
        LANG.with(|l| l.set(lang));
    }
}

/// Current interface language.
pub fn lang() -> Lang {
    current::get()
}

/// Switches the language; windows re-render through the settings global.
pub fn set_lang(lang: Lang) {
    current::set(lang);
}

macro_rules! texts {
    ($($key:ident => $ru:literal, $en:literal;)*) => {
        /// Text keys.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum T { $($key,)* }

        impl T {
            #[cfg(test)]
            pub const ALL: &'static [T] = &[$(T::$key,)*];

            pub fn get(self, lang: Lang) -> &'static str {
                match (self, lang) {
                    $((T::$key, Lang::Ru) => $ru, (T::$key, Lang::En) => $en,)*
                }
            }
        }
    };
}

texts! {
    AppName => "Parketer", "Parketer";
    DropTitle => "Перетащите файл .parquet сюда", "Drop a .parquet file here";
    DropHint => "Файлы любого размера, в память целиком не загружаются",
        "Files of any size, never loaded into memory all at once";
    OpenFile => "Открыть файл", "Open file";
    OrCtrlO => "или Ctrl+O", "or press Ctrl+O";
    RecentFiles => "Недавние файлы", "Recent files";
    OpenDialogPrompt => "Открыть Parquet-файл", "Open a Parquet file";
    Opening => "Открываем файл…", "Opening the file…";
    LoadingPage => "Загружаем страницу…", "Loading the page…";
    OpenEllipsis => "Открыть…", "Open…";
    ExportEllipsis => "Экспорт…", "Export…";
    ExportTip => "Выгрузить файл в CSV, Excel или JSON (Ctrl+E)",
        "Export the file to CSV, Excel or JSON (Ctrl+E)";
    ExportRunning => "Экспорт уже идёт", "An export is already running";
    ExportTitle => "Экспорт", "Export";
    ExportWholeFile => "Выгружается весь файл целиком, фильтры не применяются",
        "The whole file is exported; filters are not applied";
    Format => "Формат", "Format";
    CsvDescription => "Таблица с разделителем «;» в UTF-8. Открывается в Excel, LibreOffice и любой программе. Самый быстрый.",
        "Semicolon-separated text in UTF-8. Opens in Excel, LibreOffice and almost anything else. The fastest.";
    XlsxDescription => "Книга Excel: настоящие числа и даты, по 1\u{a0}000\u{a0}000 строк на лист. Самый медленный.",
        "An Excel workbook with real numbers and dates, 1,000,000 rows per sheet. The slowest.";
    JsonDescription => "Массив объектов в UTF-8, для программ и скриптов.",
        "An array of objects in UTF-8, for programs and scripts.";
    SaveTo => "Сохранить в", "Save to";
    ChangePath => "Изменить…", "Change…";
    FileExists => "Такой файл уже есть, он будет заменён",
        "A file with this name exists and will be replaced";
    DoExport => "Экспортировать", "Export";
    ExportTo => "Экспорт в", "Exporting to";
    Packing => "упаковываем файл…", "packing the file…";
    Saving => "сохраняем файл…", "saving the file…";
    CancelExport => "Отменить", "Cancel";
    Done => "Готово", "Done";
    SavedTo => "Сохранено:", "Saved to";
    ShowInFolder => "Показать в папке", "Show in folder";
    ExportFailed => "Не удалось экспортировать", "Export failed";
    Dismiss => "Скрыть", "Dismiss";
    CloseDuringExport => "Экспорт ещё идёт. Остановить и закрыть?",
        "An export is still running. Stop it and close the window?";
    CloseDuringExportHint => "Недописанный файл будет удалён.",
        "The unfinished file will be deleted.";
    KeepExporting => "Продолжить экспорт", "Keep exporting";
    StopAndClose => "Остановить и закрыть", "Stop and close";
    ToggleSchema => "Показать или скрыть схему (Ctrl+B)", "Show or hide the schema (Ctrl+B)";
    Schema => "Схема", "Schema";
    RowNumber => "№", "#";
    Null => "пусто", "null";
    NoRows => "В файле нет строк", "The file has no rows";
    Rows => "Строки", "Rows";
    Of => "из", "of";
    Page => "Страница", "Page";
    FirstPage => "Первая страница (Alt+Home)", "First page (Alt+Home)";
    PrevPage => "Предыдущая страница (Alt+←)", "Previous page (Alt+←)";
    NextPage => "Следующая страница (Alt+→)", "Next page (Alt+→)";
    LastPage => "Последняя страница (Alt+End)", "Last page (Alt+End)";
    CopyValue => "Копировать значение", "Copy value";
    CopyRowJson => "Копировать строку (JSON)", "Copy row as JSON";
    Copy => "Копировать", "Copy";
    Copied => "Скопировано", "Copied";
    Close => "Закрыть", "Close";
    ValueTruncated => "Показано начало значения: оно слишком длинное. «Копировать» берёт его целиком.",
        "This value is too long, so only its beginning is shown. “Copy” copies all of it.";
    ErrorTitle => "Не удалось открыть файл", "Could not open the file";
    OpenAnother => "Открыть другой файл", "Open another file";
    Details => "Подробнее", "Details";
    HideDetails => "Скрыть детали", "Hide details";
    CopyDetails => "Скопировать детали", "Copy details";
    PathLabel => "Путь", "Path";
    SizeLabel => "Размер", "Size";
    FileChanged => "Файл изменился на диске", "The file has changed on disk";
    FileDeleted => "Файл удалён или перемещён", "The file was deleted or moved";
    Reopen => "Открыть заново", "Reopen";
    PageReadError => "Не удалось прочитать страницу", "Could not read the page";
    Today => "сегодня", "today";
    Yesterday => "вчера", "yesterday";
    AddFilter => "Добавить фильтр", "Add filter";
    AddFilterTip => "Добавить фильтр (Ctrl+F)", "Add a filter (Ctrl+F)";
    Apply => "Применить", "Apply";
    Cancel => "Отмена", "Cancel";
    Found => "Найдено:", "Found:";
    Counting => "считаем…", "counting…";
    Reset => "Сбросить", "Clear";
    ResetFilters => "Сбросить фильтры", "Clear filters";
    RemoveFilter => "Убрать фильтр", "Remove filter";
    CancelScan => "Отменить", "Cancel";
    NothingFound => "Ничего не найдено", "No matching rows";
    FilterFailed => "Не удалось применить фильтр", "Could not apply the filter";
    HintText => "текст", "text";
    SearchColumn => "Найти колонку", "Search columns";
    HintNumber => "число", "number";
    HintDate => "ГГГГ-ММ-ДД", "YYYY-MM-DD";
    HintDateTime => "ГГГГ-ММ-ДД ЧЧ:ММ:СС", "YYYY-MM-DD HH:MM:SS";
    HintTime => "ЧЧ:ММ:СС", "HH:MM:SS";
    Settings => "Настройки", "Settings";
    Language => "Язык", "Language";
    Theme => "Тема", "Theme";
    ThemeSystem => "Системная", "System";
    ThemeLight => "Светлая", "Light";
    ThemeDark => "Тёмная", "Dark";
    Shortcuts => "Горячие клавиши", "Keyboard shortcuts";
    About => "О программе", "About Parketer";
    CheckUpdates => "Проверить обновления", "Check for updates";
    AutoUpdates => "Проверять автоматически", "Check automatically";
    UpdChecking => "проверяем…", "checking…";
    UpdLatest => "у вас последняя", "up to date";
    UpdCheckFailed => "не удалось", "failed";
    UpdReadyShort => "нужен перезапуск", "restart needed";
    UpdInstallTip => "Скачать и установить новую версию", "Download and install the new version";
    UpdOpenPageTip => "Открыть страницу загрузки", "Open the download page";
    UpdDownloading => "Загрузка", "Downloading";
    UpdRestart => "Перезапустить", "Restart";
    UpdRestartTip => "Новая версия установлена. Перезапустите Parketer, чтобы перейти на неё",
        "The new version is installed. Restart Parketer to start using it";
    UpdRestartMsiTip => "Parketer закроется, установит новую версию и откроется снова",
        "Parketer will close, install the new version and open again";
    UpdFailed => "Не удалось обновить", "Update failed";
    UpdFailedTip => "Открыть страницу загрузки и скачать новую версию вручную",
        "Open the download page to get the new version manually";
    AboutDescription => "Просмотр и экспорт Parquet-файлов любого размера. Файл читается постранично и целиком в память не загружается.",
        "View and export Parquet files of any size. Files are read page by page and never loaded into memory all at once.";
    Version => "Версия", "Version";
    Author => "Автор", "Author";
    BuiltWith => "Сделано на открытых библиотеках", "Built with open-source libraries";
    ScOpen => "Открыть файл", "Open a file";
    ScExport => "Экспорт", "Export";
    ScAddFilter => "Добавить фильтр", "Add a filter";
    ScGoToPage => "Перейти на страницу", "Go to page";
    ScPrevNext => "Предыдущая / следующая страница", "Previous / next page";
    ScFirstLast => "Первая / последняя страница", "First / last page";
    ScCopyCell => "Копировать значение ячейки", "Copy the cell value";
    ScToggleSchema => "Показать или скрыть схему", "Show or hide the schema";
    ScShortcuts => "Горячие клавиши", "Keyboard shortcuts";
    ScCloseWindow => "Закрыть окно", "Close the window";
    ScCloseDialog => "Закрыть диалог или меню", "Close a dialog or menu";
    ScFileInfo => "О файле", "About the file";
    FileInfo => "О файле", "About the file";
    FileInfoTip => "Схема, группы строк и метаданные файла (Ctrl+I)",
        "Schema, row groups and file metadata (Ctrl+I)";
    InfoSummary => "Общее", "Summary";
    InfoColumns => "Колонки", "Columns";
    InfoRowGroups => "Группы строк", "Row groups";
    InfoKeyValue => "Метаданные", "Metadata";
    InfoRows => "Строк", "Rows";
    InfoPhysical => "физических", "physical";
    InfoFileSize => "Размер файла", "File size";
    InfoData => "Данные", "Data";
    InfoUncompressed => "без сжатия", "uncompressed";
    InfoUncompressedSize => "Без сжатия", "Uncompressed";
    InfoCompression => "Сжатие", "Compression";
    InfoEncodings => "Кодировки", "Encodings";
    InfoCreatedBy => "Чем создан", "Created by";
    InfoFormatVersion => "Версия формата", "Format version";
    InfoPageIndex => "Индекс страниц", "Page index";
    IndexFull => "есть", "present";
    IndexPartial => "частично", "partial";
    IndexNone => "нет", "none";
    InfoPath => "Путь", "Path";
    InfoColumn => "Колонка", "Column";
    InfoType => "Тип", "Type";
    InfoSize => "Размер", "Size";
    InfoNulls => "Пустых (null)", "Nulls";
    InfoMin => "Мин.", "Min";
    InfoMax => "Макс.", "Max";
    InfoGroupNumber => "№", "#";
    InfoFirstRow => "С какой строки", "First row";
    InfoNoKeyValue => "В файле нет метаданных «ключ — значение».",
        "The file has no key-value metadata.";
}

/// Shortcut for the current language.
pub fn t(key: T) -> &'static str {
    key.get(lang())
}

/// A full sentence explaining an open error for the given file name.
pub fn error_sentence(kind: ErrorKind, name: &str, lang: Lang) -> String {
    match (kind, lang) {
        (ErrorKind::NotFound, Lang::Ru) => {
            format!("Файл «{name}» не найден. Возможно, его переместили или удалили.")
        }
        (ErrorKind::NotFound, Lang::En) => {
            format!("“{name}” was not found. It may have been moved or deleted.")
        }
        (ErrorKind::PermissionDenied, Lang::Ru) => {
            format!("Нет прав на чтение файла «{name}».")
        }
        (ErrorKind::PermissionDenied, Lang::En) => {
            format!("You have no permission to read “{name}”.")
        }
        (ErrorKind::IsDirectory, Lang::Ru) => format!("«{name}» — это папка, а не файл."),
        (ErrorKind::IsDirectory, Lang::En) => format!("“{name}” is a folder, not a file."),
        (ErrorKind::NotParquet, Lang::Ru) => {
            format!("Файл «{name}» не является Parquet-файлом.")
        }
        (ErrorKind::NotParquet, Lang::En) => format!("“{name}” is not a Parquet file."),
        (ErrorKind::Corrupted, Lang::Ru) => format!(
            "Файл «{name}» повреждён или обрезан. Проверьте, что файл скачался полностью, и попробуйте ещё раз."
        ),
        (ErrorKind::Corrupted, Lang::En) => format!(
            "“{name}” is damaged or truncated. Check that it downloaded completely and try again."
        ),
        (ErrorKind::Encrypted, Lang::Ru) => {
            format!(
                "Файл «{name}» зашифрован. Открывать зашифрованные файлы Parketer пока не умеет."
            )
        }
        (ErrorKind::Encrypted, Lang::En) => {
            format!("“{name}” is encrypted. Parketer cannot open encrypted files yet.")
        }
        (ErrorKind::Unsupported, Lang::Ru) => format!(
            "Файл «{name}» использует сжатие или тип данных, которые Parketer не поддерживает."
        ),
        (ErrorKind::Unsupported, Lang::En) => {
            format!("“{name}” uses a compression or data type that Parketer does not support.")
        }
        (ErrorKind::Io, Lang::Ru) => format!("Не удалось прочитать файл «{name}»."),
        (ErrorKind::Io, Lang::En) => format!("Could not read “{name}”."),
    }
}

/// Groups digits: 12483920 -> "12 483 920" (no-break spaces) in Russian,
/// "12,483,920" in English.
pub fn number(n: u64, lang: Lang) -> String {
    let digits = n.to_string();
    let sep = match lang {
        Lang::Ru => '\u{a0}',
        Lang::En => ',',
    };
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// "3,2 ГБ" / "3.2 GB" (binary units, one decimal from KB up).
pub fn bytes(n: u64, lang: Lang) -> String {
    let units: [&str; 5] = match lang {
        Lang::Ru => ["Б", "КБ", "МБ", "ГБ", "ТБ"],
        Lang::En => ["B", "KB", "MB", "GB", "TB"],
    };
    if n < 1024 {
        return format!("{n}\u{a0}{}", units[0]);
    }
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let text = format!("{value:.1}");
    let text = match lang {
        Lang::Ru => text.replace('.', ","),
        Lang::En => text,
    };
    format!("{text}\u{a0}{}", units[unit])
}

/// Russian plural form for `n`: 1 строка, 2 строки, 5 строк.
pub fn plural<'a>(n: u64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    let (last, last_two) = (n % 10, n % 100);
    if (11..=14).contains(&last_two) {
        many
    } else if last == 1 {
        one
    } else if (2..=4).contains(&last) {
        few
    } else {
        many
    }
}

/// "37 %" in Russian (no-break space), "37%" in English.
pub fn percent(p: u32, lang: Lang) -> String {
    match lang {
        Lang::Ru => format!("{p}\u{a0}%"),
        Lang::En => format!("{p}%"),
    }
}

/// "4 618 000 из 12 483 920 строк" / "4,618,000 of 12,483,920 rows".
pub fn rows_of(done: u64, total: u64, lang: Lang) -> String {
    let (d, n) = (number(done, lang), number(total, lang));
    match lang {
        Lang::Ru => format!("{d} из {n} строк"),
        Lang::En => format!("{d} of {n} rows"),
    }
}

/// "осталось ~2 мин" / "about 2 min left", rounded up; seconds below a
/// minute in steps of 5.
pub fn time_left(secs: f64, lang: Lang) -> String {
    let text = if secs < 59.5 {
        let s = ((secs / 5.0).ceil() as u64).max(1) * 5;
        format!("{s}\u{a0}{}", lang.pick("с", "s"))
    } else {
        let m = (secs / 60.0).ceil() as u64;
        format!("{m}\u{a0}{}", lang.pick("мин", "min"))
    };
    match lang {
        Lang::Ru => format!("осталось ~{text}"),
        Lang::En => format!("about {text} left"),
    }
}

/// The dialog's warning about a big Excel export.
pub fn sheets_warning(rows: u64, sheets: u64, lang: Lang) -> String {
    let (r, s) = (number(rows, lang), number(sheets, lang));
    match lang {
        Lang::Ru => format!(
            "{r} {} займут {s} {}. Excel может не открыть такой большой файл",
            plural(rows, "строка", "строки", "строк"),
            plural(sheets, "лист", "листа", "листов"),
        ),
        Lang::En => format!("{r} rows take {s} sheets. Excel may fail to open a file this large"),
    }
}

/// "Не удалось экспортировать: не хватает места на диске".
pub fn export_error(error: &parketer_core::ExportError, lang: Lang) -> String {
    let message = error.message(lang);
    let mut chars = message.chars();
    let message: String = match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    };
    format!("{}: {message}", T::ExportFailed.get(lang))
}

/// "Показаны первые 500 из 1 234" / "Showing the first 500 of 1,234".
pub fn shown_of(shown: usize, total: usize, lang: Lang) -> String {
    let (shown, total) = (number(shown as u64, lang), number(total as u64, lang));
    match lang {
        Lang::Ru => format!("Показаны первые {shown} из {total}"),
        Lang::En => format!("Showing the first {shown} of {total}"),
    }
}

/// Word after the big row count in the schema panel.
pub fn rows_word(n: u64, lang: Lang) -> &'static str {
    match lang {
        Lang::Ru => plural(n, "строка", "строки", "строк"),
        Lang::En if n == 1 => "row",
        Lang::En => "rows",
    }
}

/// "8 колонок · сжатие zstd" / "8 columns · zstd compression".
pub fn file_summary<S: AsRef<str>>(columns: usize, compression: &[S], lang: Lang) -> String {
    let n = columns as u64;
    let codecs = if compression.is_empty() {
        lang.pick("без сжатия", "no compression").to_string()
    } else {
        let list = compression
            .iter()
            .map(|c| c.as_ref().to_lowercase())
            .collect::<Vec<_>>()
            .join(", ");
        match lang {
            Lang::Ru => format!("сжатие {list}"),
            Lang::En => format!("{list} compression"),
        }
    };
    match lang {
        Lang::Ru => format!(
            "{n} {} · {codecs}",
            plural(n, "колонка", "колонки", "колонок")
        ),
        Lang::En => format!(
            "{n} {} · {codecs}",
            if n == 1 { "column" } else { "columns" }
        ),
    }
}

/// "Применяем фильтр… просмотрено 37 %" / "Applying the filter… 37% scanned".
pub fn applying_filter(percent_done: u32, lang: Lang) -> String {
    let p = percent(percent_done, lang);
    match lang {
        Lang::Ru => format!("Применяем фильтр… просмотрено {p}"),
        Lang::En => format!("Applying the filter… {p} scanned"),
    }
}

/// "12 345 байт" / "12,345 bytes".
pub fn byte_count(n: u64, lang: Lang) -> String {
    let num = number(n, lang);
    match lang {
        Lang::Ru => format!("{num} {}", plural(n, "байт", "байта", "байт")),
        Lang::En => format!("{num} {}", if n == 1 { "byte" } else { "bytes" }),
    }
}

const MONTHS_RU: [&str; 12] = [
    "янв", "фев", "мар", "апр", "мая", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
];
const MONTHS_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// "сегодня", "вчера", "3 дек", "3 дек 2025" relative to `today`.
pub fn day(date: chrono::NaiveDate, today: chrono::NaiveDate, lang: Lang) -> String {
    use chrono::Datelike as _;
    if date == today {
        return T::Today.get(lang).into();
    }
    if Some(date) == today.pred_opt() {
        return T::Yesterday.get(lang).into();
    }
    let month = date.month0() as usize;
    let base = match lang {
        Lang::Ru => format!("{} {}", date.day(), MONTHS_RU[month]),
        Lang::En => format!("{} {}", MONTHS_EN[month], date.day()),
    };
    if date.year() == today.year() {
        base
    } else {
        format!("{base} {}", date.year())
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn every_text_has_both_languages() {
        for key in T::ALL {
            assert!(!key.get(Lang::Ru).is_empty(), "{key:?}");
            assert!(!key.get(Lang::En).is_empty(), "{key:?}");
        }
        assert_eq!(t(T::Null), "пусто");
    }

    #[test]
    fn numbers_and_sizes() {
        assert_eq!(number(0, Lang::Ru), "0");
        assert_eq!(number(999, Lang::Ru), "999");
        assert_eq!(number(1000, Lang::Ru), "1\u{a0}000");
        assert_eq!(number(12_483_920, Lang::Ru), "12\u{a0}483\u{a0}920");
        assert_eq!(number(12_483_920, Lang::En), "12,483,920");
        assert_eq!(bytes(512, Lang::Ru), "512\u{a0}Б");
        assert_eq!(bytes(3_435_973_837, Lang::Ru), "3,2\u{a0}ГБ");
        assert_eq!(bytes(1_073_741_824, Lang::En), "1.0\u{a0}GB");
    }

    #[test]
    fn export_texts() {
        assert_eq!(plural(1, "строка", "строки", "строк"), "строка");
        assert_eq!(plural(3, "строка", "строки", "строк"), "строки");
        assert_eq!(plural(12, "строка", "строки", "строк"), "строк");
        assert_eq!(plural(21, "лист", "листа", "листов"), "лист");
        assert_eq!(plural(13, "лист", "листа", "листов"), "листов");
        assert_eq!(percent(37, Lang::Ru), "37\u{a0}%");
        assert_eq!(
            rows_of(4_618_000, 12_483_920, Lang::Ru),
            "4\u{a0}618\u{a0}000 из 12\u{a0}483\u{a0}920 строк"
        );
        assert_eq!(time_left(100.0, Lang::Ru), "осталось ~2\u{a0}мин");
        assert_eq!(time_left(12.0, Lang::Ru), "осталось ~15\u{a0}с");
        assert_eq!(time_left(0.2, Lang::En), "about 5\u{a0}s left");
        assert_eq!(
            sheets_warning(12_483_920, 13, Lang::Ru),
            "12\u{a0}483\u{a0}920 строк займут 13 листов. Excel может не открыть такой большой файл"
        );
        let e = parketer_core::ExportError {
            kind: parketer_core::ExportErrorKind::DiskFull,
            details: String::new(),
        };
        assert_eq!(
            export_error(&e, Lang::Ru),
            "Не удалось экспортировать: не хватает места на диске"
        );
    }

    #[test]
    fn days() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(day(today, today, Lang::Ru), "сегодня");
        assert_eq!(day(d(2026, 12, 8), today, Lang::Ru), "вчера");
        assert_eq!(day(d(2026, 12, 3), today, Lang::Ru), "3 дек");
        assert_eq!(day(d(2025, 5, 1), today, Lang::Ru), "1 мая 2025");
        assert_eq!(day(d(2026, 12, 3), today, Lang::En), "Dec 3");
    }

    #[test]
    fn error_sentences_name_the_file() {
        use ErrorKind::*;
        for kind in [
            NotFound,
            PermissionDenied,
            IsDirectory,
            NotParquet,
            Corrupted,
            Encrypted,
            Unsupported,
            Io,
        ] {
            assert!(error_sentence(kind, "x.parquet", Lang::Ru).contains("x.parquet"));
            assert!(error_sentence(kind, "x.parquet", Lang::En).contains("x.parquet"));
        }
    }
}
