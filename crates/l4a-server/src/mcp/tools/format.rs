use crate::mcp::image;
use l4a_protocol::WorkshopItemRecord;
use serde_json::{json, Value};

pub(super) fn shorten(value: &str, limit: usize) -> &str {
    &value[..value
        .char_indices()
        .nth(limit)
        .map_or(value.len(), |(end, _)| end)]
}

fn is_steam_bbcode_tag(tag_body: &str) -> bool {
    let trimmed = tag_body.trim();
    let name = trimmed.strip_prefix('/').unwrap_or(trimmed);
    let name = name.split('=').next().unwrap_or(name);
    matches!(
        name.to_ascii_lowercase().as_str(),
        "b" | "i"
            | "u"
            | "s"
            | "strike"
            | "h1"
            | "h2"
            | "h3"
            | "url"
            | "img"
            | "list"
            | "olist"
            | "*"
            | "quote"
            | "code"
            | "spoiler"
            | "noparse"
            | "table"
            | "tr"
            | "th"
            | "td"
            | "hr"
            | "previewyoutube"
    )
}

fn description_snippet(raw: Option<&str>, limit: usize) -> Option<String> {
    if limit == 0 {
        return None;
    }
    let raw = raw?;
    let mut collapsed = String::with_capacity(limit.saturating_mul(2).min(raw.len()));
    let mut count = 0usize;
    let mut truncated = false;
    let mut pending_space = false;

    let push_slice = |slice: &str,
                      collapsed: &mut String,
                      count: &mut usize,
                      pending_space: &mut bool,
                      truncated: &mut bool|
     -> bool {
        for ch in slice.chars() {
            if ch.is_whitespace() || ch.is_control() {
                if *count > 0 {
                    *pending_space = true;
                }
            } else {
                let needed = usize::from(*pending_space) + 1;
                if *count + needed > limit {
                    *truncated = true;
                    return true;
                }
                if *pending_space {
                    collapsed.push(' ');
                    *count += 1;
                    *pending_space = false;
                }
                collapsed.push(ch);
                *count += 1;
            }
        }
        false
    };

    let mut rest = raw;
    while !rest.is_empty() {
        let Some(open) = rest.find('[') else {
            push_slice(
                rest,
                &mut collapsed,
                &mut count,
                &mut pending_space,
                &mut truncated,
            );
            break;
        };
        if push_slice(
            &rest[..open],
            &mut collapsed,
            &mut count,
            &mut pending_space,
            &mut truncated,
        ) {
            break;
        }
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open
            .as_bytes()
            .iter()
            .take(161)
            .position(|&b| b == b']')
        {
            let inside = &after_open[..close];
            if is_steam_bbcode_tag(inside) {
                if count > 0 {
                    pending_space = true;
                }
                rest = &after_open[close + 1..];
                continue;
            }
        }
        if push_slice(
            "[",
            &mut collapsed,
            &mut count,
            &mut pending_space,
            &mut truncated,
        ) {
            break;
        }
        rest = after_open;
    }

    if collapsed.is_empty() {
        return None;
    }
    if truncated {
        collapsed.push('…');
    }
    Some(collapsed)
}

pub(super) fn summary(item: &WorkshopItemRecord, include_snippet: bool) -> Value {
    let mut obj = json!({
        "workshopId": item.workshop_id,
        "title": shorten(&item.title, 256),
        "fileType": item.file_type,
        "workshopUrl": format!("https://steamcommunity.com/sharedfiles/filedetails/?id={}", item.workshop_id),
        "tags": item.tags.iter().take(20).map(|tag| shorten(tag, 128)).collect::<Vec<_>>(),
        "timeUpdated": item.time_updated,
        "subscriptions": item.subscriptions
    });
    if let Some(created) = item.time_created {
        obj["timeCreated"] = json!(created);
    }
    if let Some(size) = item.file_size {
        obj["fileSize"] = json!(size);
    }
    if let Some(favorites) = item.favorites {
        obj["favorites"] = json!(favorites);
    }
    if include_snippet {
        if let Some(snippet) = description_snippet(item.description.as_deref(), 220) {
            obj["descriptionSnippet"] = json!(snippet);
        }
    }
    if !item.dependencies.is_empty() {
        obj["dependencyCount"] = json!(item.dependencies.len());
    }
    if !item.collection_children.is_empty() {
        obj["collectionChildCount"] = json!(item.collection_children.len());
    }
    obj
}

pub(super) fn item_image_urls(
    item: &WorkshopItemRecord,
    gallery_limit: usize,
    allow_loopback: bool,
) -> (Option<String>, Vec<String>) {
    let (preview, gallery) = image::split_item_image_urls(item, gallery_limit, allow_loopback);
    (
        preview.map(String::from),
        gallery.into_iter().map(String::from).collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::super::GALLERY_LIMIT;
    use super::*;

    #[test]
    fn description_snippet_strips_steam_bbcode_and_preserves_plain_brackets() {
        let raw = "[h1][2025] Urban Remake[/h1]\n[b]5-map campaign[/b] with [url=https://example.com]custom finale[/url] and [CN] subtitle.";
        let snippet = description_snippet(Some(raw), 200).unwrap();
        assert_eq!(
            snippet,
            "[2025] Urban Remake 5-map campaign with custom finale and [CN] subtitle."
        );
        let short = description_snippet(Some(raw), 19).unwrap();
        assert_eq!(short, "[2025] Urban Remake…");
        assert_eq!(description_snippet(Some("   [b][/b]\n\t"), 200), None);
        // Exact limit followed by closing BBCode tag must not emit a false ellipsis.
        assert_eq!(
            description_snippet(Some("[b]hello[/b]  "), 5).as_deref(),
            Some("hello")
        );
        // Multi-byte UTF-8 and pathological brackets stay bounded and exact.
        assert_eq!(
            description_snippet(Some("[h1]求生之路二[/h1] 战役"), 5).as_deref(),
            Some("求生之路二…")
        );
        let pathological = "[".repeat(10_000);
        assert_eq!(
            description_snippet(Some(&pathological), 10).as_deref(),
            Some("[[[[[[[[[[…")
        );
    }

    #[test]
    fn item_image_urls_filters_untrusted_hosts_upgrades_https_and_deduplicates_gallery() {
        let item: WorkshopItemRecord = serde_json::from_value(json!({
            "workshopId": "5123457",
            "title": "Gallery fixture",
            "status": "active",
            "source": "steam_kit",
            "previewUrl": "http://images.steamusercontent.com/ugc/100/COVER/",
            "previews": [
                {"url": "https://images.steamusercontent.com/ugc/100/COVER/", "previewType": 0},
                {"url": "http://images.steamusercontent.com/ugc/101/SHOT1/", "previewType": 0},
                {"url": "https://images.steamusercontent.com/ugc/101/SHOT1/", "previewType": 0},
                {"url": "https://images.steamusercontent.com/ugc/102/VIDEO_THUMB/", "youtubeVideoId": "abc", "previewType": 1},
                {"url": "https://evil.example/ssrf.png", "previewType": 0},
                {"url": "https://steamuserimages-a.akamaihd.net/ugc/103/SHOT2.jpg", "previewType": 0}
            ],
            "fetchedAt": "2026-01-01T00:00:00Z"
        }))
        .unwrap();

        let (preview, gallery) = item_image_urls(&item, GALLERY_LIMIT, false);
        assert_eq!(
            preview.as_deref(),
            Some("https://images.steamusercontent.com/ugc/100/COVER/")
        );
        assert_eq!(
            gallery,
            vec![
                "https://images.steamusercontent.com/ugc/101/SHOT1/",
                "https://steamuserimages-a.akamaihd.net/ugc/103/SHOT2.jpg",
            ]
        );

        let untrusted_cover: WorkshopItemRecord = serde_json::from_value(json!({
            "workshopId": "5123458",
            "title": "Untrusted cover",
            "status": "active",
            "source": "steam_kit",
            "previewUrl": "https://invalid.example/private.png",
            "fetchedAt": "2026-01-01T00:00:00Z"
        }))
        .unwrap();
        let (preview, gallery) = item_image_urls(&untrusted_cover, GALLERY_LIMIT, false);
        assert_eq!(preview, None);
        assert!(gallery.is_empty());
    }
}
