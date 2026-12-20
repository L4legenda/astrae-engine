//! Native command list and labels used by the Astrae layer inspector.
use super::*;

fn parse_rgb(value: &str) -> Option<[f32; 4]> {
    let [r, g, b] = super::super::palette::parse(value)?;
    Some([r, g, b, 1.])
}
pub(super) fn catalog() -> impl Iterator<Item = &'static engine::CommandSpec> {
    engine::command_specs().iter().filter(|s| {
        (s.id.starts_with("layer.")
            || s.id.starts_with("style.presets.")
            || s.id.starts_with("pattern.")
            || s.id.starts_with("gradient.presets.")
            || s.id.starts_with("shape.presets.")
            || s.id == "edit.definePattern"
            || (s.id.starts_with("filter.") && s.menu.first() == Some(&"Filter"))
            || matches!(
                s.id,
                "type.create" | "type.edit" | "type.setStyle" | "shape.create" | "shape.edit"
            ))
            && !matches!(
                s.id,
                "layer.select"
                    | "layer.setProps"
                    | "layer.layerContentOptions"
                    | "layer.layerStyle.replace"
                    | "layer.layerStyle.defaultFor"
                    | "layer.layerStyle.makeDefault"
            )
            && !s.id.ends_with(".list")
    })
}

pub(super) fn parse_color(text: &str) -> Option<[f32; 4]> {
    let text = text.trim().trim_start_matches('#');
    if text.len() == 8 {
        if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut color = parse_rgb(&text[..6])?;
        color[3] = u8::from_str_radix(&text[6..], 16).ok()? as f32 / 255.0;
        Some(color)
    } else {
        parse_rgb(text)
    }
}
pub(super) fn color_hex(color: [f32; 4]) -> String {
    let [r, g, b, a] = color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    if a < 255 {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

pub(super) fn title(id: &str) -> String {
    if let Some(kind) = id.strip_prefix("layer.newAdjustmentLayer.") {
        return match kind {
            "brightnessContrast" => "Яркость / контрастность",
            "levels" => "Уровни",
            "curves" => "Кривые",
            "hueSaturation" => "Цветовой тон / насыщенность",
            "vibrance" => "Сочность",
            "exposure" => "Экспозиция",
            "colorBalance" => "Цветовой баланс",
            "blackWhite" => "Чёрно-белое",
            "photoFilter" => "Фотофильтр",
            "channelMixer" => "Микширование каналов",
            "gradientMap" => "Карта градиента",
            "selectiveColor" => "Выборочная коррекция цвета",
            "invert" => "Инверсия",
            "posterize" => "Постеризация",
            "threshold" => "Порог",
            "colorLookup" => "Поиск цвета",
            _ => {
                return engine::commands::find(id)
                    .map_or_else(|| kind.into(), |s| s.label.trim_end_matches('…').into());
            }
        }
        .into();
    }
    match id {
        "style.presets.apply" => "Применить сохранённый стиль",
        "style.presets.new" => "Сохранить стиль слоя",
        "style.presets.edit" => "Управление наборами стилей",
        "style.presets.reset" => "Восстановить встроенные стили",
        "pattern.presets.select" => "Выбрать узор",
        "pattern.presets.apply" => "Применить сохранённый узор",
        "pattern.presets.new" | "edit.definePattern" => "Сохранить изображение как узор",
        "pattern.presets.edit" => "Управление наборами узоров",
        "pattern.rename" => "Переименовать узор",
        "pattern.delete" => "Удалить узор из библиотеки",
        "pattern.import" => "Импортировать узоры",
        "pattern.export" => "Экспортировать узоры",
        "gradient.presets.apply" => "Заливка из сохранённого градиента",
        "gradient.presets.new" => "Сохранить градиент",
        "gradient.presets.edit" => "Управление наборами градиентов",
        "gradient.presets.reset" => "Восстановить встроенные градиенты",
        "shape.presets.place" => "Добавить сохранённую фигуру",
        "shape.presets.new" => "Сохранить фигуру",
        "shape.presets.edit" => "Управление наборами фигур",
        "shape.presets.reset" => "Восстановить встроенные фигуры",
        "layer.new.layer" => "Новый слой",
        "layer.new.group" => "Новая группа",
        "layer.groupLayers" | "layer.new.groupFromLayers" => "Сгруппировать выделенные",
        "layer.ungroupLayers" => "Разгруппировать",
        "layer.duplicate" => "Дублировать",
        "layer.delete" => "Удалить",
        "layer.renameLayer" => "Переименовать",
        "layer.mergeLayers" => "Объединить выделенные",
        "layer.mergeDown" => "Объединить с нижним",
        "layer.mergeVisible" => "Объединить видимые",
        "layer.flattenImage" => "Свести изображение",
        "layer.layerMask.revealAll" => "Добавить белую маску",
        "layer.layerMask.hideAll" => "Добавить чёрную маску",
        "layer.layerMask.delete" => "Удалить маску",
        "layer.layerMask.apply" => "Применить маску",
        "layer.layerMask.edit" => "Плотность и растушёвка маски",
        "layer.layerMask.enabled" => "Включить / выключить маску",
        "layer.createClippingMask" => "Создать обтравочную маску",
        "layer.releaseClippingMask" => "Снять обтравочную маску",
        "layer.linkLayers" => "Связать слои",
        "layer.unlinkLayers" => "Разорвать связь",
        "layer.newFillLayer.solidColor" => "Цветовая заливка",
        "layer.newFillLayer.gradient" => "Градиентная заливка",
        "layer.newFillLayer.pattern" => "Заливка узором",
        "type.create" => "Новый текстовый слой",
        "type.edit" => "Содержимое текста",
        "type.setStyle" => "Шрифт и оформление текста",
        "shape.create" => "Новая векторная фигура",
        "shape.edit" => "Параметры векторной фигуры",
        "layer.layerStyle.dropShadow" => "Тень",
        "layer.layerStyle.innerShadow" => "Внутренняя тень",
        "layer.layerStyle.outerGlow" => "Внешнее свечение",
        "layer.layerStyle.innerGlow" => "Внутреннее свечение",
        "layer.layerStyle.stroke" => "Обводка",
        "layer.layerStyle.bevelEmboss" => "Тиснение",
        "layer.layerStyle.colorOverlay" => "Наложение цвета",
        "layer.layerStyle.gradientOverlay" => "Наложение градиента",
        "layer.layerStyle.patternOverlay" => "Наложение узора",
        "layer.layerStyle.satin" => "Глянец",
        "layer.layerStyle.clear" => "Очистить стиль",
        "layer.layerStyle.copyLayerStyle" => "Копировать стиль",
        "layer.layerStyle.pasteLayerStyle" => "Вставить стиль",
        "layer.layerStyle.blendingOptions" => "Параметры наложения",
        "layer.layerStyle.globalLight" => "Глобальное освещение",
        "layer.smartObjects.convertToSmartObject" => "Преобразовать в смарт-объект",
        "layer.rasterize.layer" => "Растрировать слой",
        "layer.quickExportAsPng" => "Экспортировать слой в PNG",
        "filter.other.highPass" => "Цветовой контраст",
        "filter.blur.gaussian" | "filter.blur.gaussianBlur" => "Размытие по Гауссу",
        "filter.sharpen.unsharpMask" => "Контурная резкость",
        _ => {
            return engine::commands::find(id).map_or_else(
                || id.to_owned(),
                |s| s.label.trim_end_matches('…').to_owned(),
            );
        }
    }
    .into()
}
