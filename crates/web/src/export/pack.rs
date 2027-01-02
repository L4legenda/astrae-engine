use super::*;
use flate2::{Compression, write::GzEncoder};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    io::Write,
};

const CHUNK: usize = 8 * 1024 * 1024;

/// Paths relative to the project asset root. No implicit inclusion of source
/// code, editor state, OS metadata or symlink targets.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Options {
    #[serde(default)]
    exclude: Vec<String>,
    #[serde(default)]
    include: Vec<String>,
    /// Only for custom players which handle Event::AssetProgress.
    #[serde(default)]
    after_menu: Vec<String>,
}

#[derive(Debug)]
pub(super) struct Files {
    initial: Vec<String>,
    deferred: Vec<String>,
}

#[derive(Default, Serialize)]
pub(super) struct Data {
    chunks: Vec<Chunk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    menu_chunks: Option<usize>,
    /// Several imports may reference the same texture under different paths.
    /// Mount one shared byte view without rewriting any asset references.
    aliases: BTreeMap<String, Vec<String>>,
    audio: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct Chunk {
    name: String,
    size: usize,
    files: Vec<(String, usize)>,
}
#[derive(Default)]
struct Buffer {
    bytes: Vec<u8>,
    files: Vec<(String, usize)>,
}

impl Buffer {
    fn flush(&mut self, out: &Path, data: &mut Data) -> Result<()> {
        if self.files.is_empty() {
            return Ok(());
        }
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(&self.bytes)?;
        let bytes = encoder.finish()?;
        let name = format!("assets-{}.bin", blake3::hash(&bytes).to_hex());
        fs::write(out.join(&name), &bytes)?;
        data.chunks.push(Chunk {
            name,
            size: bytes.len(),
            files: std::mem::take(&mut self.files),
        });
        self.bytes.clear();
        Ok(())
    }
}

fn runtime_asset(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "scene"
            | "sceneb"
            | "json"
            | "glb"
            | "fbx"
            | "dialog"
            | "dcharacter"
            | "locale"
            | "dataset"
            | "material"
            | "material3d"
            | "wgsl"
            | "wesl"
            | "hovl"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "bmp"
            | "tga"
            | "ico"
            | "pastrae"
            | "pastraeb"
            | "svg"
            | "ttf"
            | "otf"
            | "hdr"
            | "exr"
            | "ktx2"
            | "wav"
            | "mp3"
            | "ogg"
            | "flac"
            | "bin"
    )
}

pub(super) fn collect(project: &Path, root: &Path, scene: &str) -> Result<Files> {
    let config = project.join("web-build.json");
    let options: Options = if config.try_exists()? {
        serde_json::from_slice(&fs::read(&config)?).context("Проверьте web-build.json")?
    } else {
        Options::default()
    };
    for path in options
        .exclude
        .iter()
        .chain(&options.include)
        .chain(&options.after_menu)
    {
        ensure!(
            files::is_portable_asset_path(path),
            "Недопустимый путь в web-build.json — {path}"
        );
    }
    let mut list = Vec::new();
    files::visit_project_entries(root, usize::MAX, |path, _, kind| {
        if kind.is_file()
            && !options.exclude.iter().any(|part| path.starts_with(part))
            && (runtime_asset(path) || options.include.iter().any(|part| path.starts_with(part)))
        {
            list.push(files::portable_asset_path(path).context("Недопустимый путь к ресурсу")?);
        }
        Ok(())
    })?;
    for file in [
        astrae_assets::registry::FILE,
        ".bevy-editor-asset-moves.json",
        ".dialogue-variables.json",
    ] {
        if root
            .join(file)
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
        {
            list.push(file.to_owned());
        }
    }
    list.sort_unstable();
    list.dedup();
    ensure!(
        scene.is_empty() || list.iter().any(|name| name == scene),
        "Стартовая сцена «{scene}» не попала в сборку. Проверьте путь, регистр букв и исключения в web-build.json."
    );
    // Keep metadata with the menu. When both groups reference identical
    // bytes, pack the first copy early so menu resources are always available.
    let (deferred, initial) = list.into_iter().partition(|file| {
        !file.starts_with('.')
            && options
                .after_menu
                .iter()
                .any(|path| Path::new(file).starts_with(path))
    });
    Ok(Files { initial, deferred })
}

pub(super) fn build(root: &Path, files: Files, out: &Path) -> Result<Data> {
    let mut data = Data::default();
    let mut originals = HashMap::<blake3::Hash, String>::new();
    let mut buffer = Buffer::default();
    let mut cooker = Assets::default();
    let initial = files.initial.len();
    let count = initial + files.deferred.len();
    for (index, relative) in files.initial.into_iter().chain(files.deferred).enumerate() {
        if index == initial {
            buffer.flush(out, &mut data)?;
            data.menu_chunks = Some(data.chunks.len());
        }
        if index % 50 == 0 {
            eprintln!("Astrae assets {index}/{count}");
        }
        let path = root.join(&relative);
        let extension = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let mut bytes = match extension.as_str() {
            "fbx" => cooker
                .pack_fbx(root, &path)
                .with_context(|| format!("Импорт {relative}"))?,
            "pastrae" => {
                let mut cooked = Vec::new();
                astrae_assets::images::Archive::open(&path)?.cook(&mut cooked)?;
                cooked
            }
            _ => fs::read(&path).with_context(|| format!("Чтение {relative}"))?,
        };
        if matches!(extension.as_str(), "wav" | "mp3" | "ogg" | "flac") {
            // Audio is loaded independently by Web Audio. The game worker
            // only needs WAV headers for simulation timing.
            let name = format!("sound-{}.{extension}", blake3::hash(&bytes).to_hex());
            fs::write(out.join(&name), &bytes)?;
            data.audio.insert(relative.clone(), name);
            bytes.truncate(if extension == "wav" { 44 } else { 0 });
        }
        if bytes.len() >= 1024 {
            let hash = blake3::hash(&bytes);
            if let Some(original) = originals.get(&hash) {
                data.aliases
                    .entry(original.clone())
                    .or_default()
                    .push(relative);
                continue;
            }
            originals.insert(hash, relative.clone());
        }
        if buffer.bytes.len() + bytes.len() > CHUNK {
            buffer.flush(out, &mut data)?;
        }
        buffer.files.push((relative, bytes.len()));
        buffer.bytes.append(&mut bytes);
    }
    buffer.flush(out, &mut data)?;
    eprintln!("Astrae assets {count}/{count}");
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    #[test]
    fn packages_only_runtime_data_and_streams_audio_separately() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("assets");
        let out = t.path().join("web");
        fs::create_dir_all(root.join(".astrae-engine")).unwrap();
        fs::create_dir(&out).unwrap();
        for (name, b) in [
            ("test.scene", "scene"),
            ("музыка.wav", "wave"),
            (".env", "secret"),
            ("skip.json", "skip"),
            (".astrae-engine/private.json", "state"),
            ("source.rs", "source"),
        ] {
            fs::write(root.join(name), b).unwrap();
        }
        fs::write(
            t.path().join("web-build.json"),
            r#"{"exclude":["skip.json"]}"#,
        )
        .unwrap();
        let list = collect(t.path(), &root, "test.scene").unwrap();
        let data = build(&root, list, &out).unwrap();
        assert_eq!(data.audio.len(), 1);
        assert_eq!(data.chunks.len(), 1);
        assert_eq!(
            data.chunks[0].files,
            vec![("test.scene".into(), 5), ("музыка.wav".into(), 4)]
        );
        let mut raw = vec![];
        flate2::read::GzDecoder::new(fs::File::open(out.join(&data.chunks[0].name)).unwrap())
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(raw, b"scenewave");
    }

    #[test]
    fn duplicate_files_share_bytes_without_losing_paths() -> Result<()> {
        let t = tempfile::tempdir()?;
        let root = t.path().join("assets");
        let out = t.path().join("out");
        fs::create_dir_all(root.join("copies"))?;
        fs::create_dir(&out)?;
        fs::write(root.join("a.png"), [5; 4096])?;
        fs::write(root.join("copies/b.png"), [5; 4096])?;
        fs::write(root.join("copies/c.png"), [8; 4096])?;
        let data = build(&root, collect(t.path(), &root, "")?, &out)?;
        assert_eq!(data.aliases["a.png"], ["copies/b.png"]);
        assert_eq!(
            data.chunks[0].files,
            [
                ("a.png".to_owned(), 4096),
                ("copies/c.png".to_owned(), 4096)
            ]
        );
        Ok(())
    }

    #[test]
    fn menu_mounts_first_even_when_an_alias_sorts_before_the_original() -> Result<()> {
        let t = tempfile::tempdir()?;
        let root = t.path().join("assets");
        let out = t.path().join("out");
        fs::create_dir_all(root.join("levels"))?;
        fs::create_dir(&out)?;
        fs::write(root.join("levels/office.scene"), "test")?;
        fs::write(root.join("levels/duplicate.png"), [8; 2048])?;
        fs::write(root.join("menu.png"), [8; 2048])?;
        let config = t.path().join("web-build.json");
        fs::write(&config, r#"{"after_menu":["levels"]}"#)?;
        let data = build(
            &root,
            collect(t.path(), &root, "levels/office.scene")?,
            &out,
        )?;
        assert_eq!(data.menu_chunks, Some(1));
        assert_eq!(data.chunks.len(), 2);
        assert_eq!(data.chunks[0].files, [("menu.png".into(), 2048)]);
        assert_eq!(data.chunks[1].files, [("levels/office.scene".into(), 4)]);
        assert_eq!(data.aliases["menu.png"], ["levels/duplicate.png"]);
        fs::write(&config, r#"{"after_menu":["../private"]}"#)?;
        assert!(collect(t.path(), &root, "").is_err());
        Ok(())
    }

    #[test]
    fn filters_are_component_based_and_cannot_exclude_the_selected_scene() -> Result<()> {
        let t = tempfile::tempdir()?;
        let root = t.path().join("assets");
        fs::create_dir_all(root.join("levels"))?;
        fs::create_dir_all(root.join("levels-alternate"))?;
        fs::write(root.join("levels/intro.scene"), "scene")?;
        fs::write(root.join("levels-alternate/intro.scene"), "scene")?;
        fs::write(root.join("text.dat"), "text")?;
        let config = t.path().join("web-build.json");
        fs::write(&config, r#"{"exclude":["levels"],"include":["text.dat"]}"#)?;
        let error = collect(t.path(), &root, "levels/intro.scene").unwrap_err();
        assert!(error.to_string().contains("levels/intro.scene"));
        assert_eq!(
            collect(t.path(), &root, "levels-alternate/intro.scene")?.initial,
            ["levels-alternate/intro.scene", "text.dat"]
        );
        fs::write(config, r#"{"include":["../.git"]}"#)?;
        assert!(collect(t.path(), &root, "").is_err());
        Ok(())
    }
}
