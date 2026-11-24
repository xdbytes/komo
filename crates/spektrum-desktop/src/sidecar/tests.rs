//! 参数附属文件的测试：都在临时目录里做，测完删掉。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use spektrum_core::edit::{self, EditState, Film};

use super::{APP_VERSION, LoadError, Sidecar, Target, fnv1a64};

/// 测试用的临时目录，里面放一张“照片”（内容无所谓）和一个“用户目录”。
struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "spektrum-sidecar-{}-{}-{name}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("photos")).unwrap();
        fs::create_dir_all(root.join("user")).unwrap();
        fs::write(root.join("photos/IMG_0001.tif"), b"not really a tiff").unwrap();
        Self { root }
    }

    fn photo(&self) -> PathBuf {
        self.root.join("photos/IMG_0001.tif")
    }

    fn user(&self) -> PathBuf {
        self.root.join("user")
    }

    fn sidecar(&self) -> Sidecar {
        Sidecar::new(&self.photo(), Some(&self.user()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ =
                fs::set_permissions(self.root.join("photos"), fs::Permissions::from_mode(0o755));
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn state(ev: f64) -> EditState {
    EditState {
        film: Film {
            exposure: ev,
            ..Film::default()
        },
        ..EditState::default()
    }
}

fn set_modified(path: &Path, time: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

#[test]
fn fnv1a64_matches_the_reference_vectors() {
    // FNV 的作者公布的测试向量。
    assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
}

#[test]
fn names_the_two_locations() {
    let scratch = Scratch::new("names");
    let sidecar = scratch.sidecar();
    let photo = fs::canonicalize(scratch.photo()).unwrap();

    let mut beside = photo.clone().into_os_string();
    beside.push(".spektrum");
    assert_eq!(sidecar.beside(), Path::new(&beside));

    let hash = fnv1a64(photo.to_string_lossy().as_bytes());
    assert_eq!(
        sidecar.fallback().unwrap(),
        scratch
            .user()
            .join("Sidecars")
            .join(format!("IMG_0001.tif.{hash:016x}.spektrum"))
    );
    let name = sidecar
        .fallback()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy();
    let hex = name
        .strip_prefix("IMG_0001.tif.")
        .and_then(|rest| rest.strip_suffix(".spektrum"))
        .unwrap();
    assert_eq!(hex.len(), 16);

    // 同一张照片换个写法（相对的、带 ..），对应的还是同一对文件。
    let other = Sidecar::new(
        &scratch.root.join("photos/../photos/IMG_0001.tif"),
        Some(&scratch.user()),
    );
    assert_eq!(other.beside(), sidecar.beside());
    assert_eq!(other.fallback(), sidecar.fallback());
}

#[test]
fn saves_beside_the_photo_and_reads_it_back() {
    let scratch = Scratch::new("round-trip");
    let mut sidecar = scratch.sidecar();
    assert_eq!(sidecar.load().unwrap(), None);
    assert_eq!(sidecar.target(), Target::Beside);

    let written = sidecar.save(&state(0.5)).unwrap().unwrap().to_path_buf();
    assert_eq!(written, sidecar.beside());
    assert_eq!(
        fs::read_to_string(&written).unwrap(),
        edit::to_toml(&state(0.5), APP_VERSION).unwrap()
    );
    assert!(sidecar.fallback().is_some_and(|path| !path.exists()));
    // 临时文件改名后不留下。
    assert_eq!(
        fs::read_dir(scratch.root.join("photos")).unwrap().count(),
        2
    );

    let mut reopened = scratch.sidecar();
    assert_eq!(reopened.load().unwrap(), Some(state(0.5)));
    assert_eq!(reopened.target(), Target::Beside);
}

#[test]
fn does_not_overwrite_a_newer_or_broken_file() {
    for (name, text) in [
        (
            "newer",
            "format = 99\napp = \"9.0.0\"\n\n[film]\nid = \"N0001\"\n",
        ),
        ("broken", "format = 1\n[exposure]\nev = \"half\"\n"),
        ("syntax", "this is not toml"),
    ] {
        let scratch = Scratch::new(name);
        let mut sidecar = scratch.sidecar();
        fs::write(sidecar.beside(), text).unwrap();

        let error = sidecar.load().unwrap_err();
        match (name, &error) {
            ("newer", LoadError::Newer { found, .. }) => assert_eq!(*found, 99),
            ("newer", other) => panic!("应该是 Newer，结果是 {other:?}"),
            (_, LoadError::Invalid { .. }) => {}
            (_, other) => panic!("应该是 Invalid，结果是 {other:?}"),
        }
        assert_eq!(sidecar.target(), Target::Locked);
        assert!(sidecar.save(&state(1.0)).unwrap().is_none());
        assert_eq!(fs::read_to_string(sidecar.beside()).unwrap(), text);
        assert!(sidecar.fallback().is_some_and(|path| !path.exists()));
    }
}

/// 照片所在的目录不可写：存到用户目录，下次打开从那里读。
#[cfg(unix)]
#[test]
fn falls_back_to_the_user_directory() {
    use std::os::unix::fs::PermissionsExt as _;

    let scratch = Scratch::new("fallback");
    let photos = scratch.root.join("photos");
    fs::set_permissions(&photos, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(photos.join("probe"), b"").is_ok() {
        // root 不受权限位限制（例如在 Docker 里跑），造不出“不可写”。
        eprintln!("跳过：当前用户能写只读目录");
        return;
    }

    let mut sidecar = scratch.sidecar();
    assert_eq!(sidecar.load().unwrap(), None);
    let written = sidecar.save(&state(-1.25)).unwrap().unwrap().to_path_buf();
    assert_eq!(written, sidecar.fallback().unwrap());
    assert_eq!(sidecar.target(), Target::Fallback);
    assert!(!sidecar.beside().exists());

    let mut reopened = scratch.sidecar();
    assert_eq!(reopened.load().unwrap(), Some(state(-1.25)));
    assert_eq!(reopened.target(), Target::Fallback);
}

/// 两处都有时取最近改过的那个，以后也往那里写。
#[test]
fn prefers_the_newer_of_two_files() {
    let scratch = Scratch::new("both");
    let sidecar = scratch.sidecar();
    let beside = sidecar.beside().to_path_buf();
    let fallback = sidecar.fallback().unwrap().to_path_buf();
    fs::create_dir_all(fallback.parent().unwrap()).unwrap();
    fs::write(&beside, edit::to_toml(&state(1.0), APP_VERSION).unwrap()).unwrap();
    fs::write(&fallback, edit::to_toml(&state(2.0), APP_VERSION).unwrap()).unwrap();
    let earlier = SystemTime::now() - Duration::from_secs(3600);
    let later = SystemTime::now() - Duration::from_secs(60);

    set_modified(&beside, earlier);
    set_modified(&fallback, later);
    let mut sidecar = scratch.sidecar();
    assert_eq!(sidecar.load().unwrap(), Some(state(2.0)));
    assert_eq!(sidecar.target(), Target::Fallback);

    set_modified(&beside, later);
    set_modified(&fallback, earlier);
    let mut sidecar = scratch.sidecar();
    assert_eq!(sidecar.load().unwrap(), Some(state(1.0)));
    assert_eq!(sidecar.target(), Target::Beside);
}

/// 没有用户目录时，照片旁边能写就照常写。
#[test]
fn works_without_a_user_directory() {
    let scratch = Scratch::new("no-user-dir");
    let mut sidecar = Sidecar::new(&scratch.photo(), None);
    assert!(sidecar.fallback().is_none());
    assert_eq!(sidecar.load().unwrap(), None);
    assert!(sidecar.save(&state(0.25)).unwrap().is_some());
    assert_eq!(
        Sidecar::new(&scratch.photo(), None).load().unwrap(),
        Some(state(0.25))
    );
}

#[test]
fn user_files_create_their_missing_directory() {
    // 第一次运行时用户目录还不存在，设置和最近打开列表也要存得下来。
    let scratch = Scratch::new("user-files");
    let path = scratch.root.join("new-user/Spektrum/settings.toml");
    super::write_user_file(&path, "a = 1\n").unwrap();
    super::write_user_file(&path, "a = 2\n").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "a = 2\n");
}

#[test]
fn sidecar_beside_a_moved_folder_is_not_recreated() {
    let scratch = Scratch::new("moved-folder");
    let path = scratch.root.join("moved-away/IMG_0001.tif.spektrum");
    assert!(super::write_atomically(&path, "a = 1\n").is_err());
    assert!(!path.parent().unwrap().exists());
}
