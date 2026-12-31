use super::{
    parse::{AncestorWalk, ValidatedLine},
    BARE_EPISODE_NEEDS_CONTEXT, YEARLESS_TITLE_CONFLICT,
};
use crate::{classify, mojibake, path, tokens};

pub(super) struct TitleContext<'a> {
    pub validated: &'a ValidatedLine<'a>,
    pub repaired_stem: &'a str,
    pub name: &'a str,
    pub file: &'a tokens::Tokens,
    pub walk: &'a AncestorWalk<'a>,
    pub is_extra: bool,
    pub is_special: bool,
    pub is_tv: bool,
}

pub(super) struct ResolvedMeta {
    pub clean_title: String,
    pub en_title: Option<String>,
    pub year: Option<i32>,
    pub file_year: Option<i32>,
    pub folder_year: Option<i32>,
    pub folder_is_work: bool,
    pub title_conflict: bool,
    pub resolved_tmdb_id: Option<i32>,
    pub resolved_imdb_id: Option<String>,
    pub external_id_conflict: bool,
    pub id_placeholder_used: bool,
    pub review: Option<&'static str>,
}

struct TitleSelection {
    clean_title: String,
    en_title: Option<String>,
    file_year: Option<i32>,
    folder_year: Option<i32>,
    folder_is_work: bool,
    title_conflict: bool,
    independent_title: bool,
}

struct LeftIndexScan {
    tmdb_id: Option<i32>,
    imdb_id: Option<String>,
    title: Option<String>,
    id_conflict: bool,
    year_conflict: bool,
}

pub(super) fn resolve_title_and_ids(ctx: &TitleContext<'_>) -> Result<ResolvedMeta, &'static str> {
    let mut sel = select_title_and_years(ctx);
    let tmdb_conflict = ctx.file.tmdb_conflict
        || ctx.walk.parent_tmdb_conflict
        || ctx
            .file
            .tmdb
            .zip(ctx.walk.parent_tmdb)
            .is_some_and(|(a, b)| a != b);
    let imdb_conflict = ctx.file.imdb_conflict
        || ctx.walk.parent_imdb_conflict
        || ctx
            .file
            .imdb
            .as_ref()
            .zip(ctx.walk.parent_imdb.as_ref())
            .is_some_and(|(a, b)| a != b);

    let mut review = initial_review(ctx, &sel, tmdb_conflict || imdb_conflict);
    let year = sel.file_year.or(sel.folder_year);
    let right_tmdb = (!tmdb_conflict)
        .then(|| ctx.file.tmdb.or(ctx.walk.parent_tmdb))
        .flatten();
    let right_imdb = (!imdb_conflict)
        .then(|| ctx.file.imdb.as_deref().or(ctx.walk.parent_imdb.as_deref()))
        .flatten();

    if ctx.is_tv && sel.title_conflict {
        sel.clean_title = ctx.file.title.clone();
        sel.en_title = ctx.file.english.clone();
    }

    let left_scan = scan_left_index(
        ctx.validated.left,
        &sel.clean_title,
        sel.en_title.as_deref(),
        year,
        right_tmdb,
        right_imdb,
    );
    let index_conflict = left_scan.id_conflict || left_scan.year_conflict;
    let external_id_conflict = tmdb_conflict || imdb_conflict || left_scan.id_conflict;
    if index_conflict {
        review = Some("索引路径与物理路径的年份或 ID 冲突");
    }
    let resolved_tmdb_id = right_tmdb.or(left_scan.tmdb_id.filter(|_| !index_conflict));
    let resolved_imdb_id = right_imdb
        .map(str::to_owned)
        .or_else(|| left_scan.imdb_id.filter(|_| !index_conflict));

    let mut meta = ResolvedMeta {
        clean_title: sel.clean_title,
        en_title: sel.en_title,
        year,
        file_year: sel.file_year,
        folder_year: sel.folder_year,
        folder_is_work: sel.folder_is_work,
        title_conflict: sel.title_conflict,
        resolved_tmdb_id,
        resolved_imdb_id,
        external_id_conflict,
        id_placeholder_used: false,
        review,
    };
    finalize_empty_title(ctx, &mut meta, left_scan.title)?;
    Ok(meta)
}

fn select_title_and_years(ctx: &TitleContext<'_>) -> TitleSelection {
    let names_match = titles_match(&ctx.walk.folder, ctx.file);
    let file_title_is_pure_year = ctx.file.year.is_none()
        && ctx.repaired_stem.trim() != ctx.file.title
        && ctx.file.title.len() == 4
        && ctx.file.title.bytes().all(|b| b.is_ascii_digit())
        && matches!(ctx.file.title.parse::<i32>(), Ok(1900..=2028))
        && !ctx.walk.folder.title.is_empty()
        && ctx.walk.folder.title != ctx.file.title;
    let file_title_generic = classify::is_generic_non_title(&ctx.file.title)
        || file_title_is_pure_year
        || (!ctx.is_tv
            && !ctx.walk.folder.title.is_empty()
            && ctx.file.year.is_none()
            && ctx.file.tmdb.is_none()
            && ctx.file.imdb.is_none()
            && !ctx.name.bytes().all(|b| b.is_ascii_digit())
            && classify::is_bare_or_tech_filename(ctx.name));
    let folder_is_work = !ctx.walk.folder.title.is_empty()
        && (names_match
            || file_title_generic
            || (ctx.walk.id_root.is_some() && !ctx.walk.leaf.is_empty()));

    let (preferred, alternate) = if ctx.is_tv
        || (folder_is_work && tokens::has_chinese(&ctx.walk.folder.title))
        || file_title_generic
    {
        (&ctx.walk.folder, ctx.file)
    } else {
        (ctx.file, &ctx.walk.folder)
    };
    let selected = if preferred.title.is_empty() {
        alternate
    } else {
        preferred
    };
    let en_title = selected.english.clone().or_else(|| {
        (names_match
            || (folder_is_work && selected.year.is_some() && selected.year == alternate.year))
            .then(|| alternate.english.clone())
            .flatten()
    });
    let folder_year = if ctx.is_tv && ctx.walk.folder.season.is_some_and(|s| s > 1) {
        None
    } else {
        ctx.walk.folder.year
    };
    let file_year = if ctx.is_tv && ctx.file.season.is_some_and(|s| s > 1) {
        None
    } else if file_title_is_pure_year {
        ctx.file.title.parse::<i32>().ok()
    } else {
        ctx.file.year
    };
    let independent_title = !names_match
        && !file_title_generic
        && !classify::is_generic_non_title(&ctx.walk.folder.title)
        && !ctx.is_special
        && ctx.file.date.is_none()
        && !classify::is_bare_or_tech_filename(ctx.name);
    let title_conflict = independent_title
        && (ctx.is_tv
            || ctx.walk.folder.year.is_some()
            || ctx.walk.parent_tmdb.is_some()
            || ctx.walk.parent_imdb.is_some())
        && !tokens::title_key(&ctx.file.title)
            .starts_with(&tokens::title_key(&ctx.walk.folder.title));

    TitleSelection {
        clean_title: selected.title.clone(),
        en_title,
        file_year,
        folder_year,
        folder_is_work,
        title_conflict,
        independent_title,
    }
}

fn titles_match(folder: &tokens::Tokens, file: &tokens::Tokens) -> bool {
    [
        &folder.title,
        folder.english.as_ref().unwrap_or(&folder.title),
    ]
    .iter()
    .any(|left| {
        [&file.title, file.english.as_ref().unwrap_or(&file.title)]
            .iter()
            .any(|right| !left.is_empty() && tokens::title_key(left) == tokens::title_key(right))
    })
}

fn initial_review(
    ctx: &TitleContext<'_>,
    sel: &TitleSelection,
    id_conflict: bool,
) -> Option<&'static str> {
    let ambiguous_movie =
        !ctx.is_tv && sel.file_year.is_none() && ctx.file.tmdb.is_none() && ctx.file.imdb.is_none();
    if id_conflict {
        Some("目录与文件的外部 ID 冲突")
    } else if sel
        .file_year
        .zip(sel.folder_year)
        .is_some_and(|(a, b)| a.abs_diff(b) > 1)
    {
        Some("目录与文件的发行年份冲突")
    } else if sel.title_conflict {
        Some("目录与文件的片名冲突")
    } else if ctx.walk.range_folder && ambiguous_movie {
        Some("合集目录下缺少明确的单集或电影信息")
    } else if sel.independent_title && ambiguous_movie {
        Some(YEARLESS_TITLE_CONFLICT)
    } else if !ctx.is_tv && tokens::bare_episode(ctx.name).is_some() {
        Some(BARE_EPISODE_NEEDS_CONTEXT)
    } else {
        None
    }
}

fn scan_left_index(
    raw_left: &str,
    clean_title: &str,
    en_title: Option<&str>,
    year: Option<i32>,
    right_tmdb: Option<i32>,
    right_imdb: Option<&str>,
) -> LeftIndexScan {
    let left = path::lossy_url_decode(raw_left);
    let mut scan = LeftIndexScan {
        tmdb_id: None,
        imdb_id: None,
        title: None,
        id_conflict: false,
        year_conflict: false,
    };
    let mut seen_tmdb: Option<i32> = None;
    let mut seen_imdb: Option<String> = None;

    for (position, segment) in left.rsplit('/').filter(|s| !s.is_empty()).enumerate() {
        let left_name = if position == 0 {
            segment
                .strip_suffix(".strm")
                .or_else(|| path::video_stem_container(segment).map(|(stem, _)| stem))
                .unwrap_or(segment)
        } else {
            segment
        };
        let repaired_left = mojibake::repair_segment(left_name);
        let token = tokens::scan(&repaired_left);
        scan.id_conflict |= token.tmdb_conflict
            || token.imdb_conflict
            || right_tmdb.zip(token.tmdb).is_some_and(|(a, b)| a != b)
            || right_imdb
                .zip(token.imdb.as_deref())
                .is_some_and(|(a, b)| a != b)
            || seen_tmdb.zip(token.tmdb).is_some_and(|(a, b)| a != b)
            || seen_imdb
                .as_deref()
                .zip(token.imdb.as_deref())
                .is_some_and(|(a, b)| a != b);
        seen_tmdb = seen_tmdb.or(token.tmdb);
        if seen_imdb.is_none() {
            seen_imdb = token.imdb.clone();
        }
        if !token.title.is_empty()
            && !classify::is_collection_or_category_folder(segment)
            && !classify::is_auxiliary_subdir(segment)
            && !classify::is_special_season_dir(segment)
        {
            let names_agree = std::iter::once(clean_title)
                .chain(en_title)
                .filter(|name| !classify::is_generic_non_title(name))
                .any(|name| {
                    std::iter::once(token.title.as_str())
                        .chain(token.english.as_deref())
                        .any(|other| tokens::title_key(name) == tokens::title_key(other))
                });
            if names_agree && (token.tmdb.is_some() || token.imdb.is_some()) {
                scan.year_conflict |= year.zip(token.year).is_some_and(|(a, b)| a.abs_diff(b) > 1);
                if year.is_none() || token.year.is_some() {
                    scan.tmdb_id = scan.tmdb_id.or(token.tmdb);
                    scan.imdb_id = scan.imdb_id.or(token.imdb);
                }
            }
            if position < 4 && scan.title.is_none() && tokens::has_chinese(&token.title) {
                scan.title = Some(token.title);
            }
        }
    }
    scan
}

fn finalize_empty_title(
    ctx: &TitleContext<'_>,
    meta: &mut ResolvedMeta,
    left_title: Option<String>,
) -> Result<(), &'static str> {
    if !meta.clean_title.is_empty() {
        return Ok(());
    }
    if let Some(title) = left_title {
        meta.review.get_or_insert("仅索引路径提供了片名");
        meta.clean_title = title;
        meta.en_title = None;
        return Ok(());
    }
    if !meta.external_id_conflict
        && (meta.resolved_tmdb_id.is_some() || meta.resolved_imdb_id.is_some())
    {
        meta.review.get_or_insert("路径缺少片名，仅包含外部 ID");
        meta.clean_title = if let Some(tid) = meta.resolved_tmdb_id {
            format!("{{tmdb-{tid}}}")
        } else {
            meta.resolved_imdb_id.clone().unwrap_or_default()
        };
        meta.en_title = None;
        meta.id_placeholder_used = true;
        return Ok(());
    }
    if ctx.is_extra
        || ctx.file.episode.is_some()
        || ctx.file.date.is_some()
        || tokens::bare_episode(ctx.name).is_some()
    {
        meta.clean_title = ctx
            .validated
            .parent
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        if meta.clean_title.is_empty() {
            return Err("unrecognized_title");
        }
        return Ok(());
    }
    Err("unrecognized_title")
}
