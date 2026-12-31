use super::resolve::{ResolvedMeta, TitleContext};
use crate::{compute_path_hash, context, model::ParsedStrmRecord, path, scoring, tokens};
use rx_core::models::ProviderKind;
use serde_json::Value;

pub(super) fn build_record(
    ctx: &TitleContext<'_>,
    meta: &ResolvedMeta,
    repaired_parent_refs: &[&str],
    file_offset: i32,
    provider: ProviderKind,
) -> ParsedStrmRecord {
    let root_dir = compute_root_dir(ctx, meta);
    let raw_folder_name = if meta.id_placeholder_used {
        meta.clean_title.as_str()
    } else if ctx.walk.leaf.is_empty() || (!ctx.is_tv && root_dir.contains("::")) {
        ctx.repaired_stem
    } else {
        ctx.walk.leaf.as_ref()
    };
    let (season_number, episode_number, sub_title) =
        compute_episode_fields(ctx, meta, file_offset);
    let (version_tag, priority_score) = scoring::extract_version_tag_and_score(
        &ctx.validated.alist_path,
        &ctx.validated.file_name,
        &meta.clean_title,
        &ctx.validated.container,
    );
    let left_decoded = path::lossy_url_decode(ctx.validated.left);
    ParsedStrmRecord {
        subtitles: Vec::new(),
        root_dir,
        raw_folder_name: raw_folder_name.to_owned(),
        clean_title: meta.clean_title.clone(),
        en_title: meta.en_title.clone(),
        year: meta.year,
        file_year: ctx.file.year.or(meta.file_year),
        needs_dir_classify: false,
        episodes_unresolved: false,
        is_non_film: ctx.is_extra,
        inferred_media_type: if ctx.is_tv { "tv" } else { "movie" }.into(),
        inferred_category: path::infer_category_from_segments(repaired_parent_refs, ctx.is_tv),
        tmdb_id: meta.resolved_tmdb_id,
        imdb_id: meta.resolved_imdb_id.clone(),
        air_date: ctx.file.date.clone(),
        sub_title,
        is_special: ctx.is_special,
        season_number,
        episode_number,
        path_hash: compute_path_hash(&ctx.validated.alist_path),
        file_name: ctx.validated.file_name.clone(),
        container: ctx.validated.container.clone(),
        alist_path: ctx.validated.alist_path.clone(),
        version_tag,
        priority_score,
        has_noise_prefix: left_decoded.trim_start_matches('/').starts_with("刮削失败/"),
        external_id_conflict: meta.external_id_conflict,
        source_provider: provider,
        provider_meta_json: Value::Object(Default::default()),
    }
}

fn compute_episode_fields(
    ctx: &TitleContext<'_>,
    meta: &ResolvedMeta,
    file_offset: i32,
) -> (i32, i32, Option<String>) {
    let season_number = if ctx.is_special {
        0
    } else if ctx.is_tv {
        ctx.file.season.or(ctx.walk.parent_season).unwrap_or(1)
    } else {
        0
    };
    let episode_number = if ctx.is_tv {
        let offset = if file_offset != 0 {
            file_offset
        } else {
            ctx.walk.folder_offset
        };
        ctx.file
            .episode
            .or_else(|| tokens::loose(ctx.name))
            .unwrap_or(1)
            .saturating_add(offset)
            .max(1)
    } else {
        1
    };
    let sub_title = if ctx.is_special {
        ctx.file
            .special
            .as_deref()
            .map(|s| {
                s.strip_prefix(&meta.clean_title)
                    .map(tokens::trim)
                    .unwrap_or(s)
                    .to_owned()
            })
            .filter(|s| !s.is_empty())
            .or_else(|| ctx.walk.parent_special.clone())
    } else {
        None
    };
    (season_number, episode_number, sub_title)
}

fn compute_root_dir(ctx: &TitleContext<'_>, meta: &ResolvedMeta) -> String {
    if ctx.is_tv && meta.title_conflict {
        context::movie_key(
            ctx.validated.parent.trim_start_matches('/'),
            &meta.clean_title,
            meta.file_year,
        )
    } else if let Some(id_root) = ctx
        .walk
        .id_root
        .filter(|_| !ctx.is_tv || ctx.walk.leaf.is_empty())
    {
        id_root.trim_start_matches('/').to_owned()
    } else if ctx.is_tv && !ctx.walk.leaf.is_empty() && ctx.walk.folder.season.is_some() {
        let above = ctx.walk.root.rsplit_once('/').map_or("", |(above, _)| above);
        let above_leaf = above.rsplit('/').next().unwrap_or("");
        let season_key_year = if !above_leaf.is_empty()
            && tokens::title_key(&tokens::scan(above_leaf).title)
                == tokens::title_key(&meta.clean_title)
        {
            None
        } else {
            meta.folder_year
        };
        context::movie_key(
            above.trim_start_matches('/'),
            &meta.clean_title,
            season_key_year,
        )
    } else if ctx.is_tv || meta.folder_is_work {
        let root = ctx.walk.root.trim_start_matches('/');
        if root.is_empty() || ctx.walk.leaf.is_empty() {
            context::movie_key(root, &meta.clean_title, meta.year)
        } else {
            root.to_owned()
        }
    } else {
        context::movie_key(
            ctx.validated.parent.trim_start_matches('/'),
            &meta.clean_title,
            meta.year,
        )
    }
}
