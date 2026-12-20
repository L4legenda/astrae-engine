# Сборка и тестирование Clinic of Desires

Это отдельная рабочая область Cargo. Тесты движка с `--workspace` её не
охватывают. Выполняй команды **из корня Astrae**. Если текущая папка
`games/clinic`, сначала выполни `Set-Location ../..`. Там доступны
[правила движка](../../AGENTS.md) и команда `cargo astrae`.

В одной сессии PowerShell получи абсолютный путь к каталогу вывода движка.
Он учитывает уже заданный `CARGO_TARGET_DIR`. Так плееры окажутся рядом.

```powershell
$env:CARGO_TARGET_DIR = (cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).target_directory
cargo fmt --manifest-path games/clinic/Cargo.toml -- --check
cargo astrae check --locked --manifest-path games/clinic/Cargo.toml --all-targets
```

Для тестов укажи в `CLINIC_ASSETS` путь к полному набору ресурсов игры,
включая `levels/doctor_office.scene`. Сохрани уже заданный путь. Переменная
`ASTRAE_CLINIC_ASSETS` используется тестами редактора. Без ресурсов игры
выполни доступные проверки и явно сообщи, какие тесты не удалось запустить.

```powershell
cargo astrae test --locked --manifest-path games/clinic/Cargo.toml -- --test-threads=2
```

Для изменений рендера дополнительно запусти тесты с GPU и ресурсами игры.
Они пропускаются при обычном прогоне.

```powershell
cargo astrae test --locked --manifest-path games/clinic/Cargo.toml --lib -- --ignored --test-threads=1
```

Для запуска через F5 собери редактор, стандартный плеер и игровые программы.

```powershell
cargo astrae
cargo astrae build --release --locked --manifest-path games/clinic/Cargo.toml --bins
```

Для `"game": "clinic"` нужен `astrae-game-clinic` рядом с `astrae` в `release`.
Для отдельного запуска используй `clinic-of-desires` с `--assets`, см.
[README](README.md). Не меняй манифест ради проверки. Не создавай новый
`target` на каждый запуск и не выполняй `cargo clean`. Кэш обслуживается
автоматически. В отчёте раздели проверки игры и движка.
