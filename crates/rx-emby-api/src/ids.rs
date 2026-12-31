//! Emby 条目 ID 解析。

/// 解析 `work_{wid}` / 兼容旧 `media_{wid}` / 纯数字 ID
pub(crate) fn parse_work_id(raw: &str) -> Option<i64> {
    raw.strip_prefix("work_")
        .or_else(|| raw.strip_prefix("media_"))
        .unwrap_or(raw)
        .parse::<i64>()
        .ok()
}

/// 解析 `season_{wid}_{snum}`（允许季号 0 = 特别篇）
pub(crate) fn parse_season_id(raw: &str) -> Option<(i64, i32)> {
    let rest = raw.strip_prefix("season_")?;
    let (wid, snum) = rest.rsplit_once('_')?;
    let wid = parse_work_id(wid)?;
    let snum = snum.parse::<i32>().ok()?;
    (snum >= 0).then_some((wid, snum))
}

/// 解析 `ep_{wid}_{snum}_{epnum}`（允许集号 0 = 特殊集，季号 0 = 特别篇）
pub(crate) fn parse_episode_id(raw: &str) -> Option<(i64, i32, i32)> {
    let rest = raw.strip_prefix("ep_")?;
    let (head, epnum) = rest.rsplit_once('_')?;
    let (wid, snum) = parse_season_id(&format!("season_{head}"))?;
    let epnum = epnum.parse::<i32>().ok()?;
    (epnum >= 0).then_some((wid, snum, epnum))
}
