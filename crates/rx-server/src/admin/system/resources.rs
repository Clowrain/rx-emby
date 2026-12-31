use super::{begin_write, decode_rows, internal, AdminResult, AdminState, MIB};
use axum::{extract::State, Json};
use chrono::Utc;
use serde_json::{json, Value};
use std::{collections::VecDeque, path::Path};
use tokio::process::Command;

const GIB_IN_KIB: f64 = 1024.0 * 1024.0;
const RECENT_SAMPLES: usize = 60;

pub(super) async fn connected_users(state: &AdminState) -> AdminResult<usize> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM users")
        .fetch_all(state.repos.db.read_pool())
        .await
        .map_err(internal)?;
    Ok(ids
        .iter()
        .filter(|id| state.emby.session_hub.has_user_connections(id))
        .count())
}

#[derive(Clone, serde::Serialize)]
pub(in super::super) struct Sample {
    sampled_at: chrono::DateTime<Utc>,
    app_pid: u32,
    app_cpu_pct: f64,
    app_mem_mb: f64,
    db_size_mb: f64,
    db_active_conns: u32,
    db_total_conns: u32,
    db_max_conns: u32,
    disk_total_gb: f64,
    disk_used_gb: f64,
    disk_avail_gb: f64,
    disk_usage_pct: f64,
    image_cache_mb: f64,
    scenario: &'static str,
}

async fn collect(state: &AdminState) -> AdminResult<Sample> {
    let app_pid = std::process::id();
    let (app_cpu_pct, app_mem_mb) = process_usage(app_pid).await?;
    let pool = state.repos.db.read_pool();
    let writer = state.repos.db.write_pool();
    let (db_bytes, image_bytes, syncing): (i64, i64, bool) = sqlx::query_as(
        "SELECT page_count * page_size, (SELECT coalesce(sum(size_bytes), 0) FROM image_cache_index),
         coalesce((SELECT status = 'running' FROM sync_logs ORDER BY id DESC LIMIT 1), 0)
         FROM pragma_page_count(), pragma_page_size()",
    ).fetch_one(pool).await.map_err(internal)?;
    let disk = disk_usage(&state.config.server.db_path).await?;
    let db_total_conns = pool.size() + writer.size();
    let idle = pool.num_idle() + writer.num_idle();
    Ok(Sample {
        sampled_at: Utc::now(),
        app_pid,
        app_cpu_pct,
        app_mem_mb,
        db_size_mb: db_bytes as f64 / MIB as f64,
        db_active_conns: db_total_conns.saturating_sub(idle as u32),
        db_total_conns,
        db_max_conns: pool.options().get_max_connections() + writer.options().get_max_connections(),
        disk_total_gb: disk[0] / GIB_IN_KIB,
        disk_used_gb: disk[1] / GIB_IN_KIB,
        disk_avail_gb: disk[2] / GIB_IN_KIB,
        disk_usage_pct: disk[3],
        image_cache_mb: image_bytes as f64 / MIB as f64,
        scenario: if syncing {
            "同步中"
        } else {
            "服务运行中"
        },
    })
}

#[cfg(target_os = "linux")]
async fn process_usage(_pid: u32) -> AdminResult<(f64, f64)> {
    let stat = tokio::fs::read_to_string("/proc/self/stat")
        .await
        .map_err(internal)?;
    let status = tokio::fs::read_to_string("/proc/self/status")
        .await
        .map_err(internal)?;
    let uptime = tokio::fs::read_to_string("/proc/uptime")
        .await
        .map_err(internal)?;
    let tick_rate = command_output(Command::new("getconf").arg("CLK_TCK")).await?;
    let ticks = number(Some(tick_rate.trim()))?;
    let fields: Vec<_> = stat
        .rsplit_once(')')
        .map_or("", |(_, remaining)| remaining)
        .split_whitespace()
        .collect();
    let field = |index: usize| number(fields.get(index).copied());
    let cpu = (field(11)? + field(12)?) / ticks;
    let age = number(uptime.split_whitespace().next())? - field(19)? / ticks;
    let rss = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|line| line.split_whitespace().next());
    Ok((100.0 * cpu / age.max(0.01), number(rss)? / 1024.0))
}

#[cfg(not(target_os = "linux"))]
async fn process_usage(pid: u32) -> AdminResult<(f64, f64)> {
    let text =
        command_output(Command::new("ps").args(["-p", &pid.to_string(), "-o", "%cpu=,rss="]))
            .await?;
    let mut fields = text.split_whitespace();
    Ok((number(fields.next())?, number(fields.next())? / 1024.0))
}

async fn disk_usage(path: &Path) -> AdminResult<[f64; 4]> {
    let path = std::path::absolute(path).map_err(internal)?;
    let text = command_output(Command::new("df").arg("-Pk").arg(path)).await?;
    let columns: Vec<_> = text
        .lines()
        .nth(1)
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    Ok([
        number(columns.get(1).copied())?,
        number(columns.get(2).copied())?,
        number(columns.get(3).copied())?,
        number(columns.get(4).map(|value| value.trim_end_matches('%')))?,
    ])
}

async fn command_output(command: &mut Command) -> AdminResult<String> {
    let output = command
        .env("LC_ALL", "C")
        .output()
        .await
        .map_err(internal)?;
    if !output.status.success() {
        return Err(internal(output.status));
    }
    String::from_utf8(output.stdout).map_err(internal)
}

fn number(field: Option<&str>) -> AdminResult<f64> {
    field
        .and_then(|field| field.parse().ok())
        .ok_or_else(|| internal("无法读取系统资源统计"))
}

pub(super) async fn metrics(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    report(&state, collect(&state).await?).await
}

pub(super) async fn sample(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    let sample = collect(&state).await?;
    let mut tx = begin_write(&state).await?;
    sqlx::query(
        "INSERT INTO resource_daily_stats (stat_date, sample_count, app_cpu_avg, app_cpu_max,
         app_mem_avg_mb, app_mem_max_mb, db_size_max_mb, db_conn_avg, db_conn_max,
         peak_cpu_at, peak_mem_at, peak_cpu_scenario, peak_mem_scenario, disk_used_max_gb, disk_usage_max_pct)
         VALUES (date(?, 'localtime'), 1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(stat_date) DO UPDATE SET
         app_cpu_avg = (app_cpu_avg * sample_count + excluded.app_cpu_avg) / (sample_count + 1),
         app_mem_avg_mb = (app_mem_avg_mb * sample_count + excluded.app_mem_avg_mb) / (sample_count + 1),
         db_conn_avg = (db_conn_avg * sample_count + excluded.db_conn_avg) / (sample_count + 1.0),
         peak_cpu_at = iif(excluded.app_cpu_max >= app_cpu_max, excluded.peak_cpu_at, peak_cpu_at),
         peak_mem_at = iif(excluded.app_mem_max_mb >= app_mem_max_mb, excluded.peak_mem_at, peak_mem_at),
         peak_cpu_scenario = iif(excluded.app_cpu_max >= app_cpu_max, excluded.peak_cpu_scenario, peak_cpu_scenario),
         peak_mem_scenario = iif(excluded.app_mem_max_mb >= app_mem_max_mb, excluded.peak_mem_scenario, peak_mem_scenario),
         app_cpu_max = max(app_cpu_max, excluded.app_cpu_max),
         app_mem_max_mb = max(app_mem_max_mb, excluded.app_mem_max_mb),
         db_size_max_mb = max(db_size_max_mb, excluded.db_size_max_mb),
         db_conn_max = max(db_conn_max, excluded.db_conn_max), disk_used_max_gb = max(disk_used_max_gb, excluded.disk_used_max_gb),
         disk_usage_max_pct = max(disk_usage_max_pct, excluded.disk_usage_max_pct),
         sample_count = sample_count + 1, updated_at = excluded.updated_at",
    ).bind(sample.sampled_at).bind(sample.app_cpu_pct).bind(sample.app_cpu_pct)
        .bind(sample.app_mem_mb).bind(sample.app_mem_mb).bind(sample.db_size_mb)
        .bind(sample.db_total_conns).bind(sample.db_total_conns).bind(sample.sampled_at).bind(sample.sampled_at)
        .bind(sample.scenario).bind(sample.scenario).bind(sample.disk_used_gb).bind(sample.disk_usage_pct)
        .execute(&mut *tx).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    report(&state, sample).await
}

async fn report(state: &AdminState, sample: Sample) -> AdminResult<Json<Value>> {
    let daily = sqlx::query_scalar(
        "SELECT json_object('stat_date', stat_date, 'sample_count', sample_count,
          'app_cpu_avg', app_cpu_avg, 'app_cpu_max', app_cpu_max, 'app_mem_avg_mb', app_mem_avg_mb,
          'app_mem_max_mb', app_mem_max_mb, 'db_size_max_mb', db_size_max_mb, 'db_conn_avg', db_conn_avg,
          'db_conn_max', db_conn_max, 'peak_cpu_at', peak_cpu_at, 'peak_mem_at', peak_mem_at,
          'peak_cpu_scenario', peak_cpu_scenario, 'peak_mem_scenario', peak_mem_scenario,
          'disk_used_max_gb', disk_used_max_gb, 'disk_usage_max_pct', disk_usage_max_pct)
          FROM resource_daily_stats ORDER BY stat_date DESC LIMIT 30",
    ).fetch_all(state.repos.db.read_pool()).await.map_err(internal)?;
    let recent = {
        let mut recent = state.resource_samples.lock().await;
        if recent.len() >= RECENT_SAMPLES {
            recent.pop_front();
        }
        recent.push_back(sample.clone());
        VecDeque::clone(&recent)
    };
    Ok(Json(json!({
        "started_at": state.started_at,
        "uptime_sec": (sample.sampled_at - state.started_at).num_seconds(),
        "live_scenario": sample.scenario, "current": sample,
        "recent_samples": recent, "daily_stats": decode_rows(daily)?,
    })))
}
