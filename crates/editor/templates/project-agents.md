# Как собирать и проверять проект Astrae

Начни в папке с `project.astraengine`. Проверь в нём путь `asset_root`,
стартовую сцену и поле `game`, если оно есть. Сохрани путь к проекту
в PowerShell командой `$project = (Get-Location).Path`.

## Сцены и ресурсы

Если в проекте нет `Cargo.toml`, не создавай его ради проверки. Открой
проект в готовом редакторе через меню или командой
`astrae-editor --project "$project"`, если он доступен в PATH.
Проверь изменённую сцену и запуск по F5. Для правок ресурсов пересборка
движка обычно не нужна. Если доступна только проверка файлов, укажи это
в отчёте.

## Сборка из исходников

Для сборки нужен Rust 1.97.1+ и исходники Astrae. Найди корень движка по
настройкам проекта или локальным зависимостям. Перейди в него и проверь
наличие `.cargo/config.toml` и `crates/build/Cargo.toml`. Прочитай местный
`AGENTS.md`. Выполняй все команды ниже **из корня исходников движка**.
Сначала задай общий каталог вывода для этой сессии PowerShell.

```powershell
$env:CARGO_TARGET_DIR = (cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).target_directory
```

- `cargo astrae` собирает редактор и стандартный плеер в `release`.
- `cargo astrae check --workspace --all-targets --locked` проверяет движок.
- `cargo astrae test --workspace --locked` запускает тесты движка.

Для запуска собранного редактора в Windows используй
`& "$env:CARGO_TARGET_DIR\release\astrae-editor.exe" --project "$project"`.

У отдельной Rust-игры свои тесты. Если её `Cargo.toml` находится рядом
с `project.astraengine`, используй сохранённый путь. При отдельном каталоге
кода подставь в `$manifest` абсолютный путь к манифесту игры. Сверь
требуемые ресурсы и имя пакета с её README.

```powershell
$manifest = Join-Path $project 'Cargo.toml'
```

Флаг `--locked` требует актуального `Cargo.lock`. Только при создании
новой Rust-игры без файла блокировки сначала выполни
`cargo generate-lockfile --manifest-path "$manifest"`. Не пересоздавай
существующий `Cargo.lock` ради прохождения проверки.

```powershell
cargo astrae check --locked --manifest-path "$manifest" --all-targets
cargo astrae test --locked --manifest-path "$manifest"
```

Если игра поставляет свой плеер для F5, собери его в той же сессии
командой `cargo astrae build --release --locked --manifest-path "$manifest" --bins`.
Для `"game": "demo"` файл `astrae-game-demo` должен лежать рядом с `astrae`
и `astrae-editor` в каталоге `release`. В Windows у программ расширение `.exe`.

Сохраняй существующий каталог вывода. Дожидайся параллельных сборок.
Не меняй `CARGO_HOME` и `CARGO_BUILD_BUILD_DIR`, не создавай отдельные папки
для каждой пересборки, не запускай `cargo clean` и не удаляй старые сборки
или логи. Кэш обслуживается автоматически. Сообщи, что было собрано,
какие тесты прошли и что осталось непроверенным.
