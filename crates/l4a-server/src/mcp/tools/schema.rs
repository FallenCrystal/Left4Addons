use super::{DETAIL, IMAGE, MAX_IMAGE_URL_LEN, PREVIEW_LIMIT, SEARCH};
use crate::mcp::config::EffectiveToolSpec;
use l4a_protocol::{SearchSource, WorkshopFileType};
use rmcp::model::{Tool, ToolAnnotations};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SearchArgs {
    pub query: Option<String>,
    pub tag: Option<String>,
    pub search_target: Option<String>,
    pub file_type: Option<WorkshopFileType>,
    pub language: Option<String>,
    pub sort: Option<String>,
    #[serde(alias = "searchSource")]
    pub source: Option<SearchSource>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DetailArgs {
    pub workshop_id: String,
    #[serde(alias = "searchSource")]
    pub source: Option<SearchSource>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ImageArgs {
    pub workshop_id: Option<String>,
    pub image_index: Option<usize>,
    pub url: Option<String>,
    #[serde(alias = "searchSource")]
    pub source: Option<SearchSource>,
}

pub(super) fn definition(name: &str, spec: &EffectiveToolSpec) -> Option<Tool> {
    let id = json!({"type":"string","pattern":"^[0-9]{1,20}$","description":"Steam Workshop ID"});
    let source_schema = json!({"enum":["steam","catalog"],"description":"Optional search source override: 'steam' queries Steam Workshop live (strict, no catalog fallback) and 'catalog' queries only the local indexed SQLite catalog. Omit to use the server's configured [search].default_source."});
    let (name, description, schema) = match name {
        SEARCH => (
            SEARCH,
            spec.search_description.as_str(),
            json!({
                "type":"object","additionalProperties":false,"properties":{
                    "query":{"type":"string","maxLength":512,"description":"Specific search keywords (English or Chinese), exact #ID, or a Workshop link. Strongly preferred over empty browsing or tag-only filtering."},
                    "tag":{"type":"string","maxLength":128,"description":"Optional exact English Steam Workshop tag (e.g. Campaigns, Weapons, Survivors, Infected, Items, Sounds, Scripts, UI, Models, Textures, Miscellaneous, Co-op, Versus, Survival, Realism, Mutations, or a specific survivor/weapon/infected name). Warning: authors frequently spam or omit tags; prefer query keywords."},
                    "searchTarget":{"enum":["all","title","description"],"description":"Fields to match query against (default: all). Use 'title' to look up a specific mod name without description noise."},
                    "fileType":{"enum":["item","collection"],"description":"Filter by single add-on ('item') or player-curated collection ('collection'). Collections are great for discovering themed mod lists beyond noisy tags."},
                    "language":{"type":"string","maxLength":32,"description":"Optional Steam search language when using the 'steam' search source (e.g. english, schinese, tchinese)."},
                    "sort":{"enum":["relevance","trend","toprated","subscriptions","updated","newest","updated_asc","title"],"description":"Sorting order. Note: empty query with relevance falls back to subscriptions (dominated by 2013-2017 classics and multi-part uploads). 'trend' and 'toprated' require the 'steam' source; 'updated_asc' and 'title' require the 'catalog' source."},
                    "source": source_schema,
                    "page":{"type":"integer","minimum":1,"default":1,"description":"Page number starting at 1. Use deeper pages (page > 2) when browsing beyond all-time classics."},
                    "pageSize":{"type":"integer","minimum":1,"default":10}
                }
            }),
        ),
        DETAIL => (
            DETAIL,
            spec.detail_description.as_str(),
            json!({
                "type":"object","additionalProperties":false,"required":["workshopId"],"properties":{
                    "workshopId": id,
                    "source": source_schema
                }
            }),
        ),
        IMAGE => (
            IMAGE,
            spec.image_description.as_str(),
            json!({
                "type":"object","additionalProperties":false,"properties":{
                    "workshopId":{"type":"string","pattern":"^[0-9]{1,20}$","description":"Steam Workshop ID (provide either url or workshopId)."},
                    "imageIndex":{"type":"integer","minimum":0,"maximum":PREVIEW_LIMIT-1,"default":0,"description":"0-based image index when fetching by workshopId (0 is previewUrl when present, followed by galleryUrls)."},
                    "url":{"type":"string","maxLength":MAX_IMAGE_URL_LEN,"description":"Trusted Steam CDN image URL (for example previewUrl or an entry from galleryUrls returned by catalog_get_item)."},
                    "source": source_schema
                }
            }),
        ),
        _ => return None,
    };
    Some(
        Tool::new(
            name,
            description.to_owned(),
            schema.as_object().unwrap().clone(),
        )
        .with_annotations(ToolAnnotations::new().read_only(true)),
    )
}
