#!/usr/bin/env python3
"""
将 IMDb 官方公开免费数据集 (title.basics.tsv.gz + title.akas.tsv.gz) 转换为
rx-emby `import-catalog --tsv -` 所需的精简 TSV（流式处理，低内存）。

官方下载地址（每日更新，无需 API Key）：
  https://datasets.imdbws.com/title.basics.tsv.gz
  https://datasets.imdbws.com/title.akas.tsv.gz

用法：
  python3 docs/sql/build_imdb_catalog.py title.basics.tsv.gz title.akas.tsv.gz \
    | cargo run --release -- import-catalog --tsv -
"""
import gzip
import sys

ALLOWED_TYPES = {
    "movie": "movie",
    "tvMovie": "movie",
    "tvSeries": "tv",
    "tvMiniSeries": "tv",
}
ALLOWED_REGIONS = {"CN", "HK", "TW", "US", "GB", "JP", "KR"}


def open_maybe_gz(path: str):
    return gzip.open(path, "rt", encoding="utf-8", errors="ignore") if path.endswith(".gz") else open(path, "r", encoding="utf-8", errors="ignore")


def main():
    if len(sys.argv) != 3:
        sys.stderr.write("用法: build_imdb_catalog.py <title.basics.tsv[.gz]> <title.akas.tsv[.gz]>\n")
        sys.exit(1)

    basics_path, akas_path = sys.argv[1], sys.argv[2]
    # 1. 加载非成人 movie / tv 基础元数据 (tconst -> (media_type, year, primary_title, orig_title))
    basics = {}
    with open_maybe_gz(basics_path) as f:
        header = f.readline()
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
            basics[tconst] = (mtype, yr, primary, original)

    sys.stderr.write(f"[1/2] 已加载 {len(basics)} 条有效 IMDb 基础作品\n")

    # 输出 primary/original 标题
    emitted = 0
    for tconst, (mtype, yr, primary, original) in basics.items():
        if primary and primary != r"\N":
            sys.stdout.write(f"imdb_basics\t{mtype}\t{primary}\t{yr}\t\t{tconst}\t2.0\n")
            emitted += 1
        if original and original != r"\N" and original != primary:
            sys.stdout.write(f"imdb_basics\t{mtype}\t{original}\t{yr}\t\t{tconst}\t2.0\n")
            emitted += 1

    # 2. 流式扫描 akas，输出中/港/台/英/美/日/韩官方别名
    with open_maybe_gz(akas_path) as f:
        header = f.readline()
        for line in f:
            cols = line.rstrip("\n").split("\t")
            if len(cols) < 5:
                continue
            tconst, _, title, region = cols[0], cols[1], cols[2], cols[3]
            if region not in ALLOWED_REGIONS or not title or title == r"\N":
                continue
            info = basics.get(tconst)
            if not info:
                continue
            mtype, yr, _, _ = info
            pop = "5.0" if region in ("CN", "HK", "TW") else "3.0"
            sys.stdout.write(f"imdb_akas\t{mtype}\t{title}\t{yr}\t\t{tconst}\t{pop}\n")
            emitted += 1

    sys.stderr.write(f"[2/2] 共输出 {emitted} 条权威标题词条\n")


if __name__ == "__main__":
    main()
