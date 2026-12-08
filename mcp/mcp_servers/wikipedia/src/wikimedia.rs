use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use reqwest::{header::RETRY_AFTER, Client, Url};
use serde_json::{json, Value};
use tokio::sync::Mutex;

const META: &str = "https://meta.wikimedia.org";
const WIKIDATA: &str = "https://www.wikidata.org";
const PAGE_SIZE: usize = 8000;
const CATALOG_TTL: Duration = Duration::from_secs(3600);
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

struct Edition {
    name: String,
    site: String,
    database: String,
}

type Catalog = BTreeMap<String, Edition>;
type LookupResult<T> = Result<T, String>;

pub struct Wikimedia {
    http: Client,
    requests: Mutex<()>,
    catalog: Mutex<Option<(Instant, Arc<Catalog>)>>,
}

impl Wikimedia {
    pub fn new() -> Result<Self, reqwest::Error> {
        let http = Client::builder()
            .user_agent(concat!(
                "WikipediaLookup/",
                env!("CARGO_PKG_VERSION"),
                " (https://github.com/gaze9999/codex-toolkit)"
            ))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            http,
            requests: Mutex::new(()),
            catalog: Mutex::new(None),
        })
    }

    async fn api(&self, site: &str, params: &[(&str, &str)]) -> LookupResult<Value> {
        let _request = self.requests.lock().await;
        let mut response = self
            .http
            .get(format!("{site}/w/api.php"))
            .query(&[("format", "json"), ("formatversion", "2")])
            .query(params)
            .send()
            .await
            .map_err(network_error)?;
        if !response.status().is_success() {
            let mut message = format!("Wikimedia HTTP {}", response.status().as_u16());
            if let Some(retry) = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
            {
                message.push_str(&format!(", retry after {retry}"));
            }
            return Err(message);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network_error)? {
            if chunk.len() > MAX_RESPONSE_BYTES - bytes.len() {
                return Err("Wikimedia response exceeded 16 MiB".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        let data: Value =
            serde_json::from_slice(&bytes).map_err(|_| "Wikimedia returned invalid JSON")?;
        if let Some(error) = data.get("error") {
            return Err(error["info"]
                .as_str()
                .unwrap_or("Wikimedia API error")
                .into());
        }
        Ok(data)
    }

    async fn catalog(&self) -> LookupResult<Arc<Catalog>> {
        let mut cached = self.catalog.lock().await;
        if let Some((expires, catalog)) = cached.as_ref() {
            if Instant::now() < *expires {
                return Ok(Arc::clone(catalog));
            }
        }
        let mut catalog = Catalog::new();
        let mut continuation = BTreeMap::new();
        loop {
            let mut params = vec![("action", "sitematrix"), ("smtype", "language")];
            params.extend(
                continuation
                    .iter()
                    .map(|(key, value): (&String, &String)| (key.as_str(), value.as_str())),
            );
            let data = self.api(META, &params).await?;
            add_editions(
                &mut catalog,
                field(&data, "sitematrix", Value::as_object)?.values(),
            );
            let Some(next) = data["continue"].as_object().filter(|next| !next.is_empty()) else {
                break;
            };
            continuation = next
                .iter()
                .map(|(key, value)| {
                    let value = value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_owned);
                    (key.clone(), value)
                })
                .collect();
        }
        if catalog.is_empty() {
            return Err("Wikipedia edition directory is empty".into());
        }
        let catalog = Arc::new(catalog);
        *cached = Some((Instant::now() + CATALOG_TTL, Arc::clone(&catalog)));
        Ok(catalog)
    }

    async fn edition_site(&self, code: &str) -> LookupResult<String> {
        self.catalog()
            .await?
            .get(&code.trim().to_lowercase())
            .map(|edition| edition.site.clone())
            .ok_or_else(|| {
                "Unknown edition. Use wikipedia_languages for supported edition codes.".into()
            })
    }

    pub async fn languages(&self) -> LookupResult<Value> {
        let catalog = self.catalog().await?;
        let names: BTreeMap<_, _> = catalog
            .iter()
            .map(|(code, entry)| (code, &entry.name))
            .collect();
        Ok(json!(names))
    }

    pub async fn discover(&self, query: &str, query_language: &str) -> LookupResult<Value> {
        let query = query.trim();
        let candidates = if is_qid(query) {
            vec![json!({"id": query})]
        } else {
            let mut result = self
                .api(
                    WIKIDATA,
                    &[
                        ("action", "wbsearchentities"),
                        ("search", query),
                        ("language", query_language),
                        ("uselang", query_language),
                        ("limit", "5"),
                        ("type", "item"),
                    ],
                )
                .await?;
            serde_json::from_value(result["search"].take())
                .map_err(|_| "Wikimedia response is missing search results")?
        };
        if candidates.is_empty() {
            return Ok(json!({"topics": []}));
        }
        let ids = candidates
            .iter()
            .map(|candidate| field(candidate, "id", Value::as_str))
            .collect::<Result<Vec<_>, _>>()?;
        let data = self
            .api(
                WIKIDATA,
                &[
                    ("action", "wbgetentities"),
                    ("ids", &ids.join("|")),
                    ("props", "sitelinks"),
                ],
            )
            .await?;
        let entities = field(&data, "entities", Value::as_object)?;
        let catalog = self.catalog().await?;
        let editions: BTreeMap<_, _> = catalog
            .iter()
            .map(|(code, entry)| (entry.database.as_str(), code))
            .collect();
        let mut topics = Vec::new();
        for (candidate, id) in candidates.iter().zip(ids) {
            let Some(entity) = entities
                .get(id)
                .filter(|entity| entity.get("missing").is_none())
            else {
                continue;
            };
            let mut articles = BTreeMap::new();
            if let Some(links) = entity["sitelinks"].as_object() {
                for (site, link) in links {
                    if let Some(code) = editions.get(site.as_str()) {
                        articles.insert(*code, field(link, "title", Value::as_str)?);
                    }
                }
            }
            topics.push(json!({
                "id": id, "label": candidate["label"], "description": candidate["description"],
                "articles": articles,
            }));
        }
        Ok(json!({"topics": topics}))
    }

    pub async fn search(
        &self,
        query: &str,
        source_language: &str,
        limit: u8,
    ) -> LookupResult<Value> {
        let site = self.edition_site(source_language).await?;
        let data = self
            .api(
                &site,
                &[
                    ("action", "query"),
                    ("list", "search"),
                    ("srsearch", query),
                    ("srnamespace", "0"),
                    ("srlimit", &limit.to_string()),
                    ("srprop", ""),
                ],
            )
            .await?;
        let mut articles = Vec::new();
        for hit in field(&data["query"], "search", Value::as_array)? {
            let title = field(hit, "title", Value::as_str)?;
            let id = field(hit, "pageid", Value::as_u64)?;
            articles.push(json!({"title": title, "url": format!("{site}/?curid={id}")}));
        }
        Ok(json!({"source_language": source_language, "articles": articles}))
    }

    pub async fn read(
        &self,
        title: &str,
        source_language: &str,
        answer_language: &str,
        offset: usize,
    ) -> LookupResult<Value> {
        if title.contains(['|', '\u{1f}']) {
            return Err("Supply one article title".into());
        }
        let site = self.edition_site(source_language).await?;
        let data = self
            .api(
                &site,
                &[
                    ("action", "query"),
                    ("prop", "extracts|info"),
                    ("titles", title),
                    ("redirects", "1"),
                    ("explaintext", "1"),
                    ("inprop", "url"),
                ],
            )
            .await?;
        let page = &data["query"]["pages"][0];
        if page["ns"].as_i64() != Some(0)
            || page.get("missing").is_some()
            || page.get("invalid").is_some()
        {
            return Err("Article not found in this edition".into());
        }
        let (text, next_offset) =
            extract_page(page["extract"].as_str().unwrap_or_default(), offset);
        Ok(json!({
            "title": field(page, "title", Value::as_str)?,
            "url": field(page, "fullurl", Value::as_str)?,
            "revision": field(page, "lastrevid", Value::as_u64)?,
            "source_language": source_language, "answer_language": answer_language,
            "text": text, "next_offset": next_offset,
        }))
    }
}

fn network_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        return "Wikimedia request timed out".into();
    }
    format!("Wikimedia request failed: {}", error.without_url())
}

fn field<'a, T>(
    data: &'a Value,
    key: &str,
    extract: impl FnOnce(&'a Value) -> Option<T>,
) -> LookupResult<T> {
    extract(&data[key]).ok_or_else(|| format!("Wikimedia response is missing a valid {key} field"))
}

fn add_editions<'a>(catalog: &mut Catalog, groups: impl Iterator<Item = &'a Value>) {
    for group in groups {
        let (Some(code), Some(name), Some(sites)) = (
            group["code"].as_str(),
            group["name"].as_str(),
            group["site"].as_array(),
        ) else {
            continue;
        };
        for site in sites {
            if site["code"] != "wiki"
                || ["closed", "private", "fishbowl"]
                    .iter()
                    .any(|key| site.get(key).is_some())
            {
                continue;
            }
            let (Some(url), Some(database)) = (site["url"].as_str(), site["dbname"].as_str())
            else {
                continue;
            };
            if valid_edition_url(url) {
                catalog.insert(
                    code.into(),
                    Edition {
                        name: name.into(),
                        site: url.into(),
                        database: database.into(),
                    },
                );
            }
        }
    }
}

fn valid_edition_url(url: &str) -> bool {
    // Accept only a canonical Wikipedia origin before using it as a request destination.
    let Some(label) = url
        .strip_prefix("https://")
        .and_then(|rest| rest.strip_suffix(".wikipedia.org"))
    else {
        return false;
    };
    !label.is_empty()
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && Url::parse(url).is_ok()
}

fn is_qid(value: &str) -> bool {
    value.strip_prefix('Q').is_some_and(|id| {
        id.starts_with(|c| matches!(c, '1'..='9')) && id.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn extract_page(content: &str, offset: usize) -> (String, Option<usize>) {
    let mut chars = content.chars().skip(offset);
    let text = chars.by_ref().take(PAGE_SIZE).collect();
    let next = chars.next().map(|_| offset + PAGE_SIZE);
    (text, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wikipedia_origins_and_catalog() {
        let groups = [
            json!({"code": "nan", "name": "閩南語", "site": [
                {"code": "wiki", "url": "https://zh-min-nan.wikipedia.org", "dbname": "zh_min_nanwiki"},
                {"code": "wiktionary", "url": "https://nan.wiktionary.org", "dbname": "nanwiktionary"}
            ]}),
            json!({"code": "closed", "name": "Closed", "site": [
                {"code": "wiki", "url": "https://closed.wikipedia.org", "dbname": "closedwiki", "closed": ""}
            ]}),
        ];
        let mut catalog = Catalog::new();
        add_editions(&mut catalog, groups.iter());
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog["nan"].site, "https://zh-min-nan.wikipedia.org");
        assert!(!valid_edition_url("https://wikipedia.org.example.com"));
        assert!(!valid_edition_url("https://example.com/@en.wikipedia.org"));
    }

    #[test]
    fn offsets_count_unicode_characters() {
        let content = format!("{}Cymraeg", "閩".repeat(PAGE_SIZE));
        assert_eq!(
            extract_page(&content, 0),
            ("閩".repeat(PAGE_SIZE), Some(PAGE_SIZE))
        );
        assert_eq!(extract_page(&content, PAGE_SIZE), ("Cymraeg".into(), None));
        assert_eq!(extract_page(&content, usize::MAX), (String::new(), None));
    }
}
