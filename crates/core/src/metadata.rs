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

// ---------------------------------------------------------------------------
// Bulk cover scan (Steam only, no API key)
// ---------------------------------------------------------------------------

/// A Steam portrait cover found for a game title by [`steam_portrait_cover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamCover {
    pub appid: String,
    pub steam_name: String,
    /// Portrait cover URLs to try in order (600x900, then its 2x version).
    pub urls: Vec<String>,
}

/// Words in a Steam store name that mark an add-on rather than the game
/// itself. A hit carrying one is skipped unless the title asked for it.
const NON_GAME_WORDS: [&str; 12] = [
    "soundtrack", "ost", "demo", "benchmark", "dlc", "artbook", "playtest",
    "season pass", "expansion", "bundle", "upgrade", "wallpaper",
];

/// Turn a folder-style title into a store search query: drops bracketed
/// tags (`[FitGirl Repack]`, `(GOG)`), version strings (`v1.0.2`, `1.0.2.1`),
/// and `_`/`.` separators. Returns an empty string when nothing is left.
pub fn clean_title_for_search(title: &str) -> String {
    let no_brackets = regex::Regex::new(r"[\[\(\{][^\]\)\}]*[\]\)\}]")
        .expect("valid regex")
        .replace_all(title, " ");
    let spaced = no_brackets.replace(['_', '.'], " ");
    let no_versions = regex::Regex::new(r"(?i)\b(v\s?\d+(\s\d+)*|\d+(\s\d+){2,}|build\s\d+)\b")
        .expect("valid regex")
        .replace_all(&spaced, " ");
    let no_tags = regex::Regex::new(r"(?i)\b(repack|fitgirl|dodi|gog|steam ?rip|multi\d*|x64|x86|portable)\b")
        .expect("valid regex")
        .replace_all(&no_versions, " ");
    no_tags.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Pick the Steam hit that is this game, strictly: an exact name match, or
/// one name being the other plus a subtitle ("Grand Theft Auto IV" vs
/// "Grand Theft Auto IV: The Complete Edition"). Never falls back to the
/// first hit, since a wrong cover is worse than none. Add-ons are skipped.
pub fn pick_steam_match<'a>(hits: &'a [SearchResult], title: &str) -> Option<&'a SearchResult> {
    let q = normalize(title);
    if q.is_empty() {
        return None;
    }
    let is_addon = |name: &str| {
        NON_GAME_WORDS
            .iter()
            .any(|w| contains_word(name, w) && !contains_word(&q, w))
    };
    let candidates: Vec<(&SearchResult, String)> = hits
        .iter()
        .map(|h| (h, normalize(&h.title)))
        .filter(|(_, n)| !n.is_empty() && !is_addon(n))
        .collect();
    if let Some((h, _)) = candidates.iter().find(|(_, n)| *n == q) {
        return Some(h);
    }
    candidates
        .iter()
        .find(|(h, n)| is_same_game_longer_name(&q, &h.title) || is_same_game_longer_name(n, title))
        .map(|(h, _)| *h)
}

/// Words that may follow a game's name without a separator and still name
/// the same game ("Sleeping Dogs Definitive Edition", "... Game of the Year").
const EDITION_WORDS: [&str; 18] = [
    "edition", "complete", "definitive", "remastered", "remaster", "enhanced", "goty",
    "deluxe", "ultimate", "anniversary", "hd", "directors", "cut", "collection", "game",
    "of", "the", "year",
];

/// Whether `long_raw` names the same game as `short_norm` with something
/// added: a subtitle after a separator ("Grand Theft Auto IV: The Complete
/// Edition") or only edition words. "Europa Universalis IV" is not "Europa".
fn is_same_game_longer_name(short_norm: &str, long_raw: &str) -> bool {
    let long_norm = normalize(long_raw);
    let Some(rest) = long_norm.strip_prefix(&format!("{short_norm} ")) else {
        return false;
    };
    let base = long_raw
        .split([':', '\u{2013}', '\u{2014}'])
        .next()
        .unwrap_or(long_raw);
    let base = base.split(" - ").next().unwrap_or(base);
    normalize(base) == short_norm || rest.split_whitespace().all(|w| EDITION_WORDS.contains(&w))
}

/// The part of a title before its subtitle or alternate name:
/// "Warhammer 40,000: Space Marine - Anniversary Edition" gives
/// "Warhammer 40,000: Space Marine", "RKGK / Rakugaki" gives "RKGK".
fn base_name(title: &str) -> String {
    let cut = [" - ", " / ", " \u{2013} ", " \u{2014} "]
        .iter()
        .filter_map(|sep| title.find(sep))
        .min()
        .unwrap_or(title.len());
    title[..cut].trim().to_string()
}

fn contains_word(haystack: &str, word: &str) -> bool {
    format!(" {haystack} ").contains(&format!(" {word} "))
}

/// Find the Steam store entry that is this game, or `None` when Steam has no
/// confident match. Tries the title as is, then a cleaned-up version of it.
async fn steam_match(steam: &Steam, title: &str) -> Result<Option<SearchResult>> {
    let cleaned = clean_title_for_search(title);
    // Steam's search finds nothing for some long names ("... - Anniversary
    // Edition", "RKGK / Rakugaki"), so the base name is searched too. The
    // hit is always checked against the whole title, never the base alone.
    let mut queries: Vec<String> = Vec::new();
    let base = base_name(&cleaned);
    let before_colon = base.split(':').next().unwrap_or("").trim().to_string();
    for q in [title.trim().to_string(), cleaned.clone(), base, before_colon] {
        if !q.is_empty() && !queries.iter().any(|x| normalize(x) == normalize(&q)) {
            queries.push(q);
        }
    }
    for q in queries {
        let hits = match steam.search(&q).await {
            Ok(hits) => hits,
            // One retry: the store search refuses bursts now and then.
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(3)).await;
                steam.search(&q).await?
            }
        };
        let hit = pick_steam_match(&hits, title).or_else(|| pick_steam_match(&hits, &cleaned));
        if let Some(hit) = hit {
            return Ok(Some(hit.clone()));
        }
    }
    Ok(None)
}

/// Portrait cover URLs for a Steam app, in order: 600x900, then its 2x version.
fn steam_portrait_urls(id: &str) -> Vec<String> {
    vec![
        steam_cover_url(id),
        format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/library_600x900_2x.jpg"),
    ]
}

/// Look a game up on the Steam store (keyless) and return its portrait cover
/// URLs, or `None` when Steam has no confident match.
pub async fn steam_portrait_cover(title: &str) -> Result<Option<SteamCover>> {
    let hit = steam_match(&Steam::new(), title).await?;
    Ok(hit.map(|hit| SteamCover {
        urls: steam_portrait_urls(&hit.external_id),
        steam_name: hit.title,
        appid: hit.external_id,
    }))
}

/// Whether a normalized title names a remaster rather than the original game.
fn is_remaster(name: &str) -> bool {
    ["remaster", "remastered"].iter().any(|w| contains_word(name, w))
}

/// Text plus art candidates for a game, found by [`find_details`].
#[derive(Debug, Clone, Default)]
pub struct GameDetails {
    /// Description, genres, developers, publishers and year. Its own image
    /// URLs are empty: use `covers` and `heroes`, which are ordered fallbacks.
    pub meta: EnrichedMetadata,
    pub covers: Vec<String>,
    pub heroes: Vec<String>,
}

/// Look a game up by title for an unattended scan. Unlike [`enrich`], which
/// takes the first hit when nothing matches, this only accepts confident
/// matches: Steam for text and art, SteamGridDB (exact name) for art Steam
/// lacks. `None` when neither knows the game.
pub async fn find_details(title: &str, sgdb_key: Option<&str>) -> Result<Option<GameDetails>> {
    let steam = Steam::new();
    let mut out = GameDetails::default();
    let mut found = false;
    let mut landscape: Vec<String> = Vec::new();
    let own_name = normalize(&clean_title_for_search(title));
    // True when Steam's entry is the original of a remaster it doesn't sell.
    let mut other_release = false;
    let mut steam_name = String::new();

    if let Some(hit) = steam_match(&steam, title).await? {
        found = true;
        steam_name = normalize(&hit.title);
        other_release = is_remaster(&own_name) && !is_remaster(&steam_name);
        let mut meta = steam.fetch(&hit.external_id).await?;
        out.covers = steam_portrait_urls(&hit.external_id);
        out.heroes = meta.hero_url.take().into_iter().collect();
        meta.cover_url = None;
        if other_release {
            meta.release_year = None;
        }
        out.meta = meta;
        landscape = vec![
            steam_capsule_url(&hit.external_id),
            steam_header_url(&hit.external_id),
        ];
    }

    if let Some(key) = sgdb_key.filter(|k| !k.trim().is_empty()) {
        let sgdb = SteamGridDb::new(key.to_string());
        // Art is a bonus here: a SteamGridDB failure must not lose Steam's text.
        let hits = sgdb
            .search(&clean_title_for_search(title))
            .await
            .unwrap_or_default();
        let named = |name: &str| hits.iter().find(|h| normalize(&h.title) == name);
        if let Some(hit) = named(&own_name).or_else(|| named(&steam_name)) {
            found = true;
            let images = sgdb.images(&hit.external_id).await;
            if other_release {
                out.covers.splice(0..0, images.cover);
                out.heroes.splice(0..0, images.hero);
            } else {
                out.covers.extend(images.cover);
                out.heroes.extend(images.hero);
            }
        }
    }

    // A landscape picture is better than no cover, but only as a last resort.
    out.covers.extend(landscape);
    Ok(found.then_some(out))
}

#[cfg(test)]
mod cover_scan_tests {
    use super::*;

    fn hit(id: &str, name: &str) -> SearchResult {
        SearchResult {
            external_id: id.into(),
            title: name.into(),
            provider: "steam".into(),
            ..Default::default()
        }
    }

    #[test]
    fn exact_match_wins_over_earlier_partial() {
        let hits = [hit("2", "Hollow Knight: Silksong"), hit("1", "Hollow Knight")];
        assert_eq!(pick_steam_match(&hits, "Hollow Knight").unwrap().external_id, "1");
    }

    #[test]
    fn subtitle_edition_matches() {
        let hits = [hit("12210", "Grand Theft Auto IV: The Complete Edition")];
        assert_eq!(pick_steam_match(&hits, "Grand Theft Auto IV").unwrap().external_id, "12210");
    }

    #[test]
    fn remaster_is_told_apart_from_the_original() {
        assert!(is_remaster(&normalize("Alan Wake - Remastered")));
        assert!(!is_remaster(&normalize("Alan Wake")));
    }

    #[test]
    fn case_and_punctuation_ignored() {
        let hits = [hit("1245620", "ELDEN RING")];
        assert!(pick_steam_match(&hits, "Elden Ring").is_some());
    }

    #[test]
    fn soundtrack_and_demo_skipped() {
        let hits = [hit("9", "Hades II Original Soundtrack"), hit("8", "Hades II Demo")];
        assert!(pick_steam_match(&hits, "Hades II").is_none());
    }

    #[test]
    fn addon_word_allowed_when_title_has_it() {
        let hits = [hit("3", "Black Myth: Wukong Benchmark Tool")];
        assert!(pick_steam_match(&hits, "Black Myth Wukong Benchmark Tool").is_some());
    }

    #[test]
    fn unrelated_first_hit_is_not_taken() {
        let hits = [hit("5", "Seven Days to Die")];
        assert!(pick_steam_match(&hits, "Seven Armies").is_none());
    }

    #[test]
    fn extra_words_without_separator_are_another_game() {
        let hits = [hit("236850", "Europa Universalis IV")];
        assert!(pick_steam_match(&hits, "Europa").is_none());
    }

    #[test]
    fn edition_words_without_separator_match() {
        let hits = [hit("307690", "Sleeping Dogs Definitive Edition")];
        assert!(pick_steam_match(&hits, "Sleeping Dogs").is_some());
    }

    #[test]
    fn longer_local_title_with_subtitle_matches_shorter_steam_name() {
        let hits = [hit("1", "Hollow Knight")];
        assert!(pick_steam_match(&hits, "Hollow Knight - Voidheart Edition").is_some());
    }

    #[test]
    fn prefix_must_end_on_a_word() {
        let hits = [hit("6", "Portalis")];
        assert!(pick_steam_match(&hits, "Portal").is_none());
    }

    #[test]
    fn empty_title_matches_nothing() {
        assert!(pick_steam_match(&[hit("1", "Anything")], "  ").is_none());
    }

    #[test]
    fn base_name_cuts_subtitle_and_alternate_name() {
        assert_eq!(
            base_name("Warhammer 40,000: Space Marine - Anniversary Edition"),
            "Warhammer 40,000: Space Marine"
        );
        assert_eq!(base_name("RKGK / Rakugaki"), "RKGK");
        assert_eq!(base_name("Hades II"), "Hades II");
    }

    #[test]
    fn full_title_picked_from_base_name_hits() {
        let hits = [
            hit("2183900", "Warhammer 40,000: Space Marine 2"),
            hit("55150", "Warhammer 40,000: Space Marine - Anniversary Edition"),
        ];
        let title = "Warhammer 40,000: Space Marine - Anniversary Edition";
        assert_eq!(pick_steam_match(&hits, title).unwrap().external_id, "55150");
    }

    #[test]
    fn trademark_signs_ignored() {
        let hits = [hit("1172380", "STAR WARS Jedi: Fallen Order\u{2122}"), hit("447040", "Watch_Dogs\u{ae} 2")];
        assert_eq!(pick_steam_match(&hits, "STAR WARS Jedi: Fallen Order").unwrap().external_id, "1172380");
        assert_eq!(pick_steam_match(&hits, "Watch_Dogs 2").unwrap().external_id, "447040");
    }

    #[test]
    fn clean_title_strips_tags_and_versions() {
        assert_eq!(clean_title_for_search("Hollow_Knight [FitGirl Repack] v1.5.78"), "Hollow Knight");
        assert_eq!(clean_title_for_search("GTA6.Xbox.v1.0.2.1-oficial-build"), "GTA6 Xbox -oficial-build");
        assert_eq!(clean_title_for_search("Elden Ring (GOG)"), "Elden Ring");
        assert_eq!(clean_title_for_search("Hades II"), "Hades II");
    }
}
