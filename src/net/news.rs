//! Лента новостей для начальной страницы. Запрашивается, только если её включили.

use serde::Serialize;

const FEED: &str = "https://news.google.com/rss?hl=ru&gl=UA&ceid=UA:ru";
const LIMIT: usize = 12;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Item {
    pub title: String,
    pub url: String,
    pub source: String,
    /// Дата, как её прислала лента; разбирает интерфейс.
    pub date: String,
}

pub fn fetch(agent: &ureq::Agent) -> Result<Vec<Item>, String> {
    let text = agent
        .get(FEED)
        .call()
        .and_then(|mut r| r.body_mut().with_config().limit(4 * 1024 * 1024).read_to_string())
        .map_err(|e| format!("Лента не ответила: {e}"))?;
    let items = parse(&text);
    if items.is_empty() { Err("В ленте нет новостей".into()) } else { Ok(items) }
}

/// Содержимое первого элемента с таким именем.
fn field<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    let start = block.match_indices(&format!("<{name}")).find(|(at, open)| {
        block[at + open.len()..].starts_with(['>', ' '])
    })?.0;
    let inner = &block[start..];
    let inner = &inner[inner.find('>')? + 1..];
    Some(&inner[..inner.find(&format!("</{name}>"))?])
}

fn text(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(data) = raw.strip_prefix("<![CDATA[").and_then(|r| r.strip_suffix("]]>")) {
        return data.trim().to_string();
    }
    // &amp; последним, иначе &amp;lt; разобрался бы дважды.
    [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")]
        .iter()
        .fold(raw.to_string(), |s, (from, to)| s.replace(from, to))
}

fn parse(feed: &str) -> Vec<Item> {
    feed.split("<item>")
        .skip(1)
        .filter_map(|block| {
            let block = block.split("</item>").next()?;
            let url = text(field(block, "link")?);
            let source = field(block, "source").map(text).unwrap_or_default();
            let title = text(field(block, "title")?);
            // Google дописывает название издания в конец заголовка, а оно показано отдельно.
            let title = title.strip_suffix(&format!(" - {source}")).unwrap_or(&title).to_string();
            let date = field(block, "pubDate").map(text).unwrap_or_default();
            (url.starts_with("https://") && !title.is_empty()).then_some(Item { title, url, source, date })
        })
        .take(LIMIT)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_items_and_skips_unsafe_links() {
        let feed = r#"<rss><channel><title>Лента</title><link>https://example.com</link>
            <item><title>Погода &amp; город - Издание</title><link>https://example.com/a?x=1&amp;y=2</link>
              <pubDate>Mon, 28 Dec 2026 10:00:00 GMT</pubDate><source url="https://example.com">Издание</source></item>
            <item><title><![CDATA[Второе <b>]]></title><link>https://example.com/b</link></item>
            <item><title>Плохое</title><link>javascript:alert(1)</link></item>
            </channel></rss>"#;
        let items = parse(feed);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "Погода & город");
        assert_eq!(items[0].url, "https://example.com/a?x=1&y=2");
        assert_eq!(items[0].source, "Издание");
        assert_eq!(items[1].title, "Второе <b>");
    }
}
