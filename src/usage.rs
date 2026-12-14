//! Claude와 Codex의 남은 사용량.
//!
//! Codex는 세션 기록(`~/.codex/sessions/**/rollout-*.jsonl`)의 `rate_limits`를,
//! Claude는 CLI 스트림의 `rate_limit_event`를 읽는다. 둘 다 마지막 호출 시점의 값이다.

use crate::context::home;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cmp::Reverse,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Window {
    /// 사용한 비율(0~100). CLI가 알려주지 않으면 비어 있다.
    pub used: Option<f32>,
    /// 한도가 초기화되는 시각(유닉스 초).
    pub resets_at: Option<i64>,
    /// 한도에 걸려 요청이 거절된 상태.
    pub limited: bool,
}

impl Window {
    /// 남은 비율(0~100). 초기화 시각이 지났으면 가득 찬 것으로 본다.
    pub fn remaining(&self, now: i64) -> Option<f32> {
        if self.resets_at.is_some_and(|at| at <= now) {
            return Some(100.0);
        }
        if self.limited {
            return Some(0.0);
        }
        self.used.map(|used| (100.0 - used).clamp(0.0, 100.0))
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Limits {
    /// 5시간 창.
    pub short: Option<Window>,
    /// 주간 창.
    pub week: Option<Window>,
    /// 이 값을 확인한 시각(유닉스 초).
    pub seen_at: Option<i64>,
    pub plan: Option<String>,
}

impl Limits {
    pub fn is_empty(&self) -> bool {
        self.short.is_none() && self.week.is_none()
    }
}

fn codex_home() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".codex"))
}

fn folders(path: &Path) -> Vec<PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// Codex 대화 하나가 지금 쓰고 있는 컨텍스트: (쓴 토큰, 전체 창 크기).
pub fn codex_context(session: &str) -> Option<[u64; 2]> {
    let sessions = codex_home().join("sessions");
    let mut days: Vec<PathBuf> = folders(&sessions)
        .iter()
        .flat_map(|year| folders(year))
        .flat_map(|month| folders(&month))
        .collect();
    days.sort_by(|a, b| b.cmp(a));
    let path = days
        .iter()
        .take(60)
        .filter_map(|day| fs::read_dir(day).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(&format!("{session}.jsonl")))
        })?;
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(512 * 1024)))
        .ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    String::from_utf8_lossy(&bytes)
        .lines()
        .rev()
        .filter(|line| line.contains("\"model_context_window\""))
        .find_map(context_line)
}

fn context_line(line: &str) -> Option<[u64; 2]> {
    let record: Value = serde_json::from_str(line).ok()?;
    let info = &record["payload"]["info"];
    let window = info["model_context_window"].as_u64()?;
    let used = info["last_token_usage"]["total_tokens"].as_u64()?;
    Some([used, window])
}

/// 가장 최근 Codex 세션 기록에서 사용량을 찾는다.
pub fn codex() -> Option<Limits> {
    codex_in(&codex_home().join("sessions"))
}

fn codex_in(sessions: &Path) -> Option<Limits> {
    let mut days: Vec<PathBuf> = folders(sessions)
        .iter()
        .flat_map(|year| folders(year))
        .flat_map(|month| folders(&month))
        .collect();
    days.sort_by(|a, b| b.cmp(a));
    let mut files: Vec<_> = days
        .iter()
        .take(8)
        .filter_map(|day| fs::read_dir(day).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()? != "jsonl" {
                return None;
            }
            Some((entry.metadata().ok()?.modified().ok()?, path))
        })
        .collect();
    files.sort_by_key(|entry| Reverse(entry.0));
    // 최근 기록 중 일부는 한도 창이 비어 있는 다른 종류(예: premium)의 사용량만 담고 있어,
    // 실제 5시간·주간 값이 나올 때까지 더 거슬러 올라간다.
    files
        .iter()
        .take(400)
        .find_map(|(_, path)| codex_file(path))
}

fn codex_file(path: &Path) -> Option<Limits> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(512 * 1024)))
        .ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    String::from_utf8_lossy(&bytes)
        .lines()
        .rev()
        .filter(|line| line.contains("\"used_percent\""))
        .find_map(codex_line)
}

fn codex_line(line: &str) -> Option<Limits> {
    let record: Value = serde_json::from_str(line).ok()?;
    let payload = &record["payload"];
    let limits = [&payload["rate_limits"], &payload["info"]["rate_limits"]]
        .into_iter()
        .find(|value| value.is_object())?;
    let mut output = Limits {
        seen_at: record["timestamp"]
            .as_str()
            .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
            .map(|time| time.timestamp()),
        plan: limits["plan_type"].as_str().map(str::to_owned),
        ..Default::default()
    };
    for (key, first) in [("primary", true), ("secondary", false)] {
        let item = &limits[key];
        let Some(used) = item["used_percent"].as_f64() else {
            continue;
        };
        let window = Window {
            used: Some(used as f32),
            resets_at: item["resets_at"].as_i64(),
            limited: used >= 100.0,
        };
        let short = item["window_minutes"]
            .as_i64()
            .map_or(first, |minutes| minutes <= 24 * 60);
        if short {
            output.short = Some(window);
        } else {
            output.week = Some(window);
        }
    }
    (!output.is_empty()).then_some(output)
}

/// Claude CLI 스트림의 `rate_limit_event.rate_limit_info`를 반영한다.
/// 바뀐 내용이 있으면 true.
pub fn claude_event(current: &mut Limits, info: &Value, now: i64) -> bool {
    let percent = |value: &Value| {
        value
            .as_f64()
            .map(|part| (part * 100.0).clamp(0.0, 100.0) as f32)
    };
    let before = current.clone();
    let mut listed = [false, false];
    for (index, key) in ["five_hour", "seven_day"].into_iter().enumerate() {
        let item = &info["unifiedWindows"][key];
        if !item.is_object() {
            continue;
        }
        listed[index] = true;
        let window = Window {
            used: percent(&item["utilization"]),
            resets_at: item["resetsAt"].as_i64(),
            limited: item["status"] == "rejected",
        };
        if index == 0 {
            current.short = Some(window);
        } else {
            current.week = Some(window);
        }
    }
    // 창별 값이 없으면 지금 걸려 있는 한도 하나만 알려 준다.
    let index = match info["rateLimitType"].as_str() {
        Some("five_hour") => Some(0),
        Some(kind) if kind.starts_with("seven_day") => Some(1),
        _ => None,
    };
    if let Some(index) = index.filter(|index| !listed[*index]) {
        let slot = if index == 0 {
            &mut current.short
        } else {
            &mut current.week
        };
        let previous = slot.unwrap_or_default();
        let resets_at = info["resetsAt"].as_i64().or(previous.resets_at);
        *slot = Some(Window {
            used: percent(&info["utilization"])
                .or(previous.used.filter(|_| resets_at == previous.resets_at)),
            resets_at,
            limited: info["status"] == "rejected",
        });
    }
    if current.is_empty() {
        return false;
    }
    current.seen_at = Some(now);
    *current != before
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn codex_context_reads_the_last_request_and_window() {
        let line = r#"{"payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":2631009},"last_token_usage":{"total_tokens":80241},"model_context_window":258400}}}"#;
        assert_eq!(context_line(line), Some([80241, 258400]));
    }

    #[test]
    fn codex_rollout_line_yields_both_windows() {
        let line = json!({"timestamp":"2026-11-17T08:37:57.997Z","type":"event_msg","payload":{
            "type":"token_count","info":{},
            "rate_limits":{"primary":{"used_percent":92.0,"window_minutes":300,"resets_at":1794921983},
                "secondary":{"used_percent":45.0,"window_minutes":10080,"resets_at":1795424458},
                "plan_type":"plus"}}})
        .to_string();
        let limits = codex_line(&line).unwrap();
        let short = limits.short.unwrap();
        assert_eq!(short.used, Some(92.0));
        assert_eq!(short.remaining(1794921000), Some(8.0));
        assert_eq!(short.remaining(1794921983), Some(100.0));
        assert_eq!(limits.week.unwrap().remaining(0), Some(55.0));
        assert_eq!(limits.plan.as_deref(), Some("plus"));
        assert!(limits.seen_at.is_some());
        assert!(codex_line(r#"{"payload":{"rate_limits":null}}"#).is_none());
    }

    #[test]
    fn codex_session_title_and_forks() {
        let title = crate::agents::codex_title("COZY 게임\n기획", "배경 이미지 3장 생성\n세부 조건");
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        assert_eq!(title, format!("[OCM - COZY 게임 기획 - {date}] 배경 이미지 3장 생성"));
        assert_eq!(crate::agents::codex_title("방", "  "), format!("[OCM - 방 - {date}]"));
        let mut room = crate::store::Room::new("원본".into(), std::env::temp_dir());
        room.codex_sessions.push("01a1e971-79a9-7851-a6da-99ee3c5a1c1a".into());
        let branch = crate::store::branch_shell(&room, None).unwrap();
        assert!(branch.codex_sessions.is_empty());
    }

    #[test]
    fn codex_reads_the_newest_rollout_file() {
        let root = std::env::temp_dir().join(format!("ocm-usage-{}", crate::store::id()));
        let day = root.join("2026/11/17");
        fs::create_dir_all(&day).unwrap();
        fs::write(day.join("rollout-a.jsonl"), "{\"type\":\"other\"}\n").unwrap();
        fs::write(
            root.join("2026/11/17/rollout-b.jsonl"),
            "{\"payload\":{\"rate_limits\":{\"primary\":{\"used_percent\":10.0,\"window_minutes\":300}}}}\n{\"type\":\"tail\"}\n",
        )
        .unwrap();
        let limits = codex_in(&root).unwrap();
        assert_eq!(limits.short.unwrap().used, Some(10.0));
        assert!(limits.week.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn claude_event_reads_windows_and_single_limit() {
        let mut limits = Limits::default();
        assert!(claude_event(
            &mut limits,
            &json!({"status":"allowed","unifiedWindows":{
                "five_hour":{"utilization":0.38,"resetsAt":2000},
                "seven_day":{"utilization":0.5,"resetsAt":9000,"status":"allowed_warning"}}}),
            1000,
        ));
        assert_eq!(limits.short.unwrap().remaining(1000), Some(62.0));
        assert_eq!(limits.week.unwrap().remaining(1000), Some(50.0));

        let mut single = Limits::default();
        assert!(claude_event(
            &mut single,
            &json!({"status":"rejected","rateLimitType":"five_hour","resetsAt":2000}),
            1000,
        ));
        assert_eq!(single.short.unwrap().remaining(1000), Some(0.0));
        assert!(single.week.is_none());
        assert!(!claude_event(&mut Limits::default(), &json!({"status":"allowed"}), 1));
    }
}
