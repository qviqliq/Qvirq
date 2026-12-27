//! Новые версии из выпусков на GitHub: проверка и загрузка установщика по кнопке.

use std::path::PathBuf;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// Где выходят выпуски, если в настройках не указано другое.
pub const OFFICIAL: &str = "qviqliq/Qvirq";
const INSTALLER: &str = "Qvirq-Setup.exe";
const LIMIT: u64 = 100 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Release {
    pub version: String,
    pub page: String,
    /// Установщик в выпуске: ссылка и контрольная сумма, которую сообщает GitHub.
    pub installer: Option<(String, String)>,
}

/// "владелец/репозиторий" из того, что вставил пользователь.
pub fn repo(input: &str) -> Option<String> {
    let path = input.trim().trim_end_matches('/').trim_end_matches(".git");
    if path.is_empty() {
        return Some(OFFICIAL.into());
    }
    let path = path.strip_prefix("https://github.com/").unwrap_or(path);
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let good = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && s != "." && s != "..";
    (parts.next().is_none() && good(owner) && good(name)).then(|| format!("{owner}/{name}"))
}

fn numbers(version: &str) -> Vec<u64> {
    version.trim_start_matches(['v', 'V']).split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn newer(found: &str, current: &str) -> bool {
    numbers(found) > numbers(current)
}

/// Адреса GitHub. Отладочная сборка может подменить их для проверки на своём компьютере.
fn servers() -> (String, String) {
    #[cfg(debug_assertions)]
    if let Ok(local) = std::env::var("STRIZH_UPDATE_SERVER") {
        return (local.clone(), local);
    }
    ("https://api.github.com".into(), "https://github.com".into())
}

fn parse(text: &str, repo: &str, site: &str, current: &str) -> Result<Option<Release>, String> {
    let release: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let tag = release["tag_name"].as_str().ok_or("В ответе GitHub нет номера версии")?;
    if !newer(tag, current) {
        return Ok(None);
    }
    // Скачивать только из выпусков этого же репозитория и только с известной контрольной суммой.
    let prefix = format!("{site}/{repo}/releases/download/");
    let installer = release["assets"].as_array().into_iter().flatten().find_map(|a| {
        let url = a["browser_download_url"].as_str().filter(|u| u.starts_with(&prefix))?;
        let sum = a["digest"].as_str()?.strip_prefix("sha256:")?;
        (a["name"] == INSTALLER).then(|| (url.to_string(), sum.to_lowercase()))
    });
    Ok(Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        page: format!("{site}/{repo}/releases/latest"),
        installer,
    }))
}

/// Some — есть версия новее.
pub fn check(agent: &ureq::Agent, repo: &str, current: &str) -> Result<Option<Release>, String> {
    let (api, site) = servers();
    let text = agent
        .get(&format!("{api}/repos/{repo}/releases/latest"))
        .header("User-Agent", "Qvirq")
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| match e {
            ureq::Error::StatusCode(404) => "В этом репозитории нет выпусков".to_string(),
            e => format!("GitHub не ответил: {e}"),
        })?;
    parse(&text, repo, &site, current)
}

fn matches(bytes: &[u8], sum: &str) -> bool {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect::<String>() == sum
}

/// Скачивает установщик во временную папку и сверяет контрольную сумму.
pub fn download(agent: &ureq::Agent, url: &str, sum: &str) -> Result<PathBuf, String> {
    let bytes = agent
        .get(url)
        .header("User-Agent", "Qvirq")
        .call()
        .and_then(|mut r| r.body_mut().with_config().limit(LIMIT).read_to_vec())
        .map_err(|e| format!("Не скачалось: {e}"))?;
    if !matches(&bytes, sum) {
        return Err("Скачанный файл повреждён или подменён, он не будет запущен".into());
    }
    let folder = std::env::temp_dir().join("Qvirq-update");
    let file = folder.join(INSTALLER);
    std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, bytes)).map_err(|e| format!("Не сохранилось: {e}"))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_repo_names() {
        assert!(newer("v0.10.0", "0.9.1"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert_eq!(repo("").as_deref(), Some(OFFICIAL));
        assert_eq!(repo("https://github.com/a/b.git").as_deref(), Some("a/b"));
        assert_eq!(repo("a/b/c"), None);
        assert_eq!(repo("../b"), None);
    }

    #[test]
    fn installer_only_from_the_same_repository() {
        let release = |url: &str| {
            format!(r#"{{"tag_name":"v9.0.0","assets":[{{"name":"Qvirq-Setup.exe","digest":"sha256:ab","browser_download_url":"{url}"}}]}}"#)
        };
        let found = |url| parse(&release(url), "a/b", "https://github.com", "0.1.0").unwrap().unwrap().installer;
        assert!(found("https://github.com/a/b/releases/download/v9.0.0/Qvirq-Setup.exe").is_some());
        assert!(found("https://example.com/Qvirq-Setup.exe").is_none());
        assert!(!matches(b"text", "ab"));
    }
}
