# Проверки Astrae для ИИ и разработчиков

В этой папке лежат тестовые сцены и сценарии. Игровой рантайм и рендер находятся в `crates/`. Для артефактов и результатов указывайте отдельный выходной каталог.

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
