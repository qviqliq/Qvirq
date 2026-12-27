//! Блокировщик на движке Brave (adblock-rust) со списками EasyList / EasyPrivacy / RU AdList / uBlock.

use std::{collections::HashSet, fs, path::Path, sync::{Arc, RwLock}, time::Duration};

use adblock::{Engine, lists::{FilterSet, ParseOptions}, request::Request};

pub const ADS: &[(&str, &str)] = &[
    ("easylist.txt", "https://easylist.to/easylist/easylist.txt"),
    ("ruadlist.txt", "https://easylist-downloads.adblockplus.org/advblock.txt"),
    ("ublock.txt", "https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/filters.txt"),
    // Исправления: чтобы блокировка не ломала сайты.
    ("ublock-unbreak.txt", "https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/unbreak.txt"),
    ("ublock-quick.txt", "https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/quick-fixes.txt"),
    ("peterlowe.txt", "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=0&mimetype=plaintext"),
];
pub const TRACKERS: &[(&str, &str)] = &[
    ("easyprivacy.txt", "https://easylist.to/easylist/easyprivacy.txt"),
    ("ublock-privacy.txt", "https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/privacy.txt"),
];

const MAX_AGE: Duration = Duration::from_secs(4 * 24 * 3600);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Ad,
    Tracker,
}

pub struct Engines {
    ads: Engine,
    trackers: Engine,
}

impl Engines {
    pub fn from_text(ads: Vec<String>, trackers: Vec<String>) -> Self {
        let build = |lists: Vec<String>| {
            let mut set = FilterSet::new(false);
            for list in lists {
                set.add_filter_list(list, ParseOptions::default());
            }
            Engine::new_with_filter_set(set)
        };
        Self { ads: build(ads), trackers: build(trackers) }
    }

    pub fn check(&self, url: &str, source: &str, kind: &str, ads: bool, trackers: bool) -> Option<Kind> {
        let request = Request::new(url, source, kind, "get").ok()?;
        // Трекеры первыми: общий список Peter Lowe числится в рекламе, а метрика — не реклама.
        if trackers && self.trackers.check_network_request(&request).should_block() {
            return Some(Kind::Tracker);
        }
        if ads && self.ads.check_network_request(&request).should_block() {
            return Some(Kind::Ad);
        }
        None
    }

    /// CSS, скрывающий рекламные блоки на странице.
    pub fn page_css(&self, url: &str) -> String {
        css(self.ads.url_cosmetic_resources(url).hide_selectors.into_iter())
    }

    /// Общие правила по классам и id, которые реально есть на странице.
    pub fn generic_css(&self, url: &str, classes: &[String], ids: &[String]) -> String {
        let res = self.ads.url_cosmetic_resources(url);
        if res.generichide {
            return String::new();
        }
        let exceptions: HashSet<String> = res.exceptions;
        css(self.ads.hidden_class_id_selectors(classes, ids, &exceptions).into_iter())
    }
}

/// Одно правило на селектор: один неверный селектор не должен отменять остальные.
fn css(selectors: impl Iterator<Item = String>) -> String {
    selectors
        .filter(|s| !s.contains(['{', '}']))
        .map(|s| format!("{s}{{display:none!important}}\n"))
        .collect()
}

pub type Shared = Arc<RwLock<Option<Engines>>>;

/// HTTP-клиент, идущий через локальный прокси, то есть и через VPN, если он включён.
pub fn agent(proxy_port: u16) -> anyhow::Result<ureq::Agent> {
    Ok(ureq::Agent::config_builder()
        .proxy(Some(ureq::Proxy::new(&format!("http://127.0.0.1:{proxy_port}"))?))
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into())
}

fn fetch(agent: &ureq::Agent, url: &str) -> anyhow::Result<String> {
    let text = agent.get(url).call()?.body_mut().with_config().limit(32 * 1024 * 1024).read_to_string()?;
    anyhow::ensure!(text.len() > 1000 && !text.trim_start().starts_with('<'), "это не список фильтров: {url}");
    Ok(text)
}

/// Списки из установленной Opera GX: запасной вариант, если скачать не получилось.
fn opera_lists() -> Vec<String> {
    let Some(appdata) = std::env::var_os("APPDATA") else { return Vec::new() };
    let dir = Path::new(&appdata).join(r"Opera Software\Opera GX Stable\adblocker_data");
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "easylist"))
        .filter_map(|e| fs::read_to_string(e.path()).ok())
        .collect()
}

/// Возвращает тексты списков; второе значение — сколько из них пришлось взять из старого кэша или пропустить.
fn gather(agent: &anyhow::Result<ureq::Agent>, dir: &Path, lists: &[(&str, &str)], force: bool) -> (Vec<String>, usize) {
    let mut out = Vec::new();
    let mut failed = 0;
    for (name, url) in lists {
        let path = dir.join(name);
        let fresh = !force
            && fs::metadata(&path)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < MAX_AGE));
        if !fresh {
            match agent.as_ref().map_err(|e| anyhow::anyhow!("{e}")).and_then(|a| fetch(a, url)) {
                Ok(text) => {
                    let _ = fs::write(&path, &text);
                    out.push(text);
                    continue;
                }
                Err(e) => {
                    eprintln!("список {name}: {e}");
                    failed += 1;
                }
            }
        }
        if let Ok(text) = fs::read_to_string(&path) {
            out.push(text);
        }
    }
    (out, failed)
}

/// Синхронно, до открытия первой вкладки: кэш, а при самом первом запуске — списки из Opera GX.
/// Без этого восстановленные страницы успевают загрузиться без защиты.
pub fn preload(data: &Path, shared: &Shared) {
    let dir = data.join("lists");
    let cached = |lists: &[(&str, &str)]| -> Vec<String> {
        lists.iter().filter_map(|(n, _)| fs::read_to_string(dir.join(n)).ok()).collect()
    };
    let (mut ads, trackers) = (cached(ADS), cached(TRACKERS));
    if ads.is_empty() {
        ads = opera_lists();
    }
    if !ads.is_empty() {
        let engines = Engines::from_text(ads, trackers);
        *shared.write().unwrap() = Some(engines);
    }
}

/// Обновляет списки в фоне и подменяет движок, когда он готов. `done` получает строку состояния.
pub fn load(dir: std::path::PathBuf, shared: Shared, proxy_port: u16, force: bool, done: impl Fn(String) + Send + 'static) {
    std::thread::spawn(move || {
        let dir = dir.join("lists");
        let _ = fs::create_dir_all(&dir);
        let agent = agent(proxy_port);
        let (mut ads, f1) = gather(&agent, &dir, ADS, force);
        let (trackers, f2) = gather(&agent, &dir, TRACKERS, force);
        let mut note = String::new();
        if ads.is_empty() {
            ads = opera_lists();
            if !ads.is_empty() {
                note = "Списки не скачались, взяты локальные из Opera GX".into();
            }
        }
        if ads.is_empty() && trackers.is_empty() {
            done("Списки фильтров не загрузились. Проверьте интернет и обновите их в настройках".into());
            return;
        }
        let count: usize = ads.iter().chain(&trackers).map(|t| t.lines().filter(|l| !l.starts_with(['!', '['])).count()).sum();
        let engines = Engines::from_text(ads, trackers);
        *shared.write().unwrap() = Some(engines);
        if note.is_empty() {
            note = if f1 + f2 > 0 {
                format!("Правил: {count}. Часть списков не обновилась")
            } else {
                format!("Правил: {count}")
            };
        }
        done(note);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engines() -> Engines {
        Engines::from_text(
            vec!["||ads.example^\n@@||ads.example/allowed.js\n##.ad-banner\nshop.test##.promo".into()],
            vec!["||metrics.example^$third-party".into()],
        )
    }

    #[test]
    fn blocks_by_kind_and_respects_switches() {
        let e = engines();
        let page = "https://shop.test/";
        assert_eq!(e.check("https://ads.example/a.js", page, "script", true, true), Some(Kind::Ad));
        assert_eq!(e.check("https://ads.example/allowed.js", page, "script", true, true), None);
        assert_eq!(e.check("https://metrics.example/p", page, "xmlhttprequest", true, true), Some(Kind::Tracker));
        assert_eq!(e.check("https://ads.example/a.js", page, "script", false, true), None);
        assert_eq!(e.check("https://metrics.example/p", page, "image", true, false), None);
        assert_eq!(e.check("https://shop.test/app.js", page, "script", true, true), None);
    }

    #[test]
    fn hides_elements() {
        let e = engines();
        assert!(e.page_css("https://shop.test/").contains(".promo{display:none!important}"));
        assert!(e.generic_css("https://shop.test/", &["ad-banner".into()], &[]).contains(".ad-banner"));
    }
}
