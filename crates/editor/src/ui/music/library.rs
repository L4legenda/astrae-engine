//! File discovery, decoding and the lightweight cross-process render observer.
//! All filesystem and sample work stays off the egui thread.
use astrae_audio::preview::{self, Clip};
use astrae_music::{Score, studio};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone)]
pub(super) struct Roots {
    pub output: PathBuf,
    pub masters: PathBuf,
    pub assets: PathBuf,
    /// In a source checkout the independent music MCP server can be shared
    /// across projects. This collection is always read-only in the drawer.
    pub shared: Option<PathBuf>,
}

impl Roots {
    pub fn new(project: &Path, assets: &Path) -> Self {
        let masters = project.join("Music");
        let configured = std::env::var_os("ASTRAE_MUSIC_ROOT")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        let shared = if let Some(configured) = &configured {
            configured
                .parent()
                .filter(|p| p.ends_with("Music") && configured.ends_with("RustStudio"))
                .map(Path::to_owned)
        } else {
            std::env::current_exe()
                .ok()
                .as_deref()
                .and_then(Self::checkout)
        };
        let output = configured.unwrap_or_else(|| masters.join("RustStudio"));
        Self {
            output,
            masters,
            assets: assets.join("music"),
            shared,
        }
    }

    fn checkout(exe: &Path) -> Option<PathBuf> {
        let profile = exe.parent()?;
        if !matches!(profile.file_name()?.to_str()?, "release" | "debug") {
            return None;
        }
        let target = profile.parent()?;
        if !target.ends_with("target") {
            return None;
        }
        Some(target.parent()?.join("Music"))
    }

    fn collections(&self) -> Vec<PathBuf> {
        let mut roots = vec![self.output.clone()];
        let local = self.masters.join("RustStudio");
        if self.output != local {
            roots.push(local);
        }
        if let Some(shared) = &self.shared {
            let extra = shared.join("RustStudio");
            if !roots.contains(&extra) {
                roots.push(extra);
            }
        }
        roots
    }
}

#[derive(Clone)]
pub(super) struct Song {
    pub file: PathBuf,
    pub title: String,
    pub seconds: f64,
    pub score: Option<Arc<Score>>,
    pub modified: SystemTime,
}
impl Song {
    pub fn format(&self) -> String {
        self.file
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_uppercase()
    }
    fn load(file: PathBuf, modified: SystemTime) -> Self {
        let stem = file.file_stem().unwrap_or_default().to_string_lossy();
        let studio = stem == "track";
        let title = if studio {
            file.parent()
                .and_then(Path::file_name)
                .unwrap_or_default()
                .to_string_lossy()
        } else {
            stem
        };
        let score = if studio {
            let path = file.with_file_name("score.json");
            if path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                studio::read_score(&path).ok().map(Arc::new)
            } else {
                None
            }
        } else {
            None
        };
        let seconds = score
            .as_ref()
            .map(|s| s.seconds())
            .or_else(|| preview::duration(&file))
            .unwrap_or_default();
        Self {
            title: title.replace('_', " "),
            file,
            modified,
            seconds,
            score,
        }
    }
}

fn visit(
    dir: &Path,
    levels: usize,
    skip: Option<&Path>,
    files: &mut BTreeMap<PathBuf, (usize, PathBuf, SystemTime)>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    // On Windows an editor manifest can have a verbatim drive prefix while
    // ASTRAE_MUSIC_ROOT points to the very same folder with a plain drive path.
    // Use a stable key, keeping the source path for progress and playback.
    let identity = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || Some(path.as_path()) == skip {
            continue;
        }
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir()
            && levels > 0
            && !matches!(
                name.to_ascii_lowercase().as_str(),
                "build" | "instruments" | "stems" | "target" | "__pycache__"
            )
        {
            visit(&path, levels - 1, skip, files);
        }
        if !kind.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let Some(priority) = ["wav", "ogg", "mp3"].iter().position(|&x| x == ext) else {
            continue;
        };
        let key = identity.join(e.file_name()).with_extension("");
        if files.get(&key).is_some_and(|old| old.0 <= priority) {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        let stamp = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        files.insert(key, (priority, path, stamp));
    }
}

pub(super) fn scan(roots: &Roots, previous: &[Song]) -> Vec<Song> {
    let mut files = BTreeMap::new();
    for path in roots.collections() {
        visit(&path, 1, None, &mut files);
    }
    visit(
        &roots.masters,
        1,
        Some(&roots.masters.join("RustStudio")),
        &mut files,
    );
    if let Some(shared) = &roots.shared {
        visit(shared, 1, Some(&shared.join("RustStudio")), &mut files);
    }
    visit(&roots.assets, 5, Some(&roots.output), &mut files);
    let cache: BTreeMap<_, _> = previous.iter().map(|s| (&s.file, s)).collect();
    let mut songs: Vec<_> = files
        .into_values()
        .map(|(_, file, stamp)| {
            cache
                .get(&file)
                .filter(|old| old.modified == stamp)
                .map(|s| (*s).clone())
                .unwrap_or_else(|| Song::load(file, stamp))
        })
        .collect();
    songs.sort_by_key(|s| std::cmp::Reverse(s.modified));
    songs
}

/// Stereo peaks and the energy of bass, middle and treble for each 20 ms slice.
pub(super) struct Decoded {
    pub clip: Clip,
    pub peaks: Vec<[f32; 2]>,
    pub energy: Vec<[f32; 3]>,
}

impl Decoded {
    pub(super) fn read(path: &Path) -> anyhow::Result<Self> {
        let clip = Clip::read(path)?;
        let mut peaks = vec![];
        let mut energy = vec![];
        let (mut lo, mut mid) = (0., 0.);
        let rate = clip.rate() as f32;
        let alpha = |f: f32| 1. - (-std::f32::consts::TAU * f / rate).exp();
        let (low, high) = (alpha(170.), alpha(1800.));
        for block in clip.samples().chunks((clip.rate() / 50).max(1) as usize) {
            let mut top = [0f32; 2];
            let mut sum = [0.; 3];
            for &[l, r] in block {
                let l = l as f32 / 32768.;
                let r = r as f32 / 32768.;
                top[0] = top[0].max(l.abs());
                top[1] = top[1].max(r.abs());
                let x = 0.5 * (l + r);
                lo += low * (x - lo);
                mid += high * (x - mid);
                for (s, v) in sum.iter_mut().zip([lo, mid - lo, x - mid]) {
                    *s += v * v;
                }
            }
            peaks.push(top);
            energy.push(sum.map(|v| (v / block.len() as f32).sqrt()));
        }
        Ok(Self {
            clip,
            peaks,
            energy,
        })
    }
}

pub(super) enum Event {
    Songs(Vec<Song>),
    Job(studio::Job, Arc<Score>),
    End(PathBuf),
    Loaded(PathBuf, Result<Decoded, String>),
}

pub(super) enum Request {
    Open(bool),
    Refresh,
    Decode(PathBuf),
}
pub(super) struct Library {
    pub roots: Roots,
    rx: mpsc::Receiver<Event>,
    tx: mpsc::Sender<Request>,
}

impl Library {
    pub fn start(roots: Roots, ctx: egui::Context) -> Self {
        let (tx, requests) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let mut paths = roots.clone();
        std::thread::spawn(move || {
            // Windows may give us both a verbatim and an ordinary drive path.
            if let Some(extra) = &paths.shared
                && (paths.masters == *extra
                    || paths
                        .masters
                        .canonicalize()
                        .is_ok_and(|path| extra.canonicalize().is_ok_and(|p| p == path)))
            {
                paths.shared = None;
            }
            let collections = paths.collections();
            let send = |event| {
                if events.send(event).is_ok() {
                    ctx.request_repaint();
                }
            };
            let mut last_scan = None;
            let mut songs = vec![];
            let mut job: Option<(PathBuf, studio::Job, Arc<Score>)> = None;
            let mut open = false;
            loop {
                let delay = if job.is_some() {
                    75
                } else if open {
                    210
                } else {
                    850
                };
                let mut refresh = false;
                let mut load = None;
                match requests.recv_timeout(Duration::from_millis(delay)) {
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Ok(next) => {
                        for req in std::iter::once(next).chain(requests.try_iter()) {
                            match req {
                                Request::Refresh => refresh = true,
                                Request::Open(v) => {
                                    open = v;
                                    refresh = v;
                                }
                                Request::Decode(path) => load = Some(path),
                            }
                        }
                    }
                }
                if let Some(path) = load {
                    let decoded = Decoded::read(&path).map_err(|e| format!("{e:#}"));
                    send(Event::Loaded(path, decoded));
                }
                let current = collections
                    .iter()
                    .find_map(|root| studio::pending(root).into_iter().next());
                if current.as_ref().map(|(path, j)| (path, j))
                    != job.as_ref().map(|(path, j, _)| (path, j))
                {
                    let before = job
                        .as_ref()
                        .map(|(path, j, _)| path.with_file_name(&j.name).join("track.wav"));
                    job = current.and_then(|(path, j)| {
                        let score = if let Some((p, _, s)) = &job
                            && p == &path
                        {
                            s.clone()
                        } else {
                            Arc::new(studio::read_score(&path.join("score.json")).ok()?)
                        };
                        Some((path, j, score))
                    });
                    if let Some((_, j, s)) = &job {
                        send(Event::Job(j.clone(), s.clone()));
                    } else if let Some(path) = before {
                        send(Event::End(path));
                        refresh = true;
                    }
                }
                if refresh
                    || (open
                        && last_scan
                            .is_none_or(|t: Instant| t.elapsed() > Duration::from_millis(1500)))
                {
                    let next = scan(&paths, if refresh { &[] } else { &songs });
                    if refresh
                        || !next
                            .iter()
                            .map(|s| (&s.file, s.modified))
                            .eq(songs.iter().map(|s| (&s.file, s.modified)))
                    {
                        songs = next;
                        send(Event::Songs(songs.clone()));
                    }
                    last_scan = Some(Instant::now());
                }
            }
        });
        Self { roots, rx, tx }
    }
    pub fn poll(&self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
    pub fn request(&self, req: Request) {
        let _ = self.tx.send(req);
    }
}
