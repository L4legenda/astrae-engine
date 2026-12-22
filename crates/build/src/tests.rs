use super::*;
use tempfile::TempDir;

const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n";

fn fingerprint(dir: &Path, path: u64, profile: u64) {
    fs::create_dir_all(dir).unwrap();
    let fp = serde_json::json!({"path": path, "profile": profile});
    fs::write(dir.join("lib-game.json"), fp.to_string()).unwrap();
    fs::write(dir.join("lib-game"), "0123456789abcdef").unwrap();
}

struct Cache {
    home: TempDir,
    profile: PathBuf,
    // Explicit, distinct times keep these tests independent of filesystem clock resolution.
    start: SystemTime,
}

impl Cache {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("astrae/build-v1/ab/0123456789abcd");
        let profile = root.join("debug");
        fs::create_dir_all(profile.join("incremental")).unwrap();
        fs::write(root.join("CACHEDIR.TAG"), TAG).unwrap();
        fs::write(profile.join(".cargo-build-lock"), []).unwrap();
        Self {
            home,
            profile,
            start: SystemTime::now() + Duration::from_secs(600),
        }
    }

    fn collect(&self, limit: u64, days: u32) -> usize {
        let now = self.start + days * DAY + Duration::from_secs(300);
        collect(self.home.path(), limit, now).unwrap()
    }

    fn product(&self, path: PathBuf, index: u64) {
        fs::write(&path, [0; 512]).unwrap();
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(self.start + Duration::from_secs(index))
            .unwrap();
    }

    fn incremental(&self, index: u64) -> PathBuf {
        let path = self.profile.join(format!("incremental/demo-{index:013}"));
        let dir = path.join("s-ab-cd-0123456789abcdefghijklmno");
        fs::create_dir_all(&dir).unwrap();
        fs::write(path.join("s-ab-cd.lock"), []).unwrap();
        self.product(dir.join("dep-graph.bin"), index);
        path
    }

    fn variants(&self) -> Vec<PathBuf> {
        (1..=4).map(|i| self.incremental(i)).collect()
    }
}

#[test]
fn pressure_can_evict_even_the_last_variant() {
    let cache = Cache::new();
    let paths = cache.variants();
    assert_eq!(cache.collect(2048, 0), 0);
    assert_eq!(cache.collect(1536, 0), 1);
    assert!(!paths[0].exists());
    assert!(paths[1].exists());
    assert_eq!(cache.collect(0, 0), 3);
    assert_eq!(cache.collect(0, 0), 0);
    assert!(paths.iter().all(|p| !p.exists()));
}

#[test]
fn profiles_share_a_budget_even_for_recent_variants() {
    let mut cache = Cache::new();
    let older = cache.variants();
    cache.profile.set_file_name("release");
    cache.start += Duration::from_secs(60);
    let newer = cache.variants();
    fs::write(cache.profile.join(".cargo-build-lock"), []).unwrap();
    assert_eq!(cache.collect(3072, 0), 2);
    assert!(!older[0].exists() && !older[1].exists());
    assert!(newer.iter().all(|p| p.exists()));
    assert_eq!(cache.collect(0, 0), 6);
    assert!(!older[2].exists() && !newer[2].exists());
}

#[test]
fn arbitrary_target_directories_are_never_discovered() {
    let mut cache = Cache::new();
    for name in [
        "target",
        "astrae/build-v1/reports",
        "astrae/build-v1/aa/user",
    ] {
        cache.profile = cache.home.path().join(name).join("debug");
        let paths = cache.variants();
        fs::write(cache.profile.parent().unwrap().join("CACHEDIR.TAG"), TAG).unwrap();
        fs::write(cache.profile.join(".cargo-build-lock"), []).unwrap();
        assert_eq!(cache.collect(0, 90), 0);
        assert!(paths.iter().all(|p| p.exists()));
    }
}

#[test]
fn superseded_and_dormant_entries_expire_even_below_budget() {
    let cache = Cache::new();
    cache.variants();
    assert_eq!(cache.collect(u64::MAX, 29), 0);
    assert_eq!(cache.collect(u64::MAX, 31), 2);
    assert_eq!(cache.collect(u64::MAX, 61), 2);
    assert!(cache.profile.join(".cargo-build-lock").exists());
}

#[test]
fn running_build_and_final_output_directories_are_off_limits() {
    let cache = Cache::new();
    let paths = cache.variants();
    let lock = lock(&cache.profile.canonicalize().unwrap()).unwrap();
    assert_eq!(cache.collect(0, 100), 0);
    drop(lock);
    fs::write(cache.profile.join(".cargo-artifact-lock"), []).unwrap();
    assert_eq!(cache.collect(0, 100), 0);
    fs::remove_file(cache.profile.join(".cargo-artifact-lock")).unwrap();
    fs::write(
        cache.profile.parent().unwrap().join("CACHEDIR.TAG"),
        b"other",
    )
    .unwrap();
    assert_eq!(cache.collect(0, 100), 0);
    assert!(paths.iter().all(|path| path.exists()));
}

#[test]
fn unfinished_or_unrecognized_sessions_and_reports_survive() {
    let cache = Cache::new();
    let paths = cache.variants();
    fs::create_dir(paths[0].join("s-new-id-working")).unwrap();
    let note = paths[1].join("s-ab-cd-0123456789abcdefghijklmno/manual.txt");
    let report = cache.profile.join("results.txt");
    for path in [&note, &report] {
        fs::write(path, b"keep").unwrap();
    }
    let output = cache.home.path().join("saved.exe");
    fs::hard_link(
        paths[2].join("s-ab-cd-0123456789abcdefghijklmno/dep-graph.bin"),
        &output,
    )
    .unwrap();
    assert_eq!(cache.collect(0, 90), 2);
    assert_eq!(fs::read(note).unwrap(), b"keep");
    assert_eq!(fs::read(report).unwrap(), b"keep");
    assert_eq!(fs::metadata(output).unwrap().len(), 512);
    assert!(paths[0].exists());
}

#[test]
fn legacy_dependencies_are_removed_with_their_own_fingerprints_only() {
    let cache = Cache::new();
    let deps = cache.profile.join("deps");
    fs::create_dir_all(&deps).unwrap();
    for i in 0..4 {
        let fp = cache.profile.join(format!(".fingerprint/game-{i:016x}"));
        fingerprint(&fp, 12, 34);
        cache.product(deps.join(format!("libgame-{i:016x}.rlib")), i);
    }
    let other = deps.join("libother-0000000000000000.rlib");
    fs::write(&other, b"keep").unwrap();
    assert_eq!(cache.collect(u64::MAX, 0), 0);
    assert_eq!(cache.collect(0, 0), 4);
    for i in 0..4 {
        assert!(
            !cache
                .profile
                .join(format!(".fingerprint/game-{i:016x}"))
                .exists()
        );
        assert!(!deps.join(format!("libgame-{i:016x}.rlib")).exists());
    }
    assert!(other.exists());
}

#[test]
fn grouped_units_need_a_cargo_fingerprint() {
    let cache = Cache::new();
    let dir = cache.profile.join("build/game");
    for i in 0..4 {
        let unit = dir.join(format!("{i:016x}"));
        fs::create_dir_all(unit.join("out")).unwrap();
        cache.product(unit.join("out/game.rlib"), i);
        fingerprint(&unit.join("fingerprint"), 12, 34);
        if i == 0 {
            fs::write(unit.join("fingerprint/lib-game"), []).unwrap();
        }
    }
    assert_eq!(cache.collect(0, 2), 3);
    assert!(dir.join("0000000000000000").exists());
    assert!(!dir.join("0000000000000001").exists());
    assert!(!dir.join("0000000000000002").exists());
}

#[test]
fn unexpected_files_in_cargo_metadata_prevent_unit_removal() {
    let cache = Cache::new();
    let dir = cache.profile.join("build/game/0123456789abcdef");
    fs::create_dir_all(dir.join("out")).unwrap();
    fingerprint(&dir.join("fingerprint"), 12, 34);
    for name in ["report.txt", "fingerprint/report.txt"] {
        let report = dir.join(name);
        fs::write(&report, b"keep").unwrap();
        assert_eq!(cache.collect(0, 90), 0);
        assert_eq!(fs::read(&report).unwrap(), b"keep");
        fs::remove_file(report).unwrap();
    }
    assert_eq!(cache.collect(0, 90), 1);
}

#[test]
fn legacy_build_scripts_only_own_recognized_products() {
    let cache = Cache::new();
    for (i, target, product) in [
        (
            0,
            "build-script-build-script-build",
            "build_script_build-0000000000000000.exe",
        ),
        (1, "run-build-script-build-script-build", "output"),
        (2, "run-build-script-build-script-build", "report.txt"),
    ] {
        let name = format!("demo-{i:016x}");
        let marker = cache.profile.join(".fingerprint").join(&name);
        fs::create_dir_all(&marker).unwrap();
        fs::write(
            marker.join(format!("{target}.json")),
            br#"{"path":12,"profile":34}"#,
        )
        .unwrap();
        fs::write(marker.join(target), "0123456789abcdef").unwrap();
        let dir = cache.profile.join("build").join(&name);
        fs::create_dir_all(&dir).unwrap();
        cache.product(dir.join(product), i);
    }
    assert_eq!(cache.collect(0, 90), 2);
    assert!(
        cache
            .profile
            .join("build/demo-0000000000000002/report.txt")
            .exists()
    );
}

#[test]
fn different_dependency_versions_and_profiles_keep_their_own_slots() {
    let cache = Cache::new();
    for (i, (path, profile)) in [(1, 1), (1, 2), (2, 1), (1, 1), (1, 2), (2, 1)]
        .into_iter()
        .enumerate()
    {
        let dir = cache.profile.join(format!("build/game/{i:016x}"));
        fingerprint(&dir.join("fingerprint"), path, profile);
        fs::create_dir(dir.join("out")).unwrap();
        cache.product(dir.join("out/game.rlib"), i as u64);
    }
    assert_eq!(cache.collect(u64::MAX, 0), 0);
    assert_eq!(cache.collect(u64::MAX, 31), 4);
    assert_eq!(cache.collect(0, 31), 2);
}

#[test]
fn changed_after_inventory_is_skipped() {
    let cache = Cache::new();
    let path = cache.incremental(1);
    let profile = cache.profile.canonicalize().unwrap();
    let entry = layout::inventory(&profile).pop().unwrap();
    fs::write(path.join("new.txt"), b"keep").unwrap();
    assert!(entry.remove(&profile).is_err());
    assert!(path.join("new.txt").exists());
}

#[test]
fn windows_and_native_profiles_share_one_limit() {
    let mut cache = Cache::new();
    let root = cache.profile.parent().unwrap().to_path_buf();
    let native = cache.incremental(1);
    for (index, target) in ["x86_64-pc-windows-msvc", "x86_64-pc-windows-gnullvm"]
        .iter()
        .enumerate()
    {
        cache.profile = root.join(target).join("release");
        let path = cache.incremental(2 + index as u64);
        fs::write(root.join(target).join("CACHEDIR.TAG"), TAG).unwrap();
        fs::write(cache.profile.join(".cargo-build-lock"), []).unwrap();
        assert_eq!(cache.collect(1024, 0), index);
        assert!(path.exists());
    }
    assert!(!native.exists());
    assert_eq!(cache.collect(512, 0), 1);
    assert_eq!(cache.collect(512, 0), 0);
}

#[test]
fn busy_profile_counts_but_cannot_be_evicted() {
    let mut cache = Cache::new();
    let busy = cache.incremental(1);
    let guard = lock(&cache.profile.canonicalize().unwrap()).unwrap();
    cache.profile.set_file_name("custom");
    let free = cache.incremental(2);
    fs::write(cache.profile.join(".cargo-build-lock"), []).unwrap();
    assert_eq!(cache.collect(512, 0), 1);
    assert!(busy.exists() && !free.exists());
    drop(guard);
    assert_eq!(cache.collect(0, 0), 1);
}

// Sparse files exercise the actual byte boundary without allocating 9 GiB.
#[cfg(unix)]
#[test]
fn eight_gib_cap_spans_workspaces_and_evicts_windows_products() {
    let cache = Cache::new();
    let root = cache.home.path().join("astrae/build-v1");
    let windows = root.join("cd/abcdef01234567/x86_64-pc-windows-msvc");
    let release = windows.join("release");
    fs::create_dir_all(release.join("deps")).unwrap();
    for dir in [&windows, windows.parent().unwrap()] {
        fs::write(dir.join("CACHEDIR.TAG"), TAG).unwrap();
    }
    fs::write(release.join(".cargo-build-lock"), []).unwrap();
    let fp = release.join(".fingerprint/game-0123456789abcdef");
    fingerprint(&fp, 1, 1);
    let exe = release.join("deps/game-0123456789abcdef.exe");
    let gib = 1024 * MIB;
    File::create(&exe).unwrap().set_len(gib).unwrap();
    let native = cache.profile.join("deps");
    fs::create_dir_all(&native).unwrap();
    fingerprint(
        &cache.profile.join(".fingerprint/game-1111111111111111"),
        1,
        1,
    );
    let lib = native.join("libgame-1111111111111111.rlib");
    let file = File::create(&lib).unwrap();
    file.set_len(7 * gib - 1024).unwrap();
    file.set_modified(cache.start).unwrap();
    assert_eq!(cache.collect(MAX_MIB * MIB, 0), 0);
    file.set_len(8 * gib - 1024).unwrap();
    file.set_modified(cache.start).unwrap();
    assert_eq!(cache.collect(MAX_MIB * MIB, 0), 1);
    assert!(!exe.exists() && !fp.exists());
    assert!(lib.exists());
    assert_eq!(cache.collect(MAX_MIB * MIB, 0), 0);
}
