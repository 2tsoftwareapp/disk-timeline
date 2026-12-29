//! Recognize folders that tools can make again from project files, markers, or cache locations.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind {
    /// What a person would call it, such as "Rust build output".
    pub name: &'static str,
    /// What brings it back, to follow "made again": "when you build".
    pub back: &'static str,
}

const fn kind(name: &'static str, back: &'static str) -> Kind {
    Kind { name, back }
}

const PROJECT_FOLDERS: &[(&str, &[&str], Kind)] = &[
    (
        "node_modules",
        &["package.json"],
        kind("Node packages", "when you install"),
    ),
    (
        "target",
        &["Cargo.toml"],
        kind("Rust build output", "when you build"),
    ),
    (
        "target",
        &["pom.xml"],
        kind("Maven build output", "when you build"),
    ),
    (
        ".next",
        &["package.json"],
        kind("Next.js build output", "when Next.js builds"),
    ),
    (
        ".nuxt",
        &["package.json"],
        kind("Nuxt build output", "when Nuxt builds"),
    ),
    (
        ".turbo",
        &["package.json"],
        kind("Turborepo cache", "when Turborepo runs tasks"),
    ),
    (
        ".parcel-cache",
        &["package.json"],
        kind("Parcel cache", "when Parcel builds"),
    ),
    (
        "build",
        &["build.gradle", "build.gradle.kts"],
        kind("Gradle build output", "when Gradle builds"),
    ),
    (
        ".gradle",
        &[
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
        ],
        kind("Gradle project cache", "when Gradle runs"),
    ),
    (
        "Pods",
        &["Podfile"],
        kind("CocoaPods dependencies", "when you run pod install"),
    ),
    (
        ".build",
        &["Package.swift"],
        kind("Swift build output", "when Swift builds"),
    ),
    (
        ".dart_tool",
        &["pubspec.yaml"],
        kind("Dart tool files", "when you run pub get"),
    ),
];

const NPM: Kind = kind("npm cache", "when npm fetches packages");
const PNPM: Kind = kind("pnpm cache", "when pnpm fetches packages");
const PNPM_STORE: Kind = kind("pnpm package store", "when pnpm installs packages");
const YARN: Kind = kind("Yarn cache", "when Yarn fetches packages");
const PIP: Kind = kind("pip cache", "when pip fetches packages");
const UV: Kind = kind("uv cache", "when uv fetches packages");
#[cfg(not(windows))]
const HOMEBREW: Kind = kind("Homebrew cache", "when Homebrew downloads packages");
const GO_BUILD: Kind = kind("Go build cache", "when Go builds");
const PLAYWRIGHT: Kind = kind(
    "Playwright browser cache",
    "when you install Playwright browsers",
);

const HOME_FOLDERS: &[(&str, Kind)] = &[
    (
        ".bun/install/cache",
        kind("Bun cache", "when Bun fetches packages"),
    ),
    (
        ".cargo/registry",
        kind("Cargo registry cache", "when Cargo fetches dependencies"),
    ),
    (".gradle/caches", kind("Gradle cache", "when Gradle runs")),
    (".yarn/berry/cache", YARN),
    (
        "go/pkg/mod",
        kind("Go module cache", "when Go fetches modules"),
    ),
    #[cfg(not(windows))]
    (".npm/_cacache", NPM),
];

#[cfg(target_os = "macos")]
const PLATFORM_FOLDERS: &[(&str, Kind)] = &[
    (
        "Library/Developer/Xcode/DerivedData",
        kind("Xcode build output", "when Xcode builds or indexes"),
    ),
    ("Library/Caches/pnpm", PNPM),
    ("Library/pnpm/store", PNPM_STORE),
    ("Library/Caches/Yarn", YARN),
    ("Library/Caches/pip", PIP),
    ("Library/Caches/uv", UV),
    ("Library/Caches/Homebrew", HOMEBREW),
    ("Library/Caches/go-build", GO_BUILD),
    (
        "Library/Caches/CocoaPods",
        kind("CocoaPods cache", "when CocoaPods fetches dependencies"),
    ),
    ("Library/Caches/ms-playwright", PLAYWRIGHT),
];

#[cfg(all(unix, not(target_os = "macos")))]
const PLATFORM_FOLDERS: &[(&str, Kind)] = &[
    (".cache/pnpm", PNPM),
    (".local/share/pnpm/store", PNPM_STORE),
    (".cache/yarn", YARN),
    (".cache/pip", PIP),
    (".cache/uv", UV),
    (".cache/Homebrew", HOMEBREW),
    (".cache/go-build", GO_BUILD),
    (".cache/ms-playwright", PLAYWRIGHT),
];

#[cfg(windows)]
const PLATFORM_FOLDERS: &[(&str, Kind)] = &[
    ("AppData/Local/npm-cache/_cacache", NPM),
    ("AppData/Local/pnpm-cache", PNPM),
    ("AppData/Local/pnpm/store", PNPM_STORE),
    ("AppData/Local/Yarn/Cache", YARN),
    ("AppData/Local/pip/Cache", PIP),
    ("AppData/Local/uv/cache", UV),
    ("AppData/Local/go-build", GO_BUILD),
    ("AppData/Local/ms-playwright", PLAYWRIGHT),
];

/// The kind of the folder at `path`. None for anything not known to be safe to make again.
pub fn of(path: &Path) -> Option<Kind> {
    of_in(path, &crate::disk::home())
}

fn of_in(path: &Path, home: &Path) -> Option<Kind> {
    // A relative path can hide the ancestors that determine whether the folder is safe.
    if !path.is_absolute() {
        return None;
    }
    let name = path.file_name()?;
    let parent = path.parent()?;
    if !unlinked_directory(path) {
        return None;
    }

    if home.is_absolute() {
        for &(relative, result) in HOME_FOLDERS.iter().chain(PLATFORM_FOLDERS) {
            let leaf = relative.rsplit('/').next().unwrap();
            if name_candidate(name, leaf.as_ref()) && same_location(path, &home.join(relative)) {
                return Some(result);
            }
        }
    }

    if path.ancestors().any(is_bundle)
        || parent
            .ancestors()
            .any(|dir| directory_named(dir, "node_modules"))
    {
        return None;
    }

    if project_location(path, parent, home) {
        for &(folder, manifests, result) in PROJECT_FOLDERS {
            if directory_named(path, folder)
                && manifests
                    .iter()
                    .any(|manifest| regular_file(&parent.join(manifest)))
            {
                return Some(result);
            }
        }
        if directory_named(path, "obj") && has_dotnet_project(parent) {
            return Some(kind(".NET intermediate files", "when you build"));
        }
        if directory_named(path, "__pycache__") && has_bytecode(path) {
            return Some(kind("Python bytecode", "when Python imports modules"));
        }
        if regular_file(&path.join("pyvenv.cfg")) && has_python_manifest(parent) {
            return Some(kind(
                "Python virtual environment",
                "when you install from the project's package list",
            ));
        }
        if separate_cmake_build(path) {
            return Some(kind("CMake build files", "when CMake configures the build"));
        }
    }
    if cache_tag(path) {
        return Some(kind("Cache", "when the tool needs it"));
    }
    None
}

fn directory_named(path: &Path, expected: &str) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    name == expected
        || (name_candidate(name, expected.as_ref())
            && same_location(path, &path.with_file_name(expected)))
}

fn is_bundle(path: &Path) -> bool {
    const EXTENSIONS: &[&str] = &[
        "app",
        "appex",
        "bundle",
        "component",
        "driver",
        "framework",
        "kext",
        "mdimporter",
        "plugin",
        "prefPane",
        "qlgenerator",
        "saver",
        "service",
        "systemextension",
        "xpc",
    ];
    path.extension().is_some_and(|extension| {
        EXTENSIONS.iter().any(|&expected| {
            extension == expected
                || (name_candidate(extension, expected.as_ref())
                    && same_location(path, &path.with_extension(expected)))
        })
    })
}

fn project_location(path: &Path, parent: &Path, home: &Path) -> bool {
    const INSTALL_DIRS: &[&str] = &[
        "Applications",
        "Library",
        "System",
        "bin",
        "etc",
        "lib",
        "lib32",
        "lib64",
        "libexec",
        "opt",
        "sbin",
        "snap",
        "usr",
        "Program Files",
        "Program Files (x86)",
        "ProgramData",
        "Windows",
    ];
    for dir in parent.ancestors() {
        let Some(name) = dir.file_name() else {
            continue;
        };
        if home.is_absolute()
            && home
                .file_name()
                .is_some_and(|leaf| name_candidate(name, leaf))
            && same_location(dir, home)
        {
            break;
        }
        if name.as_encoded_bytes().starts_with(b".")
            || INSTALL_DIRS
                .iter()
                .any(|expected| directory_named(dir, expected))
        {
            return false;
        }
        if directory_named(dir, "AppData") {
            let temp = dir.join("Local/Temp");
            if !path
                .ancestors()
                .any(|ancestor| same_location(ancestor, &temp))
            {
                return false;
            }
        }
    }
    true
}

fn name_candidate(actual: &OsStr, expected: &OsStr) -> bool {
    actual == expected
        || (cfg!(any(windows, target_os = "macos")) && actual.eq_ignore_ascii_case(expected))
}

fn same_location(path: &Path, expected: &Path) -> bool {
    path == expected
        || (path.components().count() == expected.components().count()
            && path.components().zip(expected.components()).all(|(a, b)| name_candidate(a.as_os_str(), b.as_os_str()))
            // Case-sensitive volumes and directories can contain both spellings.
            && unlinked_directory(expected)
            && same_directory(path, expected))
}

#[cfg(unix)]
fn same_directory(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (plain_metadata(a), plain_metadata(b)) {
        (Some(a), Some(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

#[cfg(windows)]
fn same_directory(a: &Path, b: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    };

    let id = |path: &Path| {
        let file = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        crate::windows_api::file_id(&file)
    };
    matches!((id(a), id(b)), (Ok(a), Ok(b)) if a == b && a.1 != 0)
}

fn plain_metadata(path: &Path) -> Option<Metadata> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.is_symlink() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
    }
    Some(meta)
}

fn unlinked_directory(path: &Path) -> bool {
    // Check from the root down so symlink_metadata never traverses a linked ancestor.
    let mut current = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => return false,
            Component::Prefix(_) if path.is_absolute() => current.push(component),
            Component::Prefix(_) => return false,
            _ => {
                current.push(component);
                if !plain_metadata(&current).is_some_and(|meta| meta.is_dir()) {
                    return false;
                }
            }
        }
    }
    true
}

fn regular_file(path: &Path) -> bool {
    plain_metadata(path).is_some_and(|meta| meta.is_file())
}

fn has_python_manifest(parent: &Path) -> bool {
    let is_requirements = |name: &OsStr| {
        let bytes = name.as_encoded_bytes();
        bytes.starts_with(b"requirements") && bytes.ends_with(b".txt")
    };
    [
        "requirements.txt",
        "pyproject.toml",
        "Pipfile",
        "setup.py",
        "setup.cfg",
        "environment.yml",
        "uv.lock",
    ]
    .iter()
    .any(|manifest| regular_file(&parent.join(manifest)))
        || fs::read_dir(parent)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .any(|entry| {
                let mut name = entry.file_name();
                if cfg!(any(windows, target_os = "macos")) && !is_requirements(&name) {
                    name.make_ascii_lowercase();
                }
                is_requirements(&name) && regular_file(&parent.join(name))
            })
}

fn has_dotnet_project(parent: &Path) -> bool {
    fs::read_dir(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })
    .into_iter()
    .flatten()
    .filter_map(Result::ok)
    .any(|entry| {
        let path = entry.path();
        let Some(extension) = path.extension() else {
            return false;
        };
        ["csproj", "fsproj", "vbproj"].iter().any(|ext| {
            name_candidate(extension, ext.as_ref())
                && regular_file(&path.with_extension(ext))
                && regular_file(&path)
        })
    })
}

fn has_bytecode(path: &Path) -> bool {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|entry| {
            let path = entry.path();
            path.extension() == Some("pyc".as_ref()) && regular_file(&path)
        })
}

fn separate_cmake_build(path: &Path) -> bool {
    let cache = path.join("CMakeCache.txt");
    if !path.is_absolute() || !regular_file(&cache) {
        return false;
    }
    let Ok(file) = File::open(cache) else {
        return false;
    };
    let mut build = None;
    let mut source = None;
    for line in BufReader::new(file.take(1024 * 1024)).lines() {
        let Ok(line) = line else { return false };
        if let Some(dir) = line.strip_prefix("CMAKE_CACHEFILE_DIR:INTERNAL=") {
            build = Some(std::path::PathBuf::from(dir));
        } else if let Some(dir) = line.strip_prefix("CMAKE_HOME_DIRECTORY:INTERNAL=") {
            source = Some(std::path::PathBuf::from(dir));
        }
    }
    let (Some(build), Some(source)) = (build, source) else {
        return false;
    };

    // An in-source build also has a cache, and a copied cache might describe another folder.
    same_location(path, &build)
        && source.is_absolute()
        && unlinked_directory(&source)
        && !source
            .ancestors()
            .any(|ancestor| same_location(path, ancestor))
        && regular_file(&source.join("CMakeLists.txt"))
        && matches!(fs::symlink_metadata(path.join("CMakeLists.txt")), Err(err) if err.kind() == std::io::ErrorKind::NotFound)
}

fn cache_tag(path: &Path) -> bool {
    const SIGNATURE: &[u8; 43] = b"Signature: 8a477f597d28d172789f06886806bc55";
    let tag = path.join("CACHEDIR.TAG");
    let mut bytes = [0; SIGNATURE.len()];
    regular_file(&tag)
        && File::open(tag)
            .and_then(|mut file| file.read_exact(&mut bytes))
            .is_ok()
        && &bytes == SIGNATURE
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Tree(PathBuf);

    impl Tree {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
                "disk-timeline-kinds-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn dir(&self, relative: &str) -> PathBuf {
            let path = self.0.join(relative);
            fs::create_dir_all(&path).unwrap();
            path
        }

        fn name(&self, path: &Path) -> Option<&'static str> {
            of_in(path, &self.0).map(|kind| kind.name)
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn project_folders_require_their_own_manifest() {
        let tree = Tree::new();
        for (index, (folder, manifest, expected)) in [
            ("node_modules", "package.json", "Node packages"),
            ("target", "Cargo.toml", "Rust build output"),
            ("target", "pom.xml", "Maven build output"),
            (".next", "package.json", "Next.js build output"),
            (".nuxt", "package.json", "Nuxt build output"),
            (".turbo", "package.json", "Turborepo cache"),
            (".parcel-cache", "package.json", "Parcel cache"),
            ("build", "build.gradle", "Gradle build output"),
            ("build", "build.gradle.kts", "Gradle build output"),
            (".gradle", "settings.gradle.kts", "Gradle project cache"),
            (".gradle", "build.gradle", "Gradle project cache"),
            ("obj", "App.csproj", ".NET intermediate files"),
            ("obj", "App.fsproj", ".NET intermediate files"),
            ("obj", "App.vbproj", ".NET intermediate files"),
            ("Pods", "Podfile", "CocoaPods dependencies"),
            (".build", "Package.swift", "Swift build output"),
            (".dart_tool", "pubspec.yaml", "Dart tool files"),
        ]
        .into_iter()
        .enumerate()
        {
            let project = tree.dir(&format!("project-{index}"));
            let path = project.join(folder);
            fs::create_dir(&path).unwrap();
            assert_eq!(tree.name(&path), None, "{folder} without {manifest}");
            fs::write(project.join("unrelated.json"), "").unwrap();
            assert_eq!(tree.name(&path), None, "{folder} with an unrelated file");
            fs::write(project.join(manifest), "").unwrap();
            assert_eq!(
                tree.name(&path),
                Some(expected),
                "{folder} beside {manifest}"
            );
        }

        for folder in ["dist", "cache", "vendor", "bin"] {
            assert_eq!(tree.name(&tree.dir(folder)), None, "{folder}");
        }
    }

    #[test]
    fn same_spelling_as_the_platform() {
        let tree = Tree::new();
        let folder = tree.dir("NODE_MODULES");
        fs::write(tree.0.join("package.json"), "").unwrap();
        let expected =
            if cfg!(any(windows, target_os = "macos")) && tree.0.join("node_modules").is_dir() {
                Some("Node packages")
            } else {
                None
            };
        assert_eq!(tree.name(&folder), expected);
        if expected.is_none() {
            let canonical = tree.dir("node_modules");
            assert_eq!(tree.name(&canonical), Some("Node packages"));
            assert_eq!(tree.name(&folder), None);
        }
    }

    #[test]
    fn python_markers() {
        let tree = Tree::new();
        let env = tree.dir("example-env");
        assert_eq!(tree.name(&env), None);
        fs::write(env.join("pyvenv.cfg"), "home = /python\n").unwrap();
        assert_eq!(tree.name(&env), None);
        fs::create_dir(tree.0.join("requirements-directory.txt")).unwrap();
        assert_eq!(tree.name(&env), None);
        for manifest in [
            "requirements.txt",
            "requirements-dev.txt",
            "pyproject.toml",
            "Pipfile",
            "setup.py",
            "setup.cfg",
            "environment.yml",
            "uv.lock",
        ] {
            let manifest = tree.0.join(manifest);
            fs::write(&manifest, "").unwrap();
            assert_eq!(
                of_in(&env, &tree.0),
                Some(kind(
                    "Python virtual environment",
                    "when you install from the project's package list"
                )),
                "{}",
                manifest.display(),
            );
            fs::remove_file(manifest).unwrap();
        }

        let bytecode = tree.dir("__pycache__");
        fs::write(bytecode.join("readme.txt"), "").unwrap();
        fs::create_dir(bytecode.join("not-a-file.pyc")).unwrap();
        assert_eq!(tree.name(&bytecode), None);
        fs::write(bytecode.join("app.cpython-313.pyc"), "").unwrap();
        assert_eq!(tree.name(&bytecode), Some("Python bytecode"));
    }

    #[test]
    fn installed_node_packages_and_nested_projects_are_unclassified() {
        let tree = Tree::new();
        let matches = [
            ".vscode/extensions/x",
            "Applications/X.app/Contents/Resources/app",
            ".nvm/versions/node/v22/lib/node_modules/x",
            "AppData/Local/Programs/X/resources/app",
            "project/node_modules/x",
        ]
        .map(|relative| {
            let path = tree.dir(&format!("{relative}/node_modules"));
            fs::write(path.parent().unwrap().join("package.json"), "{}").unwrap();
            (relative, tree.name(&path))
        });
        assert!(
            matches.iter().all(|(_, kind)| kind.is_none()),
            "{matches:?}"
        );
    }

    #[test]
    fn installed_and_manual_python_environments_are_unclassified() {
        let tree = Tree::new();
        let matches = [
            ".local/pipx/venvs/x",
            ".local/share/pipx/venvs/x",
            ".local/share/uv/tools/x",
            ".virtualenvs/x",
        ]
        .map(|relative| {
            let path = tree.dir(relative);
            fs::write(path.join("pyvenv.cfg"), "home = /python\n").unwrap();
            if !relative.starts_with(".virtualenvs/") {
                fs::write(path.parent().unwrap().join("pyproject.toml"), "").unwrap();
            }
            (relative, tree.name(&path))
        });
        assert!(
            matches.iter().all(|(_, kind)| kind.is_none()),
            "{matches:?}"
        );
    }

    #[test]
    fn other_installed_project_output_is_unclassified() {
        let tree = Tree::new();
        let bytecode = tree.dir("opt/tool/__pycache__");
        fs::write(bytecode.join("tool.pyc"), "").unwrap();
        let obj = tree.dir("Program Files (x86)/tool/obj");
        fs::write(obj.parent().unwrap().join("Tool.csproj"), "").unwrap();
        let build = tree.dir("Library/tool/source/generated");
        let source = build.parent().unwrap();
        fs::write(source.join("CMakeLists.txt"), "").unwrap();
        fs::write(
            build.join("CMakeCache.txt"),
            format!(
                "CMAKE_CACHEFILE_DIR:INTERNAL={}\nCMAKE_HOME_DIRECTORY:INTERNAL={}\n",
                build.display(),
                source.display(),
            ),
        )
        .unwrap();
        assert_eq!(
            [tree.name(&bytecode), tree.name(&obj), tree.name(&build)],
            [None; 3]
        );
    }

    #[test]
    fn cache_tags_allow_hidden_and_system_paths_but_exclude_bundles_and_nested_dependencies() {
        let tree = Tree::new();
        let matches = [
            "Library/.tool/cache",
            "X.app",
            "X.framework/cache",
            "X.bundle/cache",
            "X.plugin/cache",
            "project/node_modules/x/cache",
        ]
        .map(|relative| {
            let path = tree.dir(relative);
            fs::write(
                path.join("CACHEDIR.TAG"),
                b"Signature: 8a477f597d28d172789f06886806bc55",
            )
            .unwrap();
            tree.name(&path)
        });
        assert_eq!(matches, [Some("Cache"), None, None, None, None, None]);
    }

    #[test]
    fn project_scope_starts_below_home_only_for_paths_under_home() {
        let tree = Tree::new();
        let home = tree.dir(".homes/Library/home");
        let project = tree.dir(".homes/Library/home/project/.venv");
        fs::write(project.join("pyvenv.cfg"), "").unwrap();
        fs::write(project.parent().unwrap().join("requirements.txt"), "").unwrap();
        assert_eq!(tree.name(&project), None);
        assert_eq!(
            of_in(&project, &home).unwrap().name,
            "Python virtual environment"
        );

        let outside = tree.dir("usr/local/tool/node_modules");
        fs::write(outside.parent().unwrap().join("package.json"), "{}").unwrap();
        assert_eq!(of_in(&outside, &home), None);

        let temp = tree.dir("AppData/Local/Temp/project/node_modules");
        fs::write(temp.parent().unwrap().join("package.json"), "{}").unwrap();
        assert_eq!(of_in(&temp, &home).unwrap().name, "Node packages");
    }

    #[test]
    fn cmake_only_matches_builds_outside_the_source_tree_folder() {
        let tree = Tree::new();
        let source = tree.dir("source");
        let build = tree.dir("source/generated");
        let mixed = tree.dir("mixed");
        let nested_source = tree.dir("mixed/source");
        for path in [&source, &nested_source] {
            fs::write(path.join("CMakeLists.txt"), "").unwrap();
        }
        fs::write(build.join("CMakeCache.txt"), "").unwrap();
        assert_eq!(tree.name(&build), None);
        for (path, source_dir) in [
            (&source, &source),
            (&mixed, &nested_source),
            (&build, &source),
        ] {
            fs::write(
                path.join("CMakeCache.txt"),
                format!(
                    "CMAKE_CACHEFILE_DIR:INTERNAL={}\nCMAKE_HOME_DIRECTORY:INTERNAL={}\n",
                    path.display(),
                    source_dir.display(),
                ),
            )
            .unwrap();
        }
        assert_eq!(tree.name(&source), None);
        assert_eq!(tree.name(&mixed), None);
        assert_eq!(tree.name(&build), Some("CMake build files"));

        fs::copy(build.join("CMakeCache.txt"), mixed.join("CMakeCache.txt")).unwrap();
        assert_eq!(tree.name(&mixed), None);
        fs::write(build.join("CMakeLists.txt"), "").unwrap();
        assert_eq!(tree.name(&build), None);
    }

    #[test]
    fn cache_tag_requires_a_regular_file_with_the_standard_signature() {
        let tree = Tree::new();
        let dir = tree.dir("tagged");
        let tag = dir.join("CACHEDIR.TAG");
        fs::create_dir(&tag).unwrap();
        assert_eq!(tree.name(&dir), None);
        fs::remove_dir(&tag).unwrap();
        fs::write(&tag, "ordinary notes").unwrap();
        assert_eq!(tree.name(&dir), None);
        fs::write(
            &tag,
            b"Signature: 8a477f597d28d172789f06886806bc55\n# Cache\n",
        )
        .unwrap();
        assert_eq!(tree.name(&dir), Some("Cache"));
    }

    #[test]
    fn home_caches_match_at_the_exact_tool_location() {
        let tree = Tree::new();
        for &(relative, expected) in HOME_FOLDERS.iter().chain(PLATFORM_FOLDERS) {
            let path = tree.dir(relative);
            assert_eq!(of_in(&path, &tree.0), Some(expected), "{relative}");
            let descendant = tree.dir(&format!("{relative}/user-folder"));
            assert_eq!(tree.name(&descendant), None, "{relative} descendant");
            let elsewhere = tree.dir(&format!("elsewhere/{relative}"));
            assert_eq!(
                tree.name(&elsewhere),
                None,
                "{relative} outside the expected location"
            );
        }
    }

    #[test]
    fn folders_that_can_hold_unique_data_are_unclassified() {
        let tree = Tree::new();
        for relative in [
            ".m2/repository",
            ".gradle",
            ".cargo/bin",
            ".docker",
            ".docker/desktop/vms",
            ".ollama/models",
            "Library/Developer/Xcode/Archives",
            "Library/Developer/Xcode/iOS DeviceSupport",
            "Library/Application Support/MobileSync/Backup",
            "Library/Containers/com.docker.docker/Data",
            "AppData/Local/Docker/wsl",
        ] {
            assert_eq!(tree.name(&tree.dir(relative)), None, "{relative}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_used_as_folders_ancestors_or_evidence() {
        use std::os::unix::fs::symlink;

        let tree = Tree::new();
        let real = tree.dir("real");
        fs::write(real.join("pyvenv.cfg"), "").unwrap();
        fs::write(tree.0.join("requirements.txt"), "").unwrap();
        let folder_link = tree.0.join("folder-link");
        symlink(&real, &folder_link).unwrap();
        assert_eq!(tree.name(&folder_link), None);

        let modules = tree.dir("real/node_modules");
        fs::write(real.join("package.json"), "").unwrap();
        assert_eq!(tree.name(&modules), Some("Node packages"));
        assert_eq!(tree.name(&folder_link.join("node_modules")), None);
        assert_eq!(tree.name(&real.join("../real/node_modules")), None);

        let project = tree.dir("project");
        let modules = tree.dir("project/node_modules");
        symlink(real.join("package.json"), project.join("package.json")).unwrap();
        assert_eq!(tree.name(&modules), None);

        let tagged = tree.dir("tagged");
        let tag = tree.0.join("valid-tag");
        fs::write(&tag, b"Signature: 8a477f597d28d172789f06886806bc55").unwrap();
        symlink(tag, tagged.join("CACHEDIR.TAG")).unwrap();
        symlink(real.join("pyvenv.cfg"), tagged.join("pyvenv.cfg")).unwrap();
        assert_eq!(tree.name(&tagged), None);

        let cargo = tree.dir(".cargo");
        symlink(&real, cargo.join("registry")).unwrap();
        assert_eq!(tree.name(&cargo.join("registry")), None);
    }
}
