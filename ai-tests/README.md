# Проверки Astrae для ИИ и разработчиков

В этой папке лежат тестовые сцены и сценарии. Игровой рантайм и рендер находятся в `crates/`. Для артефактов и результатов указывайте отдельный выходной каталог.

## Границы движка и тесты редактора

`python ai-tests/architecture.py` проверяет рабочие области Cargo и зависимости приложений, библиотек и игр. Дополнительный флаг `--player G:/Astrae-Editor-Checks/standalone/target/release/astrae.exe` проверяет запуск отдельной игры для обычной сцены и для несохранённого снимка во временном проекте с тестовым плеером. Тесты `level.rs` сверяют видимость, освещение и камеры в исходном и упакованном уровне. Тесты `editor/checks/narrative.rs` проверяют граф, вкладки, историю, предпросмотр и сохранение. В `editor/dialogue_text.rs` собраны проверки форматирования и поиска на Unicode.

Обычный запуск `cargo test --locked --workspace` обходится без установленной игры. Для дополнительных проверок с GPU и внешними образцами укажите каталоги исходного редактора и ресурсов игры. Сценарий диалогов работает с копиями документов во временной папке.

```powershell
$env:CARGO_TARGET_DIR = 'G:\Astrae-Editor-Checks\target'
$env:ASTRAE_BEVY_EDITOR = 'G:\bevy-editor'
$env:ASTRAE_CLINIC_ASSETS = 'G:\Clinic-of-desires-bevy\assets'
$env:TEMP = 'G:\Astrae-Editor-Checks\dialogue-gpu'
New-Item -ItemType Directory -Force -Path $env:TEMP | Out-Null
$env:TMP = $env:TEMP
$env:ASTRAE_DIALOGUE_PREVIEW_DIR = $env:TEMP
cargo test --locked --workspace -- --include-ignored --test-threads=2
```

Для проверки только диалогов запустите `cargo test --locked -p astrae-editor narrative -- --include-ignored --test-threads=1` с теми же переменными окружения. В `editor/checks/narrative_ui.rs` проверяются взаимодействия мышью и клавиатурой. При заданном `ASTRAE_DIALOGUE_PREVIEW_DIR` проверка на GPU сохраняет кадры `dialogue-*.png`. Кадр `dialogue-compare.png` показывает граф «Сигнал из туманности» из теста Bevy Editor без системной шапки и нижней панели. Кадры `trace`, `wire`, `lift`, `dissolve` и `restore` помогают сверять подсветку связей и анимацию.

Кадры `authoring`, `navigator`, `issues`, `rules` и `reading` показывают редактирование ветвящегося диалога, поиск, замечания, условия и предпросмотр. Для проверки при малой высоте есть `compact`, `rules-compact`, `portraits-compact`, `text-compact`, `search-compact` и `color-compact`. Кадры `dpi-125`, `dpi-150` и `compact-dpi-150` проверяют масштаб дисплея отдельно от масштаба графа. Цветные прямоугольники в тестовой галерее заменяют квадратный, вертикальный и горизонтальный портреты.

## Комната

```powershell
cargo run --release --locked -- --play ai-tests/room/room.json
cargo test -p astrae --locked -- --include-ignored
```

`room/checks.rs` проверяет частоту тиков и предел догоняющих шагов, коллизии игрока со стеной и дверью, дальность и направление взаимодействия, а также остановку двери при закрытии. Тесты с графическим устройством запускаются с `--include-ignored` на Vulkan или Metal. Первый сравнивает смешанный рендер с эталонной отрисовкой из одного буфера, второй проходит комнату через публичный API `astrae::headless`.

Оконный сценарий использует Python с Pillow. Он запускает комнату, отправляет WASD и E только в её окно и сохраняет снимки в указанный каталог.

```powershell
python ai-tests/room/window-smoke.py G:/Astrae-v02-Checks/astrae-v02.exe G:/Astrae-v02-Checks/results
```

## Headless и MCP

Для режима открытого редактора есть [отдельные сценарии и инструкция](../docs/mcp.md#проверки). В `ai-tests/mcp/` находятся клиент stdio, сквозной прогон, сравнение кадров, проверка через Python SDK и профилирование. В `ai-tests/editor/checks/mcp*.rs` проверяются очередь, отмена, конфликты версий и история. Все сборки, копии и снимки можно хранить за пределами репозитория на диске G.

Безоконный режим повторяет проверку комнаты: `room/door.json` идёт к двери, нажимает кнопку, ждёт открытия и проходит в проём, сохраняя три снимка.

```powershell
cargo run --release --locked -- --headless --play ai-tests/room/room.json --script ai-tests/room/door.json --out G:/Astrae-v02-Checks/headless
cargo run --release --locked -- --headless --play ai-tests/room/room.json --out G:/Astrae-v02-Checks/headless --frames 2 --keys W --ticks 20
```

Снимки и `state.json` появляются в каталоге `--out`; сценарий без `--out` пишет в `headless/`, а покадровый режим без `--out` только печатает JSON-состояние. Формат шагов сценария описан в корневом README. Инструмент `run_script` сервера `astrae-mcp` принимает тот же файл, а `screenshot` возвращает PNG прямо в ответе MCP.

```powershell
cargo build --release --locked -p astrae-mcp
.\target\release\astrae-mcp.exe
```

Сервер читает JSON-RPC по одной строке из stdin и отвечает строкой в stdout, поэтому его можно подключить как `command` в любом MCP-клиенте. На macOS бинарь называется `./target/release/astrae-mcp`. Диагностика графического устройства идёт в stderr.

## Статический рендер

Скрипт запускает один и тот же встроенный бенчмарк для двух сборок с чередованием очередности. Он проверяет число экземпляров и вызовов отрисовки, сохраняет полные логи и считает медианы p50/p95.

```powershell
python ai-tests/compare-static.py G:/Astrae-v02-Checks/astrae-v01.exe G:/Astrae-v02-Checks/astrae-v02.exe G:/Astrae-v02-Checks/results
```

## Визуальный редактор

`editor/checks.rs` проверяет сохранение и переоткрытие, несохранённый снимок F5, иерархию, два формата импорта Bevy и файловые операции с обновлением ссылок и откатом. Для проверки реальной сцены укажите путь к исходному редактору в `ASTRAE_BEVY_EDITOR`.

```powershell
$env:ASTRAE_BEVY_EDITOR = 'G:/bevy-editor'
cargo test --locked --release -p astrae-editor -- --include-ignored
python ai-tests/editor/window-smoke.py G:/Astrae-Editor-Checks/target/release/astrae-editor.exe G:/Astrae-Editor-Checks/window
```

Оконный сценарий создаёт отдельный проект, использует тестовые куб и пирамиду и сохраняет снимки при эффективном масштабе интерфейса 100% и 150%. Он требует Python с Pillow и активный сеанс Windows.

### Редактор изображений

`cargo test --locked -p astrae-editor ui::images::` проверяет в том числе быстрое перетаскивание цвета, действия с выделением, маски, фокус клавиатуры, кадры и восстановление после конфликта сохранения. Сценарии в `editor/checks/images_ux.rs` отправляют события в интерфейс редактора и проверяют положение команд, состояние документа и пиксели. Отдельно движок рисования проверяется командой `cargo test --locked -p astrae-paint`.

Для снимков на GPU запустите `cargo test --locked -p astrae-editor ui::images:: -- --include-ignored --test-threads=1`. Внешние файлы для дополнительных сценариев тесты копируют во временный проект. Укажите абсолютные пути в переменных окружения.

| Переменная | Назначение |
| --- | --- |
| `ASTRAE_IMAGE_QA_OUTPUT` | Каталог для PNG. По умолчанию используется `target/image-qa` |
| `ASTRAE_IMAGE_QA_MODEL` | Модель со скелетом `models/character/rig_character.glb` для позирования, отмены и повторного открытия |
| `ASTRAE_IMAGE_QA_COMPLEX` | Собранная модель `scenes/character/assembled.glb` для проверки мелких суставов головы, поиска костей и выбора совпадающих маркеров |
| `ASTRAE_IMAGE_QA_EXAMPLE` | PNG с соседним файлом `.png.pastrae`, содержащим анимацию с различающимися кадрами |

Без переменных с путями к исходным файлам соответствующие части графических сценариев пропускаются. Для ручной проверки узкого окна откройте снимки `42-min-zoom-transform`, `52-min-zoom-color`, `65-compact-layers-film` и `67-compact-copy`. Они показывают рабочую область 740 × 510 при масштабе интерфейса 150%.
