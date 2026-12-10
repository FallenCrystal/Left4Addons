use crate::CoreError;
use url::Url;

pub fn validate_external_url(url: &str) -> Result<String, CoreError> {
    let invalid = || CoreError::InvalidInput("仅支持 Steam 商店/社区及官方文档链接".into());
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) || url.contains('\\') {
        return Err(invalid());
    }

    if let Some(id) = url.strip_prefix("steam://url/CommunityFilePage/") {
        if id.bytes().all(|b| b.is_ascii_digit()) && id.bytes().any(|b| b != b'0') {
            return Ok(url.to_owned());
        }
        return Err(invalid());
    }

    let parsed = Url::parse(url).map_err(|_| invalid())?;
    let https_clean = url
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("https"))
        && parsed.scheme() == "https"
        && parsed.username().is_empty()
        && parsed.password().is_none();

    if !https_clean {
        return Err(invalid());
    }

    let allowed_steam = matches!(
        parsed.host_str(),
        Some("steamcommunity.com" | "store.steampowered.com")
    );
    let allowed_docs = parsed.host_str() == Some("github.com")
        && (parsed.path() == "/FallenCrystal/Left4Filters"
            || parsed.path().starts_with("/FallenCrystal/Left4Filters/"));

    if allowed_steam || allowed_docs {
        Ok(parsed.into())
    } else {
        Err(invalid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_steam_and_official_filter_docs_links() {
        for url in [
            "https://steamcommunity.com/sharedfiles/filedetails/?id=123",
            "https://store.steampowered.com/app/550/",
            "https://github.com/FallenCrystal/Left4Filters",
            "https://github.com/FallenCrystal/Left4Filters/blob/main/deploy/README.md",
            "steam://url/CommunityFilePage/123",
            "steam://url/CommunityFilePage/000123",
        ] {
            assert_eq!(validate_external_url(url).unwrap(), url);
        }
        for url in [
            "",
            "http://steamcommunity.com/",
            "https://steamcommunity.com.example.com/",
            "https://store.steampowered.com@example.com/",
            "https://example.com@steamcommunity.com/",
            "https:steamcommunity.com/",
            "https://steamcommunity.com\\path",
            "https://steamcommunity.com/\n",
            "http://github.com/FallenCrystal/Left4Filters/blob/main/deploy/README.md",
            "https://github.com/FallenCrystal/Left4FiltersEvil",
            "https://github.com/FallenCrystal/Left4Filters/../OtherRepo",
            "https://github.com/other/repo",
            "file:///tmp/local",
            "steam://run/550",
            "steam://url/CommunityFilePage/",
            "steam://url/CommunityFilePage/00",
            "steam://url/CommunityFilePage/-1",
            "steam://url/CommunityFilePage/１２３",
            "steam://url/CommunityFilePage/123?x=y",
            "steam://url/CommunityFilePage/123/",
            "steam://url/CommunityFilePage/123 ",
            "steam://url/CommunityFilePage/12\t3",
        ] {
            assert!(
                matches!(validate_external_url(url), Err(CoreError::InvalidInput(_))),
                "accepted {url:?}"
            );
        }
    }
}
