use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{Result, cli::Args, help::CommandHelp, output};

const RELEASES: &str = "https://api.github.com/repos/omidz4t/sigma/releases";
const DOWNLOADS: &str = "https://github.com/omidz4t/sigma/releases/download";
const MAX_BINARY_BYTES: u64 = 256 * 1024 * 1024;

pub(crate) const CHECK_HELP: CommandHelp = CommandHelp {
    name: "self-update-check",
    arguments: "",
    description: "Check GitHub Releases for a newer Sigma version without changing files. Includes unstable releases.",
    options: "",
    example: "self-update-check --json",
    summary: "Check for a newer Sigma release",
};

pub(crate) const UPDATE_HELP: CommandHelp = CommandHelp {
    name: "self-update",
    arguments: "",
    description: "Download the latest Sigma binary for this platform, verify its published SHA-256 checksum, and replace the executable atomically.",
    options: "",
    example: "self-update",
    summary: "Verify and install a newer Sigma release",
};

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
}

fn version(tag: &str) -> Option<(u64, u64, u64, bool)> {
    let tag = tag.strip_prefix('v').unwrap_or(tag);
    let (version, stable) = tag
        .strip_suffix("-unstable")
        .map_or((tag, true), |v| (v, false));
    let mut parts = version.split('.');
    let mut next = || {
        let part = parts.next()?;
        if !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        part.parse::<u64>().ok()
    };
    let result = (next()?, next()?, next()?, stable);
    parts.next().is_none().then_some(result)
}

fn asset_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("sigma-linux-x86_64"),
        ("macos", "aarch64") => Some("sigma-darwin-arm64"),
        _ => None,
    }
}

fn checksum(text: &str, asset: &str) -> Result<String> {
    let mut fields = text.split_whitespace();
    let hash = fields
        .next()
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let matching_name = fields
        .next()
        .is_some_and(|name| name.trim_start_matches('*') == asset);
    if let Some(hash) = hash
        && matching_name
        && fields.next().is_none()
    {
        return Ok(hash.to_ascii_lowercase());
    }
    Err("invalid or mismatched release checksum file".into())
}

struct StagedBinary(PathBuf);

impl StagedBinary {
    fn create(destination: &Path) -> Result<(Self, File)> {
        let path =
            destination.with_file_name(format!(".sigma-update-{}.tmp", uuid::Uuid::new_v4()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&path)?;
        Ok((Self(path), file))
    }
}

impl Drop for StagedBinary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

async fn install(
    client: &Client,
    release: &Release,
    asset: &str,
    destination: &Path,
) -> Result<()> {
    let checksum_name = format!("{asset}.sha256");
    for name in [asset, &checksum_name] {
        if !release.assets.iter().any(|entry| entry.name == name) {
            return Err(format!("release {} is missing {name}", release.tag_name).into());
        }
    }
    let base = format!("{DOWNLOADS}/{}", release.tag_name);
    let mut response = client
        .get(format!("{base}/{checksum_name}"))
        .send()
        .await?
        .error_for_status()?;
    let mut manifest = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > 4096 - manifest.len() {
            return Err("release checksum file is too large".into());
        }
        manifest.extend_from_slice(&chunk);
    }
    let expected = checksum(std::str::from_utf8(&manifest)?, asset)?;

    let mut response = client
        .get(format!("{base}/{asset}"))
        .send()
        .await?
        .error_for_status()?;
    let (staged, mut file) = StagedBinary::create(destination)?;
    let mut digest = Sha256::new();
    let mut length = 0;
    while let Some(chunk) = response.chunk().await? {
        length += chunk.len() as u64;
        if length > MAX_BINARY_BYTES {
            return Err("release binary is too large".into());
        }
        digest.update(&chunk);
        file.write_all(&chunk)?;
    }
    if format!("{:x}", digest.finalize()) != expected || length == 0 {
        return Err("release binary did not match its SHA-256 checksum".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Never propagate privileged mode bits from the installed executable.
        let mode = fs::metadata(destination)?.permissions().mode() & 0o777;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
    }
    file.sync_all()?;
    drop(file);
    fs::rename(&staged.0, destination)?;
    Ok(())
}

pub(crate) async fn handle(args: &Args) -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let installed = version(current).ok_or("invalid installed Sigma version")?;
    let client = Client::builder()
        .https_only(true)
        .user_agent(concat!("sigma/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(180))
        .build()?;
    let releases: Vec<Release> = client
        .get(RELEASES)
        .query(&[("per_page", 100)])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let (latest, release) = releases
        .into_iter()
        .filter(|release| !release.draft && release.tag_name.starts_with('v'))
        .filter_map(|release| Some((version(&release.tag_name)?, release)))
        .max_by_key(|(version, _)| *version)
        .ok_or("no published Sigma release found")?;
    // Prerelease tags use the same numeric Cargo version as the binary they ship.
    let available = (latest.0, latest.1, latest.2) > (installed.0, installed.1, installed.2);
    let mut updated = false;
    if args.command == "self-update" && available {
        let asset = asset_name().ok_or("there is no self-update binary for this platform")?;
        let destination = std::env::current_exe()?.canonicalize()?;
        install(&client, &release, asset, &destination).await?;
        updated = true;
    }
    let human = if updated {
        format!("Updated Sigma {current} to {}.", release.tag_name)
    } else if available {
        format!(
            "Sigma {current} is installed. {} is available.",
            release.tag_name
        )
    } else {
        format!(
            "Sigma {current} is up to date (latest release: {}).",
            release.tag_name
        )
    };
    output::record(
        "self_update",
        vec![
            ("installed_version", current.into()),
            ("latest_release", release.tag_name.into()),
            ("update_available", available.into()),
            ("updated", updated.into()),
        ],
        &human,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{checksum, version};

    #[test]
    fn release_tags_sort_numerically_and_reject_non_release_names() {
        assert!(version("v0.10.0-unstable") > version("v0.9.9"));
        assert!(version("v0.10.0") > version("v0.10.0-unstable"));
        assert_eq!(version("v0.3.0/../file"), None);
    }

    #[test]
    fn checksum_requires_the_release_asset_name() {
        let hash = "A".repeat(64);
        assert_eq!(
            checksum(&format!("{hash}  sigma\n"), "sigma").unwrap(),
            hash.to_lowercase()
        );
        assert!(checksum(&format!("{hash}  other\n"), "sigma").is_err());
        assert!(checksum("xyz  sigma", "sigma").is_err());
    }
}
