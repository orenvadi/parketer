# Parket

Нативный просмотрщик и конвертер Parquet-файлов на Rust (GPUI + gpui-kit).

Готово: **этап 0** (каркас, генератор тестовых файлов), **этап 1 «Ядро чтения»**
(`parket-core`, CLI `parket-inspect`) и **этап 2 «Окно просмотра»** (приложение
открывает и листает файлы). Фильтров, экспорта и настроек пока нет.

## Структура

| Путь                  | Что это                                                          |
| --------------------- | ---------------------------------------------------------------- |
| `crates/parket-core`  | Библиотека без UI: открытие по футеру, схема, чтение страниц, форматирование, ошибки |
| `crates/parket-app`   | Приложение, бинарь `parket` (gpui-kit 0.13, GPUI `gpui-pre` 0.3.16); тексты RU/EN в `src/i18n.rs` |
| `tools/gen-testdata`  | Генератор тестовых Parquet-файлов (arrow / parquet 60.2)         |
| `tools/parket-inspect`| CLI для ручной проверки ядра: сведения, схема, страница, замеры  |
| `justfile`            | Команды сборки, запуска и проверки                               |

## Требования

- Rust 1.85+ (edition 2024); проверено на 1.100.1.
- Linux x86_64, Wayland или X11. Для сборки GPUI нужны системные библиотеки:
  на Arch / EndeavourOS — `sudo pacman -S --needed vulkan-icd-loader libxkbcommon wayland fontconfig`
  (и Vulkan-драйвер вашей видеокарты: `vulkan-intel`, `vulkan-radeon` или `nvidia-utils`).
- [`just`](https://github.com/casey/just) — по желанию, все команды можно запустить через `cargo`.

Первая сборка долгая (5–6 минут: GPUI и его зависимости), дальше инкрементально.

## Запуск приложения

```sh
just run
# или
cargo run --release -p parket-app
```

Можно сразу передать файлы: `parket a.parquet b.parquet` (каждый в своём окне).

- Открыть файл: кнопка «Открыть файл», Ctrl+O (системный диалог через
  xdg-desktop-portal), перетаскивание файла в окно, путь в командной строке.
- Один файл на окно: пустое окно (или окно с ошибкой) открывает файл у себя,
  иначе открывается новое окно.
- Недавние файлы (до 5) хранятся в `~/.config/parket/recent.json`.
- Таблица показывает до 1000 строк на странице. Клик выделяет ячейку,
  Ctrl+C копирует значение, правый клик — «Копировать значение» и
  «Копировать строку (JSON)», двойной клик — карточка с полным значением.
- Тема следует системной (через xdg-desktop-portal); принудительно:
  `PARKET_THEME=dark` или `PARKET_THEME=light`.
- Рамка окна: если композитор рисует её сам (niri, KDE), Parket просит
  серверные декорации. Если нет (GNOME, weston), окно рисует свою полосу
  заголовка: имя файла по центру, кнопки свернуть / развернуть / закрыть,
  перетаскивание, двойной клик — развернуть, правый клик — меню окна,
  изменение размера за края, тень и скруглённые углы. Принудительно
  включить свою полосу: `PARKET_CSD=1`.

| Клавиши          | Действие                         |
| ---------------- | -------------------------------- |
| Ctrl+O           | Открыть файл                     |
| Ctrl+B           | Скрыть/показать схему            |
| Ctrl+G           | Перейти к полю номера страницы   |
| Alt+← / Alt+→    | Предыдущая / следующая страница  |
| Alt+Home / End   | Первая / последняя страница      |
| Ctrl+C           | Копировать значение ячейки       |
| Ctrl+W           | Закрыть окно                     |
| Esc              | Закрыть карточку или меню        |

## Тестовые данные

Генератор пишет файлы в `~/parket-testdata` (вне git):

```sh
just testdata                         # основной файл 1 ГБ + все малые варианты
just testdata --size 5GB --only main  # только основной файл 5 ГБ
cargo run --release -p gen-testdata -- --help
```

| Файл                       | Что внутри                                                         |
| -------------------------- | ------------------------------------------------------------------ |
| `main_<size>.parquet`      | `--size` (по умолчанию 1GB), row group по 256K строк, индекс страниц (column + offset index) |
| `no_page_index.parquet`    | `--aux-size` (64MB), статистика только по column chunk, без индекса страниц |
| `single_row_group.parquet` | `--aux-size`, всё в одном row group                                 |
| `empty.parquet`            | полная схема, 0 строк                                               |
| `corrupt_footer.parquet`   | валидный файл с обрезанным футером                                  |
| `not_parquet.parquet`      | CSV-текст с расширением `.parquet`                                  |
| `MANIFEST.txt`             | строки, row group, байты и время каждого запуска (дописывается)     |

Размеры: `1GB`, `500MB`, `64MiB`, `1.5G` — единицы двоичные (1GB = 1024³ байт), размер
приблизительный. Другие параметры: `--null-ratio` (доля NULL, по умолчанию 0.1),
`--row-group-rows`, `--compression none|snappy|zstd` (по умолчанию zstd), `--seed`.

Колонки: `id` int64, `int32_col`, `double_col` (с NaN, ±inf, −0.0), `decimal_12_2`,
`decimal_38_10`, `ts_ms_utc` timestamp(ms, UTC), `date_col` date32 (1900–2100),
`bool_col`, `category` (мало значений), `name` (кириллица, CJK, эмодзи), `long_text`
(изредка строки по 100–300 КБ), `payload` binary, `address` struct,
`items` list<struct<sku, qty, price decimal(12,2)>>, `tags` map<string, string>.
Данные детерминированы для заданного `--seed`.

## Ядро чтения и CLI

```sh
just inspect info ~/parket-testdata/main_1GB.parquet           # сведения, row groups, схема
just inspect info FILE --row-groups --lang en                  # все row groups, по-английски
just inspect page ~/parket-testdata/main_1GB.parquet 3000      # страница 3000 (по 1000 строк)
just inspect page FILE 0 --rows 3 --vertical --width 200       # строки «колонка = значение»
just inspect bench ~/parket-testdata/main_10GB.parquet         # время и пиковая память
just inspect info ~/parket-testdata/corrupt_footer.parquet     # пример ошибки
```

Основное API `parket-core`:

- `ParquetFile::open(path)` читает только футер и offset index; `info()` возвращает
  строки, row groups с накопленными смещениями, сжатие, наличие индекса страниц и
  дерево схемы (`TypeNode`: понятное название RU/EN, тип вроде `decimal(12,2)`, тип Parquet).
- `read_page(offset, limit)` / `read_page_number(n, size)` читают не больше 1000 строк:
  только нужные row groups, внутри — `RowSelection`; при наличии offset index
  ненужные страницы не читаются и не распаковываются.
- `Page::cell(row, col, &FormatOptions)` даёт текст ячейки (`None` = NULL).
  `FormatOptions::export()` выводит binary в base64.
- Ошибки `ParketError`: `kind` (не найден, нет доступа, папка, не Parquet, повреждён,
  зашифрован, не поддерживается, ввод-вывод), `message(Lang)` и технические `details`.

### Замеры (этап 1)

Release-сборка, NVMe, тёплый кэш ОС (кэш не сбрасывался). Страница = 1000 строк ×
15 колонок, каждая ячейка форматируется в текст, как это делал бы интерфейс.
«Случайная» — среднее и максимум по 10 случайным страницам. Лучший из двух прогонов.

| Файл                               | Размер  | Row groups | Открытие | Открытие + 1-я стр. | Случайная (ср./макс.) | Последняя | Пик RSS |
| ---------------------------------- | ------- | ---------- | -------- | ------------------- | --------------------- | --------- | ------- |
| main_1GB                           | 1,0 ГиБ | 27         | 1 мс     | 20 мс               | 19 / 26 мс            | 3 мс      | 29 МиБ  |
| main_5GB                           | 5,0 ГиБ | 133        | 3 мс     | 16 мс               | 18 / 22 мс            | 5 мс      | 30 МиБ  |
| main_10GB                          | 10 ГиБ  | 266        | 8 мс     | 29 мс               | 17 / 25 мс            | 3 мс      | 34 МиБ  |
| aux-1GB/no_page_index              | 1,0 ГиБ | 99         | 1 мс     | 14 мс               | 10 / 12 мс            | 8 мс      | 26 МиБ  |
| aux-1GB/single_row_group           | 1,0 ГиБ | 1          | 1 мс     | 18 мс               | 6 / 7 мс              | 4 мс      | 28 МиБ  |

Цели: первая страница ≤ 2 с, любая другая ≤ 1 с, пик памяти ≤ 500 МБ.

## Проверка

```sh
just check
```

Выполняет `cargo build`, `cargo test`, `cargo clippy -- -D warnings` и `cargo fmt --check`
для всего workspace.
