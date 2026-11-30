use super::resolver::{ExternalDetail, ExternalSearchCandidate};
use crate::state::AppState;
use anyhow::Result;
use serde_json::{json, Value};

const API: &str = "https://api.bgm.tv/v0";
const USER_AGENT: &str = concat!(
    "rx-emby/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/Clowrain/rx-emby)"
);

pub async fn search_bangumi_candidates(
    state: &AppState,
    query: &str,
) -> Result<Vec<ExternalSearchCandidate>> {
    let response: Value = state
        .tmdb_client
        .load()
        .post(format!("{API}/search/subjects?limit=20"))
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .json(&json!({"keyword":query, "filter":{"type":[2]}}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(response["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(candidate)
        .collect())
}

pub(super) async fn fetch_detail(state: &AppState, id: i64) -> Result<ExternalDetail> {
    let row: Value = state
        .tmdb_client
        .load()
        .get(format!("{API}/subjects/{id}"))
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let candidate = candidate(&row).ok_or_else(|| anyhow::anyhow!("Bangumi 条目无效"))?;
    let aliases = row["infobox"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| matches!(v["key"].as_str(), Some("别名" | "英文名")))
        .flat_map(|v| {
            let value = &v["value"];
            value.as_str().into_iter().chain(
                value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry["v"].as_str()),
            )
        })
        .map(str::to_owned)
        .collect();
    Ok(ExternalDetail {
        candidate,
        aliases,
        imdb_id: None,
        countries: Vec::new(),
        genres: vec!["动画".into()],
    })
}

fn candidate(row: &Value) -> Option<ExternalSearchCandidate> {
    if row["type"].as_i64()? != 2 {
        return None;
    }
    let name = row["name"].as_str()?;
    Some(ExternalSearchCandidate {
        source: "bangumi".into(),
        external_id: format!("bgm:{}", row["id"].as_i64()?),
        tmdb_id: None,
        title: row["name_cn"]
            .as_str()
            .filter(|v| !v.is_empty())
            .unwrap_or(name)
            .into(),
        original_title: Some(name.into()),
        year: row["date"].as_str().and_then(|d| d.get(..4)?.parse().ok()),
        media_type: if row["platform"].as_str() == Some("剧场版") {
            "movie"
        } else {
            "tv"
        }
        .into(),
        overview: row["summary"].as_str().map(str::to_owned),
        poster_path: row["images"]["large"].as_str().map(str::to_owned),
        rating: row["rating"]["score"].as_f64().map(|v| v as f32),
    })
}
