use crate::http::{self, Proxy};
use chrono::{Datelike, Days, NaiveDate, Utc};
use serde_json::Value;
use std::{collections::BTreeMap, time::SystemTime};

const ROUTES: [&str; 4] = [
    "usage/daily-token-usage-breakdown",
    "analytics/daily-workspace-usage-counts",
    "analytics/daily-skill-usage-metrics",
    "analytics/daily-plugin-usage-metrics",
];
const SERIES: [(&str, &str, &str, &str); 6] = [
    ("产品用量", "product_surface_usage_values", "", ""),
    ("模型用量", "models", "model", "credits"),
    ("模型活动", "models", "model", "turns"),
    ("使用端", "clients", "client_id", "turns"),
    (
        "技能",
        "skill_usage_overviews",
        "display_name",
        "invocation_counts",
    ),
    (
        "插件",
        "plugin_usage_overviews",
        "display_name",
        "invocation_counts",
    ),
];

fn range(route: usize) -> std::ops::Range<usize> {
    match route {
        0 => 0..2,
        1 => 2..4,
        2 => 4..5,
        _ => 5..6,
    }
}

fn headers() -> Option<String> {
    let home = std::env::var_os("CODEX_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|root| std::path::PathBuf::from(root).join(".codex"))
        })?;
    let path = home.join("auth.json");
    if path.metadata().ok()?.len() > 256 * 1024 {
        return None;
    }
    let file = std::fs::read(path).ok()?;
    let root: Value = serde_json::from_slice(&file).ok()?;
    let auth = &root["tokens"];
    let token = auth["access_token"].as_str()?;
    let account = auth["account_id"].as_str()?;
    if token.is_empty()
        || token.len() > 16384
        || !token.bytes().all(|b| b.is_ascii_graphic())
        || account.is_empty()
        || account.len() > 128
        || !account
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(format!(
        "Accept: application/json\r\nAuthorization: Bearer {token}\r\nChatGPT-Account-Id: {account}\r\n"
    ))
}

pub fn native(days: u64) -> Result<String, &'static str> {
    if days != 7 && days != 30 {
        return Err("日期范围只能选择 7 或 30 天");
    }
    let end = Utc::now()
        .date_naive()
        .checked_sub_days(Days::new(1))
        .unwrap();
    let start = end.checked_sub_days(Days::new(days - 1)).unwrap();
    let headers = headers().ok_or("未找到有效的 Codex 登录态")?;
    let report = std::thread::scope(|scope| {
        ROUTES
            .iter()
            .enumerate()
            .map(|(route, _)| {
                let headers = &headers;
                scope.spawn(move || read_route(route, start, end, headers))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .enumerate()
            .flat_map(|(route, worker)| {
                worker
                    .join()
                    .unwrap_or_else(|_| Err("查询线程异常退出".to_owned()))
                    .unwrap_or_else(|error| {
                        range(route)
                            .map(|index| format!("{} · {error}", SERIES[index].0))
                            .collect()
                    })
            })
            .collect::<Vec<_>>()
            .join("\r\n\r\n")
    });
    // The service returns whole UTC days. Show their exact East Asia interval.
    let until = end.succ_opt().ok_or("无效的统计日期")?;
    Ok(format!("{start} 08:00 至 {until} 08:00 前（UTC+8）\r\n\r\n{report}"))
}

fn read_route(
    route: usize,
    start: NaiveDate,
    end: NaiveDate,
    headers: &str,
) -> Result<Vec<String>, String> {
    let route_name = ROUTES[route];
    let mut url = url::Url::parse(&format!(
        "https://chatgpt.com/backend-api/wham/{route_name}"
    ))
    .unwrap();
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("start_date", &start.to_string())
            .append_pair("end_date", &end.to_string())
            .append_pair("group_by", "day");
        if route > 0 {
            query.append_pair("workspace_user", "true");
        }
        if route == 2 {
            query.append_pair("top_skill_limit", "10");
        }
        if route == 3 {
            query.append_pair("top_plugin_limit", "10");
        }
    }
    let proxy = crate::update::proxy();
    let response = http::request(
        &url,
        "GET",
        "codex-cli",
        proxy.as_deref().map_or(Proxy::System, Proxy::Named),
        headers,
        &[],
    )
    .map_err(|_| "连接失败，请检查网络或代理".to_owned())?;
    if response.status == 401 {
        return Err("登录已过期，请在 Codex 重新登录".to_owned());
    }
    let bytes = response
        .into_body(4 * 1024 * 1024)
        .map_err(|error| error.to_string())?;
    let data: Value =
        serde_json::from_slice(&bytes).map_err(|_| "接口返回格式无法识别".to_owned())?;
    Ok(range(route)
        .map(|index| {
            parse_series(index, &data, start, end)
                .unwrap_or_else(|error| format!("{} · {error}", SERIES[index].0))
        })
        .collect())
}

fn parse_series(
    index: usize,
    root: &Value,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<String, String> {
    let (title, field, identity, metric) = SERIES[index];
    let invalid = || "接口数据格式不匹配".to_owned();
    let rows = root["data"]
        .as_array()
        .ok_or_else(|| format!("接口缺少 data 数组（字段：{}）", fields(root)))?;
    let unit = match index {
        0 | 1 => match root["units"].as_str() {
            Some("percent") => "%",
            Some("credits") => "credits",
            _ => return Err(invalid()),
        },
        2 | 3 => "轮次",
        _ => "调用次数",
    };
    let mut dates = std::collections::BTreeSet::new();
    let mut totals = BTreeMap::<String, f64>::new();
    for row in rows {
        let date = NaiveDate::parse_from_str(row["date"].as_str().ok_or_else(invalid)?, "%Y-%m-%d")
            .map_err(|_| invalid())?;
        if !(start..=end).contains(&date) {
            continue;
        }
        if !dates.insert(date) {
            return Err("同一日期出现重复数据".to_owned());
        }
        let mut add = |label: &str, value: &Value| {
            let number = value
                .as_f64()
                .or_else(|| value.as_str().and_then(|value| value.parse().ok()));
            let label = label.trim();
            if !label.is_empty()
                && let Some(number) = number.filter(|value| value.is_finite() && *value >= 0.0)
            {
                let label: String = label
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(160)
                    .collect();
                *totals.entry(label).or_default() += number;
            }
        };
        if index == 0 {
            for (key, value) in row[field].as_object().ok_or_else(invalid)? {
                add(
                    if key.starts_with("work_") {
                        "工作"
                    } else {
                        "Codex"
                    },
                    value,
                );
            }
        } else if index == 2 && row[field].as_array().is_none() {
            let records = row["clients"].as_array().ok_or_else(invalid)?;
            for client in records {
                let Some(models) = client["models"].as_array() else {
                    continue;
                };
                for model in models {
                    if let Some(label) = model["model"].as_str() {
                        add(label, &model[metric]);
                    }
                }
            }
        } else {
            for entry in row[field]
                .as_array()
                .ok_or_else(|| format!("日期行缺少 {field} 数组（字段：{}）", fields(row)))?
            {
                let label = entry[identity]
                    .as_str()
                    .filter(|label| !label.is_empty())
                    .or_else(|| match index {
                        4 => entry["skill_name"].as_str(),
                        5 => entry["plugin_name"].as_str(),
                        _ => None,
                    });
                if let Some(label) = label {
                    add(label, &entry[metric]);
                }
            }
        }
    }
    let mut rows = totals.into_iter().collect::<Vec<_>>();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut output = format!("{title} · {} 天有记录 · {unit}", dates.len());
    if rows.is_empty() {
        output.push_str(if index == 2 && !dates.is_empty() {
            "\r\n当前接口未提供按模型拆分的轮次"
        } else {
            "\r\n暂无数据"
        });
    }
    for (label, value) in rows {
        output.push_str(&format!("\r\n{label}   {value:.2}"));
    }
    Ok(output)
}

fn fields(root: &Value) -> String {
    root.as_object().map_or_else(String::new, |value| {
        value
            .keys()
            .filter(|key| {
                key.bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
            })
            .take(24)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    })
}

pub fn summarize(data: &Value) -> String {
    let today: chrono::DateTime<Utc> = SystemTime::now().into();
    let rows = buckets(data, today.date_naive());
    if rows.is_empty() {
        return "Codex 未返回可用的每日用量数据".to_owned();
    }
    let mut sections = Vec::new();
    for days in [7, 30] {
        let start = today
            .date_naive()
            .checked_sub_days(Days::new(days))
            .unwrap();
        let (count, total) = rows
            .range(start..)
            .map(|(_, value)| *value)
            .fold((0, 0u128), |(count, total), value| {
                (count + 1, total + u128::from(value))
            });
        let total = if count > 0 {
            total.to_string()
        } else {
            "—".to_owned()
        };
        sections.push(format!(
            "{days} 天   {total} Token   {count}/{days} 天有记录"
        ));
    }
    for (date, value) in rows.iter().rev().take(30) {
        sections.push(format!("{:02}-{:02}   {value}", date.month(), date.day()));
    }
    sections.join("\r\n")
}

fn buckets(data: &Value, today: NaiveDate) -> BTreeMap<NaiveDate, u64> {
    let mut rows = BTreeMap::new();
    for row in data["dailyUsageBuckets"].as_array().into_iter().flatten() {
        let value = (|| {
            let date = NaiveDate::parse_from_str(row["startDate"].as_str()?, "%Y-%m-%d").ok()?;
            let count = row["tokens"].as_u64()?;
            (date < today).then_some((date, count))
        })();
        if let Some((date, count)) = value {
            rows.entry(date)
                .and_modify(|existing| {
                    if *existing != Some(count) {
                        *existing = None;
                    }
                })
                .or_insert(Some(count));
        }
    }
    rows.into_iter()
        .filter_map(|(date, count)| Some((date, count?)))
        .collect()
}

#[test]
fn daily_data_omits_today_and_conflicting_duplicates() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
    let data = serde_json::json!({"dailyUsageBuckets":[
        {"startDate":"2026-12-12","tokens":11},
        {"startDate":"2026-12-11","tokens":7},
        {"startDate":"2026-12-11","tokens":8},
        {"startDate":"2026-12-08","tokens":30},
        {"startDate":"2026-12-08","tokens":30}
    ]});
    assert_eq!(
        buckets(&data, today).into_values().collect::<Vec<_>>(),
        [30]
    );
}

#[test]
fn newer_activity_payload_keeps_client_turns_when_models_are_absent() {
    let start = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
    let end = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
    let data = serde_json::json!({"data":[{"date":"2026-12-11",
        "clients":[{"client_id":"test-desktop","turns":12}],"totals":{"turns":12}}]});
    let model = parse_series(2, &data, start, end).unwrap();
    let client = parse_series(3, &data, start, end).unwrap();
    assert!(model.contains("当前接口未提供按模型拆分的轮次"));
    assert!(client.contains("test-desktop   12.00"));
}
