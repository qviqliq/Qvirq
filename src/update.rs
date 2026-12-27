//! Проверка новой версии по выпускам на GitHub. Ничего само не скачивает и не запускает.

use serde_json::Value;

/// "владелец/репозиторий" из того, что вставил пользователь.
pub fn repo(input: &str) -> Option<String> {
    let path = input.trim().trim_end_matches('/').trim_end_matches(".git");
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

/// Some(версия, страница выпуска) — есть версия новее.
pub fn check(agent: &ureq::Agent, repo: &str, current: &str) -> Result<Option<(String, String)>, String> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let text = agent
        .get(&url)
        .header("User-Agent", "Qvirq")
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| match e {
            ureq::Error::StatusCode(404) => "В этом репозитории нет выпусков".to_string(),
            e => format!("GitHub не ответил: {e}"),
        })?;
    let release: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let tag = release["tag_name"].as_str().ok_or("В ответе GitHub нет номера версии")?;
    // Ссылка только на страницу этого же репозитория.
    let page = format!("https://github.com/{repo}/releases/latest");
    Ok(newer(tag, current).then(|| (tag.trim_start_matches(['v', 'V']).to_string(), page)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_repo_names() {
        assert!(newer("v0.10.0", "0.9.1"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert_eq!(repo("https://github.com/a/b.git").as_deref(), Some("a/b"));
        assert_eq!(repo("a/b/c"), None);
        assert_eq!(repo("../b"), None);
    }
}
