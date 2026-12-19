# Clinic of Desires

Самостоятельный проект игры на Astrae. В эту папку входят код игры и данные навигации. Полный набор ресурсов, модели, диалоги и сцены остаются в каталоге игры. Для запуска нужен корень ресурсов с `levels/doctor_office.scene` и остальным содержимым проекта.

## Запуск

Команды выполняются из корня репозитория Astrae. Подставьте свой путь к ресурсам в `CLINIC_ASSETS`.

```powershell
$env:CARGO_TARGET_DIR = 'G:\Astrae-Editor-Checks\standalone\target'
$env:CLINIC_ASSETS = 'G:\Clinic-of-desires-bevy\assets'
cargo build --locked --release -p astrae -p astrae-editor
cargo build --locked --release --manifest-path games/clinic/Cargo.toml --bins
& "$env:CARGO_TARGET_DIR\release\clinic-of-desires.exe" --assets $env:CLINIC_ASSETS --start-game
```

Для запуска через **F5** добавьте `"game": "clinic"` в манифест проекта `project.astraengine`. Редактор передаст уровень и корень ресурсов в `astrae-game-clinic.exe`. Сохранена совместимость с именем `clinic-of-desires`. Сцена комнаты или её временный снимок задаёт место начала игры. Остальные сцены открываются для просмотра.

## Разделение ответственности

Игра определяет персонажей, сценарий смены, пациентов, кабинеты, расположение дверей, мини-игры, интерфейс и обработку событий. Библиотеки движка загружают ресурсы и уровни, проигрывают графы и анимации, рассчитывают физику и навигацию, выводят звук и изображение. Игровые метаданные реплик хранятся в блоке `clinic` файлов `.dialog`. Кэш диалогов использует этот блок через `DialogueLibrary::with_extension`.

## Проверки

```powershell
cargo test --locked --manifest-path games/clinic/Cargo.toml -- --test-threads=2
& "$env:CARGO_TARGET_DIR\release\clinic-of-desires.exe" --assets $env:CLINIC_ASSETS --game-shot G:\Astrae-Editor-Checks\clinic.png --start-game --run-seconds 2 --width 960 --height 540
```

Параметры `--auto-dialogue`, `--auto-play` и `--tour` доступны в режиме `--game-shot`. Команда `--help` выводит полный список.
