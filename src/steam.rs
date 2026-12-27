use crate::vdf::{self, Node};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    time::SystemTime,
};

#[derive(Default, Debug)]
pub struct Game {
    pub id: u32,
    pub name: String,
    pub bytes: u64,
    pub last: u64,
    pub mins: u64,
    pub drive: Option<usize>,
    pub folder: Option<PathBuf>,
    pub prefix: Option<PathBuf>,
    pub cover: Option<PathBuf>,
    pub hero: Option<PathBuf>,
    pub header: Option<PathBuf>,
    pub runtime: String,
    pub mapping: String,
    pub os: String,
    pub update: bool,
    pub tool: bool,
}
impl Game {
    pub fn installed(&self) -> bool {
        self.drive.is_some()
    }
    pub fn engine(&self) -> String {
        if !self.mapping.is_empty() {
            return pretty_tool(&self.mapping);
        }
        if !self.runtime.is_empty() {
            return self.runtime.clone();
        }
        if self.os.contains("linux") {
            "Linux supported".into()
        } else if self.os.contains("windows") {
            "Windows".into()
        } else {
            "Steam default".into()
        }
    }
}
pub fn pretty_tool(s: &str) -> String {
    match s {
        "proton_experimental" => "Proton Experimental".into(),
        "proton_hotfix" => "Proton Hotfix".into(),
        "" => "Steam default".into(),
        _ => s
            .strip_prefix("proton_")
            .map_or_else(|| s.to_owned(), |v| format!("Proton {v}")),
    }
}
#[derive(Default)]
pub struct Drive {
    pub path: PathBuf,
    pub used: u64,
    pub free: u64,
    pub total: u64,
}
#[derive(Default)]
pub struct Friend {
    pub name: String,
    pub avatar: Option<PathBuf>,
    pub id: u64,
}
#[derive(Default)]
pub struct Library {
    pub root: PathBuf,
    pub games: Vec<Game>,
    pub friends: Vec<Friend>,
    pub drives: Vec<Drive>,
    pub tools: Vec<(String, PathBuf)>,
    pub account: u32,
    pub errors: usize,
    pub stars: HashSet<u32>,
    pub hidden: HashSet<u32>,
}

fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}
fn newest(paths: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    paths.filter(|p| p.is_file()).max_by_key(|p| {
        p.metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH)
    })
}
pub fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}
pub fn root() -> PathBuf {
    if let Some(p) = env::var_os("ARCADE_STEAM_ROOT") {
        return PathBuf::from(p);
    }
    [
        ".steam/root",
        ".local/share/Steam",
        ".steam/steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ]
    .iter()
    .map(|p| home().join(p))
    .find(|p| p.join("steamapps").is_dir())
    .and_then(|p| p.canonicalize().ok())
    .unwrap_or_else(|| home().join(".local/share/Steam"))
}

fn drive(path: PathBuf) -> Drive {
    let mut d = Drive {
        path,
        ..Default::default()
    };
    if let Ok(p) = std::ffi::CString::new(d.path.as_os_str().as_encoded_bytes()) {
        let mut stat = std::mem::MaybeUninit::uninit();
        // SAFETY: p is NUL-terminated and statvfs initializes stat on success.
        unsafe {
            if libc::statvfs(p.as_ptr(), stat.as_mut_ptr()) == 0 {
                let stat = stat.assume_init();
                d.total = stat.f_blocks * stat.f_frsize;
                d.free = stat.f_bavail * stat.f_frsize;
            }
        }
    }
    d
}
fn safe_folder(base: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty()
        || !Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    let path = base.join(rel);
    path.is_dir().then_some(path)
}
fn artwork(g: &mut Game, cache: &Path, grid: &Path) {
    let id = g.id;
    let dir = cache.join(id.to_string());
    let mut files: Vec<_> = entries(&dir)
        .flat_map(|p| {
            if p.is_dir() {
                entries(&p).collect()
            } else {
                vec![p]
            }
        })
        .collect();
    files.extend(
        ["library_600x900", "library_hero", "header"].map(|s| cache.join(format!("{id}_{s}.jpg"))),
    );
    let find = |suffix: &str, labels: &[&str]| {
        let custom = || {
            newest(
                ["png", "jpg", "webp", "jpeg"]
                    .into_iter()
                    .map(|ext| grid.join(format!("{id}{suffix}.{ext}"))),
            )
        };
        let stock = || {
            newest(
                files
                    .iter()
                    .filter(|p| {
                        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                        labels.iter().any(|label| {
                            stem == *label || stem.strip_prefix(&format!("{id}_")) == Some(label)
                        })
                    })
                    .cloned(),
            )
        };
        if env::var_os("ARCADE_CUSTOM_ART").is_some() {
            custom().or_else(stock)
        } else {
            stock().or_else(custom)
        }
    };
    g.hero = find("_hero", &["library_hero"]);
    g.cover = find("p", &["library_600x900", "library_capsule"]);
    g.header = find("", &["header", "library_header"]);
}
const STEAM_ID_BASE: u64 = 76561197960265728;
fn contacts(node: &Node, me: u32, cache: &Path) -> Vec<Friend> {
    let mut people = vec![];
    for (k, v) in &node.fields {
        let Ok(account) = k.parse::<u32>() else {
            continue;
        };
        if me == account || account == 0 || v.val("name").is_empty() {
            continue;
        }
        let hash = v.val("avatar");
        let avatar = if hash.len() == 40 && hash.bytes().all(|c| c.is_ascii_hexdigit()) {
            ["_medium", "", "_full"]
                .iter()
                .map(|suffix| cache.join(&hash[..2]).join(format!("{hash}{suffix}.jpg")))
                .find(|p| p.is_file())
        } else {
            None
        };
        people.push(Friend {
            name: v.val("name").into(),
            avatar,
            id: STEAM_ID_BASE + account as u64,
        });
    }
    people.sort_by_key(|f| f.name.to_lowercase());
    people
}
fn collections(path: &Path) -> (HashSet<u32>, HashSet<u32>) {
    let mut stars = HashSet::new();
    let mut hidden = HashSet::new();
    let Some(rows) = fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<(String, serde_json::Value)>>(&b).ok())
    else {
        return (stars, hidden);
    };
    for (key, row) in rows {
        let set = match key.as_str() {
            "user-collections.favorite" => &mut stars,
            "user-collections.hidden" => &mut hidden,
            _ => continue,
        };
        if row["deleted"].as_bool() == Some(true) {
            continue;
        }
        let Some(value) = row["value"]
            .as_str()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        else {
            continue;
        };
        for field in ["added", "removed"] {
            for id in value[field]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| u32::try_from(v.as_u64()?).ok())
            {
                if field == "added" {
                    set.insert(id);
                } else {
                    set.remove(&id);
                }
            }
        }
    }
    (stars, hidden)
}

pub fn data_root() -> PathBuf {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"))
        .join("aridlin-arcade")
}
pub fn card_dir() -> PathBuf {
    data_root().join("hero-fade-v2")
}
impl Library {
    pub fn card_jobs(&self, missing_only: bool) -> serde_json::Value {
        let dir = card_dir();
        let jobs: Vec<_> = self
            .games
            .iter()
            .filter(|g| !g.tool)
            .filter(|g| {
                !missing_only
                    || !dir.join(format!("{}p.jpg", g.id)).is_file()
                    || !dir.join(format!("{}.jpg", g.id)).is_file()
            })
            .map(|g| serde_json::json!({"id":g.id,"title":g.name}))
            .collect();
        serde_json::json!({"games":jobs,"root":self.root,"account":self.account,"out":dir})
    }

    /// Optional local renderer. Only run when the user has configured an absolute script path.
    pub fn render_missing(&self) -> Option<std::process::Child> {
        let config = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".config"));
        let path = fs::read_to_string(config.join("aridlin-arcade/renderer")).ok()?;
        let path = Path::new(path.trim());
        if !path.is_absolute() || !path.is_file() {
            return None;
        }
        let jobs = self.card_jobs(true);
        if jobs.get("games")?.as_array()?.is_empty() {
            return None;
        }
        let mut child = Command::new("node")
            .arg(path)
            .env("MAGICK_THREAD_LIMIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(stdin) = child.stdin.take() {
            std::thread::spawn(move || {
                let _ = serde_json::to_writer(stdin, &jobs);
            });
        }
        Some(child)
    }
    pub fn scan(root: PathBuf) -> Self {
        let catalog = vdf::catalog(&root);
        let mut lib = Self {
            root: root.clone(),
            ..Default::default()
        };
        let user = newest(
            entries(&root.join("userdata"))
                .filter(|p| {
                    p.file_name()
                        .and_then(|s| s.to_str()?.parse::<u32>().ok())
                        .is_some()
                })
                .map(|p| p.join("config/localconfig.vdf")),
        )
        .unwrap_or_else(|| root.join("userdata/0/config/localconfig.vdf"));
        let cfg = user.parent().unwrap();
        lib.account = cfg
            .parent()
            .and_then(|p| p.file_name()?.to_str()?.parse().ok())
            .unwrap_or(0);
        (lib.stars, lib.hidden) =
            collections(&cfg.join("cloudstorage/cloud-storage-namespace-1.json"));
        let local = vdf::read(&user);
        if let Some(n) = local.at(&["UserLocalConfigStore", "friends"]) {
            lib.friends = contacts(n, lib.account, &root.join("appcache/avatarcache"));
        }
        let config = vdf::read(&root.join("config/config.vdf"));
        let mapping = config.at(&[
            "InstallConfigStore",
            "Software",
            "Valve",
            "Steam",
            "CompatToolMapping",
        ]);
        let mut apps = HashMap::<u32, Game>::new();
        if let Some(n) = local.at(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"]) {
            for (key, v) in &n.fields {
                let Ok(id) = key.parse() else { continue };
                let Some(meta) = catalog.get(&id) else {
                    continue;
                };
                if !matches!(meta.kind.as_str(), "game" | "demo" | "beta")
                    || (v.num("Playtime") == 0 && v.num("LastPlayed") == 0)
                {
                    continue;
                }
                apps.insert(
                    id,
                    Game {
                        id,
                        name: meta.name.clone(),
                        mins: v.num("Playtime"),
                        last: v.num("LastPlayed"),
                        ..Default::default()
                    },
                );
            }
        }
        for &id in lib.stars.union(&lib.hidden) {
            if let Some(info) = catalog.get(&id)
                && matches!(info.kind.as_str(), "game" | "demo" | "beta")
            {
                apps.entry(id).or_insert_with(|| Game {
                    id,
                    name: info.name.clone(),
                    ..Default::default()
                });
            }
        }
        let libraries = vdf::read(&root.join("steamapps/libraryfolders.vdf"));
        let mut paths = vec![root.clone()];
        if let Some(n) = libraries.get("libraryfolders") {
            for (num, entry) in &n.fields {
                if num.parse::<u32>().is_err() {
                    continue;
                }
                let p = PathBuf::from(if entry.value.is_empty() {
                    entry.val("path")
                } else {
                    &entry.value
                });
                if p.is_absolute() {
                    paths.push(p)
                }
            }
        }
        let mut seen = HashSet::new();
        for path in paths {
            let path = path.canonicalize().unwrap_or(path);
            if !seen.insert(path.clone()) {
                continue;
            }
            let base = path.join("steamapps");
            if !base.is_dir() {
                lib.errors += 1;
                continue;
            }
            let mut disk = drive(path);
            for f in entries(&base) {
                let Some(id) = f.file_name().and_then(|s| {
                    s.to_str()?
                        .strip_prefix("appmanifest_")?
                        .strip_suffix(".acf")?
                        .parse::<u32>()
                        .ok()
                }) else {
                    continue;
                };
                let manifest = vdf::read(&f);
                let Some(n) = manifest.get("AppState") else {
                    lib.errors += 1;
                    continue;
                };
                if n.num("appid") != u64::from(id) || n.val("name").is_empty() {
                    lib.errors += 1;
                    continue;
                }
                let size = n.num("SizeOnDisk");
                disk.used = disk.used.saturating_add(size);
                let name = n.val("name");
                let folder = safe_folder(&base.join("common"), n.val("installdir"));
                if name.starts_with("Proton ")
                    && let Some(p) = &folder
                    && p.join("proton").is_file()
                {
                    lib.tools.push((name.into(), p.clone()));
                }
                let tool = name.starts_with("Proton ")
                    || name.starts_with("Steam Linux Runtime")
                    || name.starts_with("Steamworks Common")
                    || name.ends_with("Original Soundtrack")
                    || catalog.get(&id).is_some_and(|m| {
                        matches!(
                            m.kind.as_str(),
                            "tool" | "music" | "dlc" | "config" | "application" | "video"
                        )
                    });
                let g = apps.entry(id).or_default();
                if g.installed() {
                    continue;
                }
                g.id = id;
                g.name = name.into();
                g.tool = tool;
                g.bytes = size;
                g.folder = folder;
                g.drive = Some(lib.drives.len());
                g.update = n.num("StateFlags") & 2 != 0;
                g.last = g.last.max(n.num("LastPlayed"));
                if let Some(a) = local.at(&[
                    "UserLocalConfigStore",
                    "Software",
                    "Valve",
                    "Steam",
                    "apps",
                    &id.to_string(),
                ]) {
                    g.mins = a.num("Playtime");
                }
                let compat = base.join("compatdata").join(id.to_string());
                if compat.join("pfx").is_dir() {
                    g.prefix = Some(compat.join("pfx"));
                    if let Ok(info) = fs::read_to_string(compat.join("config_info")) {
                        g.runtime = info
                            .lines()
                            .nth(1)
                            .and_then(|s| s.split("/files/").next()?.rsplit('/').next())
                            .unwrap_or("")
                            .replace("Proton - ", "Proton ");
                    }
                }
            }
            lib.drives.push(disk);
        }
        for p in entries(&root.join("compatibilitytools.d")) {
            if p.join("proton").is_file()
                && let Some(s) = p.file_name()
            {
                lib.tools.push((s.to_string_lossy().into(), p))
            }
        }
        lib.tools.sort();
        let grid = cfg.join("grid");
        let cache = root.join("appcache/librarycache");
        let dir = card_dir();
        for (id, mut g) in apps {
            if let Some(meta) = catalog.get(&id) {
                g.os = meta.os.clone()
            }
            if let Some(m) = mapping.and_then(|m| m.get(&id.to_string())) {
                g.mapping = m.val("name").into()
            }
            artwork(&mut g, &cache, &grid);
            for (suffix, field) in [("p", &mut g.cover), ("", &mut g.header)] {
                let path = dir.join(format!("{id}{suffix}.jpg"));
                if path.metadata().is_ok_and(|m| m.len() > 256) {
                    *field = Some(path);
                }
            }
            lib.games.push(g);
        }
        lib.games
            .sort_by_cached_key(|g| (std::cmp::Reverse(g.last), g.name.to_lowercase()));
        lib
    }
    pub fn summary(&self) {
        let count = |f: fn(&Game) -> bool| self.games.iter().filter(|g| !g.tool && f(g)).count();
        println!(
            "{} libraries, {} installed games, {} other cached games, {} other manifests, {} Proton tools, {} contacts, {} unreadable entries",
            self.drives.len(),
            count(Game::installed),
            count(|g| !g.installed()),
            self.games.len() - count(|_| true),
            self.tools.len(),
            self.friends.len(),
            self.errors
        );
        println!(
            "{} favourites, {} hidden, {} played recently",
            self.games
                .iter()
                .filter(|g| !g.tool && self.stars.contains(&g.id))
                .count(),
            self.games
                .iter()
                .filter(|g| !g.tool && self.hidden.contains(&g.id))
                .count(),
            count(|g| g.last != 0).min(20)
        );
        println!(
            "Installed games with covers: {}, heroes: {}, playtime: {}, Proton prefixes: {}",
            count(|g| g.installed() && g.cover.is_some()),
            count(|g| g.installed() && g.hero.is_some()),
            count(|g| g.installed() && g.mins > 0),
            count(|g| g.prefix.is_some())
        );
    }
}
#[derive(Clone, Debug)]
pub enum Action {
    Play(u32),
    Install(u32),
    Properties(u32),
    Verify(u32),
    Uninstall(u32),
    Chat(u64),
    Friends,
    Overlay,
    Storage,
    Downloads,
    Settings,
    Folder(PathBuf),
}
impl Action {
    pub fn uri(&self) -> String {
        use Action::*;
        let path = match self {
            Play(i) => format!("rungameid/{i}"),
            Install(i) => format!("install/{i}"),
            Properties(i) => format!("gameproperties/{i}"),
            Verify(i) => format!("validate/{i}"),
            Uninstall(i) => format!("uninstall/{i}"),
            Chat(i) => format!("friends/message/{i}"),
            Friends => "open/friends".into(),
            Overlay => "open/settings/ingame".into(),
            Storage => "open/settings/storage".into(),
            Downloads => "open/downloads".into(),
            Settings => "open/settings".into(),
            Folder(_) => return String::new(),
        };
        format!("steam://{path}")
    }
    pub fn send(&self, root: &Path) -> Result<(), String> {
        let mut command = if let Self::Folder(path) = self {
            if !path.is_absolute() || !path.is_dir() {
                return Err("Folder unavailable".into());
            }
            let mut cmd = Command::new("xdg-open");
            cmd.arg(path);
            cmd
        } else {
            let mut cmd = if root.starts_with(home().join(".var/app/com.valvesoftware.Steam")) {
                let mut cmd = Command::new("flatpak");
                cmd.args(["run", "com.valvesoftware.Steam"]);
                cmd
            } else {
                Command::new("steam")
            };
            cmd.arg(self.uri());
            cmd
        };
        let mut proc = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not open request · {e}"))?;
        std::thread::spawn(move || {
            let _ = proc.wait();
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_typed_steam_requests() {
        assert_eq!(Action::Play(220).uri(), "steam://rungameid/220");
        assert_eq!(Action::Install(70).uri(), "steam://install/70");
        assert_eq!(
            Action::Chat(76561197960265729).uri(),
            "steam://friends/message/76561197960265729"
        );
        assert_eq!(Action::Properties(50).uri(), "steam://gameproperties/50");
        assert_eq!(Action::Uninstall(70).uri(), "steam://uninstall/70");
        assert!(safe_folder(Path::new("/"), "../tmp").is_none());
        assert!(safe_folder(Path::new("/"), "/tmp").is_none());
    }
    #[test]
    fn reads_secondary_drive_artwork_collections_and_proton() {
        let root = std::env::temp_dir().join(format!(
            "arcade-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let other = root.join("other drive");
        for path in [
            "steamapps",
            "appcache/librarycache/17/hash",
            "userdata/9/config/cloudstorage",
            "other drive/steamapps/common/Test",
            "other drive/steamapps/compatdata/17/pfx",
            "config",
        ] {
            fs::create_dir_all(root.join(path)).unwrap();
        }
        fs::write(
            root.join("steamapps/libraryfolders.vdf"),
            format!(
                r#""libraryfolders" {{ "0" {{ "path" "{}" }} "1" {{ "path" "{}" }} }}"#,
                root.display(),
                other.display()
            ),
        )
        .unwrap();
        fs::write(other.join("steamapps/appmanifest_17.acf"),r#""AppState" { "appid" "17" "name" "Écho" "SizeOnDisk" "512" "StateFlags" "4" "installdir" "Test" }"#).unwrap();
        fs::write(
            root.join("appcache/librarycache/17/hash/library_600x900.jpg"),
            "",
        )
        .unwrap();
        fs::write(root.join("userdata/9/config/localconfig.vdf"),r#""UserLocalConfigStore" { "friends" { "9" {"name" "me"} "10" {"name" "Player"} } "Software" {"Valve" {"Steam" {"apps" {"17" {"Playtime" "62"} } } } } }"#).unwrap();
        fs::write(root.join("config/config.vdf"),r#""InstallConfigStore" {"Software" {"Valve" {"Steam" {"CompatToolMapping" {"17" {"name" "proton_10"} } } } } }"#).unwrap();
        let fav = serde_json::json!([["user-collections.favorite",{"value":r#"{"added":[17,42],"removed":[42]}"#}],["user-collections.hidden",{"value":r#"{"added":[65]}"#}]]);
        fs::write(
            root.join("userdata/9/config/cloudstorage/cloud-storage-namespace-1.json"),
            fav.to_string(),
        )
        .unwrap();
        let lib = Library::scan(root.clone());
        assert_eq!(lib.drives.len(), 2);
        assert_eq!(lib.drives[1].used, 512);
        assert_eq!(lib.games.len(), 1);
        let g = &lib.games[0];
        assert_eq!(g.name, "Écho");
        assert_eq!(g.mins, 62);
        assert!(g.cover.is_some() && g.prefix.is_some() && g.folder.is_some());
        assert_eq!(g.engine(), "Proton 10");
        assert_eq!(lib.friends.len(), 1);
        assert_eq!(lib.friends[0].id, STEAM_ID_BASE + 10);
        assert_eq!(lib.stars, HashSet::from([17]));
        assert!(lib.hidden.contains(&65));
        fs::remove_dir_all(root).unwrap();
    }
}
