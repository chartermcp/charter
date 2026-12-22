use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db::{self, AssertSqlSafe, col};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan, Unit, ZonedDateTime};
use serde::Serialize;

use crate::models::{AccessToken, Field, LedgerEntry, Permission, Resource};
use crate::support::api::openapi;
use crate::support::auth_gates;

const RECENT_CHANGES: u64 = 5;
const DAY_BUCKET_SQL: &str = "to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD')";
const HOUR_BUCKET_SQL: &str = "to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24')";
const LEDGER_DAY_SQL: &str = "to_char(occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD')";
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

    const fn record_bucket_sql(self) -> &'static str {
        match self {
            Self::Hours24 => HOUR_BUCKET_SQL,
            Self::Days7 | Self::Days30 | Self::Days90 => DAY_BUCKET_SQL,
        }
    }

    const fn records_delta_label(self) -> &'static str {
        match self {
            Self::Hours24 => "in 24 hours",
            Self::Days7 => "in 7 days",
            Self::Days30 => "in 30 days",
            Self::Days90 => "in 90 days",
        }
    }

    const fn audit_meta(self) -> &'static str {
        match self {
            Self::Hours24 => "All ledger entries in the last 24 hours",
            Self::Days7 => "All ledger entries in the last 7 days",
            Self::Days30 => "All ledger entries in the last 30 days",
            Self::Days90 => "All ledger entries in the last 90 days",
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
            Self::Days90 => build_daily_buckets(now, 90),
        }
    }

    fn activity_subtitle(self, buckets: &[BucketSpec]) -> String {
        let Some(first) = buckets.first() else {
            return String::from("Records created by resource");
        };
        let Some(last) = buckets.last() else {
            return String::from("Records created by resource");
        };

        match self {
            Self::Hours24 => format!(
                "Records created per hour by resource · {}–{}, UTC · {} is the current hour so far",
                first.tooltip_label.trim_end_matches(" UTC"),
                last.tooltip_label.trim_end_matches(" UTC"),
                last.label
            ),
            Self::Days7 | Self::Days30 | Self::Days90 => {
                let range = format_day_range(first, last);
                format!(
                    "Records created per day by resource · {range}, UTC · {} is today so far",
                    last.label
                )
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

fn format_day_range(first: &BucketSpec, last: &BucketSpec) -> String {
    match (first.label.split_once(' '), last.label.split_once(' ')) {
        (Some((first_month, first_day)), Some((last_month, last_day))) if first_month == last_month => {
            format!("{first_month} {first_day}–{last_day}")
        }
        _ => format!("{}–{}", first.label, last.label),
    }
}

struct BucketSpec {
    key: String,
    label: String,
    tooltip_label: String,
    sql_keys: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DashboardResource {
    name: String,
    href: String,
    record_count: u64,
    field_count: usize,
    provisioned: bool,
    enabled: bool,
    read_only: bool,
    allow_anonymous_access: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DashboardTotals {
    resources: usize,
    records: u64,
    active_tokens: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AttentionItem {
    kind: &'static str,
    message: String,
    href: String,
    link_label: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecentChange {
    id: Uuid,
    action: String,
    object_label: String,
    actor: String,
    source: String,
    relative_time: String,
    occurred_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetupProgress {
    has_resource: bool,
    has_fields_attached: bool,
    has_permission: bool,
    has_active_token: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionDetails {
    base_url: String,
    docs_enabled: bool,
    openapi_enabled: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DashboardKpis {
    records: RecordsKpi,
    resources: ResourcesKpi,
    audit_entries: AuditEntriesKpi,
    active_tokens: ActiveTokensKpi,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecordsKpi {
    total: u64,
    added_in_window: u64,
    resource_count: usize,
    delta_label: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResourcesKpi {
    total: usize,
    fields: usize,
    fields_meta: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditEntriesKpi {
    in_window: u64,
    today: u64,
    meta: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ActiveTokensKpi {
    total: u64,
    expiring_soon: u64,
    next_expiring: Option<NextExpiringToken>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NextExpiringToken {
    name: String,
    expires_on: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ActivitySeries {
    key: String,
    label: String,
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
    subtitle: String,
    period_total: u64,
    series: Vec<ActivitySeries>,
    buckets: Vec<ActivityBucket>,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
struct AuditLedgerPulseData {
    days: Vec<LedgerPulseDay>,
}

struct AuditCharts {
    sources: AuditSourcesData,
    pulse: AuditLedgerPulseData,
}

struct TokenStatus {
    active: u64,
    expiring_soon: u64,
    next_expiring_name: Option<String>,
    next_expiring_on: Option<String>,
}

struct CollectedResource {
    item: DashboardResource,
    added_in_window: u64,
    bucket_counts: HashMap<String, u64>,
}

pub async fn index(Query(query): Query<DashboardQuery>) -> laravel::Result<Page> {
    let window = Window::parse(query.window.as_deref());
    let now = laravel::now();
    let now_ts = now.timestamp();
    let today_start = now.start_of_day()?.timestamp();
    let pulse_start = now.minus(13.days()).start_of_day()?.timestamp();
    let (window_start, bucket_specs) = window.start_and_buckets(&now)?;

    let (
        resources,
        fields,
        binding_pairs,
        permissions,
        tokens,
        recent_entries,
        audit_in_window,
        audit_today,
        audit_charts,
    ) = tokio::try_join!(
        Resource::all_live(),
        Field::all_live(),
        fetch_binding_pairs(),
        Permission::query().get(),
        fetch_token_status(now_ts),
        LedgerEntry::query()
            .order_by(LedgerEntry::occurred_at.desc())
            .order_by(LedgerEntry::id.desc())
            .limit(RECENT_CHANGES)
            .get(),
        LedgerEntry::query()
            .filter(LedgerEntry::occurred_at.ge(window_start))
            .count(),
        LedgerEntry::query()
            .filter(LedgerEntry::occurred_at.ge(today_start))
            .count(),
        fetch_audit_charts(window_start, pulse_start, &now),
    )?;

    let live_field_ids: HashSet<Uuid> = fields.iter().map(|field| field.id).collect();
    let live_resource_ids: HashSet<Uuid> = resources.iter().map(|resource| resource.id).collect();
    let mut fields_by_resource: HashMap<Uuid, usize> = HashMap::new();

    for (resource_id, field_id) in binding_pairs {
        if live_resource_ids.contains(&resource_id) && live_field_ids.contains(&field_id) {
            *fields_by_resource.entry(resource_id).or_default() += 1;
        }
    }

    let mut collected = collect_resources(
        &resources,
        &fields_by_resource,
        window_start,
        window.record_bucket_sql(),
    )
    .await;
    collected.sort_by(|left, right| {
        right
            .item
            .record_count
            .cmp(&left.item.record_count)
            .then_with(|| left.item.name.cmp(&right.item.name))
    });

    let record_activity = build_record_activity(window, &bucket_specs, &collected);
    let resource_distribution = build_resource_distribution(&collected);
    let added_in_window = collected.iter().map(|resource| resource.added_in_window).sum();
    let items = collected.into_iter().map(|resource| resource.item).collect::<Vec<_>>();
    let totals = DashboardTotals {
        resources: items.len(),
        records: items.iter().map(|item| item.record_count).sum(),
        active_tokens: tokens.active,
    };

    let attention = attention_items(&items, &tokens);

    let setup = SetupProgress {
        has_resource: !resources.is_empty(),
        has_fields_attached: !fields_by_resource.is_empty(),
        has_permission: permissions
            .iter()
            .any(|permission| live_resource_ids.contains(&permission.resource_id)),
        has_active_token: tokens.active > 0,
    };

    let recent_changes = recent_entries
        .into_iter()
        .map(|entry| {
            let object_label = entry.object_label();
            let actor = entry.actor_label();
            let source = entry.source();
            let relative_time = entry.occurred_at.compact_for_humans();
            let occurred_at = entry.occurred_at.to_string();

            RecentChange {
                id: entry.id,
                action: entry.action,
                object_label,
                actor,
                source,
                relative_time,
                occurred_at,
            }
        })
        .collect::<Vec<_>>();

    let charter = auth_gates::charter();
    let connection = ConnectionDetails {
        base_url: openapi::origin().trim_end_matches('/').to_string(),
        docs_enabled: !charter.disable_docs,
        openapi_enabled: !charter.disable_openapi,
    };

    let kpis = DashboardKpis {
        records: RecordsKpi {
            total: totals.records,
            added_in_window,
            resource_count: totals.resources,
            delta_label: window.records_delta_label(),
        },
        resources: ResourcesKpi {
            total: totals.resources,
            fields: fields.len(),
            fields_meta: fields_meta(&items),
        },
        audit_entries: AuditEntriesKpi {
            in_window: audit_in_window,
            today: audit_today,
            meta: window.audit_meta(),
        },
        active_tokens: ActiveTokensKpi {
            total: tokens.active,
            expiring_soon: tokens.expiring_soon,
            next_expiring: match (tokens.next_expiring_name, tokens.next_expiring_on) {
                (Some(name), Some(expires_on)) => Some(NextExpiringToken { name, expires_on }),
                _ => None,
            },
        },
    };

    Ok(inertia::render(
        "console/dashboard/Index",
        props! {
            window => window.key(),
            resources => items,
            totals => totals,
            attention => attention,
            recentChanges => recent_changes,
            setup => setup,
            connection => connection,
            kpis => kpis,
            recordActivity => record_activity,
            auditSources => audit_charts.sources,
            resourceDistribution => resource_distribution,
            ledgerPulse => audit_charts.pulse,
        },
    ))
}

async fn fetch_binding_pairs() -> laravel::Result<Vec<(Uuid, Uuid)>> {
    db::table("_resource_field")
        .select((col("resource_id"), col("field_id")))
        .get::<(Uuid, Uuid)>()
        .await
}

async fn fetch_token_status(now: Timestamp) -> laravel::Result<TokenStatus> {
    let soon = now.plus(7.days());
    let expiring =
        AccessToken::revoked_at.is_null() & AccessToken::expires_at.gt(now) & AccessToken::expires_at.le(soon);

    let (active, expiring_soon, next_expiring) = tokio::try_join!(
        AccessToken::query()
            .filter(AccessToken::revoked_at.is_null() & AccessToken::expires_at.gt(now))
            .count(),
        AccessToken::query().filter(expiring.clone()).count(),
        AccessToken::query()
            .filter(expiring)
            .order_by(AccessToken::expires_at)
            .order_by(AccessToken::name)
            .first(),
    )?;

    Ok(TokenStatus {
        active,
        expiring_soon,
        next_expiring_name: next_expiring.as_ref().map(|token| token.name.clone()),
        next_expiring_on: next_expiring.map(|token| token.expires_at.format("%b %-d")),
    })
}

async fn collect_resources(
    resources: &[Resource],
    fields_by_resource: &HashMap<Uuid, usize>,
    window_start: Timestamp,
    bucket_sql: &'static str,
) -> Vec<CollectedResource> {
    let connection = match db::default_connection() {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!(%error, "Failed to acquire default DB connection for dashboard resources");
            return resources
                .iter()
                .map(|resource| CollectedResource {
                    item: dashboard_resource(resource, fields_by_resource, false, 0),
                    added_in_window: 0,
                    bucket_counts: HashMap::new(),
                })
                .collect();
        }
    };

    let mut items = Vec::with_capacity(resources.len());
    for resource in resources {
        let provisioned = match connection.schema().has_table(&resource.name).await {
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

        if !provisioned {
            items.push(CollectedResource {
                item: dashboard_resource(resource, fields_by_resource, false, 0),
                added_in_window: 0,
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

        let record_count = match total_result {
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
            added_in_window = added_in_window.saturating_add(count);
            bucket_counts.insert(bucket, count);
        }

        items.push(CollectedResource {
            item: dashboard_resource(resource, fields_by_resource, true, record_count),
            added_in_window,
            bucket_counts,
        });
    }

    items
}

fn dashboard_resource(
    resource: &Resource,
    fields_by_resource: &HashMap<Uuid, usize>,
    provisioned: bool,
    record_count: u64,
) -> DashboardResource {
    DashboardResource {
        href: format!("/console/resources/{}/records", resource.name),
        name: resource.name.clone(),
        record_count,
        field_count: fields_by_resource.get(&resource.id).copied().unwrap_or(0),
        provisioned,
        enabled: resource.enabled,
        read_only: resource.read_only,
        allow_anonymous_access: resource.allow_anonymous_access,
    }
}

fn fields_meta(resources: &[DashboardResource]) -> String {
    if resources.is_empty() {
        return String::from("No resources yet");
    }

    let first = resources[0].field_count;
    if resources.iter().all(|resource| resource.field_count == first) {
        return match first {
            1 => String::from("1 field on each resource"),
            count => format!("{count} fields on each resource"),
        };
    }

    let total_bindings: usize = resources.iter().map(|resource| resource.field_count).sum();
    format!("{total_bindings} field bindings across resources")
}

fn build_record_activity(
    window: Window,
    bucket_specs: &[BucketSpec],
    resources: &[CollectedResource],
) -> RecordActivityData {
    let series = resources
        .iter()
        .map(|resource| ActivitySeries {
            key: resource.item.name.clone(),
            label: resource.item.name.clone(),
        })
        .collect::<Vec<_>>();

    let mut period_total = 0u64;
    let buckets = bucket_specs
        .iter()
        .map(|spec| {
            let mut series_values = BTreeMap::new();
            let mut total = 0u64;
            for resource in resources {
                let count = spec
                    .sql_keys
                    .iter()
                    .map(|key| resource.bucket_counts.get(key).copied().unwrap_or(0))
                    .sum::<u64>();
                series_values.insert(resource.item.name.clone(), count);
                total = total.saturating_add(count);
            }
            period_total = period_total.saturating_add(total);
            ActivityBucket {
                key: spec.key.clone(),
                label: spec.label.clone(),
                tooltip_label: spec.tooltip_label.clone(),
                total,
                series: series_values,
            }
        })
        .collect::<Vec<_>>();

    RecordActivityData {
        subtitle: window.activity_subtitle(bucket_specs),
        period_total,
        series,
        buckets,
    }
}

fn build_resource_distribution(resources: &[CollectedResource]) -> ResourceDistributionData {
    let items = resources
        .iter()
        .map(|resource| ResourceDistributionItem {
            name: resource.item.name.clone(),
            href: resource.item.href.clone(),
            total_records: resource.item.record_count,
            added_in_window: resource.added_in_window,
            field_bindings: resource.item.field_count,
        })
        .collect::<Vec<_>>();

    ResourceDistributionData {
        total_bindings: items.iter().map(|item| item.field_bindings).sum(),
        total_resources: items.len(),
        items,
    }
}

async fn fetch_audit_charts(
    window_start: Timestamp,
    pulse_start: Timestamp,
    now: &ZonedDateTime,
) -> laravel::Result<AuditCharts> {
    let (source_action_rows, pulse_rows) = tokio::try_join!(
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
            .filter(col("occurred_at").ge(pulse_start))
            .select((
                db::raw!(AssertSqlSafe(LEDGER_DAY_SQL)).alias("day"),
                col("action"),
                col("*").count().alias("total"),
            ))
            .group_by([db::raw!(AssertSqlSafe(LEDGER_DAY_SQL)), db::raw!("action")])
            .get::<(String, String, i64)>(),
    )?;

    let total = source_action_rows
        .iter()
        .map(|(_, _, raw_count)| u64::try_from(*raw_count).unwrap_or(0))
        .sum();

    Ok(AuditCharts {
        sources: build_audit_sources(total, source_action_rows),
        pulse: AuditLedgerPulseData {
            days: build_ledger_pulse_days(now, pulse_rows)?,
        },
    })
}

fn build_audit_sources(total: u64, rows: Vec<(String, String, i64)>) -> AuditSourcesData {
    let mut counts: HashMap<AuditSource, u64> = HashMap::new();
    let mut actions_by_source: HashMap<AuditSource, HashMap<String, u64>> = HashMap::new();

    for (raw_source, action, raw_count) in rows {
        let count = u64::try_from(raw_count).unwrap_or(0);
        let source = AuditSource::from_raw(&raw_source);
        *counts.entry(source).or_default() += count;
        *actions_by_source.entry(source).or_default().entry(action).or_default() += count;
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
            let top_action = actions_by_source.get(&source).and_then(|actions| {
                actions
                    .iter()
                    .max_by(|(left_key, left_count), (right_key, right_count)| {
                        left_count.cmp(right_count).then_with(|| right_key.cmp(left_key))
                    })
                    .map(|(action, _)| action.clone())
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

fn attention_items(resources: &[DashboardResource], tokens: &TokenStatus) -> Vec<AttentionItem> {
    let mut items = Vec::new();

    if let Some(name) = &tokens.next_expiring_name {
        let others = tokens.expiring_soon.saturating_sub(1);
        let message = match others {
            0 => format!("\"{name}\" expires within 7 days"),
            1 => format!("\"{name}\" and 1 other token expire within 7 days"),
            count => format!("\"{name}\" and {count} other tokens expire within 7 days"),
        };
        items.push(AttentionItem {
            kind: "expiringTokens",
            message,
            href: String::from("/console/tokens"),
            link_label: "API Tokens →",
        });
    }

    if !resources.is_empty() && tokens.active == 0 {
        items.push(AttentionItem {
            kind: "noActiveTokens",
            message: String::from("There are no active API tokens"),
            href: String::from("/console/tokens"),
            link_label: "API Tokens →",
        });
    }

    for resource in resources.iter().filter(|resource| !resource.provisioned) {
        items.push(AttentionItem {
            kind: "missingTable",
            message: format!("{} is not ready yet", resource.name),
            href: resource.href.clone(),
            link_label: "Open resource →",
        });
    }

    for resource in resources.iter().filter(|resource| !resource.enabled) {
        items.push(AttentionItem {
            kind: "disabledResource",
            message: format!("{} is disabled", resource.name),
            href: resource.href.clone(),
            link_label: "Open resource →",
        });
    }

    items
}
