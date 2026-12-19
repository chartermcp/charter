use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::config::app::Environment;
use laravel::config::opentelemetry::OpenTelemetry;
use laravel::db::{self, AssertSqlSafe, col};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan, Unit, ZonedDateTime};
use serde::Serialize;

use crate::models::{AccessToken, Field, LedgerEntry, Permission, Resource, Role, User};
use crate::support::auth_gates;

const DAY_BUCKET_SQL: &str = "to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD')";
const HOUR_BUCKET_SQL: &str = "to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24')";
const LEDGER_DAY_SQL: &str = "to_char(occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD')";
const LEDGER_HOUR_SQL: &str = "to_char(occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24')";
const LEDGER_SOURCE_SQL: &str = "coalesce(context->>'source', 'unknown')";

#[laravel::query]
pub struct DashboardQuery {
    #[serde(default)]
    pub window: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Window {
    Hours24,
    Days7,
    Days30,
    Days90,
}

impl Window {
    fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some("24h") => Self::Hours24,
            Some("30d") => Self::Days30,
            Some("90d") => Self::Days90,
            _ => Self::Days7,
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Hours24 => "24h",
            Self::Days7 => "7d",
            Self::Days30 => "30d",
            Self::Days90 => "90d",
        }
    }

    const fn label(self) -> &'static str {
        self.key()
    }

    const fn record_bucket_sql(self) -> &'static str {
        match self {
            Self::Hours24 => HOUR_BUCKET_SQL,
            Self::Days7 | Self::Days30 | Self::Days90 => DAY_BUCKET_SQL,
        }
    }

    const fn ledger_bucket_sql(self) -> &'static str {
        match self {
            Self::Hours24 => LEDGER_HOUR_SQL,
            Self::Days7 | Self::Days30 | Self::Days90 => LEDGER_DAY_SQL,
        }
    }

    const fn activity_subtitle(self) -> &'static str {
        match self {
            Self::Hours24 => "Records created per hour by top resources · 24h",
            Self::Days7 => "Records created per day by top resources · 7d",
            Self::Days30 => "Records created per day by top resources · 30d",
            Self::Days90 => "Records created per 6-day window by top resources · 90d",
        }
    }

    fn start_and_buckets(self, now: &ZonedDateTime) -> laravel::Result<(Timestamp, Vec<BucketSpec>)> {
        match self {
            Self::Hours24 => {
                let current_hour = now.round(Unit::Hour)?;
                let anchor = if current_hour > *now {
                    current_hour.minus(1.hour())
                } else {
                    current_hour
                };
                let start_dt = anchor.minus(23.hours());
                let mut buckets = Vec::with_capacity(24);
                for offset in 0..24 {
                    let dt = start_dt.plus(offset.hours());
                    let key = dt.format("%Y-%m-%dT%H");
                    buckets.push(BucketSpec {
                        key: key.clone(),
                        label: dt.format("%H:00"),
                        tooltip_label: dt.format("%b %-d · %H:00 UTC"),
                        sql_keys: vec![key],
                    });
                }
                Ok((start_dt.timestamp(), buckets))
            }
            Self::Days7 => build_daily_buckets(now, 7),
            Self::Days30 => build_daily_buckets(now, 30),
            Self::Days90 => {
                let start_dt = now.minus(89.days()).start_of_day()?;
                let mut buckets = Vec::with_capacity(15);
                for group in 0..15 {
                    let group_start = start_dt.plus((group * 6).days());
                    let group_end = group_start.plus(5.days());
                    let sql_keys = (0..6)
                        .map(|day| group_start.plus(day.days()).format("%Y-%m-%d"))
                        .collect::<Vec<_>>();
                    buckets.push(BucketSpec {
                        key: group_start.format("%Y-%m-%d"),
                        label: group_start.format("%b %-d"),
                        tooltip_label: format!("{} – {}", group_start.format("%b %-d"), group_end.format("%b %-d")),
                        sql_keys,
                    });
                }
                Ok((start_dt.timestamp(), buckets))
            }
        }
    }
}

fn build_daily_buckets(now: &ZonedDateTime, days: i64) -> laravel::Result<(Timestamp, Vec<BucketSpec>)> {
    let start_dt = now.minus((days - 1).days()).start_of_day()?;
    let mut buckets = Vec::with_capacity(usize::try_from(days).unwrap_or(7));
    for offset in 0..days {
        let dt = start_dt.plus(offset.days());
        let key = dt.format("%Y-%m-%d");
        buckets.push(BucketSpec {
            key: key.clone(),
            label: dt.format("%b %-d"),
            tooltip_label: dt.format("%b %-d, %Y"),
            sql_keys: vec![key],
        });
    }
    Ok((start_dt.timestamp(), buckets))
}

struct BucketSpec {
    key: String,
    label: String,
    tooltip_label: String,
    sql_keys: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DashboardKpis {
    live_records: LiveRecordsKpi,
    schema_surface: SchemaSurfaceKpi,
    control_plane_events: ControlPlaneEventsKpi,
    access_and_tokens: AccessAndTokensKpi,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LiveRecordsKpi {
    total: u64,
    added_in_window: u64,
    resource_count: usize,
    daily_created: Vec<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SchemaSurfaceKpi {
    resources: usize,
    fields: usize,
    bindings: usize,
    permissions: u64,
    provisioned_count: usize,
    unprovisioned_count: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ControlPlaneEventsKpi {
    in_window: u64,
    today: u64,
    daily_events: Vec<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AccessAndTokensKpi {
    active_tokens: u64,
    expiring_soon_tokens: u64,
    expired_tokens: u64,
    revoked_tokens: u64,
    total_users: u64,
    verified_users: u64,
    sso_users: u64,
    roles: u64,
    next_expiring_token: Option<NextExpiringToken>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NextExpiringToken {
    name: String,
    days_remaining: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
enum AuditSource {
    Console,
    Mcp,
    Cli,
    Api,
}

impl AuditSource {
    const ALL: [Self; 4] = [Self::Console, Self::Mcp, Self::Cli, Self::Api];

    fn from_raw(raw: &str) -> Self {
        match raw {
            "console" => Self::Console,
            "mcp" => Self::Mcp,
            "cli" => Self::Cli,
            _ => Self::Api,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Console => "console",
            Self::Mcp => "mcp",
            Self::Cli => "cli",
            Self::Api => "api",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum SeriesTone {
    Accent,
    Blue,
    Muted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum LedgerCategory {
    Schema,
    Access,
    Tokens,
}

impl LedgerCategory {
    fn from_action(action: &str) -> Self {
        if action.starts_with("resource.") || action.starts_with("field.") {
            Self::Schema
        } else if action.starts_with("token.") {
            Self::Tokens
        } else {
            Self::Access
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ActivitySeriesMeta {
    key: String,
    label: String,
    tone: SeriesTone,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ActivityBucket {
    key: String,
    label: String,
    tooltip_label: String,
    total: u64,
    series: BTreeMap<String, u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecordActivityData {
    subtitle: &'static str,
    series: Vec<ActivitySeriesMeta>,
    buckets: Vec<ActivityBucket>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditSourceSlice {
    source: AuditSource,
    label: &'static str,
    count: u64,
    percentage: u64,
    top_action: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditSourcesData {
    total: u64,
    slices: Vec<AuditSourceSlice>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResourceDistributionItem {
    name: String,
    href: String,
    total_records: u64,
    added_in_window: u64,
    field_bindings: usize,
    provisioned: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResourceDistributionData {
    items: Vec<ResourceDistributionItem>,
    total_bindings: usize,
    total_resources: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LedgerPulseDay {
    date: String,
    label: String,
    schema: u64,
    access: u64,
    tokens: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LedgerPulseEntry {
    id: Uuid,
    action: String,
    object_label: String,
    source: String,
    category: LedgerCategory,
    relative_time: String,
    occurred_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditLedgerPulseData {
    days: Vec<LedgerPulseDay>,
    recent: Vec<LedgerPulseEntry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemPostureData {
    app_env: String,
    version: &'static str,
    auth_mode: String,
    sso_providers: Vec<&'static str>,
    signup_enabled: bool,
    docs_enabled: bool,
    openapi_enabled: bool,
    otel_enabled: bool,
}

struct ResourceStats {
    name: String,
    provisioned: bool,
    total_records: u64,
    added_in_window: u64,
    field_bindings: usize,
    bucket_counts: HashMap<String, u64>,
}

pub async fn index(Query(query): Query<DashboardQuery>) -> laravel::Result<Page> {
    let window = Window::parse(query.window.as_deref());
    let now = laravel::now();
    let now_ts = now.timestamp();
    let today_start = now.start_of_day()?.timestamp();
    let pulse_start = now.minus(13.days()).start_of_day()?.timestamp();
    let (window_start, bucket_specs) = window.start_and_buckets(&now)?;

    let (resources, fields, binding_pairs, permissions_count, roles_count, user_metrics, token_metrics, ledger_metrics) =
        tokio::try_join!(
            Resource::all_live(),
            Field::all_live(),
            fetch_binding_pairs(),
            Permission::query().count(),
            Role::query().filter(Role::deleted_at.is_null()).count(),
            fetch_user_metrics(),
            fetch_token_metrics(now_ts),
            fetch_ledger_metrics(window, window_start, today_start, pulse_start, &now),
        )?;

    let live_field_ids: HashSet<Uuid> = fields.iter().map(|field| field.id).collect();
    let live_resource_ids: HashSet<Uuid> = resources.iter().map(|resource| resource.id).collect();
    let mut bindings_by_resource: HashMap<Uuid, usize> = HashMap::new();
    let mut total_bindings = 0usize;

    for (resource_id, field_id) in binding_pairs {
        if live_resource_ids.contains(&resource_id) && live_field_ids.contains(&field_id) {
            *bindings_by_resource.entry(resource_id).or_default() += 1;
            total_bindings += 1;
        }
    }

    let mut resource_stats = collect_resource_stats(
        &resources,
        &bindings_by_resource,
        window_start,
        window.record_bucket_sql(),
    )
    .await;

    resource_stats.sort_by(|left, right| {
        right
            .total_records
            .cmp(&left.total_records)
            .then_with(|| left.name.cmp(&right.name))
    });

    let total_live_records: u64 = resource_stats.iter().map(|stat| stat.total_records).sum();
    let added_records_in_window: u64 = resource_stats.iter().map(|stat| stat.added_in_window).sum();
    let provisioned_count = resource_stats.iter().filter(|stat| stat.provisioned).count();
    let unprovisioned_count = resource_stats.len().saturating_sub(provisioned_count);

    let ledger_bucket_totals = bucket_specs
        .iter()
        .map(|spec| {
            spec.sql_keys
                .iter()
                .map(|key| ledger_metrics.bucket_counts.get(key).copied().unwrap_or(0))
                .sum()
        })
        .collect::<Vec<u64>>();
    let ledger_sparkline = downsample_to_bars(&ledger_bucket_totals, 7);

    let (record_activity, record_bucket_totals) = build_record_activity(window, bucket_specs, &resource_stats);
    let record_sparkline = downsample_to_bars(&record_bucket_totals, 7);

    let distribution_items = resource_stats
        .into_iter()
        .map(|stat| {
            let href = format!("/console/resources/{}", stat.name);
            ResourceDistributionItem {
                name: stat.name,
                href,
                total_records: stat.total_records,
                added_in_window: stat.added_in_window,
                field_bindings: stat.field_bindings,
                provisioned: stat.provisioned,
            }
        })
        .collect::<Vec<_>>();

    let kpis = DashboardKpis {
        live_records: LiveRecordsKpi {
            total: total_live_records,
            added_in_window: added_records_in_window,
            resource_count: resources.len(),
            daily_created: record_sparkline,
        },
        schema_surface: SchemaSurfaceKpi {
            resources: resources.len(),
            fields: fields.len(),
            bindings: total_bindings,
            permissions: permissions_count,
            provisioned_count,
            unprovisioned_count,
        },
        control_plane_events: ControlPlaneEventsKpi {
            in_window: ledger_metrics.in_window,
            today: ledger_metrics.today,
            daily_events: ledger_sparkline,
        },
        access_and_tokens: AccessAndTokensKpi {
            active_tokens: token_metrics.active,
            expiring_soon_tokens: token_metrics.expiring_soon,
            expired_tokens: token_metrics.expired,
            revoked_tokens: token_metrics.revoked,
            total_users: user_metrics.total,
            verified_users: user_metrics.verified,
            sso_users: user_metrics.sso,
            roles: roles_count,
            next_expiring_token: token_metrics.next_expiring,
        },
    };

    let resource_distribution = ResourceDistributionData {
        items: distribution_items,
        total_bindings,
        total_resources: resources.len(),
    };

    let posture = build_posture();

    Ok(inertia::render(
        "console/dashboard/Index",
        props! {
            window => window.key(),
            windowLabel => window.label(),
            kpis => kpis,
            recordActivity => record_activity,
            auditSources => ledger_metrics.sources,
            resourceDistribution => resource_distribution,
            ledgerPulse => ledger_metrics.pulse,
            posture => posture,
        },
    ))
}

async fn fetch_binding_pairs() -> laravel::Result<Vec<(Uuid, Uuid)>> {
    db::table("_resource_field")
        .select((col("resource_id"), col("field_id")))
        .get::<(Uuid, Uuid)>()
        .await
}

struct UserMetrics {
    total: u64,
    verified: u64,
    sso: u64,
}

async fn fetch_user_metrics() -> laravel::Result<UserMetrics> {
    let (total, verified, sso) = tokio::try_join!(
        User::query().count(),
        User::query().filter(User::email_verified_at.is_not_null()).count(),
        User::query().filter(User::provider.is_not_null()).count(),
    )?;

    Ok(UserMetrics { total, verified, sso })
}

struct TokenMetrics {
    active: u64,
    expiring_soon: u64,
    expired: u64,
    revoked: u64,
    next_expiring: Option<NextExpiringToken>,
}

async fn fetch_token_metrics(now: Timestamp) -> laravel::Result<TokenMetrics> {
    let soon = now.plus(7.days());

    let (active, expiring_soon, expired, revoked, next_expiring_row) = tokio::try_join!(
        AccessToken::query()
            .filter(AccessToken::revoked_at.is_null() & AccessToken::expires_at.gt(now))
            .count(),
        AccessToken::query()
            .filter(
                AccessToken::revoked_at.is_null() & AccessToken::expires_at.gt(now) & AccessToken::expires_at.le(soon)
            )
            .count(),
        AccessToken::query()
            .filter(AccessToken::revoked_at.is_null() & AccessToken::expires_at.le(now))
            .count(),
        AccessToken::query()
            .filter(AccessToken::revoked_at.is_not_null())
            .count(),
        AccessToken::query()
            .filter(
                AccessToken::revoked_at.is_null() & AccessToken::expires_at.gt(now) & AccessToken::expires_at.le(soon)
            )
            .order_by(AccessToken::expires_at)
            .first(),
    )?;

    let next_expiring = next_expiring_row.map(|token| {
        let days_remaining = now.diff_in_days(&token.expires_at).max(0);
        NextExpiringToken {
            name: token.name,
            days_remaining,
        }
    });

    Ok(TokenMetrics {
        active,
        expiring_soon,
        expired,
        revoked,
        next_expiring,
    })
}

struct LedgerMetrics {
    in_window: u64,
    today: u64,
    bucket_counts: HashMap<String, u64>,
    sources: AuditSourcesData,
    pulse: AuditLedgerPulseData,
}

async fn fetch_ledger_metrics(
    window: Window,
    window_start: Timestamp,
    today_start: Timestamp,
    pulse_start: Timestamp,
    now: &ZonedDateTime,
) -> laravel::Result<LedgerMetrics> {
    let bucket_sql = window.ledger_bucket_sql();

    let (in_window, today, source_action_rows, bucket_rows, pulse_rows, recent_entries) = tokio::try_join!(
        LedgerEntry::query()
            .filter(LedgerEntry::occurred_at.ge(window_start))
            .count(),
        LedgerEntry::query()
            .filter(LedgerEntry::occurred_at.ge(today_start))
            .count(),
        db::table("_ledger_entries")
            .filter(col("occurred_at").ge(window_start))
            .select((
                db::raw!(AssertSqlSafe(LEDGER_SOURCE_SQL)).alias("source"),
                col("action"),
                col("*").count().alias("total"),
            ))
            .group_by([db::raw!(AssertSqlSafe(LEDGER_SOURCE_SQL)), db::raw!("action")])
            .get::<(String, String, i64)>(),
        db::table("_ledger_entries")
            .filter(col("occurred_at").ge(window_start))
            .select((
                db::raw!(AssertSqlSafe(bucket_sql)).alias("bucket"),
                col("*").count().alias("total"),
            ))
            .group_by([db::raw!(AssertSqlSafe(bucket_sql))])
            .get::<(String, i64)>(),
        db::table("_ledger_entries")
            .filter(col("occurred_at").ge(pulse_start))
            .select((
                db::raw!(AssertSqlSafe(LEDGER_DAY_SQL)).alias("day"),
                col("action"),
                col("*").count().alias("total"),
            ))
            .group_by([db::raw!(AssertSqlSafe(LEDGER_DAY_SQL)), db::raw!("action")])
            .get::<(String, String, i64)>(),
        LedgerEntry::query()
            .order_by(LedgerEntry::occurred_at.desc())
            .limit(4)
            .get(),
    )?;

    let bucket_counts = bucket_rows
        .into_iter()
        .map(|(bucket, total)| (bucket, u64::try_from(total).unwrap_or(0)))
        .collect::<HashMap<_, _>>();

    let sources = build_audit_sources(in_window, source_action_rows);
    let pulse_days = build_ledger_pulse_days(now, pulse_rows)?;
    let recent = recent_entries
        .into_iter()
        .map(|entry| {
            let category = LedgerCategory::from_action(&entry.action);
            let object_label = entry.object_label();
            let source = entry.source();
            let relative_time = entry.occurred_at.compact_for_humans();
            let occurred_at = entry.occurred_at.to_string();

            LedgerPulseEntry {
                id: entry.id,
                action: entry.action,
                object_label,
                source,
                category,
                relative_time,
                occurred_at,
            }
        })
        .collect::<Vec<_>>();

    Ok(LedgerMetrics {
        in_window,
        today,
        bucket_counts,
        sources,
        pulse: AuditLedgerPulseData {
            days: pulse_days,
            recent,
        },
    })
}

fn build_audit_sources(total: u64, rows: Vec<(String, String, i64)>) -> AuditSourcesData {
    let mut counts: HashMap<AuditSource, u64> = HashMap::new();
    let mut families_by_source: HashMap<AuditSource, HashMap<String, u64>> = HashMap::new();

    for (raw_source, action, raw_count) in rows {
        let count = u64::try_from(raw_count).unwrap_or(0);
        let source = AuditSource::from_raw(&raw_source);
        *counts.entry(source).or_default() += count;

        let family = match action.split('.').next().filter(|prefix| !prefix.is_empty()) {
            Some(prefix) => format!("{prefix}.*"),
            None => action,
        };
        *families_by_source.entry(source).or_default().entry(family).or_default() += count;
    }

    let slices = AuditSource::ALL
        .into_iter()
        .map(|source| {
            let count = counts.get(&source).copied().unwrap_or(0);
            let percentage = count
                .saturating_mul(100)
                .saturating_add(total / 2)
                .checked_div(total)
                .unwrap_or(0);
            let top_action = families_by_source.get(&source).and_then(|families| {
                families
                    .iter()
                    .max_by(|(left_key, left_count), (right_key, right_count)| {
                        left_count.cmp(right_count).then_with(|| right_key.cmp(left_key))
                    })
                    .map(|(family, _)| family.clone())
            });

            AuditSourceSlice {
                source,
                label: source.label(),
                count,
                percentage,
                top_action,
            }
        })
        .collect();

    AuditSourcesData { total, slices }
}

fn build_ledger_pulse_days(
    now: &ZonedDateTime,
    rows: Vec<(String, String, i64)>,
) -> laravel::Result<Vec<LedgerPulseDay>> {
    let mut totals_by_day: HashMap<String, (u64, u64, u64)> = HashMap::new();
    for (day, action, raw_count) in rows {
        let count = u64::try_from(raw_count).unwrap_or(0);
        let entry = totals_by_day.entry(day).or_default();
        match LedgerCategory::from_action(&action) {
            LedgerCategory::Schema => entry.0 += count,
            LedgerCategory::Access => entry.1 += count,
            LedgerCategory::Tokens => entry.2 += count,
        }
    }

    let start = now.minus(13.days()).start_of_day()?;
    let mut days = Vec::with_capacity(14);
    for offset in 0..14 {
        let dt = start.plus(offset.days());
        let date = dt.format("%Y-%m-%d");
        let (schema, access, tokens) = totals_by_day.get(&date).copied().unwrap_or((0, 0, 0));
        days.push(LedgerPulseDay {
            date,
            label: dt.format("%b %-d"),
            schema,
            access,
            tokens,
        });
    }

    Ok(days)
}

async fn collect_resource_stats(
    resources: &[Resource],
    bindings_by_resource: &HashMap<Uuid, usize>,
    window_start: Timestamp,
    bucket_sql: &'static str,
) -> Vec<ResourceStats> {
    let connection = match db::default_connection() {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!(%error, "Failed to acquire default DB connection for dashboard stats");
            return Vec::new();
        }
    };

    let mut stats = Vec::with_capacity(resources.len());
    for resource in resources {
        let field_bindings = bindings_by_resource.get(&resource.id).copied().unwrap_or(0);
        let has_table = match connection.schema().has_table(&resource.name).await {
            Ok(exists) => exists,
            Err(error) => {
                tracing::warn!(
                    table = %resource.name,
                    %error,
                    "Failed to check resource table existence for dashboard"
                );
                false
            }
        };

        if !has_table {
            stats.push(ResourceStats {
                name: resource.name.clone(),
                provisioned: false,
                total_records: 0,
                added_in_window: 0,
                field_bindings,
                bucket_counts: HashMap::new(),
            });
            continue;
        }

        let (total_result, bucket_result) = tokio::join!(
            db::table(resource.name.as_str())
                .filter(col("deleted_at").is_null())
                .count(),
            db::table(resource.name.as_str())
                .filter(col("deleted_at").is_null() & col("created_at").ge(window_start))
                .select((
                    db::raw!(AssertSqlSafe(bucket_sql)).alias("bucket"),
                    col("*").count().alias("total"),
                ))
                .group_by([db::raw!(AssertSqlSafe(bucket_sql))])
                .get::<(String, i64)>(),
        );

        let total_records = match total_result {
            Ok(count) => count,
            Err(error) => {
                tracing::warn!(
                    table = %resource.name,
                    %error,
                    "Failed to count live records for dashboard"
                );
                0
            }
        };

        let bucket_rows = match bucket_result {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(
                    table = %resource.name,
                    %error,
                    "Failed to query bucketed record counts for dashboard"
                );
                Vec::new()
            }
        };

        let mut bucket_counts = HashMap::with_capacity(bucket_rows.len());
        let mut added_in_window = 0u64;
        for (bucket, raw_total) in bucket_rows {
            let count = u64::try_from(raw_total).unwrap_or(0);
            added_in_window += count;
            bucket_counts.insert(bucket, count);
        }

        stats.push(ResourceStats {
            name: resource.name.clone(),
            provisioned: true,
            total_records,
            added_in_window,
            field_bindings,
            bucket_counts,
        });
    }

    stats
}

fn build_record_activity(
    window: Window,
    bucket_specs: Vec<BucketSpec>,
    resource_stats: &[ResourceStats],
) -> (RecordActivityData, Vec<u64>) {
    let mut series = Vec::new();
    if let Some(first) = resource_stats.first() {
        series.push(ActivitySeriesMeta {
            key: first.name.clone(),
            label: first.name.clone(),
            tone: SeriesTone::Accent,
        });
    }
    if let Some(second) = resource_stats.get(1) {
        series.push(ActivitySeriesMeta {
            key: second.name.clone(),
            label: second.name.clone(),
            tone: SeriesTone::Blue,
        });
    }
    let other_count = resource_stats.len().saturating_sub(2);
    if other_count > 0 {
        series.push(ActivitySeriesMeta {
            key: String::from("__other"),
            label: format!("other ({other_count})"),
            tone: SeriesTone::Muted,
        });
    }

    let mut bucket_totals = Vec::with_capacity(bucket_specs.len());
    let mut buckets = Vec::with_capacity(bucket_specs.len());

    for spec in bucket_specs {
        let mut series_values = BTreeMap::new();
        let mut total = 0u64;

        if let Some(first) = resource_stats.first() {
            let count = sum_bucket_keys(&first.bucket_counts, &spec.sql_keys);
            series_values.insert(first.name.clone(), count);
            total += count;
        }
        if let Some(second) = resource_stats.get(1) {
            let count = sum_bucket_keys(&second.bucket_counts, &spec.sql_keys);
            series_values.insert(second.name.clone(), count);
            total += count;
        }
        if other_count > 0 {
            let count: u64 = resource_stats[2..]
                .iter()
                .map(|stat| sum_bucket_keys(&stat.bucket_counts, &spec.sql_keys))
                .sum();
            series_values.insert(String::from("__other"), count);
            total += count;
        }

        bucket_totals.push(total);
        buckets.push(ActivityBucket {
            key: spec.key,
            label: spec.label,
            tooltip_label: spec.tooltip_label,
            total,
            series: series_values,
        });
    }

    (
        RecordActivityData {
            subtitle: window.activity_subtitle(),
            series,
            buckets,
        },
        bucket_totals,
    )
}

fn sum_bucket_keys(counts: &HashMap<String, u64>, keys: &[String]) -> u64 {
    keys.iter().map(|key| counts.get(key).copied().unwrap_or(0)).sum()
}

fn downsample_to_bars(values: &[u64], bars: usize) -> Vec<u64> {
    if values.is_empty() || bars == 0 {
        return vec![0; bars];
    }
    if values.len() <= bars {
        return values.to_vec();
    }

    let mut result = Vec::with_capacity(bars);
    for idx in 0..bars {
        let start = (idx * values.len()) / bars;
        let end = (((idx + 1) * values.len()) / bars).max(start.saturating_add(1));
        let sum = values.get(start..end).unwrap_or_default().iter().sum();
        result.push(sum);
    }
    result
}

fn build_posture() -> SystemPostureData {
    let charter = auth_gates::charter();
    let app_env = match &laravel::config().app.env {
        Environment::Production => String::from("prod"),
        Environment::Staging => String::from("staging"),
        Environment::Local => String::from("local"),
        Environment::Testing => String::from("test"),
        other => other.to_string(),
    };
    let otel_enabled = laravel::config().section::<OpenTelemetry>().endpoint.is_some();

    SystemPostureData {
        app_env,
        version: env!("CARGO_PKG_VERSION"),
        auth_mode: charter.auth_mode.trim().to_ascii_lowercase(),
        sso_providers: auth_gates::configured_sso_providers(),
        signup_enabled: charter.allows_signup(),
        docs_enabled: !charter.disable_docs,
        openapi_enabled: !charter.disable_openapi,
        otel_enabled,
    }
}
