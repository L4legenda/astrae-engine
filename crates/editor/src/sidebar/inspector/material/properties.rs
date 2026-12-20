use super::*;
use std::collections::BTreeMap;

type Maps = BTreeMap<Map, TextureSource>;

struct Picker<'a, 'b> {
    assets: &'a mut InspectorAssets<'b>,
    source: &'a Material3d,
}

impl Picker<'_, '_> {
    fn map(&mut self, ui: &mut Ui, maps: &mut Maps, slot: Map, label: &str) {
        let mut value = maps.get(&slot).cloned();
        let response = image_field(
            ui,
            label,
            &mut value,
            self.assets,
            self.source.maps.contains_key(&slot),
            is_texture,
        );
        if let Some(response) = response {
            crate::mcp::inspect::response(
                ui,
                format_args!("material.map.{slot:?}"),
                "button",
                &response,
            );
        }
        if let Some(value) = value {
            maps.insert(slot, value);
        } else {
            maps.remove(&slot);
        }
    }
}

fn channel(ui: &mut Ui, name: &str, value: &mut Channel) {
    choice(
        ui,
        name,
        value,
        Channel::Red,
        &[
            (Channel::Red, "R · Красный"),
            (Channel::Green, "G · Зелёный"),
            (Channel::Blue, "B · Синий"),
            (Channel::Alpha, "A · Альфа"),
            (Channel::Gray, "Серый"),
        ],
    );
}

pub(super) fn show(
    ui: &mut Ui,
    m: &mut Material3d,
    assets: &mut InspectorAssets<'_>,
    source: &Material3d,
    query: &str,
) -> bool {
    let mut picker = Picker { assets, source };
    let mut found = section(
        ui,
        "Поверхность",
        "материал цвет albedo base color металличность metallic roughness шероховатость отражение блик specular блеск карта текстура pbr прозрачность непрозрачность opacity альфа",
        query,
        true,
        |ui| {
            color(ui, "Цвет", &mut m.albedo, [1.; 3]);
            picker.map(ui, &mut m.maps, Map::Albedo, "Текстура");
            unit(ui, "Металличность", &mut m.metallic, 0.);
            unit(ui, "Шероховатость", &mut m.roughness, 0.8);
            unit(ui, "Блик", &mut m.reflectance, 0.5);
            if m.transparency != Transparency::Opaque
                || m.refraction_enabled
                || m.blend != Blend::Mix
            {
                unit(ui, "Непрозрачность", &mut m.opacity, 1.);
            }
        },
    );
    found |= transparency(ui, m, query);
    found |= section(
        ui,
        "Карты PBR",
        "orm metallic roughness металличность шероховатость occlusion ao маска каналы texture текстура",
        query,
        false,
        |ui| {
            toggle(ui, "Упакованная карта ORM", &mut m.orm, false);
            if m.orm {
                picker.map(ui, &mut m.maps, Map::Orm, "Карта ORM");
                note(ui, "R — затенение, G — шероховатость, B — металличность.");
            } else {
                picker.map(ui, &mut m.maps, Map::Metallic, "Металличность");
                if m.maps.contains_key(&Map::Metallic) {
                    channel(ui, "Канал металла", &mut m.metallic_channel);
                }
                picker.map(ui, &mut m.maps, Map::Roughness, "Шероховатость");
                if m.maps.contains_key(&Map::Roughness) {
                    channel(ui, "Канал карты", &mut m.roughness_channel);
                }
            }
        },
    );
    found |= feature(
        ui,
        "Нормали",
        "normal map сила рельеф инверсия зеленый канал текстура",
        query,
        &mut m.normal_enabled,
        |ui| {
            picker.map(ui, &mut m.maps, Map::Normal, "Карта нормалей");
            number(ui, "Сила", &mut m.normal_scale, 1., 0.01, -16. ..=16.);
            toggle(ui, "Инвертировать Y", &mut m.normal_flip_y, false);
        },
    );
    found |= feature(
        ui,
        "Свечение",
        "эмиссия emission hdr цвет энергия яркость множитель карта сложение оператор uv2",
        query,
        &mut m.emission_enabled,
        |ui| {
            color(ui, "Цвет", &mut m.emission, [1.; 3]);
            number(
                ui,
                "Энергия",
                &mut m.emission_energy,
                1.,
                0.05,
                0. ..=10000.,
            );
            let mut physical = m.emission_nits.is_some();
            toggle(ui, "Яркость в нитах", &mut physical, false);
            if physical {
                number(
                    ui,
                    "Нит",
                    m.emission_nits.get_or_insert(100.),
                    100.,
                    1.,
                    0. ..=1_000_000.,
                );
                note(ui, "При энергии 1 за опорный белый принято 100 нит.");
            } else {
                m.emission_nits = None;
            }
            picker.map(ui, &mut m.maps, Map::Emission, "Текстура");
            if m.maps.contains_key(&Map::Emission) {
                choice(
                    ui,
                    "Смешивание",
                    &mut m.emission_operator,
                    EmissionOperator::Multiply,
                    &[
                        (EmissionOperator::Add, "Сложить"),
                        (EmissionOperator::Multiply, "Умножить"),
                    ],
                );
                toggle(ui, "Использовать UV2", &mut m.emission_uv2, false);
            }
        },
    );
    found |= feature(
        ui,
        "Затенение AO",
        "ambient occlusion окклюзия ao свет канал карта uv2",
        query,
        &mut m.ao_enabled,
        |ui| {
            if m.orm {
                note(ui, "Используется красный канал ORM.");
            } else {
                picker.map(ui, &mut m.maps, Map::AmbientOcclusion, "Карта AO");
                channel(ui, "Канал", &mut m.ao_channel);
            }
            unit(ui, "Прямой свет", &mut m.ao_light_affect, 0.);
            toggle(ui, "Использовать UV2", &mut m.ao_uv2, false);
        },
    );
    found |= feature(
        ui,
        "Изогнутые нормали",
        "bent normal карта",
        query,
        &mut m.bent_normal_enabled,
        |ui| {
            picker.map(ui, &mut m.maps, Map::BentNormal, "Текстура");
        },
    );
    found |= coatings(ui, m, &mut picker, query);
    found |= relief(ui, m, &mut picker, query);
    found |= lighting(ui, m, query);
    found |= mapping(ui, m, &mut picker, query);
    found |= geometry(ui, m, query);
    found |= stencil(ui, m, query);
    found |= program::show(ui, &mut m.shader, query, |ui| {
        picker.map(ui, &mut m.maps, Map::ShaderMask, "Маска RGBA");
    });
    found |= section(
        ui,
        "Ресурс",
        "материал имя material name render priority приоритет",
        query,
        false,
        |ui| {
            string(ui, "Имя", &mut m.name, "Материал");
            integer(ui, "Приоритет", &mut m.priority, 0, -128..=127);
        },
    );
    found
}

fn transparency(ui: &mut Ui, m: &mut Material3d, query: &str) -> bool {
    section(
        ui,
        "Прозрачность",
        "alpha альфа scissor порог hash depth prepass blend mix add вычитание сглаживание opacity смешивание отсечение непрозрачность",
        query,
        false,
        |ui| {
            choice(
                ui,
                "Режим",
                &mut m.transparency,
                Transparency::Opaque,
                &[
                    (Transparency::Opaque, "Непрозрачный"),
                    (Transparency::Alpha, "Альфа"),
                    (Transparency::Scissor, "Отсечение"),
                    (Transparency::Hash, "Альфа-хеш"),
                    (Transparency::DepthPrepass, "С предзаписью"),
                ],
            );
            if matches!(
                m.transparency,
                Transparency::Scissor | Transparency::DepthPrepass
            ) {
                unit(ui, "Порог", &mut m.alpha_scissor, 0.5);
            }
            if m.transparency == Transparency::Hash {
                number(
                    ui,
                    "Шаг хеша",
                    &mut m.alpha_hash_scale,
                    1.,
                    0.01,
                    0.01..=128.,
                );
            }
            if matches!(m.transparency, Transparency::Hash | Transparency::Scissor) {
                choice(
                    ui,
                    "Сглаживание",
                    &mut m.alpha_edge,
                    AlphaEdge::Off,
                    &[
                        (AlphaEdge::Off, "Выкл."),
                        (AlphaEdge::Coverage, "По покрытию"),
                        (AlphaEdge::CoverageToOne, "До непрозрачного"),
                    ],
                );
                if m.alpha_edge != AlphaEdge::Off {
                    unit(ui, "Ширина края", &mut m.alpha_antialias_edge, 0.3);
                }
            }
            choice(
                ui,
                "Смешивание",
                &mut m.blend,
                Blend::Mix,
                &[
                    (Blend::Mix, "Обычное"),
                    (Blend::Add, "Сложить"),
                    (Blend::Subtract, "Вычесть"),
                    (Blend::Multiply, "Умножить"),
                    (Blend::Premultiplied, "Премультипл."),
                ],
            );
        },
    )
}

fn coatings(ui: &mut Ui, m: &mut Material3d, p: &mut Picker<'_, '_>, q: &str) -> bool {
    let mut found = feature(
        ui,
        "Контурный свет",
        "rim tint тонировка сила интенсивность текстура",
        q,
        &mut m.rim_enabled,
        |ui| {
            unit(ui, "Сила", &mut m.rim, 1.);
            unit(ui, "Оттенок", &mut m.rim_tint, 0.5);
            p.map(ui, &mut m.maps, Map::Rim, "Текстура");
        },
    );
    found |= feature(
        ui,
        "Лак",
        "clearcoat clear coat лак блеск слой шероховатость покрытие текстура",
        q,
        &mut m.clearcoat_enabled,
        |ui| {
            unit(ui, "Сила", &mut m.clearcoat, 1.);
            unit(ui, "Шероховатость", &mut m.clearcoat_roughness, 0.2);
            p.map(ui, &mut m.maps, Map::Clearcoat, "Текстура");
        },
    );
    found |= feature(
        ui,
        "Анизотропия",
        "anisotropy flowmap поток направление сила",
        q,
        &mut m.anisotropy_enabled,
        |ui| {
            number(ui, "Сила", &mut m.anisotropy, 0.5, 0.005, -1. ..=1.);
            p.map(ui, &mut m.maps, Map::Anisotropy, "Карта потока");
        },
    );
    found |= feature(
        ui,
        "Подповерхностный свет",
        "subsurface scattering sss рассеяние кожа skin текстура",
        q,
        &mut m.subsurface_enabled,
        |ui| {
            unit(ui, "Рассеяние", &mut m.subsurface, 0.5);
            toggle(ui, "Режим кожи", &mut m.skin_mode, false);
            p.map(ui, &mut m.maps, Map::Subsurface, "Текстура");
        },
    );
    found |= feature(
        ui,
        "Пропускание света",
        "transmittance глубина усиление цвет текстура sss",
        q,
        &mut m.transmittance_enabled,
        |ui| {
            color(ui, "Цвет", &mut m.transmittance, [1.; 3]);
            number(
                ui,
                "Глубина, м",
                &mut m.transmittance_depth,
                0.1,
                0.002,
                0.001..=100.,
            );
            number(
                ui,
                "Усиление",
                &mut m.transmittance_boost,
                0.,
                0.005,
                0. ..=4.,
            );
            p.map(ui, &mut m.maps, Map::Transmittance, "Текстура");
        },
    );
    found |= feature(
        ui,
        "Обратное освещение",
        "backlight back light подсветка цвет текстура",
        q,
        &mut m.backlight_enabled,
        |ui| {
            color(ui, "Цвет", &mut m.backlight, [1.; 3]);
            p.map(ui, &mut m.maps, Map::Backlight, "Текстура");
        },
    );
    found |= feature(
        ui,
        "Преломление",
        "refraction glass стекло сила карта канал прозрачность",
        q,
        &mut m.refraction_enabled,
        |ui| {
            number(ui, "Сила", &mut m.refraction, 0.05, 0.002, -1. ..=1.);
            p.map(ui, &mut m.maps, Map::Refraction, "Текстура");
            if m.maps.contains_key(&Map::Refraction) {
                channel(ui, "Канал", &mut m.refraction_channel);
            }
            if m.opacity >= 1. {
                note(
                    ui,
                    "Уменьшите непрозрачность в разделе «Поверхность», чтобы увидеть объекты за стеклом.",
                );
            }
        },
    );
    found
}

fn relief(ui: &mut Ui, m: &mut Material3d, p: &mut Picker<'_, '_>, q: &str) -> bool {
    let mut found = feature(
        ui,
        "Карта высот",
        "heightmap parallax рельеф глубина параллакс слои инвертировать tangent binormal",
        q,
        &mut m.height_enabled,
        |ui| {
            p.map(ui, &mut m.maps, Map::Height, "Высоты");
            number(ui, "Глубина", &mut m.height_scale, 5., 0.1, 0. ..=100.);
            toggle(ui, "Глубокий параллакс", &mut m.deep_parallax, false);
            if m.deep_parallax {
                integer(
                    ui,
                    "Мин. слоёв",
                    &mut m.min_layers,
                    8.min(m.max_layers),
                    1..=m.max_layers,
                );
                integer(
                    ui,
                    "Макс. слоёв",
                    &mut m.max_layers,
                    32.max(m.min_layers),
                    m.min_layers..=64,
                );
            }
            toggle(ui, "Инвертировать высоты", &mut m.flip_height, false);
            toggle(ui, "Инвертировать касательную", &mut m.flip_tangent, false);
            toggle(ui, "Инвертировать битангенс", &mut m.flip_binormal, false);
            if m.uv1.projection != Projection::Uv {
                note(ui, "Параллакс работает с обычной развёрткой UV1.");
            }
        },
    );
    found |= feature(
        ui,
        "Детали",
        "detail albedo mask normal uv2 маска цвет нормали смешивание",
        q,
        &mut m.detail_enabled,
        |ui| {
            p.map(ui, &mut m.maps, Map::DetailMask, "Маска");
            p.map(ui, &mut m.maps, Map::DetailAlbedo, "Цвет");
            p.map(ui, &mut m.maps, Map::DetailNormal, "Нормали");
            choice(
                ui,
                "Смешивание",
                &mut m.detail_blend,
                DetailBlend::Mix,
                &[
                    (DetailBlend::Mix, "Обычное"),
                    (DetailBlend::Add, "Сложить"),
                    (DetailBlend::Subtract, "Вычесть"),
                    (DetailBlend::Multiply, "Умножить"),
                ],
            );
            toggle(ui, "Использовать UV2", &mut m.detail_uv2, true);
        },
    );
    found
}

fn lighting(ui: &mut Ui, m: &mut Material3d, query: &str) -> bool {
    let mut found = section(
        ui,
        "Освещение",
        "shading specular diffuse toon lambert unshaded burley блик рассеяние свет тени фон затенение shadow ambient fog туман",
        query,
        false,
        |ui| {
            choice(
                ui,
                "Режим",
                &mut m.shading,
                Shading::PerPixel,
                &[
                    (Shading::PerPixel, "По пикселям"),
                    (Shading::PerVertex, "По вершинам"),
                    (Shading::Unshaded, "Без света"),
                ],
            );
            if m.shading == Shading::PerPixel {
                choice(
                    ui,
                    "Рассеяние",
                    &mut m.diffuse,
                    Diffuse::Burley,
                    &[
                        (Diffuse::Burley, "Burley"),
                        (Diffuse::Lambert, "Ламберт"),
                        (Diffuse::Wrap, "С обтеканием"),
                        (Diffuse::Toon, "Мультфильм"),
                    ],
                );
                choice(
                    ui,
                    "Блик",
                    &mut m.specular,
                    Specular::SchlickGgx,
                    &[
                        (Specular::SchlickGgx, "Schlick GGX"),
                        (Specular::Toon, "Мультфильм"),
                        (Specular::Disabled, "Нет"),
                    ],
                );
                toggle(ui, "Принимать тени", &mut m.receive_shadows, true);
                if m.receive_shadows {
                    toggle(ui, "Тени в альфа-канал", &mut m.shadow_to_opacity, false);
                }
            }
            if m.shading != Shading::Unshaded {
                toggle(ui, "Свет окружения", &mut m.ambient_light, true);
                toggle(ui, "Затенять отражения", &mut m.specular_occlusion, true);
            }
            toggle(ui, "Туман окружения", &mut m.fog, true);
            toggle(ui, "Отбрасывать тени", &mut m.cast_shadows, true);
        },
    );
    found |= section(
        ui,
        "Грани и глубина",
        "отсечение двусторонний cull depth test draw режим проверка запись",
        query,
        false,
        |ui| {
            choice(
                ui,
                "Отсечение",
                &mut m.cull,
                Cull::Back,
                &[
                    (Cull::Back, "Задние грани"),
                    (Cull::Front, "Передние грани"),
                    (Cull::Disabled, "Нет"),
                ],
            );
            choice(
                ui,
                "Запись глубины",
                &mut m.depth_draw,
                DepthDraw::Opaque,
                &[
                    (DepthDraw::Opaque, "Непрозрачные"),
                    (DepthDraw::Always, "Всегда"),
                    (DepthDraw::Never, "Никогда"),
                ],
            );
            choice(
                ui,
                "Тест глубины",
                &mut m.depth_test,
                DepthTest::Normal,
                &[
                    (DepthTest::Normal, "Обычный"),
                    (DepthTest::Disabled, "Отключён"),
                    (DepthTest::Inverted, "Обратный"),
                ],
            );
        },
    );
    found
}

fn mapping(ui: &mut Ui, m: &mut Material3d, p: &mut Picker<'_, '_>, q: &str) -> bool {
    let mut found = section(
        ui,
        "Текстуры",
        "texture repeat filter фильтрация повторение пиксели анизотропная цвет вершин vertex color srgb оборот изнанка",
        q,
        false,
        |ui| {
            choice(
                ui,
                "Фильтр",
                &mut m.filter,
                Filter::LinearMipmaps,
                &[
                    (Filter::Nearest, "Ближайший"),
                    (Filter::Linear, "Линейный"),
                    (Filter::NearestMipmaps, "Ближайший с MIP"),
                    (Filter::LinearMipmaps, "Линейный с MIP"),
                    (Filter::NearestAnisotropic, "Анизотропный 4×"),
                    (Filter::LinearAnisotropic, "Анизотропный 8×"),
                ],
            );
            toggle(ui, "Повторять текстуры", &mut m.repeat, true);
            if !m.msdf_enabled
                && matches!(m.maps.get(&Map::Albedo), Some(TextureSource::File { .. }))
            {
                toggle(ui, "Основная текстура в sRGB", &mut m.albedo_srgb, true);
            }
            choice(
                ui,
                "Цвет вершин",
                &mut m.vertex_color,
                VertexColor::Ignore,
                &[
                    (VertexColor::Ignore, "Не учитывать"),
                    (VertexColor::Linear, "Линейный"),
                    (VertexColor::Srgb, "sRGB"),
                ],
            );
            if m.cull != Cull::Back {
                p.map(ui, &mut m.maps, Map::BackFace, "Оборот");
            }
        },
    );
    for (name, uv) in [("UV1", &mut m.uv1), ("UV2", &mut m.uv2)] {
        found |= section(
            ui,
            name,
            "проекция развёртка масштаб сдвиг смещение поворот резкость triplanar трипланарная мировая scale offset",
            q,
            false,
            |ui| {
                choice(
                    ui,
                    "Проекция",
                    &mut uv.projection,
                    Projection::Uv,
                    &[
                        (Projection::Uv, "Развёртка"),
                        (Projection::Triplanar, "Три плоскости"),
                        (Projection::WorldTriplanar, "По миру"),
                    ],
                );
                if uv.projection != Projection::Uv {
                    number(ui, "Резкость", &mut uv.sharpness, 1., 0.05, 0. ..=150.);
                }
                vector(ui, "Масштаб", &mut uv.scale, [1.; 3], 0.01);
                vector(ui, "Смещение", &mut uv.offset, [0.; 3], 0.005);
                number(
                    ui,
                    "Поворот, °",
                    &mut uv.rotation_degrees,
                    0.,
                    0.5,
                    -360. ..=360.,
                );
            },
        );
    }
    found |= feature(
        ui,
        "Текст MSDF",
        "distance field шрифт сглаживание контур диапазон обводка",
        q,
        &mut m.msdf_enabled,
        |ui| {
            number(
                ui,
                "Диапазон, px",
                &mut m.msdf_pixel_range,
                4.,
                0.1,
                0.1..=128.,
            );
            number(ui, "Обводка, px", &mut m.msdf_outline, 0., 0.05, 0. ..=64.);
        },
    );
    found
}

fn geometry(ui: &mut Ui, m: &mut Material3d, q: &str) -> bool {
    let mut found = section(
        ui,
        "Геометрия",
        "grow смещение вершин билборд billboard частицы кадры спрайт фов fov масштаб размер fixed size z clip отсечение камера точки point size пиксели",
        q,
        false,
        |ui| {
            number(ui, "Смещение, м", &mut m.grow, 0., 0.001, -100. ..=100.);
            choice(
                ui,
                "Билборд",
                &mut m.billboard,
                Billboard::Disabled,
                &[
                    (Billboard::Disabled, "Нет"),
                    (Billboard::Enabled, "К камере"),
                    (Billboard::FixedY, "Вокруг Y"),
                    (Billboard::Particles, "Частицы"),
                ],
            );
            if m.billboard != Billboard::Disabled {
                toggle(ui, "Сохранить масштаб", &mut m.keep_scale, true);
            }
            if m.billboard == Billboard::Particles {
                toggle(ui, "Следы частиц", &mut m.particle_trails, false);
                if m.particle_trails {
                    note(
                        ui,
                        "Используйте ленту или трубку с привязкой к костям. Форму следа задаёт скелет.",
                    );
                }
                integer(ui, "Столбцы", &mut m.frames[0], 1, 1..=1024);
                integer(ui, "Строки", &mut m.frames[1], 1, 1..=1024);
                number(ui, "Кадров в с", &mut m.frame_rate, 0., 0.5, 0. ..=240.);
                toggle(ui, "Повтор кадров", &mut m.loop_frames, false);
                let last = if m.loop_frames {
                    1_048_575
                } else {
                    m.frames[0] * m.frames[1] - 1
                };
                integer(ui, "Кадр", &mut m.frame, 0, 0..=last);
            }
            let mut points = m.point_size.is_some();
            toggle(ui, "Показать вершины точками", &mut points, false);
            if points {
                number(
                    ui,
                    "Размер, px",
                    m.point_size.get_or_insert(3.),
                    3.,
                    0.25,
                    0.1..=256.,
                );
            } else {
                m.point_size = None;
            }
            toggle(ui, "Фиксированный размер", &mut m.fixed_size, false);
            let mut custom = m.fov_override.is_some();
            toggle(ui, "Свой угол обзора", &mut custom, false);
            if custom {
                number(
                    ui,
                    "Обзор, °",
                    m.fov_override.get_or_insert(75.),
                    75.,
                    0.2,
                    1. ..=179.,
                );
            } else {
                m.fov_override = None;
            }
            let mut clip = m.z_clip_scale.is_some();
            toggle(ui, "Приближать по глубине", &mut clip, false);
            if clip {
                number(
                    ui,
                    "Масштаб Z",
                    m.z_clip_scale.get_or_insert(1.),
                    1.,
                    0.005,
                    0.0001..=1.,
                );
                note(
                    ui,
                    "Сдвигает глубину к камере без изменения размера в кадре. Полезно для предметов в руках.",
                );
            } else {
                m.z_clip_scale = None;
            }
        },
    );
    found |= section(
        ui,
        "Затухание",
        "близость дистанция расстояние прозрачность proximity fade distance pixel dither предел минимум максимум",
        q,
        false,
        |ui| {
            let mut proximity = m.proximity_fade.is_some();
            toggle(ui, "Смягчать пересечения", &mut proximity, false);
            if proximity {
                number(
                    ui,
                    "Глубина, м",
                    m.proximity_fade.get_or_insert(1.),
                    1.,
                    0.01,
                    0.001..=1000.,
                );
            } else {
                m.proximity_fade = None;
            }
            choice(
                ui,
                "По расстоянию",
                &mut m.distance_fade,
                DistanceFade::Disabled,
                &[
                    (DistanceFade::Disabled, "Нет"),
                    (DistanceFade::PixelAlpha, "Альфа"),
                    (DistanceFade::PixelDither, "Шум пикселей"),
                    (DistanceFade::ObjectDither, "Шум объекта"),
                ],
            );
            if m.distance_fade != DistanceFade::Disabled {
                number(ui, "Прозрачен, м", &mut m.fade_min, 0., 0.1, 0. ..=100_000.);
                number(ui, "Виден, м", &mut m.fade_max, 10., 0.1, 0. ..=100_000.);
            }
        },
    );
    found
}

fn stencil(ui: &mut Ui, m: &mut Material3d, q: &str) -> bool {
    section(
        ui,
        "Трафарет",
        "stencil outline контур обводка сквозь стены рентген xray чтение запись маска сравнение цвет",
        q,
        false,
        |ui| {
            choice(
                ui,
                "Режим",
                &mut m.stencil,
                StencilMode::Disabled,
                &[
                    (StencilMode::Disabled, "Отключён"),
                    (StencilMode::Outline, "Обводка"),
                    (StencilMode::Xray, "Сквозь стены"),
                    (StencilMode::Custom, "Вручную"),
                ],
            );
            if m.stencil == StencilMode::Disabled {
                return;
            }
            integer(ui, "Значение", &mut m.stencil_reference, 1, 0..=255);
            if m.stencil != StencilMode::Custom {
                color(ui, "Цвет", &mut m.stencil_color, [0.; 3]);
                unit(ui, "Непрозрачность", &mut m.stencil_opacity, 1.);
                if m.stencil == StencilMode::Outline {
                    number(
                        ui,
                        "Толщина, м",
                        &mut m.stencil_thickness,
                        0.01,
                        0.001,
                        0. ..=100.,
                    );
                } else {
                    note(
                        ui,
                        "Закрытые другими объектами части модели будут видны в виде силуэта.",
                    );
                }
                if m.stencil_reference == 0 {
                    note(
                        ui,
                        "Фон имеет значение 0. Выберите другое значение, чтобы увидеть эффект.",
                    );
                }
                return;
            }
            toggle(ui, "Проверять значение", &mut m.stencil_read, false);
            if m.stencil_read {
                choice(
                    ui,
                    "Сравнение",
                    &mut m.stencil_compare,
                    StencilCompare::Always,
                    &[
                        (StencilCompare::Always, "Всегда"),
                        (StencilCompare::Less, "Меньше"),
                        (StencilCompare::Equal, "Равно"),
                        (StencilCompare::LessEqual, "Меньше или равно"),
                        (StencilCompare::Greater, "Больше"),
                        (StencilCompare::NotEqual, "Не равно"),
                        (StencilCompare::GreaterEqual, "Больше или равно"),
                    ],
                );
            }
            toggle(ui, "Записывать при успехе", &mut m.stencil_write, false);
            toggle(
                ui,
                "Записывать за преградой",
                &mut m.stencil_depth_fail,
                false,
            );
            note(
                ui,
                "Сначала отрисуйте материал, записывающий маску. Порядок задаётся приоритетом в разделе «Ресурс».",
            );
        },
    )
}
