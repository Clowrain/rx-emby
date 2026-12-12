#!/usr/bin/env python3
"""
将 IMDb 官方公开免费数据集 (title.basics.tsv.gz + title.akas.tsv.gz + 可选 title.ratings.tsv.gz)
与可选的 TMDB 官方每日导出 (movie_ids_*.json.gz / tv_series_ids_*.json.gz)
合并转换为 rx-emby `import-catalog` 与自动同步所需的精简去重 TSV。

官方下载地址（无需 API Key）：
  https://datasets.imdbws.com/title.basics.tsv.gz
  https://datasets.imdbws.com/title.akas.tsv.gz
  https://datasets.imdbws.com/title.ratings.tsv.gz

用法：
  python3 docs/sql/build_imdb_catalog.py \
    --basics title.basics.tsv.gz \
    --akas title.akas.tsv.gz \
    [--ratings title.ratings.tsv.gz] \
    [--tmdb-movie movie_ids.json.gz] \
    [--tmdb-tv tv_series_ids.json.gz] \
    [--min-votes 50] \
    [--output catalog_titles.tsv.gz]

也兼容旧位置参数用法：
  python3 docs/sql/build_imdb_catalog.py title.basics.tsv.gz title.akas.tsv.gz
"""
import argparse
import gzip
import json
import math
import sys
import unicodedata

ALLOWED_TYPES = {
    "movie": "movie",
    "tvMovie": "movie",
    "tvSeries": "tv",
    "tvMiniSeries": "tv",
}
ALLOWED_REGIONS = {"CN", "HK", "TW", "US", "GB", "JP", "KR"}
CJK_PRIORITY_REGIONS = {"CN", "HK", "TW"}


def open_maybe_gz(path: str, mode: str = "rt"):
    if path.endswith(".gz"):
        return gzip.open(path, mode, encoding="utf-8", errors="ignore")
    return open(path, mode, encoding="utf-8", errors="ignore")


def normalize_key(text: str) -> str:
    out = []
    for ch in text:
        code = ord(ch)
        if 0xFF01 <= code <= 0xFF5E:
            ch = chr(code - 0xFEE0)
            code = ord(ch)
        if ch.isascii() and ch.isalnum():
            out.append(ch.lower())
        elif (
            0x4E00 <= code <= 0x9FFF
            or 0x3040 <= code <= 0x30FF
            or 0xAC00 <= code <= 0xD7AF
        ):
            out.append(ch)
    return "".join(out)


def has_cjk(text: str) -> bool:
    return any(0x4E00 <= ord(c) <= 0x9FFF for c in text)


def valid_title(title: str) -> bool:
    if not title or title == r"\N":
        return False
    norm = normalize_key(title)
    if not norm or norm.isdigit():
        return False
    if has_cjk(norm):
        return len(norm) >= 2
    return len(norm) >= 4


def sanitize_tsv_cell(s: str) -> str:
    return s.replace("\t", " ").replace("\r", " ").replace("\n", " ").strip()


def load_ratings(path: str) -> dict[str, int]:
    ratings: dict[str, int] = {}
    with open_maybe_gz(path) as f:
        _ = f.readline()
        for line in f:
            cols = line.rstrip("\n").split("\t")
            if len(cols) >= 3 and cols[2].isdigit():
                ratings[cols[0]] = int(cols[2])
    sys.stderr.write(f"[ratings] 已加载 {len(ratings)} 条 IMDb 投票数\n")
    return ratings


def load_tmdb_export(path: str, media_type: str, min_pop: float, seen: set, emit):
    added = 0
    with open_maybe_gz(path) as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except json.JSONDecodeError:
                continue
            if obj.get("adult"):
                continue
            pop = float(obj.get("popularity") or 0.0)
            if pop < min_pop:
                continue
            title = sanitize_tsv_cell(str(obj.get("original_title") or obj.get("original_name") or ""))
            if not valid_title(title):
                continue
            tid = obj.get("id")
            if not isinstance(tid, int) or tid <= 0:
                continue
            norm = normalize_key(title)
            dedup_key = (f"tmdb_{media_type}", media_type, norm, "", str(tid))
            if dedup_key in seen:
                continue
            seen.add(dedup_key)
            emit(f"tmdb_{media_type}\t{media_type}\t{title}\t\t{tid}\t\t{pop:.2f}\n")
            added += 1
    sys.stderr.write(f"[tmdb_{media_type}] 输出 {added} 条权威原名\n")


def parse_args():
    if len(sys.argv) == 3 and not sys.argv[1].startswith("-"):
        ns = argparse.Namespace(
            basics=sys.argv[1],
            akas=sys.argv[2],
            ratings=None,
            tmdb_movie=None,
            tmdb_tv=None,
            min_votes=0,
            min_tmdb_pop=2.0,
            output="-",
        )
        return ns

    p = argparse.ArgumentParser(description="构建 rx-emby Tier 2 离线权威片名词典包")
    p.add_argument("--basics", required=True, help="IMDb title.basics.tsv[.gz]")
    p.add_argument("--akas", required=True, help="IMDb title.akas.tsv[.gz]")
    p.add_argument("--ratings", help="可选 IMDb title.ratings.tsv[.gz]，用于按投票数过滤冷门垃圾并计算热度")
    p.add_argument("--tmdb-movie", help="可选 TMDB movie_ids_*.json[.gz]")
    p.add_argument("--tmdb-tv", help="可选 TMDB tv_series_ids_*.json[.gz]")
    p.add_argument("--min-votes", type=int, default=50, help="非中文译名作品最低 IMDb 投票门槛（默认 50）")
    p.add_argument("--min-tmdb-pop", type=float, default=2.0, help="TMDB 导出最低 popularity（默认 2.0）")
    p.add_argument("--output", default="-", help="输出文件路径（支持 .gz，默认 stdout）")
    return p.parse_args()


def main():
    args = parse_args()
    ratings = load_ratings(args.ratings) if args.ratings else {}

    # 1. 加载非成人 movie / tv 基础元数据
    basics: dict[str, tuple[str, str, str, str, int]] = {}
    with open_maybe_gz(args.basics) as f:
        _ = f.readline()
        for line in f:
            cols = line.rstrip("\n").split("\t")
            if len(cols) < 6:
                continue
            tconst, ttype, primary, original, is_adult, start_year = cols[:6]
            if is_adult == "1":
                continue
            mtype = ALLOWED_TYPES.get(ttype)
            if not mtype:
                continue
            yr = start_year if start_year.isdigit() and 1895 <= int(start_year) <= 2030 else ""
            votes = ratings.get(tconst, 0)
            basics[tconst] = (mtype, yr, sanitize_tsv_cell(primary), sanitize_tsv_cell(original), votes)

    sys.stderr.write(f"[1/3] 已加载 {len(basics)} 条 IMDb 基础作品\n")

    out_fh = sys.stdout if args.output == "-" else open_maybe_gz(args.output, "wt")
    emitted = 0
    seen: set[tuple[str, str, str, str, str]] = set()
    cjk_tconsts: set[str] = set()

    def emit(row: str):
        nonlocal emitted
        out_fh.write(row)
        emitted += 1

    try:
        # 2. 先流式扫描 akas：保留全部 CN/HK/TW/JP/KR 译名 + 达投票门槛的 US/GB 别名
        with open_maybe_gz(args.akas) as f:
            _ = f.readline()
            for line in f:
                cols = line.rstrip("\n").split("\t")
                if len(cols) < 5:
                    continue
                tconst, _, raw_title, region = cols[0], cols[1], cols[2], cols[3]
                if region not in ALLOWED_REGIONS:
                    continue
                info = basics.get(tconst)
                if not info:
                    continue
                mtype, yr, _, _, votes = info
                title = sanitize_tsv_cell(raw_title)
                if not valid_title(title):
                    continue
                is_cjk_region = region in CJK_PRIORITY_REGIONS or has_cjk(title)
                if is_cjk_region:
                    cjk_tconsts.add(tconst)
                elif args.ratings and votes < args.min_votes:
                    continue
                norm = normalize_key(title)
                dedup_key = ("imdb_akas", mtype, norm, yr, tconst)
                if dedup_key in seen:
                    continue
                seen.add(dedup_key)
                base_pop = math.log10(votes + 1) * 2.0 if votes > 0 else 1.0
                pop = base_pop + (5.0 if is_cjk_region else 2.0)
                emit(f"imdb_akas\t{mtype}\t{title}\t{yr}\t\t{tconst}\t{pop:.2f}\n")

        sys.stderr.write(f"[2/3] akas 扫描完成，累计 {emitted} 条\n")

        # 3. 输出满足投票门槛或有中文译名的 primary/original 标题
        for tconst, (mtype, yr, primary, original, votes) in basics.items():
            if args.ratings and votes < args.min_votes and tconst not in cjk_tconsts:
                continue
            pop = (math.log10(votes + 1) * 2.0 if votes > 0 else 1.5) + 1.0
            for candidate in (primary, original):
                if not valid_title(candidate):
                    continue
                norm = normalize_key(candidate)
                dedup_key = ("imdb_basics", mtype, norm, yr, tconst)
                if dedup_key in seen:
                    continue
                seen.add(dedup_key)
                emit(f"imdb_basics\t{mtype}\t{candidate}\t{yr}\t\t{tconst}\t{pop:.2f}\n")

        if args.tmdb_movie:
            load_tmdb_export(args.tmdb_movie, "movie", args.min_tmdb_pop, seen, emit)
        if args.tmdb_tv:
            load_tmdb_export(args.tmdb_tv, "tv", args.min_tmdb_pop, seen, emit)

        sys.stderr.write(f"[3/3] 全部完成，去重后共输出 {emitted} 条权威标题词条\n")
    finally:
        if out_fh is not sys.stdout:
            out_fh.close()


if __name__ == "__main__":
    main()
