use super::{
    build::build_record,
    resolve::{resolve_title_and_ids, TitleContext},
    Recognizer,
};
use crate::{classify, context, model::ParsedStrmRecord, mojibake, path, tokens, words};
use rx_core::models::ProviderKind;
use std::borrow::Cow;

pub(super) struct ValidatedLine<'a> {
    pub left: &'a str,
    pub alist_path: String,
    pub parent: String,
    pub file_name: String,
    pub stem: String,
    pub container: String,
}

pub(super) struct AncestorWalk<'a> {
    pub root: &'a str,
    pub leaf: Cow<'a, str>,
    pub folder: tokens::Tokens,
    pub parent_season: Option<i32>,
    pub parent_special: Option<String>,
    pub parent_explicit_special: bool,
    pub parent_tmdb: Option<i32>,
    pub parent_imdb: Option<String>,
    pub parent_tmdb_conflict: bool,
    pub parent_imdb_conflict: bool,
    pub folder_offset: i32,
    pub id_root: Option<&'a str>,
    pub range_folder: bool,
}

pub(super) fn parse_line_with_review(
    rec: &Recognizer,
    line: &str,
    provider: ProviderKind,
    hits: &mut Vec<String>,
) -> Result<(ParsedStrmRecord, Option<&'static str>), &'static str> {
    let validated = validate_line(rec, line)?;
    let repaired_stem = mojibake::repair_segment(&validated.stem);
    let (name, file_offset) = words::apply(&rec.words, &repaired_stem, hits);
    let file = tokens::scan_file(&name);
    let walk = walk_ancestors(rec, &validated.parent, &file, hits);

    let repaired_parent_segs: Vec<_> = validated
        .parent
        .split('/')
        .filter(|s| !s.is_empty())
        .map(mojibake::repair_segment)
        .collect();
    let repaired_parent_refs: Vec<&str> = repaired_parent_segs.iter().map(Cow::as_ref).collect();
    let is_extra = repaired_parent_refs.iter().any(|s| context::is_extra_dir(s));
    let is_special = compute_is_special(&walk, &file, &name, is_extra);
    if is_special && rec.filter_specials {
        return Err("special_mode");
    }

    let effective_ep =
        if file.part_only_episode && walk.parent_season.is_none() && !walk.folder.series_hint {
            None
        } else {
            file.episode
        };
    let is_tv = is_special
        || effective_ep.is_some()
        || file.season.is_some()
        || walk.parent_season.is_some()
        || file.date.is_some()
        || walk.folder.series_hint
        || file.series_hint;

    let ctx = TitleContext {
        validated: &validated,
        repaired_stem: &repaired_stem,
        name: &name,
        file: &file,
        walk: &walk,
        is_extra,
        is_special,
        is_tv,
    };
    let resolved = resolve_title_and_ids(&ctx)?;
    let record = build_record(&ctx, &resolved, &repaired_parent_refs, file_offset, provider);
    Ok((record, resolved.review))
}

fn validate_line<'a>(rec: &Recognizer, line: &'a str) -> Result<ValidatedLine<'a>, &'static str> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Err("empty_or_comment");
    }
    let (index, right) = line
        .split_once('#')
        .map_or(("", line), |(l, r)| (l.trim(), r.trim()));
    let left = if rec.ignore_left { "" } else { index };
    let right_no_query = right.split('?').next().unwrap_or(right).trim();
    if right_no_query.ends_with('/') {
        return Err("invalid_path");
    }
    if !line.contains('#')
        && !right_no_query.starts_with('/')
        && !right_no_query.contains("://")
        && !right_no_query
            .rsplit_once('.')
            .is_some_and(|(_, ext)| !ext.is_empty() && ext.len() <= 5)
    {
        return Err("invalid_path");
    }
    let alist_path = path::extract_clean_alist_path(right).ok_or("invalid_path")?;
    let (parent, file_name) = alist_path.rsplit_once('/').ok_or("invalid_path")?;
    let (stem, container) = path::video_stem_container(file_name).ok_or("non_video")?;
    if let Some(reason) = rec.filters.rejects(&alist_path, file_name) {
        return Err(reason);
    }
    Ok(ValidatedLine {
        left,
        parent: parent.to_owned(),
        file_name: file_name.to_owned(),
        stem: stem.to_owned(),
        container,
        alist_path,
    })
}

fn walk_ancestors<'a>(
    rec: &Recognizer,
    parent: &'a str,
    file: &tokens::Tokens,
    hits: &mut Vec<String>,
) -> AncestorWalk<'a> {
    let mut walk = AncestorWalk {
        root: parent,
        leaf: Cow::Borrowed(""),
        folder: tokens::scan(""),
        parent_season: None,
        parent_special: None,
        parent_explicit_special: false,
        parent_tmdb: None,
        parent_imdb: None,
        parent_tmdb_conflict: false,
        parent_imdb_conflict: false,
        folder_offset: 0,
        id_root: None,
        range_folder: false,
    };
    let mut remaining_above = "";
    while let Some((above, segment)) = walk.root.rsplit_once('/') {
        let repaired_seg = mojibake::repair_segment(segment);
        let (name, offset) = words::apply(&rec.words, &repaired_seg, hits);
        let mut token = tokens::scan(&name);
        let se_subdir_season = tokens::extract_se_season_subdir(&repaired_seg);
        if token.season.is_none() {
            token.season = se_subdir_season;
        }
        absorb_parent_token(&mut walk, &repaired_seg, &name, &token);
        if classify::is_pure_tmdb_segment(&repaired_seg)
            || classify::is_pure_imdb_segment(&repaired_seg)
        {
            walk.id_root.get_or_insert(walk.root);
        }
        let is_range = is_range_subdir(&repaired_seg);
        let is_season_prefixed = is_season_prefixed_subdir(
            &repaired_seg,
            above,
            token.season.is_some(),
            se_subdir_season.is_some(),
        );
        walk.range_folder |= is_range || tokens::episode_bundle(&name);
        if should_skip_dir_segment(&repaired_seg, &token, is_range, is_season_prefixed) {
            walk.root = above;
            continue;
        }
        if !classify::is_collection_or_category_folder(&repaired_seg) {
            walk.leaf = repaired_seg;
            walk.folder = token;
            walk.folder_offset = offset;
        } else if classify::is_generic_non_title(&file.title) {
            walk.root = above;
            continue;
        }
        remaining_above = above;
        break;
    }
    scan_remaining_ancestors(rec, remaining_above, file, &mut walk);
    walk
}

fn absorb_parent_token(
    walk: &mut AncestorWalk<'_>,
    repaired_seg: &str,
    name: &str,
    token: &tokens::Tokens,
) {
    walk.parent_season = walk.parent_season.or(token.season);
    walk.parent_tmdb_conflict |= token.tmdb_conflict
        || walk
            .parent_tmdb
            .zip(token.tmdb)
            .is_some_and(|(a, b)| a != b);
    walk.parent_imdb_conflict |= token.imdb_conflict
        || walk
            .parent_imdb
            .as_deref()
            .zip(token.imdb.as_deref())
            .is_some_and(|(a, b)| a != b);
    walk.parent_tmdb = walk.parent_tmdb.or(token.tmdb);
    if walk.parent_imdb.is_none() {
        walk.parent_imdb = token.imdb.clone();
    }
    if walk.parent_special.is_none() {
        walk.parent_special = token.special.clone();
    }
    walk.parent_explicit_special |=
        classify::is_special_season_dir(repaired_seg) || tokens::has_special_episode_code(name);
}

fn is_range_subdir(repaired_seg: &str) -> bool {
    let trimmed = repaired_seg.trim();
    let is_collection_range = trimmed
        .strip_suffix("合集")
        .or_else(|| trimmed.strip_suffix("全集"))
        .or_else(|| trimmed.strip_suffix('集'))
        .is_some_and(|head| tokens::range(head.trim()));
    is_collection_range || tokens::range(repaired_seg)
}

fn is_season_prefixed_subdir(
    repaired_seg: &str,
    above: &str,
    has_season: bool,
    has_se_season: bool,
) -> bool {
    ((has_season && tokens::has_leading_season_prefix(repaired_seg)) || has_se_season)
        && above.rsplit_once('/').is_some_and(|(_, up)| {
            !up.is_empty()
                && !classify::is_category_bucket_dir(up)
                && !classify::is_collection_or_category_folder(up)
        })
}

fn should_skip_dir_segment(
    repaired_seg: &str,
    token: &tokens::Tokens,
    is_range: bool,
    is_season_prefixed: bool,
) -> bool {
    token.title.is_empty()
        || is_range
        || is_season_prefixed
        || classify::is_auxiliary_subdir(repaired_seg)
        || classify::is_auxiliary_subdir(&token.title)
        || token.special.is_some()
        || classify::is_special_season_dir(repaired_seg)
}

fn scan_remaining_ancestors(
    rec: &Recognizer,
    mut scan_above: &str,
    file: &tokens::Tokens,
    walk: &mut AncestorWalk<'_>,
) {
    let mut ancestor_tmdb: Option<i32> = None;
    let mut ancestor_imdb: Option<String> = None;
    while let Some((above, segment)) = scan_above.rsplit_once('/') {
        let repaired_seg = mojibake::repair_segment(segment);
        let (name, _) = words::apply(&rec.words, &repaired_seg, &mut Vec::new());
        let token = tokens::scan(&name);
        walk.parent_tmdb_conflict |= token.tmdb_conflict
            || file.tmdb.zip(token.tmdb).is_some_and(|(a, b)| a != b)
            || walk
                .parent_tmdb
                .zip(token.tmdb)
                .is_some_and(|(a, b)| a != b)
            || ancestor_tmdb.zip(token.tmdb).is_some_and(|(a, b)| a != b);
        walk.parent_imdb_conflict |= token.imdb_conflict
            || file
                .imdb
                .as_deref()
                .zip(token.imdb.as_deref())
                .is_some_and(|(a, b)| a != b)
            || walk
                .parent_imdb
                .as_deref()
                .zip(token.imdb.as_deref())
                .is_some_and(|(a, b)| a != b)
            || ancestor_imdb
                .as_deref()
                .zip(token.imdb.as_deref())
                .is_some_and(|(a, b)| a != b);
        ancestor_tmdb = ancestor_tmdb.or(token.tmdb);
        if ancestor_imdb.is_none() {
            ancestor_imdb = token.imdb;
        }
        scan_above = above;
    }
}

fn compute_is_special(
    walk: &AncestorWalk<'_>,
    file: &tokens::Tokens,
    name: &str,
    is_extra: bool,
) -> bool {
    let movie_title_special_only = !walk.parent_explicit_special
        && walk.parent_season.is_none()
        && file.season.is_none()
        && file.episode.is_none()
        && !walk.folder.series_hint
        && !file.series_hint
        && (file.special_is_en_word_only
            || (!tokens::has_special_episode_code(name)
                && !classify::is_generic_non_title(&file.title)
                && !file.title.trim().is_empty()));
    if is_extra {
        true
    } else if file.explicit_season_ep || movie_title_special_only {
        false
    } else {
        file.special.is_some()
            || walk.parent_special.is_some()
            || file.season.or(walk.parent_season) == Some(0)
    }
}
