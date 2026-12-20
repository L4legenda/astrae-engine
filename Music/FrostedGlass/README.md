# Матовое стекло

Второй вариант музыки для медицинского кабинета. Цикл длится 3 мин 36 с. Размер 4/4, 48 тактов, темп 53⅓ BPM. В основе мелодии — нисходящая пара фа и ми над ре минорным аккордом. В середине цикла нота си плавно сменяется си-бемолем.

Включите повтор одного трека без паузы и автоматического кроссфейда. Для игрового движка подойдёт OGG с включённым зацикливанием всего файла.

- WAV — стерео, 24 бита, 44,1 кГц. Блок smpl задаёт границы цикла от 0 до 9 525 599 включительно.
- OGG Vorbis — LOOPSTART=0, LOOPEND=9525600.
- MP3 — 256 кбит/с. Точность повтора зависит от плеера.

Для рояля использованы отдельные ноты [Salamander Grand Piano v3](https://github.com/sfzinstruments/SalamanderGrandPiano) Александра Хольма (Alexander Holm), [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/), из [Tone Piano](https://github.com/tambien/Piano). Ноты транспонированы и обработаны фильтрами и реверберацией. Часть затухающих нот звучит в обратном направлении. Остальные тембры синтезированы в glass.py.

Для повторного рендера из папки FrostedGlass с FFmpeg и окружением соседнего проекта

```powershell
$py = '..\CoroDeFerro\.venv\Scripts\python.exe'
New-Item -ItemType Directory -Force -Path build | Out-Null
if (!(Test-Path ..\SoftLight\build\C4v1.mp3)) { & $py piano.py }
& $py glass.py
& $py export.py
```

