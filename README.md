# Parket

Нативный просмотрщик и конвертер Parquet-файлов на Rust (GPUI + gpui-kit).

Сейчас это **этап 0 «Каркас и проверка рисков»**: окно с таблицей на синтетических
данных и генератор тестовых Parquet-файлов. Чтения Parquet в интерфейсе пока нет.

## Структура

| Путь                  | Что это                                                          |
| --------------------- | ---------------------------------------------------------------- |
| `crates/parket-core`  | Библиотека без UI (чтение, фильтры, экспорт; пока заготовка)     |
| `crates/parket-app`   | Приложение, бинарь `parket` (gpui-kit 0.13, GPUI `gpui-pre` 0.3.16) |
| `tools/gen-testdata`  | Генератор тестовых Parquet-файлов (arrow / parquet 60.2)         |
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

Окно «Parket» показывает таблицу 1000 строк × 50 колонок (виртуальная прокрутка).
В строке состояния видно текущий масштаб экрана и тему. Тема следует системной
(светлая/тёмная, через xdg-desktop-portal); принудительно: `PARKET_THEME=dark` или `PARKET_THEME=light`.

При запуске и при каждом изменении масштаба или темы в терминал пишется строка вида
`parket: scale factor 1.70, system appearance Dark, dark theme true`.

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

## Проверка

```sh
just check
```

Выполняет `cargo build`, `cargo test`, `cargo clippy -- -D warnings` и `cargo fmt --check`
для всего workspace.
