# Astrae Physics

Общая библиотека для игр, инструментов и безоконной симуляции. Один экземпляр `Physics` владеет миром Rapier 0.36.1. В этом мире ткань и объёмные тела могут толкать друг друга и твёрдые тела. Библиотека готовит геометрию, распределяет массу, связывает физику с анимацией, ECS и PBR-мешами Astrae. Экспериментальный модуль `nedo` решает задачу ткани отдельно на GPU.

## Проверить в движке

Из корня репозитория на Windows или macOS запустите одну из команд.

```sh
cargo astrae run --release --locked -p astrae --example physics_lab
cargo astrae run --release --locked -p astrae --features nedo --example physics_lab -- --nedo
cargo astrae run --release --locked -p astrae --example physics_lab -- --capture physics.png --ticks 88
cargo astrae run --release --locked -p astrae --example physics_lab -- --sequence headless/physics --ticks 358
cargo astrae run --release --locked -p astrae --example physics_lab -- --bench --ticks 600
```

В [демосцене](../app/examples/physics_lab/main.rs) мяч падает на ткань, персонаж в плаще шагает на месте, пресс сжимает упругий блок. **B** подбрасывает мяч, **W** переключает ветер, **пробел** ставит на паузу, **стрелки** вращают камеру и меняют расстояние, **R** сбрасывает сцену, **Esc** закрывает окно. `--sequence` пишет PNG через один тик, начиная с нулевого, для воспроизведения при 30 кадрах/с.

`--bench` измеряет тики после 30 шагов прогрева, без рендера и чтения позиций для отрисовки. В режиме `--nedo` среднее включает ожидание очереди GPU в конце прогона. Перцентили описывают время на стороне CPU. Два режима используют разные модели деформации и ветра, это замер всей сцены, а не сравнение солверов на идентичной задаче.

## Подключить

В крейте workspace добавьте в `[dependencies]` строку `astrae-physics.workspace = true`. Во внешнем проекте укажите `astrae-physics = { path = "../astrae-engine/crates/physics" }`. Чтобы импортировать `astrae::physics` через зависимость `astrae`, добавьте к ней `features = ["physics"]`.

| Режим | Что доступно |
| --- | --- |
| `default-features = false` | Мир, геометрия, материалы, запросы и таймер без ресурсов, ECS и GPU |
| `engine` (по умолчанию) | Адаптеры `astrae-assets` и `astrae-ecs` без оконной системы |
| `nedo` | Опциональная нейросетевая ткань на wgpu 30, без CUDA и отдельного устройства |

Используется `glam 0.30`. Расстояния задаются в метрах, масса в килограммах, время в секундах, ось Y направлена вверх. Дескрипторы действуют только внутри создавшего их мира. По умолчанию один вызов `step` продвигает мир на 1/60 с.

```rust
use astrae_physics::{Fabric, Motion, Physics, Rigid, Shape, Solid, Surface, Volume};
use glam::Vec3;

let mut physics = Physics::default();
let floor = Rigid::new(Motion::Fixed,
    Shape::Box { half_extents: Vec3::new(5.0, 0.1, 5.0) }, -0.1 * Vec3::Y);
physics.add_rigid(floor)?;

let cloth = Surface::grid(Vec3::Y, Vec3::X, Vec3::Z, [11, 11])?;
let sheet = physics.add_cloth(&cloth, Fabric::default(), &[0, 10, 110, 120])?;
let ball = physics.add_rigid(Rigid::new(
    Motion::Dynamic, Shape::Sphere(0.2), Vec3::new(0.5, 1.6, 0.5)))?;
let block = Volume::cuboid(Vec3::new(2.0, 1.0, 0.0), Vec3::splat(0.35), [4; 3])?;
let soft = physics.add_solid(&block, Solid::default())?;

for _ in 0..10 {
    physics.wind(sheet, Vec3::X, 1.0)?;
    physics.step();
}
let model = physics.rigid_matrix(ball).unwrap();
let vertices: Vec<_> = physics.positions(soft)?.collect();
assert_eq!(vertices.len(), 64);
assert!(model.w_axis.y < 1.6);
# Ok::<(), anyhow::Error>(())
```

- В существующем фиксированном цикле вызывайте `step` один раз за тик. Для переменного времени кадра `FixedClock::ticks(elapsed_seconds)` возвращает число тиков и долю интерполяции. Таймер догоняет до восьми тиков за кадр.
- `Physics::from(rapier_world)` принимает существующий мир и сохраняет его шаг. Для мира с другой частотой используйте соответствующий ему таймер. Через `physics.world` доступны дополнительные коллайдеры, группы, события и суставы Rapier.
- Для кинематического тела вызывайте `move_kinematic` перед шагом. Для динамического применяйте `impulse`. Для мягкого тела укажите радиус действия импульса. `raycast` возвращает тело, точку, нормаль и расстояние по последнему рассчитанному состоянию.
- `pin` перемещает точку ткани в заданное место или освобождает её при `None`. `attach` связывает свободную точку с твёрдым телом с передачей нагрузки, `detach` разрывает связь. `remove` удаляет тело с коллайдерами.
- `Fabric` задаёт поверхностную плотность в кг/м², частоты растяжения и изгиба, трение и запас на контакт. Для самоколлизий включите `self_contact`. Контакты дискретные, возможны пересечения при резких перемещениях и на грубой сетке.
- `Solid` задаёт плотность в кг/м³, модуль Юнга в Па и коэффициент Пуассона. Например, `Solid { yield_strain: 0.04, creep: 3.0, ..Default::default() }` даёт остаточную деформацию после превышения порога. При нулевом пороге пластичность выключена.

## Одежда и анимация

[Пример персонажа](../app/examples/physics_lab/actor.rs) строит скелет, анимационный клип и меш программно. Для GLB или FBX возьмите `ModelMesh` из `Assets`, а индекс скина из узла. Создайте выкройку один раз в надетой позе. `pins` — индексы вершин **исходного** меша, например воротник и плечи. При включённой склейке совпадающие координаты в исходной позе образуют одну частицу. Отдельные UV сохраняются, для анимации используется первая копия вершины. Выключите склейку для намеренно совмещённых слоёв.

```rust
# #[cfg(feature = "engine")]
# fn example(physics: &mut astrae_physics::Physics, assets: &mut astrae_assets::Assets,
# source: astrae_assets::model::ModelMeshId, pins: &[u32], root: glam::Mat4,
# palette: &[glam::Mat4], next_palette: &[glam::Mat4]) -> anyhow::Result<()> {
use astrae_physics::{Fabric, Pattern, SkinPose};

let pose = SkinPose { root, joints: palette };
let pattern = Pattern::new(assets.model_mesh(source), pose, pins, true)?;
let mut garment = pattern.spawn(physics, assets, Fabric::default())?;

// После расчёта анимации очередного тика
garment.animate(physics, SkinPose { root, joints: next_palette })?;
physics.step();

// Перед подготовкой PBR-кадра
garment.sync(physics, assets)?;
let mesh = garment.mesh().id();
# Ok(())
# }
```

Для выбора креплений по высоте вместо ручных индексов создайте `mut pattern` с пустым списком и до `spawn` вызовите `pattern.set_pins_by(|_, point| point.y >= waist_y)`. Значение `waist_y` задаётся в мировых координатах исходной позы. Первый аргумент замыкания содержит цвета, веса и другие атрибуты вершины. Для шва достаточно выбрать любую из совпадающих вершин.

1. На каждом фиксированном тике вызовите `Model::sample_animation`, затем `world_matrices` и `joint_matrices`. Для повторного использования памяти доступны `Assets::write_world_matrices` и `Model::write_joint_matrices`.
2. В `SkinPose` передайте корневую матрицу объекта и палитру `joint_world * inverse_bind`. Для столкновений добавьте на торс и конечности `BoneCollider`. Его `animate` получает матрицы узлов **до** умножения на обратные матрицы привязки. Размеры коллайдера заданы в мировых метрах. Для сегмента постоянной длины `BoneCollider::between(physics, &nodes, root, [hip, knee], 0.07)` строит капсулу вдоль кости. Центр и ориентация следуют за первым узлом, длина задаётся при создании. При телепортации вызовите `reset` у одежды и коллайдеров.
3. Обновите все цели до единственного шага мира. После последнего тика вызовите `sync` и отрисуйте `PbrObject::new(mesh, material, Mat4::IDENTITY)` без повторного скиннинга. Для ткани подходит двусторонний материал. Изменяемый меш хранит мировые координаты, пересчитанные нормали и границы. Исходный ресурс остаётся общим.
4. Для плотной одежды замените `spawn` на `spawn_coarse(physics, assets, fabric, 0.035)`. Последний аргумент задаёт радиус объединения соседей в метрах. Движение упрощённых треугольников переносится на подробную анимированную поверхность. Полностью закреплённые участки и детали, для которых не осталось треугольников, следуют за скиннингом. Контакты рассчитываются только для упрощённой сетки. При потере складок уменьшите радиус.

## Объёмная геометрия и ECS

- Для готовых тетраэдров используйте `Volume { positions, cells }` и `add_solid`. Для рендера границы создайте `DynamicMesh::from_body`, затем вызывайте `sync`. Для обычной замкнутой модели создайте `Pattern::new(mesh, SkinPose::unskinned(root), &[], true)` и вызовите `spawn_solid(physics, assets, cell_size, material)`. Метод возвращает пару `(SoftId, DynamicMesh)`. Внутри строится тетраэдральная сетка, вершины исходной поверхности привязываются к ячейкам. Коллизии соответствуют границе ячеек. Нужна согласованная ориентация граней наружу. Для раздельных предметов создавайте отдельные тела.
- Подготовка топологии выполняется при создании. Меш с вырожденными гранями или неиспользуемыми вершинами нужно очистить перед импортом. При разрывах через низкоуровневый API `sync` возвращает ошибку. Для каждой части можно заново построить простую поверхность через `DynamicMesh::from_body`. Автоматического восстановления UV и привязок одежды после разрыва нет.
- В ECS создайте `ecs::PhysicsScene`, добавьте тело в `scene.physics` и привяжите его через `scene.bind(&mut world, entity, id)`. Вызывайте `scene.step(&mut world)` вместо отдельного шага физики. Компонент `Body` хранит дескриптор, `PhysicsPose::interpolate(alpha)` даёт матрицу твёрдого тела. После удаления сущности или компонента `Body` следующий шаг освобождает связанное тело. Дополнительные коллайдеры костей удаляйте через `physics.remove(collider.body)`. Как и другие меши Astrae, созданные ресурсы живут до уничтожения соответствующего `Assets`. При перезапуске позы используйте `reset`.

## Экспериментальный NeDO

`nedo::Nedo::new(&gpu.device, &gpu.queue)` создаёт общие вычислительные конвейеры. Один вызов `program.cloth(pattern.surface(), fabric, pattern.pins())` создаёт отдельное состояние ткани. Передайте результаты `pattern.targets` в `nedo::Frame` и вызывайте `cloth.step(&frame)` с частотой 60 Гц. При телепортации вычислите все позиции через `pattern.skinned_positions(pose, &mut positions)?` и вызовите `cloth.reset(&positions)?`, чтобы убрать скорость от предыдущего положения. Буфер `cloth.buffer()` содержит `vec4<f32>` на частицу в порядке сетки, где xyz — положение, w — масса. В примере `read_positions()` синхронно читает данные для стандартного PBR-меша Astrae.

Реализация WGSL использует [графовый оптимизатор NeDO](https://github.com/zhojyu/nedo) с шириной 96 каналов и исходными весами FP32. Градиент строится из инерции, пружин рёбер и пружин между противоположными вершинами смежных граней. Есть закрепления, горизонтальная опора и до 16 внешних сфер или капсул. Проекция контактов односторонняя, по вершинам. Нет самоколлизий, передачи импульса обратно телам и гарантии отсутствия пересечений. Для связанных объектов используйте основной мир CPU. Происхождение весов и способ их повторной упаковки описаны в [NOTICE](src/nedo/NOTICE), рядом находится [Apache-2.0](src/nedo/LICENSE).

## Проверки

```sh
cargo astrae test --locked -p astrae-physics --no-default-features
cargo astrae test --locked -p astrae-physics
cargo astrae test --locked --release -p astrae-physics --features nedo --test nedo -- --ignored --nocapture
```

Последняя команда требует Metal или Vulkan. Она сравнивает результат трёх итераций сети с эталоном, проверяет сброс после телепортации и затем рассчитывает 120 тиков ткани на движущихся креплениях. Чтобы воспроизвести эталон, запустите [nedo_reference.py](tests/nedo_reference.py) с путём к исходному файлу `2026-12-05.pt`. Только этому скрипту нужен NumPy.

Отдельный [тест Clinic](../../games/clinic/src/character/garment_test.rs) запускает анимацию ходьбы, двигает капсулы ног и проверяет положение воротника и подола на протяжении 180 тиков. Ему нужны ресурсы соседнего проекта `Clinic-of-desires-astrae/assets`. Другой путь можно задать в переменной `CLINIC_ASSETS`. Сначала настройте общий каталог вывода по [инструкции Clinic](../../games/clinic/AGENTS.md).

```sh
cargo astrae test --locked --manifest-path games/clinic/Cargo.toml walking_character_drives_robe -- --nocapture
```
