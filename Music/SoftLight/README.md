# Мягкий свет

Инструментальная музыка для кабинета. Ре мажор, 60 BPM, 48 тактов, 3 мин 12 с. Включите повтор одного файла без паузы и перекрёстного затухания.

- WAV — 24 бита, 44,1 кГц, стерео. В блоке smpl указан цикл по всей записи.
- OGG Vorbis — LOOPSTART=0 и LOOPEND=8467200. Для движков с собственным переключателем цикла включите повтор при импорте.
- MP3 — 256 кбит/с, для прослушивания.

Рояль — [Salamander Grand Piano v3](https://github.com/sfzinstruments/SalamanderGrandPiano) Александра Хольма (Alexander Holm), [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/). Отдельные ноты из [Tone Piano](https://github.com/tambien/Piano) транспонированы и обработаны фильтрами и реверберацией. Мелодия, гармония и синтезированный фон созданы для этой композиции.

Для повторного рендера из папки SoftLight с установленным FFmpeg и окружением соседнего проекта

```powershell
$py = '..\CoroDeFerro\.venv\Scripts\python.exe'
& $py piano.py
& $py soft_light.py
& $py export.py
```
