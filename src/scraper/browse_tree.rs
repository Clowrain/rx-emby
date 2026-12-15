use anyhow::Result;
use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use xxhash_rust::xxh3::xxh3_64;

pub const BROWSE_CATEGORY: &str = "网盘目录";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowsePathPlan {
    /// 从顶层到直接父目录的虚拟目录节点链：(node_id, parent_id, name, full_path)
    pub ancestors: Vec<(i64, i64, String, String)>,
    /// 叶子节点：(node_id, parent_id, name, full_path)
    pub leaf: (i64, i64, String, String),
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct BrowseNodeRow {
    pub node_id: i64,
    pub parent_id: i64,
    pub node_kind: i16,
    pub name: String,
    pub full_path: String,
    pub folder_id: Option<i64>,
    pub work_id: Option<i64>,
    pub child_dir_count: i32,
    pub file_count: i32,
}

fn stable_node_id(prefix: &str, key: &str) -> i64 {
    let mut raw = String::with_capacity(prefix.len() + key.len() + 1);
    raw.push_str(prefix);
    raw.push(':');
    raw.push_str(key);
    let h = xxh3_64(raw.as_bytes()) as i64;
    if h == 0 {
        1
    } else {
        h
    }
}

/// 将物理 `root_dir` 拆解为确定的祖先虚拟目录链 + 叶子节点，保证 dir 与 leaf 永不冲突。
pub fn plan_browse_path(root_dir: &str) -> Option<BrowsePathPlan> {
    let normalized = root_dir.trim().replace('\\', "/");
    let normalized = normalized.trim_matches('/');
    if normalized.is_empty() {
        return None;
    }

    let (dir_segs, leaf_name, leaf_full_path): (Vec<&str>, String, String) =
        if let Some((dir_part, file_part)) = normalized.split_once("::") {
            let dirs: Vec<&str> = dir_part
                .split('/')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            let fname = file_part.trim();
            let name = if fname.is_empty() {
                dirs.last().copied().unwrap_or(normalized).to_string()
            } else {
                fname.to_string()
            };
            (dirs, name, normalized.to_string())
        } else {
            let mut segs: Vec<&str> = normalized
                .split('/')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if segs.is_empty() {
                return None;
            }
            let leaf = segs.pop().unwrap().to_string();
            (segs, leaf, normalized.to_string())
        };

    let mut ancestors = Vec::with_capacity(dir_segs.len());
    let mut parent_id = 0i64;
    let mut acc = String::new();
    for seg in dir_segs {
        if !acc.is_empty() {
            acc.push('/');
        }
        acc.push_str(seg);
        let dir_full_path = format!("{acc}/");
        let nid = stable_node_id("d", &acc);
        ancestors.push((nid, parent_id, seg.to_string(), dir_full_path));
        parent_id = nid;
    }

    let leaf_id = stable_node_id("f", &leaf_full_path);
    Some(BrowsePathPlan {
        ancestors,
        leaf: (leaf_id, parent_id, leaf_name, leaf_full_path),
    })
}

/// 在事务中增量插入/更新一个 Tier 4 叶子目录及其祖先节点，并自底向上更新聚合计数（O(深度)）。
pub async fn upsert_browse_leaf(
    tx: &mut Transaction<'_, Postgres>,
    folder_id: i64,
    work_id: i64,
    root_dir: &str,
    file_count: i32,
) -> Result<()> {
    let Some(plan) = plan_browse_path(root_dir) else {
        return Ok(());
    };

    for (nid, pid, name, full_path) in &plan.ancestors {
        sqlx::query(
            r#"
            INSERT INTO browse_nodes (node_id, parent_id, node_kind, name, full_path, updated_at)
            VALUES ($1, $2, 0, $3, $4, NOW())
            ON CONFLICT (node_id) DO UPDATE SET
                parent_id = EXCLUDED.parent_id,
                name = EXCLUDED.name,
                updated_at = NOW()
            "#,
        )
        .bind(nid)
        .bind(pid)
        .bind(name)
        .bind(full_path)
        .execute(&mut **tx)
        .await?;
    }

    let (leaf_id, leaf_parent, leaf_name, leaf_path) = &plan.leaf;
    sqlx::query(
        r#"
        INSERT INTO browse_nodes (node_id, parent_id, node_kind, name, full_path, folder_id, work_id, child_dir_count, file_count, updated_at)
        VALUES ($1, $2, 1, $3, $4, $5, $6, 0, $7, NOW())
        ON CONFLICT (node_id) DO UPDATE SET
            parent_id = EXCLUDED.parent_id,
            name = EXCLUDED.name,
            folder_id = EXCLUDED.folder_id,
            work_id = EXCLUDED.work_id,
            file_count = EXCLUDED.file_count,
            updated_at = NOW()
        "#,
    )
    .bind(leaf_id)
    .bind(leaf_parent)
    .bind(leaf_name)
    .bind(leaf_path)
    .bind(folder_id)
    .bind(work_id)
    .bind(file_count.max(0))
    .execute(&mut **tx)
    .await?;

    refresh_ancestors_upward(tx, *leaf_parent).await
}

/// 当目录转正入 TMDB 海报墙或被屏蔽时，从 `browse_nodes` 删除叶子并自动裁剪空祖先。
pub async fn remove_browse_leaf(
    tx: &mut Transaction<'_, Postgres>,
    folder_id: i64,
) -> Result<bool> {
    let removed_parent: Option<i64> = sqlx::query_scalar(
        "DELETE FROM browse_nodes WHERE folder_id = $1 RETURNING parent_id",
    )
    .bind(folder_id)
    .fetch_optional(&mut **tx)
    .await?;

    let Some(parent_id) = removed_parent else {
        return Ok(false);
    };

    refresh_ancestors_upward(tx, parent_id).await?;
    Ok(true)
}

async fn refresh_ancestors_upward(
    tx: &mut Transaction<'_, Postgres>,
    mut current_id: i64,
) -> Result<()> {
    let mut hops = 0;
    while current_id != 0 && hops < 32 {
        hops += 1;
        let (child_count, total_files): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*)::bigint, COALESCE(SUM(file_count), 0)::bigint FROM browse_nodes WHERE parent_id = $1",
        )
        .bind(current_id)
        .fetch_one(&mut **tx)
        .await?;

        if child_count == 0 {
            let next_parent: Option<i64> = sqlx::query_scalar(
                "DELETE FROM browse_nodes WHERE node_id = $1 AND node_kind = 0 RETURNING parent_id",
            )
            .bind(current_id)
            .fetch_optional(&mut **tx)
            .await?;
            current_id = next_parent.unwrap_or(0);
        } else {
            let next_parent: Option<i64> = sqlx::query_scalar(
                r#"
                UPDATE browse_nodes
                SET child_dir_count = $2,
                    file_count = $3,
                    updated_at = NOW()
                WHERE node_id = $1 AND node_kind = 0
                RETURNING parent_id
                "#,
            )
            .bind(current_id)
            .bind(i32::try_from(child_count).unwrap_or(i32::MAX))
            .bind(i32::try_from(total_files).unwrap_or(i32::MAX))
            .fetch_optional(&mut **tx)
            .await?;
            current_id = next_parent.unwrap_or(0);
        }
    }
    Ok(())
}

/// 同步删掉过期 `sync_folders` 后调用：清理因 ON DELETE CASCADE 留下的空虚拟目录并修复聚合计数。
pub async fn prune_empty_browse_dirs(db: &PgPool) -> Result<u64> {
    let mut total_deleted = 0u64;
    loop {
        let res = sqlx::query(
            r#"
            DELETE FROM browse_nodes p
            WHERE p.node_kind = 0
              AND NOT EXISTS (
                  SELECT 1 FROM browse_nodes c WHERE c.parent_id = p.node_id
              )
            "#,
        )
        .execute(db)
        .await?;
        let n = res.rows_affected();
        total_deleted += n;
        if n == 0 {
            break;
        }
    }
    // 级联删除叶子后父目录可能仍非空。直接汇总存活叶子，避免读取尚未更新的子目录计数。
    sqlx::query(
        r#"
        WITH RECURSIVE files(parent_id, file_count) AS (
            SELECT parent_id, file_count FROM browse_nodes WHERE node_kind = 1
            UNION ALL
            SELECT p.parent_id, f.file_count FROM files f
            JOIN browse_nodes p ON p.node_id = f.parent_id AND p.node_kind = 0
        ), totals AS (
            SELECT parent_id, SUM(file_count)::int AS files FROM files GROUP BY parent_id
        ), children AS (
            SELECT parent_id, COUNT(*)::int AS cnt FROM browse_nodes GROUP BY parent_id
        )
        UPDATE browse_nodes p
        SET child_dir_count = c.cnt, file_count = t.files, updated_at = NOW()
        FROM children c JOIN totals t USING (parent_id)
        WHERE p.node_id = c.parent_id AND p.node_kind = 0
          AND (p.child_dir_count, p.file_count) IS DISTINCT FROM (c.cnt, t.files)
        "#,
    )
    .execute(db)
    .await?;
    Ok(total_deleted)
}

pub async fn has_any_browse_nodes(db: &PgPool) -> Result<bool> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM browse_nodes LIMIT 1)")
        .fetch_one(db)
        .await?;
    Ok(exists)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "需要 TEST_DATABASE_URL，使用单连接临时表"]
    async fn leaf_removal_updates_shared_ancestors_and_prunes_last_branch() -> Result<()> {
        let db = sqlx::postgres::PgPoolOptions::new().max_connections(1)
            .connect(&std::env::var("TEST_DATABASE_URL")?).await?;
        sqlx::query("CREATE TEMP TABLE browse_nodes(node_id bigint PRIMARY KEY, parent_id bigint,
            node_kind smallint, name text, full_path text, folder_id bigint, work_id bigint,
            child_dir_count int, file_count int, updated_at timestamptz)").execute(&db).await?;
        let mut tx = db.begin().await?;
        upsert_browse_leaf(&mut tx, 1, 11, "根/分组/甲", 3).await?;
        upsert_browse_leaf(&mut tx, 2, 12, "根/分组/乙", 5).await?;
        tx.commit().await?;
        sqlx::query("DELETE FROM browse_nodes WHERE folder_id = 1").execute(&db).await?;
        assert_eq!(prune_empty_browse_dirs(&db).await?, 0);
        let counts: Vec<(i32, i32)> = sqlx::query_as(
            "SELECT child_dir_count, file_count FROM browse_nodes WHERE node_kind = 0"
        ).fetch_all(&db).await?;
        assert_eq!(counts, [(1, 5), (1, 5)]);
        let mut tx = db.begin().await?;
        assert!(remove_browse_leaf(&mut tx, 2).await?);
        assert!(!remove_browse_leaf(&mut tx, 2).await?);
        tx.commit().await?;
        assert!(!has_any_browse_nodes(&db).await?);
        Ok(())
    }

    #[test]
    fn plan_browse_path_splits_nested_dirs_and_single_file_suffix() {
        let p1 = plan_browse_path("/动漫/儿童/巧虎全集/巧虎动脑学数学205集").unwrap();
        assert_eq!(p1.ancestors.len(), 3);
        assert_eq!(p1.ancestors[0].1, 0);
        assert_eq!(p1.ancestors[0].2, "动漫");
        assert_eq!(p1.ancestors[0].3, "动漫/");
        assert_eq!(p1.ancestors[1].1, p1.ancestors[0].0);
        assert_eq!(p1.ancestors[2].2, "巧虎全集");
        assert_eq!(p1.leaf.1, p1.ancestors[2].0);
        assert_eq!(p1.leaf.2, "巧虎动脑学数学205集");
        assert_eq!(p1.leaf.3, "动漫/儿童/巧虎全集/巧虎动脑学数学205集");

        let p2 = plan_browse_path("纪录片/合集::某单集.mkv").unwrap();
        assert_eq!(p2.ancestors.len(), 2);
        assert_eq!(p2.ancestors[1].2, "合集");
        assert_eq!(p2.leaf.1, p2.ancestors[1].0);
        assert_eq!(p2.leaf.2, "某单集.mkv");
        assert_eq!(p2.leaf.3, "纪录片/合集::某单集.mkv");
    }

    #[test]
    fn dir_and_leaf_same_path_never_collide() {
        let parent_as_leaf = plan_browse_path("/纪录片/BBC").unwrap();
        let child_under_same = plan_browse_path("/纪录片/BBC/地球脉动").unwrap();
        // child_under_same 的第 2 个祖先是 dir("纪录片/BBC")，不能与 leaf("纪录片/BBC") 撞 ID 或 full_path
        let dir_bbc = &child_under_same.ancestors[1];
        assert_ne!(dir_bbc.0, parent_as_leaf.leaf.0);
        assert_ne!(dir_bbc.3, parent_as_leaf.leaf.3);
    }
}
