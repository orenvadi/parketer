//! All interface texts in one place, keyed, with Russian and English.
//!
//! The language is fixed to Russian for now; switching comes with settings.

use std::sync::atomic::{AtomicBool, Ordering};

use parket_core::{ErrorKind, Lang};

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// Current interface language.
pub fn lang() -> Lang {
    if ENGLISH.load(Ordering::Relaxed) {
        Lang::En
    } else {
        Lang::Ru
    }
}

#[allow(dead_code)] // Used by the settings stage.
pub fn set_lang(lang: Lang) {
    ENGLISH.store(lang == Lang::En, Ordering::Relaxed);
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
    AppName => "Parket", "Parket";
    DropTitle => "Перетащите файл .parquet сюда", "Drop a .parquet file here";
    DropHint => "Файлы любого размера, в память целиком не загружаются",
        "Files of any size, never loaded into memory whole";
    OpenFile => "Открыть файл", "Open file";
    OrCtrlO => "или Ctrl+O", "or Ctrl+O";
    RecentFiles => "Недавние файлы", "Recent files";
    OpenDialogPrompt => "Открыть Parquet-файл", "Open a Parquet file";
    Opening => "Открываем файл…", "Opening the file…";
    LoadingPage => "Загружаем страницу…", "Loading the page…";
    OpenEllipsis => "Открыть…", "Open…";
    ExportEllipsis => "Экспорт…", "Export…";
    ExportLater => "Экспорт появится в следующей версии", "Export comes in a later version";
    ToggleSchema => "Показать или скрыть схему (Ctrl+B)", "Show or hide the schema (Ctrl+B)";
    Schema => "Схема", "Schema";
    RowsWord => "строк", "rows";
    Columns => "колонок", "columns";
    Compression => "сжатие", "compression";
    RowNumber => "№", "#";
    Null => "пусто", "empty";
    NoRows => "В файле нет строк", "The file has no rows";
    Rows => "Строки", "Rows";
    Of => "из", "of";
    Page => "Страница", "Page";
    FirstPage => "Первая страница (Alt+Home)", "First page (Alt+Home)";
    PrevPage => "Предыдущая страница (Alt+←)", "Previous page (Alt+←)";
    NextPage => "Следующая страница (Alt+→)", "Next page (Alt+→)";
    LastPage => "Последняя страница (Alt+End)", "Last page (Alt+End)";
    CopyValue => "Копировать значение", "Copy value";
    CopyRowJson => "Копировать строку (JSON)", "Copy row (JSON)";
    Copy => "Копировать", "Copy";
    Copied => "Скопировано", "Copied";
    Close => "Закрыть", "Close";
    ValueTruncated => "Показано начало значения: оно слишком длинное. «Копировать» берёт его целиком.",
        "Only the start of this long value is shown. “Copy” takes all of it.";
    ErrorTitle => "Не удалось открыть файл", "Could not open the file";
    OpenAnother => "Открыть другой файл", "Open another file";
    Details => "Подробнее", "Details";
    HideDetails => "Скрыть детали", "Hide details";
    CopyDetails => "Скопировать детали", "Copy details";
    PathLabel => "Путь", "Path";
    SizeLabel => "Размер", "Size";
    FileChanged => "Файл изменился на диске", "The file changed on disk";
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
    Reset => "Сбросить", "Reset";
    ResetFilters => "Сбросить фильтры", "Reset filters";
    RemoveFilter => "Убрать фильтр", "Remove the filter";
    ApplyingFilter => "Применяем фильтр…", "Applying the filter…";
    Scanned => "просмотрено", "scanned";
    CancelScan => "Отменить", "Cancel";
    NothingFound => "Ничего не найдено", "Nothing found";
    FilterFailed => "Не удалось применить фильтр", "Could not apply the filter";
    Yes => "да", "yes";
    No => "нет", "no";
    HintText => "текст", "text";
    SearchColumn => "Найти колонку", "Find a column";
    HintNumber => "число", "number";
    HintDate => "ГГГГ-ММ-ДД", "YYYY-MM-DD";
    HintDateTime => "ГГГГ-ММ-ДД ЧЧ:ММ:СС", "YYYY-MM-DD HH:MM:SS";
    HintTime => "ЧЧ:ММ:СС", "HH:MM:SS";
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
            format!("Файл «{name}» зашифрован. Открывать зашифрованные файлы Parket пока не умеет.")
        }
        (ErrorKind::Encrypted, Lang::En) => {
            format!("“{name}” is encrypted. Parket cannot open encrypted files yet.")
        }
        (ErrorKind::Unsupported, Lang::Ru) => format!(
            "Файл «{name}» использует сжатие или тип данных, которые Parket не поддерживает."
        ),
        (ErrorKind::Unsupported, Lang::En) => {
            format!("“{name}” uses a compression or data type that Parket does not support.")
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
