# Образцы Substance Painter

Три маленьких синтетических контейнера HDF5 сгенерированы тестовыми функциями из `src/editor/model_paint_spp_fixture.rs` проекта Bevy Editor, ревизия `d534202`. Генератор адаптирован из SubCraft под лицензией MIT, см. [LICENSE-MIT](../../../crates/editor/vendor/subcraft-spp/LICENSE-MIT).

- `paint.spp` использует `assbin_quad()`, `document(0)` и `cache_blob(4, 2, &pixels)` для канала 128. В красном канале восемь значений от 0 до 70 с шагом 10, в альфа-канале 255.
- `bitmap.spp` использует `assbin_quad()`, `document_with_bitmap` и `bitmap_blob([204, 45, 19, 255])`, без кэша.
- `tiles.spp` использует `assbin_udim()` и `document_with_udim()`.

Файлы содержат тестовые данные. Для их чтения не нужна установка Substance Painter или Bevy.
