# Архитектура Astrae

## Кто от кого зависит

Стрелка указывает на зависимость. Движок можно собрать из чистой копии без установленных игр.

```text
astrae (окно и CLI) ──→ platform ──→ render
                 └───→ headless ←── astrae-mcp
                           ↓
                        runtime ───→ ecs, clock
                           └───────→ render ──→ assets ──→ scene-format
```

| Задача | Место в исходниках |
| --- | --- |
| Добавить компонент, запрос или стадию систем | [ecs](../crates/ecs/src/lib.rs) |
| Подключить системы с фиксированным шагом, извлечь кадр | [runtime](../crates/runtime/src/lib.rs) |
| Открыть сцену, выполнить последовательность команд, получить кадр без окна | [headless](../crates/headless/src/lib.rs) |
| Изменить ввод, цикл окна, консольный запуск или бенчмарк | [app](../crates/app/src), [platform](../crates/platform/src) |
| Добавить импорт данных, ссылку на ресурс или формат модели | [assets](../crates/assets/src), [scene-format](../crates/scene-format/src) |
| Изменить проход рендера, загрузку на GPU или шейдер | [render](../crates/render/src), [pbr](../crates/render/src/pbr) |
| Изменить поведение редактора и его интерфейс | [состояние и команды](../crates/editor/src/editor), [файловый менеджер](../crates/editor/src/browser_ui) |
| Подключить команду автоматизации | [mcp](../crates/mcp/src), [editor-protocol](../crates/editor-protocol/src) и [editor-ipc](../crates/editor-ipc/src) |

Сервер MCP создаёт `astrae_headless::Session` напрямую. Сервер и редактор обмениваются
командами через общий протокол. В библиотечных пакетах нет зависимости от исполняемых
приложений. Публичные пути `astrae::headless`, `astrae::runtime` и `astrae::scenes`
сохранены для существующих клиентов.

Физика, диалоги, навигация, уровни и звук подключаются по необходимости. Реальные
уровни, имена предметов, правила игры и свой плеер живут в отдельном репозитории.
Тестовые примеры и сценарии для ИИ лежат в [ai-tests](../ai-tests/README.md).
Для логов и снимков используйте каталог вне исходников.

## Симуляция

`Runtime::new` создаёт мир и регистрирует камеру и направленный свет. Для динамики
игра добавляет объекты через `add_moving`, регистрирует свои компоненты в `world_mut()`
и устанавливает `Stage<FixedUpdate>` через `set_simulation` до загрузки сцены на GPU.
Контекст системы содержит идентификатор камеры, ввод и длительность шага. Системы
оставляют камеру и свет в мире. При перемещении объекта система записывает прежнюю
позицию в `MovingTransform::previous_position`. Кадр интерполируется между тиками.

[Комната](../crates/headless/src/room.rs) показывает регистрацию трёх систем для JSON
с коллизиями, кнопкой и дверью. Обычная статичная сцена работает без стадии симуляции.
[Общий рендерер](../crates/runtime/src/scene_renderer.rs) готовит статические объекты
при загрузке. В смешанном проходе обновляется буфер движущихся объектов. У движущихся
объектов сохраняется исходная матрица родителя, включая неравномерный масштаб.
Для расчёта движения вдоль стен, попадания луча и пересечений без физического
мира используйте [Aabb](../crates/runtime/src/collision.rs).

## Навигация

Пакет [astrae-navigation](../crates/navigation/src/lib.rs) работает без рендера,
окна и ECS. `NavGrid::path` возвращает маршрут на плоскости XZ. Передайте его в
`PathFollower::path` и вызывайте `advance` на шаге симуляции. В `WalkProfile`
игра задаёт скорость, ускорение, торможение, поворот и точность прибытия. Возвращаемое
значение подходит для анимации ходьбы. Геометрия уровней, выбор цели и действие
по прибытии остаются в проекте игры. Для выбора объектов по лучу доступны
`ray_box` и `hit_vertical_capsule`.

## Запуск игры

Положите репозитории движка и игры рядом. У игры есть свой `project.astraengine`,
`asset_root`, а для проекта Rust ещё и собственные `Cargo.toml` и `Cargo.lock`.
Внешний пакет подключает нужные библиотеки, например
`astrae-assets = { path = "../astrae-engine/crates/assets" }`.

Поле `"game": "demo"` выбирает исполняемый файл `astrae-game-demo` рядом со стандартным
плеером. Разрешены 1–64 латинских буквы, цифры, дефисы и подчёркивания. Без поля
`game` сцену показывает стандартный плеер. Для проекта с игровым кодом создайте цель
`src/bin/astrae-game-demo.rs` и примите аргументы `--scene PATH --asset-root PATH`.
При наличии Cargo.toml редактор перед F5 собирает цель игры с `--locked` в профиле и
каталоге стандартного плеера. Если Cargo завершился с ошибкой, запуск отменяется.
Явный `--player` и команда MCP `scene_play` используют готовый плеер.
В настройках запуска параметр `settings.play_from_menu` переключает F5 на
`--play --asset-root PATH`. Игра должна поддерживать этот режим.
По умолчанию F5 передаёт сохранённый файл либо временный снимок несохранённой вкладки. Определяйте
проект по корню ресурсов, так как снимок может лежать в другой папке.

Пример из корня движка в PowerShell для игры `../my-project`

```powershell
$project = (Resolve-Path ../my-project).Path
$env:CARGO_TARGET_DIR = (cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).target_directory
cargo astrae
cargo astrae test --locked --manifest-path "$project/Cargo.toml"
cargo astrae build --locked --release --manifest-path "$project/Cargo.toml" --bins
python ai-tests/architecture.py --project "$project" --player "$env:CARGO_TARGET_DIR/release/astrae.exe"
```

## Импорт FBX

[Импортёр](../crates/assets/src/model/fbx.rs) ищет ближайший `fbx.import.json`
от папки модели до корня ресурсов. Без него загружается обычный FBX с индексом
сцены 0. Правила применяются при импорте и кэшируются вместе с моделью.

```json
{
  "version": 1,
  "profiles": "assemblies",
  "materials": [
    {
      "name": "Screen",
      "model": "Panel",
      "base_color_texture": "textures/screen.png",
      "emissive": [1.0, 0.9, 0.6],
      "unlit": true
    },
    {
      "prefix": "Metal_",
      "metallic": 0.9,
      "roughness": 0.4
    }
  ]
}
```

- Поля `profiles` и `materials` необязательны. Все пути внутри файла задаются от корня
  ресурсов проекта. Ссылки за пределы этого корня отклоняются.
- Точная запись в ближайшей палитре `materials.json` имеет приоритет. Для остальных
  материалов применяется первое подходящее правило. Укажите одно из полей `name`
  или `prefix`. Регистр латинских букв при сравнении материалов игнорируется.
  Дополнительный фильтр `model` совпадает с именем файла без расширения с учётом регистра.
- Правило меняет только переданные свойства. Доступны `base_color` (RGBA), `emissive`
  (RGB), `metallic` и `roughness` от 0 до 1, `double_sided`, `unlit`, `alpha_mode`
  (`opaque`, `mask`, `blend`, `add`). Карты `base_color_texture` и `emissive_texture`
  читаются как sRGB, `metallic_roughness_texture` и `normal_texture` как линейные данные.
- При заданном `profiles` каждой модели нужен файл с тем же именем и расширением
  `.json` в указанном каталоге. Для `Panel.fbx` в примере это `assemblies/Panel.json`.
  В файле хранится массив сборок. `load_model_scene(path, index)` выбирает элемент по
  индексу от нуля. В `nodes` перечислены `typed_id` узлов ufbx. `rotation` задаёт
  кватернион XYZW. Необязательное поле `adjustments` задаёт такие же преобразования
  для отдельных узлов по их идентификаторам.

```json
[
  {
    "nodes": [1],
    "translation": [0, 0, 0],
    "rotation": [0, 0, 0, 1],
    "scale": [1, 1, 1]
  }
]
```

Проба освещения доступна по логическому пути `lighting/probe.ktx2`. Если физическое
имя отличается, добавьте логический путь в `aliases` записи реестра ресурсов,
сохранив UID.

## Проверка на внешних ресурсах

Обычные тесты создают небольшой образец во временной папке. Для проверки импорта
и предпросмотра на реальном проекте
положите в его корень файл `tests/editor.json`. Пути задаются от `asset_root`.

```json
{
  "scenes": ["levels/intro.scene"],
  "models": ["models/panel.glb"],
  "min_dialogues": 1,
  "min_characters": 1,
  "min_cool_pixels": 0,
  "require_probe": false
}
```

Тесты читают модели и сцены из проекта, а для редактирования копируют документы
из `dialogue/` во временный каталог. Укажите хотя бы одну сцену с текстурами.
Остальные поля необязательны. `min_cool_pixels` задаёт минимум пикселей, где
зелёный канал превышает красный больше чем на 12. Для сохранения миниатюр
задайте в `ASTRAE_BROWSER_PREVIEW_DIR` путь к существующему каталогу. Для кадра по умолчанию выбирается первая сцена.
Чтобы сменить её, укажите `ASTRAE_TEST_SCENE`. Для сохранения снимка укажите
`ASTRAE_PREVIEW_OUT`.

```powershell
$env:ASTRAE_TEST_PROJECT = (Resolve-Path ../my-project).Path
cargo astrae test --locked -p astrae-editor external_project -- --include-ignored --test-threads=2
```
