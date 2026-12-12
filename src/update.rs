//! Updates from the latest public, stable Lightning DAW release on GitHub.
use crate::version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use tempfile::NamedTempFile;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const CURRENT: &str = env!("LIGHTNING_DAW_VERSION");
const LATEST: &str = "https://api.github.com/repos/Kansoku111/Lightning-DAW/releases/latest";
const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");
const EXE: &str = "lightning_daw.exe";

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    prerelease: bool,
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone)]
pub struct Release {
    pub tag: String,
    size: u64,
    digest: String,
}

fn available(json: &[u8], current: &str) -> Result<Option<Release>, String> {
    let info: GithubRelease =
        serde_json::from_slice(json).map_err(|_| "リリース情報を読み取れません")?;
    let Some(next) = info.tag_name.strip_prefix('v').and_then(version::parse) else {
        return Ok(None);
    };
    if info.draft || info.prerelease || next <= version::parse(current).unwrap() {
        return Ok(None);
    }
    // Publishing triggers the build. Don't announce the release until the upload finishes.
    let asset = info
        .assets
        .into_iter()
        .find(|a| a.name == EXE && a.state == "uploaded")
        .ok_or("最新版の配布ファイルは準備中です")?;
    let digest = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("配布ファイルの SHA-256 を確認できません")?;
    if !(1..=128 * 1024 * 1024).contains(&asset.size) {
        return Err("配布ファイルのサイズが不正です".into());
    }
    Ok(Some(Release {
        tag: info.tag_name,
        size: asset.size,
        digest: digest.into(),
    }))
}

fn client(seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .user_agent(concat!("Lightning-DAW/", env!("LIGHTNING_DAW_VERSION")))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent()
}

pub fn check() -> Result<Option<Release>, String> {
    let mut response = match client(15).get(LATEST).call() {
        Ok(response) => response,
        // GitHub returns 404 until the first stable release is published.
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(e) => return Err(format!("更新を確認できませんでした: {e}")),
    };
    let json = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(|e| format!("リリース情報の受信に失敗しました: {e}"))?;
    available(&json, CURRENT)
}

impl Release {
    pub fn notes(&self) -> String {
        format!("{RELEASES}/tag/{}", self.tag)
    }

    fn verify(&self, data: &[u8]) -> Result<(), String> {
        if data.len() as u64 != self.size
            || !data.starts_with(b"MZ")
            || !self
                .digest
                .eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(data)))
        {
            return Err("配布ファイルの検証に失敗しました".into());
        }
        Ok(())
    }

    pub fn download(self) -> Result<Package, String> {
        // Build the URL from the fixed repository and the validated tag, not an arbitrary link.
        let url = format!("{RELEASES}/download/{}/{EXE}", self.tag);
        let data = client(180)
            .get(&url)
            .call()
            .and_then(|mut r| r.body_mut().with_config().limit(self.size).read_to_vec())
            .map_err(|e| format!("ダウンロードに失敗しました: {e}"))?;
        self.package(data)
    }

    pub fn package(self, data: Vec<u8>) -> Result<Package, String> {
        self.verify(&data)?;
        Ok(Package {
            tag: self.tag,
            data,
        })
    }
}

pub struct Package {
    pub tag: String,
    data: Vec<u8>,
}

impl Package {
    /// Stage next to the EXE so switching versions needs only same-volume renames.
    pub fn stage(&self) -> std::io::Result<NamedTempFile> {
        let exe = std::env::current_exe()?;
        let mut file = NamedTempFile::new_in(exe.parent().unwrap())?;
        file.write_all(&self.data)?;
        file.as_file().sync_all()?;
        Ok(file)
    }
}

/// Run only after the audio engine and plug-ins have shut down. Windows allows
/// renaming a running EXE. Keep the previous version beside the new one.
pub fn install(exe: &Path, staged: NamedTempFile) -> Result<(), String> {
    let backup = exe.with_extension("exe.previous");
    fs::rename(exe, &backup).map_err(|e| format!("旧版を退避できません: {e}"))?;
    let result = staged.persist(exe).map_err(|e| e.error).and_then(|file| {
        drop(file);
        Command::new(exe).spawn()
    });
    if let Err(e) = result {
        fs::rename(&backup, exe).map_err(|restore| {
            format!(
                "更新失敗: {e}\n旧版を復元できません: {restore}\n退避先: {}",
                backup.display()
            )
        })?;
        return Err(format!("更新に失敗したため旧版に戻しました: {e}"));
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::{json, Value};

    pub const SAMPLE: &[u8] = b"MZupdate";

    fn metadata(tag: &str) -> Value {
        json!({
            "tag_name": tag, "draft": false, "prerelease": false,
            "assets": [{ "name": EXE, "state": "uploaded", "size": SAMPLE.len(),
                "digest": format!("sha256:{:x}", Sha256::digest(SAMPLE)) }]
        })
    }

    fn parse(info: &Value) -> Result<Option<Release>, String> {
        available(info.to_string().as_bytes(), "0.1.9")
    }

    pub fn sample() -> Release {
        parse(&metadata("v0.2.0")).unwrap().unwrap()
    }

    #[test]
    fn only_newer_stable_releases_are_announced() {
        assert_eq!(parse(&metadata("v0.1.10")).unwrap().unwrap().tag, "v0.1.10");
        for tag in [
            "v0.1.9",
            "v0.1.8",
            "v0.2",
            "v0.2.0-rc1",
            "v0.02.0",
            "v1.0.0/other",
            "v65536.0.0",
        ] {
            assert!(parse(&metadata(tag)).unwrap().is_none(), "{tag}");
        }
        for flag in ["prerelease", "draft"] {
            let mut info = metadata("v2.0.0");
            info[flag] = json!(true);
            assert!(parse(&info).unwrap().is_none());
        }
    }

    #[test]
    fn require_completed_upload_and_matching_sha256() {
        assert!(available(b"invalid", CURRENT).is_err());
        for (field, value) in [
            ("name", json!("other.exe")),
            ("size", json!(0)),
            ("size", json!(1 << 29)),
            ("state", json!("starter")),
            ("digest", Value::Null),
            ("digest", json!("sha256:bad")),
        ] {
            let mut info = metadata("v0.2.0");
            info["assets"][0][field] = value;
            assert!(parse(&info).is_err(), "{field}");
        }
        assert!(sample().package(b"MZtamper".to_vec()).is_err());
        assert!(sample().package(SAMPLE[..4].to_vec()).is_err());
        assert!(sample().package(SAMPLE.to_vec()).is_ok());
    }

    #[test]
    fn a_failed_replacement_restores_the_old_exe() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(EXE);
        fs::write(&exe, b"original").unwrap();
        let missing = NamedTempFile::new_in(dir.path()).unwrap();
        fs::remove_file(missing.path()).unwrap();
        let error = install(&exe, missing).unwrap_err();
        assert!(error.contains("旧版に戻しました"));
        assert_eq!(fs::read(exe).unwrap(), b"original");
    }

    #[test]
    #[ignore = "contacts the public GitHub API"]
    fn github_update_check() {
        println!("GitHub: {:?}", check().unwrap().map(|r| r.tag));
    }
}
