//! `known`: brings the two lists of `data/known/` up to date with the releases on GitHub.
//!
//! The task reads the releases of the repositories of `SOURCES` and downloads each asset
//! that neither list has, one after the other. A file of the table that it finds in the
//! asset goes into `files.json` with the SHA-256 of its bytes, and with the settings of the
//! INI beside it where the table names one. A PE image for another machine than 32-bit x86
//! is no such file: a game cannot load it. A release without assets and an asset without
//! such a file go into `broken.json` with the reason. So a run reads no asset that an
//! earlier run has read, and a run without new assets changes neither list. An asset that
//! cannot be downloaded goes into neither, for the next run. The task holds an asset in
//! memory: it runs nothing that it downloads and writes nothing out of an archive.
//!
//! It needs `curl`. It asks GitHub with the token of `GH_TOKEN`, of `GITHUB_TOKEN` or of
//! `gh auth token`, and without one where there is none: GitHub then answers 60 requests an
//! hour, and a run makes one for each repository and one more for each whose forks it reads.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::error::Error;
use std::fs;
use std::io::{self, Cursor, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use belt_data::{Broken, KnownFile};
use object::{Architecture, Object};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use zip::ZipArchive;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// An entry of `SOURCES`.
struct Source {
    /// On GitHub, as `owner/name`.
    repository: &'static str,
    /// Whether the task reads the forks of the repository too, and their forks.
    forks: bool,
    /// The names of the file in the archives of the releases. A name with a folder is the
    /// whole path in the archive, a name without one is a file in any folder, and the case
    /// of the letters does not count.
    names: &'static [&'static str],
    /// The INI beside the file in the archives, by the rule of the names. Its settings are
    /// the defaults of the file's entry.
    ini: Option<&'static str>,
}

/// The files that the task looks for, under the name by which a game loads each, with the
/// repositories whose releases have the file.
///
/// A new entry needs nothing else. After a change of the names or of the INI of an entry,
/// take what the two lists have of its repository out of them: the task reads no asset
/// again that a list has.
const SOURCES: &[Source] = &[
    // ToyStory2Fix.asi
    Source {
        repository: "RibShark/ToyStory2Fix",
        forks: true,
        names: &["scripts/ToyStory2Fix.asi"],
        ini: Some("scripts/ToyStory2Fix.ini"),
    },
    // dsound.dll. DxWrapper and Ultimate ASI Loader are each one DLL that a user gives the
    // name of a system DLL: `dxwrapper.dll`, which ToyStory2Fix ships as its `dsound.dll`,
    // and `dinput8.dll`, the one name that a release of the loader with a version has.
    Source {
        repository: "elishacloud/dxwrapper",
        forks: false,
        names: &["dsound.dll", "dxwrapper.dll"],
        ini: None,
    },
    Source {
        repository: "ThirteenAG/Ultimate-ASI-Loader",
        forks: false,
        names: &["dsound.dll", "dinput8.dll"],
        ini: None,
    },
    // ddraw.dll
    Source {
        repository: "WinterSnowfall/d7vk",
        forks: false,
        names: &["ddraw.dll"],
        ini: None,
    },
    Source {
        repository: "dege-diosg/dgVoodoo2",
        forks: false,
        names: &["ddraw.dll"],
        ini: None,
    },
    // SDL3.dll
    Source {
        repository: "libsdl-org/SDL",
        forks: false,
        names: &["SDL3.dll"],
        ini: None,
    },
];

/// The most bytes of an asset that the task downloads, and of a file that it reads out of
/// an archive.
const ASSET_LIMIT: u64 = 256 << 20;
const FILE_LIMIT: u64 = 64 << 20;

const NO_ASSETS: &str = "the release has no assets";

/// A release as GitHub's API lists it.
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    /// A draft is not published: only who can write to the repository sees it.
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    created_at: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct Fork {
    full_name: String,
}

/// The files of an asset, each as its path in the archive and its SHA-256, and the settings
/// of the INI beside them where the table names one.
type Found = (Vec<(String, String)>, Option<BTreeMap<String, String>>);

pub fn run() -> Result<()> {
    let mut lists = Lists::read(crate::root().join("data/known"))?;
    let token = token();
    match token {
        Some(_) => println!("GitHub is asked with a token"),
        None => println!("GitHub is asked without a token: it answers 60 requests an hour"),
    }

    // Each repository once. A fork is read for the entry that led to it.
    let sources = SOURCES.iter();
    let mut queue: VecDeque<(String, &Source)> = sources
        .map(|source| (source.repository.to_owned(), source))
        .collect();
    let mut seen = BTreeSet::new();
    let mut counts = Vec::new();
    while let Some((repository, source)) = queue.pop_front() {
        if !seen.insert(repository.clone()) {
            continue;
        }
        let mut releases: Vec<Release> = list(&token, &format!("repos/{repository}/releases"))?;
        releases.retain(|release| !release.draft);
        let broken = lists.broken.len();
        forget(&mut lists.broken, &repository, &releases);
        if lists.broken.len() != broken {
            lists.write_broken()?;
        }
        for release in &releases {
            lists.update(&repository, release, source)?;
        }
        let assets: usize = releases.iter().map(|release| release.assets.len()).sum();
        counts.push((repository.clone(), releases.len(), assets));
        if source.forks {
            // The forks come next, in the order of GitHub's list.
            let forks: Vec<Fork> = list(&token, &format!("repos/{repository}/forks"))?;
            for fork in forks.into_iter().rev() {
                queue.push_front((fork.full_name, source));
            }
        }
    }

    for (repository, releases, assets) in counts {
        let of = |name: &String| *name == repository;
        let files = lists.files.iter().filter(|file| of(&file.repository));
        let broken = lists.broken.iter().filter(|entry| of(&entry.repository));
        println!(
            "{repository}: releases {releases}, assets {assets}, files {}, broken {}",
            files.count(),
            broken.count(),
        );
    }
    println!(
        "assets read {}, files in data/known/files.json {}, \
         entries in data/known/broken.json {}",
        lists.read,
        lists.files.len(),
        lists.broken.len(),
    );
    match lists.failed {
        0 => Ok(()),
        failed => Err(format!("assets that are left for the next run: {failed}").into()),
    }
}

/// The two lists of `data/known/`, each sorted as its file has it, and how many assets the
/// run has read and has failed to download.
struct Lists {
    directory: PathBuf,
    files: Vec<KnownFile>,
    broken: Vec<Broken>,
    read: usize,
    failed: usize,
}

impl Lists {
    fn read(directory: PathBuf) -> Result<Self> {
        Ok(Self {
            files: read(directory.join("files.json"))?,
            broken: read(directory.join("broken.json"))?,
            directory,
            read: 0,
            failed: 0,
        })
    }

    /// Brings the lists up to date with a release, and writes a list after each change, so
    /// that a run that ends early has lost nothing.
    fn update(&mut self, repository: &str, release: &Release, source: &Source) -> Result<()> {
        let tag = &release.tag_name;
        let entry = |asset: Option<&Asset>, reason: String| Broken {
            repository: repository.to_owned(),
            release: tag.clone(),
            asset: asset.map(|asset| asset.name.clone()),
            id: asset.map(|asset| asset.id),
            reason,
        };
        let empty = entry(None, NO_ASSETS.into());
        if release.assets.is_empty() && !self.broken.contains(&empty) {
            self.broken.push(empty);
            self.write_broken()?;
            println!("{repository} {tag}: broken: {NO_ASSETS}");
        }

        for asset in &release.assets {
            let listed = self.files.iter().any(|file| file.id == asset.id)
                || self.broken.iter().any(|entry| entry.id == Some(asset.id));
            if listed {
                continue;
            }
            // The line of an asset says what its list has: it comes after the list is written.
            let result = match search(asset, source) {
                Ok(Ok((found, defaults))) => {
                    let paths: Vec<&str> = found.iter().map(|(path, _)| &**path).collect();
                    let mut result = paths.join(", ");
                    if let Some(defaults) = &defaults {
                        result += &format!(", with {} defaults", defaults.len());
                    }
                    let file = |(path, sha256)| KnownFile {
                        uploaded: asset.created_at.clone(),
                        repository: repository.to_owned(),
                        release: tag.clone(),
                        asset: asset.name.clone(),
                        id: asset.id,
                        path,
                        sha256,
                        defaults: defaults.clone(),
                    };
                    self.files.extend(found.into_iter().map(file));
                    self.files.sort();
                    crate::write_json(self.directory.join("files.json"), &self.files)?;
                    self.read += 1;
                    result
                }
                Ok(Err(reason)) => {
                    let result = format!("broken: {reason}");
                    self.broken.push(entry(Some(asset), reason));
                    self.write_broken()?;
                    self.read += 1;
                    result
                }
                // The asset is in no list, so that the next run tries it again.
                Err(error) => {
                    self.failed += 1;
                    format!("not read: {error}")
                }
            };
            println!("{repository} {tag} {}: {result}", asset.name);
        }
        Ok(())
    }

    fn write_broken(&mut self) -> Result<()> {
        self.broken.sort();
        crate::write_json(self.directory.join("broken.json"), &self.broken)
    }
}

/// Takes out of the broken list what GitHub no longer lists of a repository: an asset that
/// is gone, and a release that is gone or has assets. The releases `Win32-latest` and
/// `x64-latest` of Ultimate ASI Loader get every build as new assets under the same names.
fn forget(broken: &mut Vec<Broken>, repository: &str, releases: &[Release]) {
    let listed = |entry: &Broken| match entry.id {
        Some(id) => {
            let mut assets = releases.iter().flat_map(|release| &release.assets);
            assets.any(|asset| asset.id == id)
        }
        None => {
            let mut releases = releases.iter().filter(|release| release.assets.is_empty());
            releases.any(|release| release.tag_name == entry.release)
        }
    };
    broken.retain(|entry| entry.repository != repository || listed(entry));
}

/// Reads a list from its file.
fn read<T: DeserializeOwned>(path: PathBuf) -> Result<Vec<T>> {
    let named = |error: &dyn Error| format!("{}: {error}", path.display());
    let text = fs::read_to_string(&path).map_err(|error| named(&error))?;
    Ok(serde_json::from_str(&text).map_err(|error| named(&error))?)
}

/// A token for GitHub's API, where the environment or `gh` has one. It goes to curl alone,
/// and there into no line that is printed or kept.
fn token() -> Option<String> {
    let variable = |name| env::var(name).ok().filter(|token| !token.is_empty());
    let gh = || {
        let mut gh = Command::new("gh");
        let gh = gh.args(["auth", "token"]).stderr(Stdio::null());
        let gh = gh.output().ok()?;
        let token = String::from_utf8(gh.stdout).ok()?.trim().to_owned();
        (gh.status.success() && !token.is_empty()).then_some(token)
    };
    variable("GH_TOKEN")
        .or_else(|| variable("GITHUB_TOKEN"))
        .or_else(gh)
}

/// Every entry of a list of GitHub's API, which answers in pages.
fn list<T: DeserializeOwned>(token: &Option<String>, path: &str) -> Result<Vec<T>> {
    let mut entries = Vec::new();
    for page in 1.. {
        let url = format!("https://api.github.com/{path}?per_page=100&page={page}");
        let page: Vec<T> = serde_json::from_slice(&twice(|| ask(token, &url))?)?;
        let last = page.len() < 100;
        entries.extend(page);
        if last {
            break;
        }
    }
    Ok(entries)
}

/// The answer of GitHub's API to a request.
fn ask(token: &Option<String>, url: &str) -> Result<Vec<u8>> {
    let mut curl = curl()
        .args(["--fail-with-body", "--max-time", "60", "--header", "@-"])
        .args(["--url", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(no_curl)?;
    // The token goes through standard input: the arguments of a process are for all to read.
    if let (Some(token), Some(mut input)) = (token, curl.stdin.take()) {
        writeln!(input, "Authorization: Bearer {token}")?;
    }
    let output = curl.wait_with_output()?;
    if !output.status.success() {
        // GitHub says what is wrong, as that the limit of its requests is reached.
        let answer: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
        let message = answer["message"].as_str().unwrap_or("no answer");
        return Err(format!("GitHub refuses {url}: {message}").into());
    }
    Ok(output.stdout)
}

/// The files with one of the names in an asset, or why the asset has none. An asset that
/// cannot be downloaded is an error, and no asset without a file.
fn search(asset: &Asset, source: &Source) -> Result<std::result::Result<Found, String>> {
    if asset.size > ASSET_LIMIT {
        let reason = format!("the asset has more than {} MiB", ASSET_LIMIT >> 20);
        return Ok(Err(reason));
    }
    Ok(look(&twice(|| download(asset))?, source.names, source.ini))
}

/// A transfer, with a second try two seconds after one that fails, and no more.
fn twice<T>(transfer: impl Fn() -> Result<T>) -> Result<T> {
    transfer().or_else(|_| {
        thread::sleep(Duration::from_secs(2));
        transfer()
    })
}

/// The bytes of an asset. The request has no token: the assets of a public repository are
/// public.
fn download(asset: &Asset) -> Result<Vec<u8>> {
    let url = &asset.browser_download_url;
    let limit = ASSET_LIMIT.to_string();
    let curl = curl()
        .args(["--fail", "--max-time", "600", "--max-filesize", &limit])
        .args(["--url", url])
        .stderr(Stdio::inherit())
        .output()
        .map_err(no_curl)?;
    if !curl.status.success() {
        return Err(format!("{url} cannot be downloaded").into());
    }
    if curl.stdout.len() as u64 != asset.size {
        let (has, named) = (curl.stdout.len(), asset.size);
        return Err(format!("{url} has {has} bytes, and GitHub names {named}").into());
    }
    Ok(curl.stdout)
}

/// Curl for one transfer over HTTPS, which says only what fails.
fn curl() -> Command {
    let mut curl = Command::new("curl");
    curl.args(["--silent", "--show-error", "--location"]);
    curl.args(["--proto", "=https"]);
    curl
}

fn no_curl(error: io::Error) -> String {
    format!("the task needs curl, and cannot start it: {error}")
}

/// The files with one of the names in a ZIP archive, with the settings of the INI where the
/// table names one, or why the archive gives no file.
fn look(archive: &[u8], names: &[&str], ini: Option<&str>) -> std::result::Result<Found, String> {
    let mut archive = ZipArchive::new(Cursor::new(archive))
        .map_err(|error| format!("the asset is no ZIP archive that can be read: {error}"))?;
    let mut found = Vec::new();
    let mut machine = "";
    // An archive without the INI has no settings, and its entries say so.
    let mut defaults = ini.map(|_| BTreeMap::new());
    for index in 0..archive.len() {
        let Some(Ok(path)) = archive.name_for_index(index) else {
            continue;
        };
        let path = path.replace('\\', "/");
        let named = names.iter().any(|name| is(&path, name));
        if !named && !ini.is_some_and(|ini| is(&path, ini)) {
            continue;
        }
        let unread = |error: &dyn Error| format!("{path} of the archive cannot be read: {error}");
        let file = archive.by_index(index).map_err(|error| unread(&error))?;
        let mut bytes = Vec::new();
        let read = file.take(FILE_LIMIT + 1).read_to_end(&mut bytes);
        read.map_err(|error| unread(&error))?;
        if bytes.len() as u64 > FILE_LIMIT {
            let limit = FILE_LIMIT >> 20;
            return Err(format!("{path} of the archive has more than {limit} MiB"));
        }
        if named {
            // A game is a 32-bit x86 program. A file that is no PE image is listed.
            let image = object::File::parse(&*bytes);
            match image.is_ok_and(|image| image.architecture() != Architecture::I386) {
                true => machine = " for 32-bit x86",
                false => found.push((path, crate::sha256(&bytes))),
            }
        } else {
            defaults = Some(belt_data::ini_settings(&String::from_utf8_lossy(&bytes)));
        }
    }
    if found.is_empty() {
        let names = names.join(" and no ");
        return Err(format!("the archive has no {names}{machine}"));
    }
    Ok((found, defaults))
}

/// Whether a path in an archive is a file of this name.
fn is(path: &str, name: &str) -> bool {
    let file = match name.contains('/') {
        true => path,
        false => path.rsplit('/').next().unwrap_or(path),
    };
    file.eq_ignore_ascii_case(name)
}

#[cfg(test)]
mod tests {
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    /// The SHA-256 of the texts `a` and `b`.
    const A: &str = "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb";
    const B: &str = "3e23e8160039594a33894f6564e1b1348bbd7a0088d42c4acb73eeaed59c009d";

    /// A ZIP archive with these files.
    fn archive<T: AsRef<[u8]>>(files: &[(&str, T)]) -> Vec<u8> {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        for (path, text) in files {
            let options = SimpleFileOptions::default();
            archive.start_file(*path, options).unwrap();
            archive.write_all(text.as_ref()).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    #[test]
    fn a_name_is_found_in_any_folder_and_a_path_at_its_place() {
        let archive = archive(&[
            ("Readme.txt", "-"),
            ("MS/x86/DDraw.dll", "a"),
            ("MS/x64/ddraw.dll", "b"),
            ("MS/ddraw.dll.txt", "-"),
            ("scripts/ToyStory2Fix.asi", "b"),
            ("old/scripts/ToyStory2Fix.asi", "-"),
        ]);
        let found = |path: &str, sha256: &str| (path.to_owned(), sha256.to_owned());
        let both = vec![found("MS/x86/DDraw.dll", A), found("MS/x64/ddraw.dll", B)];
        assert_eq!(look(&archive, &["ddraw.dll"], None), Ok((both, None)));
        assert_eq!(
            look(&archive, &["dsound.dll", "scripts/toystory2fix.asi"], None),
            Ok((vec![found("scripts/ToyStory2Fix.asi", B)], None))
        );
        assert_eq!(
            look(&archive, &["dsound.dll", "dinput8.dll"], None),
            Err("the archive has no dsound.dll and no dinput8.dll".to_owned())
        );
    }

    #[test]
    fn a_file_has_the_settings_of_the_ini_at_its_place() {
        let (asi, ini) = ("scripts/ToyStory2Fix.asi", "scripts/ToyStory2Fix.ini");
        let found = vec![(asi.to_owned(), A.to_owned())];
        let with_ini = archive(&[
            (asi, "a"),
            (
                "old/ToyStory2Fix.ini",
                "[ToyStory2Fix]\nFullscreen = false\n",
            ),
            (
                "Scripts/toystory2fix.INI",
                "[ToyStory2Fix]\r\n; Both\r\nFullscreen = true\r\n",
            ),
        ]);
        let defaults = BTreeMap::from([("Fullscreen".to_owned(), "true".to_owned())]);
        assert_eq!(
            look(&with_ini, &[asi], Some(ini)),
            Ok((found.clone(), Some(defaults)))
        );
        assert_eq!(look(&with_ini, &[asi], None), Ok((found.clone(), None)));
        // An archive without the INI gives no setting.
        let without_ini = archive(&[(asi, "a")]);
        assert_eq!(
            look(&without_ini, &[asi], Some(ini)),
            Ok((found, Some(BTreeMap::new())))
        );
    }

    #[test]
    fn a_pe_image_for_another_machine_is_no_file_of_an_asset() {
        // The headers of a PE image without sections: for 32-bit x86, and for x64.
        let image = |machine: u16, magic: u16, optional: u8| {
            let mut image = vec![0; 0x58 + usize::from(optional)];
            image[..2].copy_from_slice(b"MZ");
            image[0x3c] = 0x40;
            image[0x40..0x44].copy_from_slice(b"PE\0\0");
            image[0x44..0x46].copy_from_slice(&machine.to_le_bytes());
            image[0x54] = optional;
            image[0x58..0x5a].copy_from_slice(&magic.to_le_bytes());
            image
        };
        let x86 = image(0x014c, 0x010b, 0x60);
        let x64 = image(0x8664, 0x020b, 0x70);
        let both = archive(&[("x86/SDL3.dll", &x86), ("x64/SDL3.dll", &x64)]);
        let found = vec![("x86/SDL3.dll".to_owned(), crate::sha256(&x86))];
        assert_eq!(look(&both, &["SDL3.dll"], None), Ok((found, None)));
        assert_eq!(
            look(&archive(&[("SDL3.dll", &x64)]), &["SDL3.dll"], None),
            Err("the archive has no SDL3.dll for 32-bit x86".to_owned())
        );
    }

    #[test]
    fn the_broken_list_forgets_what_github_no_longer_lists() {
        let entry = |repository: &str, release: &str, id: Option<u64>| Broken {
            repository: repository.to_owned(),
            release: release.to_owned(),
            asset: id.map(|_| "asset.zip".to_owned()),
            id,
            reason: String::new(),
        };
        let release = |tag: &str, ids: &[u64]| Release {
            tag_name: tag.to_owned(),
            draft: false,
            assets: Vec::from_iter(ids.iter().map(|&id| Asset {
                id,
                name: "asset.zip".to_owned(),
                size: 0,
                created_at: String::new(),
                browser_download_url: String::new(),
            })),
        };
        let releases = [release("v1", &[]), release("v2", &[21, 22])];
        let stay = [
            entry("one/a", "v1", None),
            entry("one/a", "v2", Some(21)),
            // Of another repository, which has other releases.
            entry("two/b", "v2", None),
            entry("two/b", "v3", Some(23)),
        ];
        let go = [
            entry("one/a", "v2", None),
            entry("one/a", "v3", None),
            entry("one/a", "v2", Some(23)),
        ];
        let mut broken = Vec::from_iter(stay.iter().chain(&go).cloned());
        forget(&mut broken, "one/a", &releases);
        assert_eq!(broken, stay);
    }

    #[test]
    fn an_asset_that_is_no_archive_has_a_reason() {
        let reason = look(b"MZ: a program, and no archive", &["ddraw.dll"], None).unwrap_err();
        assert!(
            reason.starts_with("the asset is no ZIP archive"),
            "{reason}"
        );
    }
}
