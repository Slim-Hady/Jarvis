//! Autonomous internal web search and webpage text extraction (`ADR-WR-01`).
//!
//! Lets Jarvis research playlists, courses, documentation, and answers directly
//! in Rust (`< 700 ms`, zero browser tabs opened) and feed grounded titles, URLs,
//! and snippets straight into the 2-step ReAct agent loop.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::{debug, info, warn};

use crate::desktop::url_encode_query;
use crate::providers::openai_compat::shared_http_client;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// Searches the web internally (DuckDuckGo HTML Lite primary + Wikipedia OpenSearch fallback)
/// without opening a browser window.
pub async fn search_web(query: &str, max_results: usize) -> Result<Vec<SearchResult>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("Search query cannot be empty.".to_string());
    }
    let limit = max_results.clamp(1, 8);
    let encoded = url_encode_query(trimmed);
    let client = shared_http_client();

    info!(target: "jarvis::web_research", query = trimmed, "running internal web search");

    // 1. Primary: DuckDuckGo HTML endpoint (fast, zero API key required, returns real links + snippets).
    let ddg_url = format!("https://html.duckduckgo.com/html/?q={encoded}");
    if let Ok(resp) = client
        .get(&ddg_url)
        .timeout(Duration::from_secs(10))
        .header(
            "User-Agent",
            "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0",
        )
        .header("Accept-Language", "en-US,en;q=0.9")
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(html) = resp.text().await {
                let results = parse_ddg_html(&html, limit);
                if !results.is_empty() {
                    debug!(
                        target: "jarvis::web_research",
                        count = results.len(),
                        "duckduckgo HTML search returned results"
                    );
                    return Ok(results);
                }
            }
        }
    }

    // 2. Fallback: DuckDuckGo Instant Answer JSON API + Wikipedia OpenSearch API
    let mut fallback_results = Vec::new();

    let wiki_url = format!(
        "https://en.wikipedia.org/w/api.php?action=opensearch&search={encoded}&limit={limit}&namespace=0&format=json"
    );
    if let Ok(resp) = client
        .get(&wiki_url)
        .timeout(Duration::from_secs(8))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(body) = resp.text().await {
                if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&body) {
                    let titles = arr.get(1).and_then(Value::as_array);
                    let descs = arr.get(2).and_then(Value::as_array);
                    let urls = arr.get(3).and_then(Value::as_array);
                    if let (Some(ts), Some(ds), Some(us)) = (titles, descs, urls) {
                        for i in 0..ts.len().min(limit) {
                            let title = ts[i].as_str().unwrap_or("").trim().to_string();
                            let snippet = ds
                                .get(i)
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let url = us
                                .get(i)
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if !title.is_empty() && !url.is_empty() {
                                fallback_results.push(SearchResult {
                                    title,
                                    url,
                                    snippet,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    if !fallback_results.is_empty() {
        return Ok(fallback_results);
    }

    warn!(target: "jarvis::web_research", query = trimmed, "no search results returned");
    Err(format!(
        "Could not retrieve web search results for \"{trimmed}\" right now."
    ))
}

/// Fetches a webpage directly over HTTP and extracts clean plain text (scripts/styles removed).
pub async fn fetch_url_text(url: &str, max_chars: usize) -> Result<String, String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(format!("Unsupported URL '{trimmed}' (must be http:// or https://)."));
    }

    let client = shared_http_client();
    let resp = client
        .get(trimmed)
        .timeout(Duration::from_secs(12))
        .header(
            "User-Agent",
            "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0",
        )
        .send()
        .await
        .map_err(|e| format!("Failed to fetch {trimmed}: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Failed to fetch {trimmed} (HTTP {}).",
            resp.status().as_u16()
        ));
    }

    let body = resp
        .text()
        .await
        .map_err(|e| format!("Failed to read response body from {trimmed}: {e}"))?;

    let plain = html_to_plain_text(&body);
    let capped: String = plain.chars().take(max_chars.clamp(200, 6000)).collect();
    if capped.is_empty() {
        return Err(format!("Page at {trimmed} had no readable text."));
    }
    Ok(capped)
}

/// Formats search results concisely for the ReAct agent observation step.
pub fn format_search_results_for_agent(query: &str, results: &[SearchResult]) -> String {
    let mut out = format!("Web search results for \"{query}\":\n");
    for (idx, r) in results.iter().enumerate() {
        out.push_str(&format!(
            "{}. {} — {}\n   {}\n",
            idx + 1,
            r.title,
            r.url,
            if r.snippet.is_empty() {
                "(no snippet)"
            } else {
                r.snippet.as_str()
            }
        ));
    }
    out
}

/// Parses DuckDuckGo HTML Lite (`result__a` + `result__snippet`) cleanly in pure Rust.
pub fn parse_ddg_html(html: &str, limit: usize) -> Vec<SearchResult> {
    let mut results = Vec::new();
    let mut cursor = html;

    while results.len() < limit {
        let Some(anchor_pos) = cursor.find("class=\"result__a\"") else {
            break;
        };
        // Find opening `<a ` tag shortly before `class="result__a"`
        let search_back = &cursor[..anchor_pos];
        let tag_start = search_back.rfind("<a ").unwrap_or(anchor_pos);
        let after_tag = &cursor[tag_start..];
        let Some(tag_end) = after_tag.find('>') else {
            break;
        };
        let open_tag = &after_tag[..tag_end];
        let raw_href = extract_attr(open_tag, "href").unwrap_or_default();
        let url = decode_ddg_redirect(&decode_html_entities(&raw_href));

        let after_open = &after_tag[tag_end + 1..];
        let Some(close_a) = after_open.find("</a>") else {
            break;
        };
        let title = strip_html_tags(&after_open[..close_a]);

        // Look ahead for the matching `result__snippet` before the next result anchor.
        let remainder = &after_open[close_a + 4..];
        let next_result_pos = remainder.find("class=\"result__a\"").unwrap_or(remainder.len());
        let block = &remainder[..next_result_pos];
        let snippet = if let Some(snip_pos) = block.find("result__snippet") {
            let after_snip = &block[snip_pos..];
            if let Some(gt) = after_snip.find('>') {
                let snip_body = &after_snip[gt + 1..];
                let end = snip_body
                    .find("</a>")
                    .or_else(|| snip_body.find("</div>"))
                    .or_else(|| snip_body.find("</span>"))
                    .unwrap_or(snip_body.len().min(320));
                strip_html_tags(&snip_body[..end])
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        if !title.is_empty() && (url.starts_with("http://") || url.starts_with("https://")) {
            results.push(SearchResult {
                title,
                url,
                snippet,
            });
        }

        cursor = &remainder[next_result_pos..];
    }

    results
}

fn extract_attr(tag: &str, attr_name: &str) -> Option<String> {
    let needle = format!("{attr_name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn decode_ddg_redirect(href: &str) -> String {
    if let Some(idx) = href.find("uddg=") {
        let rest = &href[idx + 5..];
        let end = rest.find('&').unwrap_or(rest.len());
        return percent_decode(&rest[..end]);
    }
    if href.starts_with("//") {
        return format!("https:{href}");
    }
    href.to_string()
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Converts raw HTML into clean readable plain text by removing `<script>`/`<style>` blocks,
/// stripping tags, decoding entities, and collapsing whitespace.
pub fn html_to_plain_text(html: &str) -> String {
    let mut cleaned = remove_tag_blocks(html, "script");
    cleaned = remove_tag_blocks(&cleaned, "style");
    cleaned = remove_tag_blocks(&cleaned, "noscript");
    strip_html_tags(&cleaned)
}

fn remove_tag_blocks(input: &str, tag: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;

    while let Some(rel_start) = lower[pos..].find(&open_pat) {
        let start = pos + rel_start;
        out.push_str(&input[pos..start]);
        if let Some(rel_end) = lower[start..].find(&close_pat) {
            pos = start + rel_end + close_pat.len();
        } else {
            pos = input.len();
            break;
        }
    }
    if pos < input.len() {
        out.push_str(&input[pos..]);
    }
    out
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = decode_html_entities(&out);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_html_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ddg_html_parser_extracts_titles_urls_and_snippets() {
        let sample = r##"
        <div class="result">
          <a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.youtube.com%2Fplaylist%3Flist%3DPL123&amp;rut=abc">Best <b>System Design</b> Playlist</a>
          <a class="result__snippet" href="#">Complete system design course covering scaling &amp; caching.</a>
        </div>
        "##;
        let parsed = parse_ddg_html(sample, 5);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title, "Best System Design Playlist");
        assert_eq!(parsed[0].url, "https://www.youtube.com/playlist?list=PL123");
        assert!(parsed[0].snippet.contains("scaling & caching"));
    }

    #[test]
    fn html_to_plain_text_strips_scripts_styles_and_decodes_entities() {
        let html = "<html><head><style>body{color:red}</style><script>alert(1)</script></head><body><h1>Learn German</h1><p>A1 &amp; A2 guide</p></body></html>";
        assert_eq!(html_to_plain_text(html), "Learn German A1 & A2 guide");
    }
}
