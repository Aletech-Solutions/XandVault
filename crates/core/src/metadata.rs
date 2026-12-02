//! Game metadata enrichment via Steam, Wikipedia, and SteamGridDB.
//!
//! Ported and streamlined from XandStation's metadata service. Each provider
//! exposes `search` + `fetch_details`; `enrich` combines Wikipedia text with
//! SteamGridDB imagery (falling back to Steam) to produce a single result.

use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

fn http_client() -> Client {
    Client::builder()
        .timeout(HTTP_TIMEOUT)
        .connect_timeout(Duration::from_secs(5))
        .user_agent("XandVault/0.1 (+https://github.com/keyce/xandvault)")
        .build()
        .unwrap_or_else(|_| Client::new())
}

/// A lightweight search hit from any provider. Carries just enough for a
/// picker UI to preview candidates (title, year, a cover thumbnail with
/// fallbacks); full metadata is fetched on demand via [`fetch_by_id`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchResult {
    pub external_id: String,
    pub title: String,
    pub provider: String,
    #[serde(default)]
    pub cover_url: Option<String>,
    /// Extra cover URLs the UI walks through if `cover_url` 404s (Steam in
    /// particular doesn't have a 600x900 portrait for every app).
    #[serde(default)]
    pub cover_url_fallbacks: Vec<String>,
    #[serde(default)]
    pub release_year: Option<i64>,
}

/// Combined metadata + image URLs for a game.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EnrichedMetadata {
    pub title: String,
    pub description: Option<String>,
    pub cover_url: Option<String>,
    pub hero_url: Option<String>,
    pub extra_image_urls: Vec<String>,
    pub genres: Vec<String>,
    pub developers: Vec<String>,
    pub publishers: Vec<String>,
    pub release_year: Option<i64>,
    pub sources: Vec<String>,
}

// ---------------------------------------------------------------------------
// Wikipedia
// ---------------------------------------------------------------------------

pub struct Wikipedia {
    client: Client,
}

#[derive(Default)]
struct WikiText {
    title: String,
    description: Option<String>,
    cover_url: Option<String>,
    hero_url: Option<String>,
    genres: Vec<String>,
    developers: Vec<String>,
    publishers: Vec<String>,
    release_year: Option<i64>,
}

impl Wikipedia {
    pub fn new() -> Self {
        Self {
            client: http_client(),
        }
    }

    pub async fn search(&self, query: &str) -> Result<Vec<SearchResult>> {
        let augmented = format!("{query} video game");
        let url = format!(
            "https://en.wikipedia.org/w/rest.php/v1/search/page?q={}&limit=8",
            urlencoding::encode(&augmented)
        );
        let body: Value = self
            .client
            .get(&url)
            .send()
            .await
            .context("Wikipedia search failed")?
            .json()
            .await
            .context("Wikipedia search parse failed")?;

        let results = body["pages"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| {
                        let title = p["title"].as_str()?.to_string();
                        let id = p["key"]
                            .as_str()
                            .or_else(|| p["title"].as_str())?
                            .to_string();
                        Some(SearchResult {
                            external_id: id,
                            title,
                            provider: "wikipedia".to_string(),
                            ..Default::default()
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(results)
    }

    async fn fetch(&self, page_key: &str) -> Result<WikiText> {
        let url = format!(
            "https://en.wikipedia.org/api/rest_v1/page/summary/{}",
            urlencoding::encode(page_key)
        );
        let body: Value = self
            .client
            .get(&url)
            .send()
            .await
            .context("Wikipedia summary failed")?
            .json()
            .await
            .context("Wikipedia summary parse failed")?;

        let mut out = WikiText {
            title: body["title"].as_str().unwrap_or(page_key).to_string(),
            description: body["extract"].as_str().map(String::from),
            cover_url: body["thumbnail"]["source"].as_str().map(String::from),
            hero_url: body["originalimage"]["source"].as_str().map(String::from),
            ..Default::default()
        };

        if let Ok(info) = self.fetch_infobox(page_key).await {
            out.genres = info.genres;
            out.developers = info.developers;
            out.publishers = info.publishers;
            out.release_year = info.release_year;
        }
        Ok(out)
    }

    async fn fetch_infobox(&self, page_key: &str) -> Result<WikiInfobox> {
        let url = format!(
            "https://en.wikipedia.org/w/api.php?action=parse&page={}&prop=wikitext&format=json&redirects=1",
            urlencoding::encode(page_key)
        );
        let json: Value = self
            .client
            .get(&url)
            .send()
            .await
            .context("Wikipedia parse failed")?
            .json()
            .await
            .context("Wikipedia parse json failed")?;
        let wikitext = json["parse"]["wikitext"]["*"].as_str().unwrap_or("");
        Ok(parse_wiki_infobox(wikitext))
    }
}

impl Default for Wikipedia {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Default)]
struct WikiInfobox {
    developers: Vec<String>,
    publishers: Vec<String>,
    genres: Vec<String>,
    release_year: Option<i64>,
}

fn parse_wiki_infobox(wikitext: &str) -> WikiInfobox {
    let mut info = WikiInfobox::default();
    let lower = wikitext.to_lowercase();
    let start = match lower.find("{{infobox video game") {
        Some(s) => s,
        None => return info,
    };

    let bytes = wikitext.as_bytes();
    let mut depth = 0i32;
    let mut end = start;
    let mut i = start;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'}' && bytes[i + 1] == b'}' {
            depth -= 1;
            if depth == 0 {
                end = i + 2;
                break;
            }
            i += 2;
        } else {
            i += 1;
        }
    }

    let block = &wikitext[start..end];
    info.developers = extract_infobox_list(block, "developer");
    info.publishers = extract_infobox_list(block, "publisher");
    info.genres = extract_infobox_list(block, "genre");
    info.release_year = extract_infobox_year(block);
    info
}

fn extract_infobox_list(block: &str, field: &str) -> Vec<String> {
    let pattern = format!("| {}", field);
    let lower = block.to_lowercase();
    let field_start = match lower.find(&pattern) {
        Some(s) => s,
        None => return Vec::new(),
    };
    let after_eq = match block[field_start..].find('=') {
        Some(s) => s,
        None => return Vec::new(),
    };
    let value_start = field_start + after_eq + 1;
    let next_pipe = block[value_start..]
        .find("\n|")
        .unwrap_or(block.len() - value_start);
    strip_wiki_markup_list(&block[value_start..value_start + next_pipe])
}

fn extract_infobox_year(block: &str) -> Option<i64> {
    let lower = block.to_lowercase();
    let field_start = lower.find("| release")?;
    let after_eq = block[field_start..].find('=')?;
    let value_start = field_start + after_eq + 1;
    let next_pipe = block[value_start..]
        .find("\n|")
        .unwrap_or(block.len() - value_start);
    let raw = &block[value_start..value_start + next_pipe];
    let re = regex::Regex::new(r"((?:19|20)\d{2})").ok()?;
    re.captures(raw)?.get(1)?.as_str().parse::<i64>().ok()
}

fn strip_wiki_markup_list(raw: &str) -> Vec<String> {
    let link_re = regex::Regex::new(r"\[\[(?:[^|\]]*\|)?([^\]]+)\]\]").unwrap();
    let tag_re = regex::Regex::new(r"<[^>]+>").unwrap();
    let template_re = regex::Regex::new(r"\{\{[^}]*\}\}").unwrap();
    let cleaned = link_re.replace_all(raw, "$1");
    let cleaned = tag_re.replace_all(&cleaned, "");
    let cleaned = template_re.replace_all(&cleaned, "");
    cleaned
        .split(&[',', '\n', '*', '·'][..])
        .map(|s| {
            s.trim()
                .trim_matches(&['[', ']', '{', '}', '|', '*'][..])
                .trim()
                .to_string()
        })
        .filter(|s| s.len() > 1)
        .collect()
}

// ---------------------------------------------------------------------------
// SteamGridDB
// ---------------------------------------------------------------------------

pub struct SteamGridDb {
    client: Client,
    api_key: String,
}

struct SgdbImages {
    cover: Option<String>,
    hero: Option<String>,
    extras: Vec<String>,
}

impl SteamGridDb {
    const BASE: &'static str = "https://www.steamgriddb.com/api/v2";

    pub fn new(api_key: String) -> Self {
        Self {
            client: http_client(),
            api_key,
        }
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.api_key)
    }

    pub async fn search(&self, query: &str) -> Result<Vec<SearchResult>> {
        let url = format!(
            "{}/search/autocomplete/{}",
            Self::BASE,
            urlencoding::encode(query)
        );
        let body: Value = self
            .client
            .get(&url)
            .header("Authorization", self.auth())
            .send()
            .await
            .context("SteamGridDB search failed")?
            .json()
            .await
            .context("SteamGridDB search parse failed")?;
        let results = body["data"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|it| {
                        let id = it["id"].as_i64()?.to_string();
                        let name = it["name"].as_str()?.to_string();
                        Some(SearchResult {
                            external_id: id,
                            title: name,
                            provider: "steamgriddb".to_string(),
                            ..Default::default()
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(results)
    }

    async fn asset_urls(&self, path: &str) -> Vec<String> {
        let url = format!("{}/{}", Self::BASE, path);
        let resp = match self
            .client
            .get(&url)
            .header("Authorization", self.auth())
            .send()
            .await
        {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };
        let body: Value = match resp.json().await {
            Ok(b) => b,
            Err(_) => return Vec::new(),
        };
        body["data"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|it| it["url"].as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn images(&self, game_id: &str) -> SgdbImages {
        let grids = self
            .asset_urls(&format!(
                "grids/game/{game_id}?dimensions=600x900&types=static&nsfw=false&humor=false&limit=10"
            ))
            .await;
        let heroes = self
            .asset_urls(&format!(
                "heroes/game/{game_id}?types=static&nsfw=false&humor=false&limit=10"
            ))
            .await;
        let logos = self
            .asset_urls(&format!(
                "logos/game/{game_id}?types=static&nsfw=false&humor=false&limit=6"
            ))
            .await;

        let cover = grids.first().cloned();
        let hero = heroes.first().cloned();
        let extras: Vec<String> = heroes
            .into_iter()
            .skip(1)
            .take(6)
            .chain(logos.into_iter().take(4))
            .collect();
        SgdbImages {
            cover,
            hero,
            extras,
        }
    }
}

// ---------------------------------------------------------------------------
// Steam
// ---------------------------------------------------------------------------

pub struct Steam {
    client: Client,
}

impl Steam {
    pub fn new() -> Self {
        Self {
            client: http_client(),
        }
    }

    pub async fn search(&self, query: &str) -> Result<Vec<SearchResult>> {
        let url = format!(
            "https://store.steampowered.com/api/storesearch/?term={}&l=english&cc=US",
            urlencoding::encode(query.trim())
        );
        let body: Value = self
            .client
            .get(&url)
            .send()
            .await
            .context("Steam search failed")?
            .json()
            .await
            .context("Steam search parse failed")?;
        let results = body["items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|it| {
                        let id = it["id"].as_i64()?.to_string();
                        let name = it["name"].as_str()?.to_string();
                        Some(SearchResult {
                            cover_url: Some(steam_cover_url(&id)),
                            cover_url_fallbacks: vec![
                                steam_capsule_url(&id),
                                steam_header_url(&id),
                            ],
                            release_year: None,
                            external_id: id,
                            title: name,
                            provider: "steam".to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(results)
    }

    async fn fetch(&self, appid: &str) -> Result<EnrichedMetadata> {
        let url = format!(
            "https://store.steampowered.com/api/appdetails?appids={appid}&l=english&cc=US"
        );
        let body: Value = self
            .client
            .get(&url)
            .send()
            .await
            .context("Steam appdetails failed")?
            .json()
            .await
            .context("Steam appdetails parse failed")?;
        let data = &body[appid]["data"];
        let title = data["name"].as_str().unwrap_or("").to_string();
        let description = data["short_description"].as_str().map(String::from);
        let cover_url = Some(steam_cover_url(appid));
        let hero_url = data["background_raw"]
            .as_str()
            .map(String::from)
            .or_else(|| Some(steam_hero_url(appid)));
        let extra_image_urls = data["screenshots"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|s| s["path_full"].as_str().map(String::from))
                    .take(8)
                    .collect()
            })
            .unwrap_or_default();
        let genres = data["genres"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|g| g["description"].as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let developers = json_str_array(&data["developers"]);
        let publishers = json_str_array(&data["publishers"]);
        let release_year = data["release_date"]["date"]
            .as_str()
            .and_then(parse_year_from_text);

        Ok(EnrichedMetadata {
            title,
            description,
            cover_url,
            hero_url,
            extra_image_urls,
            genres,
            developers,
            publishers,
            release_year,
            sources: vec!["steam".to_string()],
        })
    }
}

impl Default for Steam {
    fn default() -> Self {
        Self::new()
    }
}

fn steam_cover_url(appid: &str) -> String {
    format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/library_600x900.jpg")
}

fn steam_capsule_url(appid: &str) -> String {
    format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/capsule_616x353.jpg")
}

fn steam_header_url(appid: &str) -> String {
    format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/header.jpg")
}

fn steam_hero_url(appid: &str) -> String {
    format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/library_hero.jpg")
}

fn json_str_array(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn parse_year_from_text(s: &str) -> Option<i64> {
    let re = regex::Regex::new(r"((?:19|20)\d{2})").ok()?;
    re.captures(s)?.get(1)?.as_str().parse::<i64>().ok()
}

// ---------------------------------------------------------------------------
// Combined enrichment
// ---------------------------------------------------------------------------

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn pick_best<'a>(results: &'a [SearchResult], title: &str) -> Option<&'a SearchResult> {
    if results.is_empty() {
        return None;
    }
    let q = normalize(title);
    for r in results {
        if normalize(&r.title) == q {
            return Some(r);
        }
    }
    for r in results {
        let rn = normalize(&r.title);
        if rn.contains(&q) || q.contains(&rn) {
            return Some(r);
        }
    }
    results.first()
}

/// Enrich a game by title. Strategy: Wikipedia for text + SteamGridDB for
/// images, falling back to Steam for both when either half is unavailable.
///
/// `sgdb_key` is optional; without it, SteamGridDB imagery is skipped.
pub async fn enrich(title: &str, sgdb_key: Option<&str>) -> Result<EnrichedMetadata> {
    let wiki = Wikipedia::new();
    let mut wiki_text: Option<WikiText> = None;
    if let Ok(hits) = wiki.search(title).await {
        if let Some(best) = pick_best(&hits, title) {
            if let Ok(t) = wiki.fetch(&best.external_id).await {
                wiki_text = Some(t);
            }
        }
    }

    let mut sgdb_images: Option<SgdbImages> = None;
    if let Some(key) = sgdb_key {
        let sgdb = SteamGridDb::new(key.to_string());
        if let Ok(hits) = sgdb.search(title).await {
            if let Some(best) = pick_best(&hits, title) {
                sgdb_images = Some(sgdb.images(&best.external_id).await);
            }
        }
    }

    if wiki_text.is_none() && sgdb_images.is_none() {
        // Fall back entirely to Steam.
        let steam = Steam::new();
        if let Ok(hits) = steam.search(title).await {
            if let Some(best) = pick_best(&hits, title) {
                if let Ok(meta) = steam.fetch(&best.external_id).await {
                    return Ok(meta);
                }
            }
        }
        return Ok(EnrichedMetadata {
            title: title.to_string(),
            ..Default::default()
        });
    }

    let wt = wiki_text.unwrap_or_default();
    let si = sgdb_images;

    let mut sources = Vec::new();
    if !wt.title.is_empty() {
        sources.push("wikipedia".to_string());
    }
    let (cover_url, hero_url, extra_image_urls) = match si {
        Some(imgs) => {
            sources.push("steamgriddb".to_string());
            (
                imgs.cover.or(wt.cover_url),
                imgs.hero.or(wt.hero_url),
                imgs.extras,
            )
        }
        None => (wt.cover_url, wt.hero_url, Vec::new()),
    };

    let final_title = if wt.title.is_empty() {
        title.to_string()
    } else {
        wt.title
    };

    Ok(EnrichedMetadata {
        title: final_title,
        description: wt.description,
        cover_url,
        hero_url,
        extra_image_urls,
        genres: wt.genres,
        developers: wt.developers,
        publishers: wt.publishers,
        release_year: wt.release_year,
        sources,
    })
}

/// Search a single provider by title and return candidate hits for a picker
/// UI. `steamgriddb` requires `sgdb_key`; `steam` and `wikipedia` do not.
pub async fn search_provider(
    provider: &str,
    query: &str,
    sgdb_key: Option<&str>,
) -> Result<Vec<SearchResult>> {
    match provider {
        "steam" => Steam::new().search(query).await,
        "wikipedia" => Wikipedia::new().search(query).await,
        "steamgriddb" => {
            let key = sgdb_key
                .filter(|k| !k.trim().is_empty())
                .context("SteamGridDB API key not configured")?;
            SteamGridDb::new(key.to_string()).search(query).await
        }
        other => anyhow::bail!("unknown metadata provider: {other}"),
    }
}

/// Fetch full metadata for a specific candidate previously returned by
/// [`search_provider`]. Mirrors the per-result "apply" model: the caller picks
/// one hit, we resolve its complete metadata + image URLs.
pub async fn fetch_by_id(
    provider: &str,
    external_id: &str,
    sgdb_key: Option<&str>,
) -> Result<EnrichedMetadata> {
    match provider {
        "steam" => Steam::new().fetch(external_id).await,
        "wikipedia" => {
            let wt = Wikipedia::new().fetch(external_id).await?;
            Ok(EnrichedMetadata {
                title: wt.title,
                description: wt.description,
                cover_url: wt.cover_url,
                hero_url: wt.hero_url,
                extra_image_urls: Vec::new(),
                genres: wt.genres,
                developers: wt.developers,
                publishers: wt.publishers,
                release_year: wt.release_year,
                sources: vec!["wikipedia".to_string()],
            })
        }
        "steamgriddb" => {
            let key = sgdb_key
                .filter(|k| !k.trim().is_empty())
                .context("SteamGridDB API key not configured")?;
            let imgs = SteamGridDb::new(key.to_string()).images(external_id).await;
            Ok(EnrichedMetadata {
                cover_url: imgs.cover,
                hero_url: imgs.hero,
                extra_image_urls: imgs.extras,
                sources: vec!["steamgriddb".to_string()],
                ..Default::default()
            })
        }
        other => anyhow::bail!("unknown metadata provider: {other}"),
    }
}
