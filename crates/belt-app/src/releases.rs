//! The releases of a repository on GitHub: the address of a release's page, the newest
//! release, and an asset of a release, of ToyStory2Fix or of UtilityBelt itself. The one
//! module of the app that reaches the network, and it reaches GitHub alone.

use std::env;
use std::time::Duration;

use belt_data::{KnownFile, known_files};
use ureq::{Agent, ResponseExt};

/// The repository whose ToyStory2Fix the app installs, and the asset of its releases.
pub const REPOSITORY: &str = "cheeseandcereal/ToyStory2Fix";
pub const ASSET: &str = "ToyStory2Fix.zip";
/// The repository of the app itself, and the archive among the assets of its releases.
pub const APP_REPOSITORY: &str = "woodys-workshop/UtilityBelt";
pub const APP_ASSET: &str = "UtilityBelt.zip";
const GITHUB: &str = "https://github.com";
/// Names another address in the place of GitHub's for the requests of the app: for a
/// check, which must not depend on GitHub.
const GITHUB_VARIABLE: &str = "UTILITYBELT_GITHUB";
/// How long the question for the newest release and the download of an asset can take, and
/// the most bytes of an asset and of a file in an archive.
const TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD: Duration = Duration::from_secs(600);
pub const LIMIT: u64 = 64 << 20;
const NO_RELEASE: &str = "the repository has no release";

/// The address of the page of a release, for a link.
pub fn page(repository: &str, tag: &str) -> String {
    format!("{GITHUB}/{repository}/releases/tag/{tag}")
}

/// The address that leads to the page of the newest release of a repository, for a link.
pub fn latest_page(repository: &str) -> String {
    format!("{GITHUB}/{repository}/releases/latest")
}

/// What a request takes: a client that gives it this long, and the address of a path of
/// GitHub.
fn request(path: &str, timeout: Duration) -> (Agent, String) {
    let github = env::var(GITHUB_VARIABLE).unwrap_or_else(|_| GITHUB.into());
    let config = Agent::config_builder().timeout_global(Some(timeout));
    (config.build().into(), format!("{github}/{path}"))
}

/// The tag of the newest release of a repository. GitHub leads `releases/latest` on to the
/// page of that release, and to the list of the releases where there is none. The request
/// has no body and is none of GitHub's API, which answers 60 requests an hour.
pub fn latest(repository: &str) -> Result<String, String> {
    let (agent, address) = request(&format!("{repository}/releases/latest"), TIMEOUT);
    let page = agent.head(address).call();
    let page = page.map_err(|error| error.to_string())?;
    let address = page.get_uri().to_string();
    Ok(tag(&address).ok_or(NO_RELEASE)?.to_owned())
}

/// The tag in the address of the page of a release.
fn tag(address: &str) -> Option<&str> {
    let (_, tag) = address.rsplit_once("/releases/tag/")?;
    (!tag.is_empty()).then_some(tag)
}

/// The asset with this name of a release of a repository.
pub fn asset(repository: &str, tag: &str, name: &str) -> Result<Vec<u8>, String> {
    let path = format!("{repository}/releases/download/{tag}/{name}");
    let (agent, address) = request(&path, DOWNLOAD);
    let asset = agent.get(address).call();
    let mut asset = asset.map_err(|error| error.to_string())?;
    let body = asset.body_mut().with_config().limit(LIMIT);
    body.read_to_vec().map_err(|error| error.to_string())
}

/// Whether a tag of the app's repository, as `v1.0.1`, names a later version than this
/// one, number by number. A tag that is no such version is not later.
pub fn later(tag: &str, version: &str) -> bool {
    let numbers = |version: &str| -> Vec<Option<u32>> {
        version.split('.').map(|part| part.parse().ok()).collect()
    };
    numbers(tag.strip_prefix('v').unwrap_or(tag)) > numbers(version)
}

/// Whether the release of a repository with this tag is newer than another release of it:
/// the tag is another one, and the list of the known files does not have it for the
/// repository, or has it with a later upload. A release that the list lacks came out after
/// the list was made, so none of the list is newer than it. No version number is read.
pub fn newer(repository: &str, release: &str, tag: &str) -> bool {
    let uploaded = |release: &str| {
        let of = |file: &&KnownFile| file.repository == repository && file.release == release;
        known_files().iter().find(of).map(|file| &file.uploaded)
    };
    let later = |tag: &String| uploaded(release).is_some_and(|release| tag > release);
    tag != release && uploaded(tag).is_none_or(later)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tag_of_an_address() {
        let github = "https://github.com/cheeseandcereal/ToyStory2Fix/releases";
        assert_eq!(tag(&format!("{github}/tag/v1.3.1")), Some("v1.3.1"));
        assert_eq!(page(REPOSITORY, "v1.3.1"), format!("{github}/tag/v1.3.1"));
        assert_eq!(latest_page(REPOSITORY), format!("{github}/latest"));
        // The tags of other repositories, and the address of a check's stand-in.
        let other = "http://127.0.0.1:35543/grasmanek94/ToyStory2Fix/releases/tag/version_3_0_0";
        assert_eq!(tag(other), Some("version_3_0_0"));
        assert_eq!(
            tag(&format!("{github}/tag/release/1.0")),
            Some("release/1.0")
        );
        // A repository without a release leads to the list of its releases.
        for none in [
            github,
            &format!("{github}/latest"),
            &format!("{github}/tag/"),
            "",
        ] {
            assert_eq!(tag(none), None, "{none}");
        }
    }

    #[test]
    fn a_release_of_the_app_is_later_by_its_number() {
        assert!(later("v1.0.1", "1.0.0") && later("v1.10.0", "1.9.3") && later("2.0.0", "1.9.3"));
        assert!(later("v1.0.0.1", "1.0.0"));
        // The version itself and the ones before it, as of a build that is not released.
        assert!(!later("v1.0.0", "1.0.0") && !later("v1.0.0", "1.0.1") && !later("v0.9", "1.0.0"));
        // A tag that is no version.
        assert!(
            !later("nightly", "1.0.0") && !later("v1.0.1-beta", "1.0.0") && !later("", "1.0.0")
        );
    }

    #[test]
    fn a_release_is_newer_by_the_list_and_not_by_its_number() {
        let (first, second) = ("v1.2.0", "v1.3.1");
        let newer = |release, tag| newer(REPOSITORY, release, tag);
        // The release itself, a later one of the list and an earlier one.
        assert!(!newer(first, "v1.2.0"));
        assert!(newer(first, "v1.3.0") && newer(first, "v1.3.1"));
        assert!(!newer(second, "v1.2.0") && !newer(second, "v1.3.0"));
        // A tag that the list does not have is newer, whatever its number, as one that
        // another repository has alone.
        assert!(newer(second, "v1.4.0") && newer(second, "v0.1") && newer(second, "1.0.2"));
        let other = |tag| super::newer("AndetSTK/ToyStory2Fix", "1.0.1", tag);
        assert!(other("1.0.2") && other("v1.3.1"));
        assert!(!other("1.0.0") && !other("1.0.1"));
        // A release that the list does not have, as one that the app installed after the
        // list was made: a tag of the list is not newer, and another one that it lacks is.
        assert!(!newer("v1.4.0", "v1.4.0") && !newer("v1.4.0", "v1.3.1"));
        assert!(newer("v1.4.0", "v1.4.1") && newer("v1.4.0", "v1.3.2"));
    }
}
