# Сборка и тестирование Astrae

Эти правила действуют для движка и всех пакетов в `crates/`. Работай из корня
исходников Astrae, где лежат `.cargo/config.toml` и `crates/build/Cargo.toml`.
Нужен Rust 1.97.1 или новее, на Windows — MSVC.

## Выбери команду по задаче

| Цель | Команда из корня Astrae |
| --- | --- |
| Собрать редактор и плеер для F5 в release | `cargo astrae` |
| Проверить изменённый пакет и его тесты | `cargo astrae check --locked -p astrae-editor --all-targets` |
| Выполнить тесты пакета | `cargo astrae test --locked -p astrae-editor` |
| Проверить пакет в Clippy без анализа зависимостей | `cargo astrae clippy --locked -p astrae-editor --all-targets --no-deps` |
| Открыть готовый редактор в Windows со стандартным `target` | `.\target\release\astrae-editor.exe --manager` |
| Собрать сервер MCP | `cargo astrae build --release --locked -p astrae-mcp` |
| Проверить форматирование | `cargo fmt --all -- --check` |
| Проверить границы движка и игр | `python ai-tests/architecture.py` |

Для локальной правки подставь имя пакета из его `Cargo.toml`. Можно указать
фильтр тестов, например `cargo astrae test --locked -p astrae-editor project_manager::projects::tests`.
Убедись, что фильтр выбрал тесты. `check` проверяет компиляцию без запуска тестов.

Для изменений в нескольких пакетах проверь весь движок. В командах
`check` и `test` без `-p` или `--workspace` Cargo выбирает только `astrae`.
Если нужен полный прогон, сразу выбери `--workspace`. При смене списка
пакетов Cargo может пересобрать общие зависимости с другим набором `features`.

```sh
cargo astrae check --workspace --all-targets --locked
cargo astrae test --workspace --locked
```

Для полной сборки используй `cargo astrae build --workspace --locked`, для
Clippy — `cargo astrae clippy --workspace --all-targets --locked -- -D warnings`.
Тесты с `--ignored` и `--include-ignored` требуют отдельных условий. Сверь GPU,
ресурсы и пути с [ai-tests/README.md](ai-tests/README.md). В отчёте укажи
команды, результат и пропущенные проверки. Отделяй ошибки сборки от замечаний
Clippy и rustfmt.

## Проекты игр

Исходники игры, её сценарии, ресурсы, тесты и манифесты принадлежат отдельному
проекту за пределами репозитория. В `crates/` помещай универсальные библиотеки,
в `ai-tests/` — небольшие тестовые сцены и сценарии проверок. Держи временные
сборки и снимки вне исходников. См. [границы пакетов](docs/architecture.md).

Для проекта Rust укажи его `--manifest-path` после `cargo astrae check`, `test`
или `build`. Для F5 собери игровой плеер в один каталог с редактором и `astrae`.
Проверь связку командой `python ai-tests/architecture.py --project ../my-project`,
при наличии готового плеера добавь `--player PATH`. Проект со сценами без
`Cargo.toml` работает со стандартным плеером. При ручном создании проекта
используй [шаблон инструкций](crates/editor/templates/project-agents.md).

## Повторные сборки

- Для повторного запуска без изменений кода используй готовую программу.
  Если задан `CARGO_TARGET_DIR`, ищи её в его папке `release`. Для запуска
  из исходников подходит `cargo astrae run --release --locked -p astrae-editor -- --manager`.
- Используй `cargo astrae` для `build`, `check`, `test`, `run` и `clippy`.
  Это локальная команда репозитория. Передавай `--locked` после подкоманды.
  При ошибке файла блокировки разберись в причине до изменения зависимостей.
- Сохраняй заданный `CARGO_TARGET_DIR` или стандартный `target`. При сообщении
  `Blocking waiting for file lock` дождись параллельной сборки. Не создавай
  отдельный каталог для каждого запуска. Не меняй `CARGO_HOME`,
  `CARGO_BUILD_BUILD_DIR`, профили и флаги компилятора ради обычной проверки.
- После успешной команды Astrae сама обслуживает [кэш](docs/cargo-cache.md).
  Не запускай `cargo clean` и не удаляй старые сборки, кэш, логи или отчёты.
