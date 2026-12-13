//! Plain-words schedules for routines: `0 9 * * *` reads 「每天 9:00」 /
//! "Every day at 9:00". Anything without a short phrasing keeps the
//! gateway's own text, so a schedule is never hidden or guessed at. The
//! mobile app's `cron_schedule.dart` follows the same rules.

use chrono::{DateTime, Local};
use serde_json::Value;

/// The parts of a job's schedule as the gateway reports them.
#[derive(Default)]
pub struct ScheduleParts<'a> {
    pub kind: Option<&'a str>,
    pub expr: Option<&'a str>,
    pub minutes: Option<i64>,
    pub run_at: Option<&'a str>,
    /// `schedule_display`, `schedule.display` or a bare string schedule.
    pub raw: &'a str,
}

impl<'a> ScheduleParts<'a> {
    /// Reads a gateway job row.
    pub fn from_job(job: &'a Value) -> Self {
        let schedule = &job["schedule"];
        let raw = job["schedule_display"]
            .as_str()
            .or_else(|| schedule.as_str())
            .or_else(|| schedule["display"].as_str())
            .or_else(|| schedule["expr"].as_str())
            .unwrap_or_default();
        Self {
            kind: schedule["kind"].as_str(),
            expr: schedule["expr"].as_str().or_else(|| schedule.as_str()),
            minutes: schedule["minutes"].as_i64(),
            run_at: schedule["run_at"].as_str(),
            raw,
        }
    }
}

/// The schedule in plain words, in the app's language.
pub fn schedule_words(parts: &ScheduleParts) -> String {
    describe(parts, crate::i18n::is_english())
}

/// The schedule in plain words; [english] picks the language.
pub fn describe(parts: &ScheduleParts, english: bool) -> String {
    let words = Words { english };
    let raw = parts.raw.trim();
    if parts.kind == Some("interval")
        && let Some(minutes) = parts.minutes.filter(|m| *m > 0)
    {
        return words.every(minutes);
    }
    if parts.kind == Some("once")
        && let Some(at) = parts
            .run_at
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
    {
        return words.once(at.with_timezone(&Local));
    }
    if let Some(text) = parts.expr.and_then(|expr| describe_cron(expr, english)) {
        return text;
    }
    describe_cron(raw, english)
        .or_else(|| describe_every(raw, &words))
        .or_else(|| parts.expr.and_then(|expr| describe_every(expr, &words)))
        .unwrap_or_else(|| raw.to_owned())
}

fn describe_every(text: &str, words: &Words) -> Option<String> {
    let rest = text.trim().strip_prefix("every")?.trim();
    let unit = rest.chars().last()?;
    let n: i64 = rest[..rest.len() - unit.len_utf8()].trim().parse().ok()?;
    let scale = match unit {
        'm' => 1,
        'h' => 60,
        'd' => 1440,
        _ => return None,
    };
    (n > 0).then(|| words.every(n * scale))
}

/// A five-field cron expression (or `@daily` and friends) in plain words,
/// or None when it has no short phrasing.
pub fn describe_cron(expression: &str, english: bool) -> Option<String> {
    let words = Words { english };
    let text = expression.trim().to_lowercase();
    match text.as_str() {
        "@hourly" => return Some(words.hourly(0)),
        "@daily" | "@midnight" => return Some(words.daily(&[0], 0)),
        "@weekly" => return Some(words.weekly(&[0], &[0], 0)),
        "@monthly" => return Some(words.monthly(1, &[0], 0)),
        _ => {}
    }
    let fields: Vec<&str> = text.split_whitespace().collect();
    let [minute, hour, day, month, weekday] = fields[..] else {
        return None;
    };
    if month != "*" {
        return None;
    }
    let step = |field: &str| field.strip_prefix("*/")?.parse::<i64>().ok();
    if let Some(n) = step(minute)
        && hour == "*"
        && day == "*"
        && weekday == "*"
    {
        return (1..60).contains(&n).then(|| words.every(n));
    }
    let at = number(minute, 0, 59)?;
    if day == "*" && weekday == "*" {
        if hour == "*" {
            return Some(words.hourly(at));
        }
        if let Some(n) = step(hour)
            && at == 0
        {
            return (1..24).contains(&n).then(|| words.every(n * 60));
        }
    }
    let hours = list(hour, 0, 23)?;
    match (day, weekday) {
        ("*", "*") => Some(words.daily(&hours, at)),
        ("*", _) => Some(words.weekly(&weekdays(weekday)?, &hours, at)),
        (_, "*") => Some(words.monthly(number(day, 1, 31)?, &hours, at)),
        _ => None,
    }
}

fn number(text: &str, min: u32, max: u32) -> Option<u32> {
    text.parse().ok().filter(|v| (min..=max).contains(v))
}

/// `9`, `9,18` or `8-10` as sorted values, or None.
fn list(text: &str, min: u32, max: u32) -> Option<Vec<u32>> {
    let mut values = Vec::new();
    for part in text.split(',') {
        match part.split_once('-') {
            None => values.push(number(part, min, max)?),
            Some((from, to)) => {
                let (from, to) = (number(from, min, max)?, number(to, min, max)?);
                if from > to {
                    return None;
                }
                values.extend(from..=to);
            }
        }
    }
    values.sort_unstable();
    values.dedup();
    (!values.is_empty()).then_some(values)
}

const DAY_NAMES: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// Weekdays 0 (Sunday) to 6, from numbers (7 is Sunday too) or names.
fn weekdays(text: &str) -> Option<Vec<u32>> {
    let mut normalized = text.to_owned();
    for (index, name) in DAY_NAMES.iter().enumerate() {
        normalized = normalized.replace(name, &index.to_string());
    }
    let mut days: Vec<u32> = list(&normalized, 0, 7)?.into_iter().map(|d| d % 7).collect();
    days.sort_unstable();
    days.dedup();
    Some(days)
}

struct Words {
    english: bool,
}

const ZH_DAYS: [&str; 7] = ["日", "一", "二", "三", "四", "五", "六"];
const EN_DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const EN_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const EN_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

impl Words {
    fn times(&self, hours: &[u32], minute: u32) -> String {
        hours
            .iter()
            .map(|h| format!("{h}:{minute:02}"))
            .collect::<Vec<_>>()
            .join(if self.english { ", " } else { "、" })
    }

    fn every(&self, minutes: i64) -> String {
        let en = self.english;
        if minutes % 1440 == 0 {
            return match (minutes / 1440, en) {
                (1, true) => "Every day".into(),
                (1, false) => "每天".into(),
                (n, true) => format!("Every {n} days"),
                (n, false) => format!("每 {n} 天"),
            };
        }
        if minutes % 60 == 0 {
            return match (minutes / 60, en) {
                (1, true) => "Every hour".into(),
                (1, false) => "每小时".into(),
                (n, true) => format!("Every {n} hr"),
                (n, false) => format!("每 {n} 小时"),
            };
        }
        if en {
            format!("Every {minutes} min")
        } else {
            format!("每 {minutes} 分钟")
        }
    }

    fn hourly(&self, minute: u32) -> String {
        match (self.english, minute) {
            (true, m) => format!("Every hour at :{m:02}"),
            (false, 0) => "每小时整点".into(),
            (false, m) => format!("每小时第 {m} 分钟"),
        }
    }

    fn daily(&self, hours: &[u32], minute: u32) -> String {
        let times = self.times(hours, minute);
        if self.english {
            format!("Every day at {times}")
        } else {
            format!("每天 {times}")
        }
    }

    fn weekly(&self, days: &[u32], hours: &[u32], minute: u32) -> String {
        let times = self.times(hours, minute);
        if days.len() == 7 {
            return self.daily(hours, minute);
        }
        if days == [1, 2, 3, 4, 5] {
            return if self.english {
                format!("Weekdays at {times}")
            } else {
                format!("工作日 {times}")
            };
        }
        if days == [0, 6] {
            return if self.english {
                format!("Weekends at {times}")
            } else {
                format!("周末 {times}")
            };
        }
        if self.english {
            let names = match days {
                [day] => EN_DAYS[*day as usize].to_owned(),
                _ => days
                    .iter()
                    .map(|d| EN_SHORT[*d as usize])
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            format!("Every {names} at {times}")
        } else {
            let names: Vec<_> = days.iter().map(|d| ZH_DAYS[*d as usize]).collect();
            format!("每周{} {times}", names.join("、"))
        }
    }

    fn monthly(&self, date: u32, hours: &[u32], minute: u32) -> String {
        let times = self.times(hours, minute);
        if self.english {
            format!("Monthly on the {} at {times}", ordinal(date))
        } else {
            format!("每月 {date} 日 {times}")
        }
    }

    fn once(&self, at: DateTime<Local>) -> String {
        use chrono::{Datelike, Timelike};
        let time = format!("{}:{:02}", at.hour(), at.minute());
        if self.english {
            format!("Once · {} {}, {time}", EN_MONTHS[at.month0() as usize], at.day())
        } else {
            format!("一次 · {}月{}日 {time}", at.month(), at.day())
        }
    }
}

fn ordinal(n: u32) -> String {
    let suffix = match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cron(expr: &str, english: bool) -> String {
        let job = json!({
            "schedule": {"kind": "cron", "expr": expr, "display": expr},
            "schedule_display": expr,
        });
        describe(&ScheduleParts::from_job(&job), english)
    }
    fn zh(expr: &str) -> String {
        cron(expr, false)
    }
    fn en(expr: &str) -> String {
        cron(expr, true)
    }

    #[test]
    fn daily_weekly_weekday_and_weekend_times() {
        assert_eq!(zh("0 9 * * *"), "每天 9:00");
        assert_eq!(en("0 9 * * *"), "Every day at 9:00");
        assert_eq!(zh("0 17 * * 5"), "每周五 17:00");
        assert_eq!(en("0 17 * * 5"), "Every Friday at 17:00");
        assert_eq!(zh("30 8 * * 1-5"), "工作日 8:30");
        assert_eq!(en("30 8 * * MON-FRI"), "Weekdays at 8:30");
        assert_eq!(zh("0 10 * * 0,6"), "周末 10:00");
        assert_eq!(en("0 10 * * 6,7"), "Weekends at 10:00");
        assert_eq!(zh("0 9 * * 1,3,5"), "每周一、三、五 9:00");
        assert_eq!(en("0 9 * * 1,3,5"), "Every Mon, Wed, Fri at 9:00");
        assert_eq!(zh("0 9 * * 7"), "每周日 9:00");
        assert_eq!(zh("0 9 * * 0-6"), "每天 9:00");
    }

    #[test]
    fn several_hours_monthly_hourly_and_steps() {
        assert_eq!(zh("0 9,18 * * *"), "每天 9:00、18:00");
        assert_eq!(en("5 9,18 * * *"), "Every day at 9:05, 18:05");
        assert_eq!(zh("0 9 1 * *"), "每月 1 日 9:00");
        assert_eq!(en("0 9 1 * *"), "Monthly on the 1st at 9:00");
        assert_eq!(en("0 9 22 * *"), "Monthly on the 22nd at 9:00");
        assert_eq!(en("0 9 11 * *"), "Monthly on the 11th at 9:00");
        assert_eq!(zh("0 * * * *"), "每小时整点");
        assert_eq!(zh("15 * * * *"), "每小时第 15 分钟");
        assert_eq!(en("5 * * * *"), "Every hour at :05");
        assert_eq!(zh("*/15 * * * *"), "每 15 分钟");
        assert_eq!(en("0 */2 * * *"), "Every 2 hr");
        assert_eq!(zh("@daily"), "每天 0:00");
        assert_eq!(en("@weekly"), "Every Sunday at 0:00");
    }

    #[test]
    fn interval_and_one_off_jobs() {
        let interval = json!({"schedule": {"kind": "interval", "minutes": 30, "display": "every 30m"}});
        assert_eq!(describe(&ScheduleParts::from_job(&interval), false), "每 30 分钟");
        let hours = json!({"schedule": {"kind": "interval", "minutes": 120}});
        assert_eq!(describe(&ScheduleParts::from_job(&hours), true), "Every 2 hr");
        let bare = json!({"schedule": "every 1d"});
        assert_eq!(describe(&ScheduleParts::from_job(&bare), false), "每天");
        let at = Local::now()
            .with_timezone(&Local)
            .date_naive()
            .and_hms_opt(9, 5, 0)
            .unwrap()
            .and_local_timezone(Local)
            .unwrap();
        let once = json!({"schedule": {"kind": "once", "run_at": at.to_rfc3339()}});
        use chrono::Datelike;
        assert_eq!(
            describe(&ScheduleParts::from_job(&once), false),
            format!("一次 · {}月{}日 9:05", at.month(), at.day())
        );
        assert_eq!(
            describe(&ScheduleParts::from_job(&once), true),
            format!("Once · {} {}, 9:05", EN_MONTHS[at.month0() as usize], at.day())
        );
    }

    #[test]
    fn patterns_without_a_short_phrasing_keep_the_raw_text() {
        assert_eq!(zh("0 9 1 1 *"), "0 9 1 1 *");
        assert_eq!(zh("0 9 1 * 1"), "0 9 1 * 1");
        assert_eq!(zh("15 */2 * * *"), "15 */2 * * *");
        assert_eq!(zh("0 9 L * *"), "0 9 L * *");
        let custom = json!({"schedule_display": "whenever"});
        assert_eq!(describe(&ScheduleParts::from_job(&custom), false), "whenever");
        assert_eq!(describe(&ScheduleParts::from_job(&json!({})), false), "");
    }
}
