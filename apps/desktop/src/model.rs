//! Pure UI model helpers: filtering, source stats, search stale-check, dates.

use std::collections::HashMap;

use chrono::{DateTime, Datelike, Local, Timelike};
use nexthrum_core::MessageListItem;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSummary {
    pub appid: i64,
    pub name: String,
    pub total: usize,
    pub unread: usize,
}

pub fn source_label(appid: i64, names: &HashMap<i64, String>) -> String {
    names
        .get(&appid)
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("App {appid}"))
}

/// Group visible messages by source, most urgent first (unread, total, id).
pub fn source_summaries(
    messages: &[MessageListItem],
    names: &HashMap<i64, String>,
) -> Vec<SourceSummary> {
    let mut totals: HashMap<i64, (usize, usize)> = HashMap::new();
    for message in messages {
        let entry = totals.entry(message.appid).or_insert((0, 0));
        entry.0 += 1;
        if !message.read {
            entry.1 += 1;
        }
    }
    let mut result: Vec<SourceSummary> = totals
        .into_iter()
        .map(|(appid, (total, unread))| SourceSummary {
            appid,
            name: source_label(appid, names),
            total,
            unread,
        })
        .collect();
    result.sort_by(|a, b| {
        b.unread
            .cmp(&a.unread)
            .then(b.total.cmp(&a.total))
            .then(a.appid.cmp(&b.appid))
    });
    result
}

/// Indices of messages to display. Searching uses indices into the search
/// result list; otherwise indices refer to the full snapshot and may be
/// filtered by source. No message bodies are cloned, so large snapshots stay
/// cheap to re-filter.
pub fn visible_indices(
    messages: &[MessageListItem],
    search_len: usize,
    query: &str,
    selected_source: Option<i64>,
) -> Vec<usize> {
    if !query.trim().is_empty() {
        return (0..search_len).collect();
    }
    match selected_source {
        Some(appid) => messages
            .iter()
            .enumerate()
            .filter(|(_, message)| message.appid == appid)
            .map(|(index, _)| index)
            .collect(),
        None => (0..messages.len()).collect(),
    }
}

/// A search response is only valid if it matches the current non-empty input.
pub fn accept_search_result(current_input: &str, result_query: &str) -> bool {
    let current = current_input.trim();
    !current.is_empty() && current == result_query.trim()
}

/// Tracks what the runtime's `active_search` currently holds and whether a
/// debounced query is pending. Used to send exactly one empty `Search` command
/// when the UI clears a query, cancelling any pending timer first.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SearchTracker {
    active: Option<String>,
    pending: Option<String>,
}

impl SearchTracker {
    /// Record the current trimmed non-empty input (or clear pending when empty).
    pub fn note_input(&mut self, trimmed: &str) {
        if trimmed.is_empty() {
            self.pending = None;
        } else {
            self.pending = Some(trimmed.to_string());
        }
    }

    /// Mark a query as accepted by the runtime after `Command::Search` succeeds.
    pub fn mark_sent(&mut self, query: &str) {
        self.pending = None;
        if query.is_empty() {
            self.active = None;
        } else {
            self.active = Some(query.to_string());
        }
    }

    pub fn cancel_pending(&mut self) {
        self.pending = None;
    }

    /// Cancel any pending debounce and return true exactly once when the
    /// runtime still has a non-empty active query that must be cleared with
    /// `Command::Search(String::new())`. Repeated clears return false.
    pub fn take_clear_command(&mut self) -> bool {
        self.pending = None;
        self.active.take().is_some()
    }
}

/// Prevents overlapping settings saves so a single pending preferences slot
/// cannot be overwritten or matched against the wrong `Saved` / `SaveFailed`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SaveGate {
    in_flight: bool,
}

impl SaveGate {
    /// Enter the saving state; returns false if another save is still active.
    pub fn try_start(&mut self) -> bool {
        if self.in_flight {
            false
        } else {
            self.in_flight = true;
            true
        }
    }

    /// Release the saving state after `Saved`, `SaveFailed`, or a local send failure.
    pub fn finish(&mut self) {
        self.in_flight = false;
    }
}

pub fn should_show_onboarding(
    settings_loaded: bool,
    server_url: &str,
    onboarding_dismissed: bool,
) -> bool {
    settings_loaded && server_url.trim().is_empty() && !onboarding_dismissed
}

fn parse_date(raw: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|date| date.with_timezone(&Local))
}

/// `HH:mm` today, `MM-DD HH:mm` same year, `YYYY-MM-DD` otherwise.
pub fn list_time_label(raw: &str, now: DateTime<Local>) -> String {
    let Some(date) = parse_date(raw) else {
        return raw.chars().take(16).collect();
    };
    let time = format!("{:02}:{:02}", date.hour(), date.minute());
    if date.date_naive() == now.date_naive() {
        return time;
    }
    let month_day = format!("{:02}-{:02}", date.month(), date.day());
    if date.year() == now.year() {
        format!("{month_day} {time}")
    } else {
        format!("{:04}-{month_day}", date.year())
    }
}

pub fn full_time_label(raw: &str) -> String {
    match parse_date(raw) {
        Some(date) => date.format("%Y-%m-%d %H:%M:%S").to_string(),
        None => raw.to_string(),
    }
}

/// Single-line preview for compact list rows, character-safe for CJK.
pub fn body_preview(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let mut out: String = collapsed.chars().take(max_chars).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, TimeZone};

    fn message(id: i64, appid: i64, title: &str, read: bool) -> MessageListItem {
        MessageListItem {
            id,
            appid,
            message: format!("body {id}"),
            title: title.to_string(),
            priority: 0,
            date: "2026-01-01T00:00:00Z".to_string(),
            read,
            received_at: String::new(),
        }
    }

    #[test]
    fn sources_use_resolved_names_fallback_and_urgency_sort() {
        let mut names = HashMap::new();
        names.insert(1, "Build".to_string());
        let messages = vec![
            message(1, 1, "a", false),
            message(2, 1, "b", true),
            message(3, 2, "c", false),
            message(4, 2, "d", false),
            message(5, 2, "e", true),
            message(6, 3, "f", false),
        ];
        let sources = source_summaries(&messages, &names);
        assert_eq!(sources[0].appid, 2);
        assert_eq!(sources[0].name, "App 2");
        assert_eq!((sources[0].total, sources[0].unread), (3, 2));
        assert_eq!(sources[1].appid, 1);
        assert_eq!(sources[1].name, "Build");
        assert_eq!(sources[2].appid, 3);
        assert_eq!(source_label(9, &names), "App 9");
    }

    #[test]
    fn search_ignores_source_filter_and_clear_restores_it() {
        let messages = vec![
            message(1, 10, "deploy", false),
            message(2, 20, "other", false),
        ];
        let filtered = visible_indices(&messages, 1, "deploy", Some(20));
        assert_eq!(filtered, vec![0]);
        let restored = visible_indices(&messages, 1, "  ", Some(20));
        assert_eq!(restored, vec![1]);
        let all = visible_indices(&messages, 1, "", None);
        assert_eq!(all, vec![0, 1]);
    }

    #[test]
    fn stale_search_results_are_rejected() {
        assert!(accept_search_result("  deploy ", "deploy"));
        assert!(!accept_search_result("deploy2", "deploy"));
        assert!(!accept_search_result("", "deploy"));
    }

    #[test]
    fn onboarding_waits_for_loaded_settings_and_can_be_dismissed() {
        assert!(!should_show_onboarding(false, "", false));
        assert!(should_show_onboarding(true, "  ", false));
        assert!(!should_show_onboarding(true, "", true));
        assert!(!should_show_onboarding(
            true,
            "https://gotify.example",
            false
        ));
    }

    #[test]
    fn list_time_label_matches_platform_contract() {
        let now = Local.with_ymd_and_hms(2026, 10, 24, 15, 0, 0).unwrap();
        let today = Local.with_ymd_and_hms(2026, 10, 24, 14, 5, 0).unwrap();
        let same_year = Local.with_ymd_and_hms(2026, 10, 22, 14, 5, 0).unwrap();
        let older = Local.with_ymd_and_hms(2024, 10, 22, 14, 5, 0).unwrap();
        assert_eq!(list_time_label(&today.to_rfc3339(), now), "14:05");
        assert_eq!(list_time_label(&same_year.to_rfc3339(), now), "10-22 14:05");
        assert_eq!(list_time_label(&older.to_rfc3339(), now), "2024-10-22");
        assert_eq!(
            list_time_label("not-a-date-but-longer", now),
            "not-a-date-but-l"
        );
    }

    #[test]
    fn preview_is_char_safe_for_cjk() {
        let text = "部署完成\n服务已重启，所有健康检查通过";
        let preview = body_preview(text, 6);
        assert_eq!(preview, "部署完成 服…");
        assert_eq!(body_preview("short", 20), "short");
    }

    #[test]
    fn clearing_active_search_sends_empty_command_once_and_cancels_pending() {
        let mut tracker = SearchTracker::default();
        tracker.note_input("deploy");
        tracker.mark_sent("deploy");
        assert_eq!(tracker.active.as_deref(), Some("deploy"));
        tracker.note_input("deploy2");
        assert_eq!(tracker.pending.as_deref(), Some("deploy2"));
        assert!(tracker.take_clear_command());
        assert_eq!(tracker.pending, None);
        assert_eq!(tracker.active, None);
        assert!(!tracker.take_clear_command());
    }

    #[test]
    fn clearing_unsent_pending_search_does_not_send_empty_command() {
        let mut tracker = SearchTracker::default();
        tracker.note_input("deploy");
        tracker.note_input("");
        assert!(!tracker.take_clear_command());
        assert_eq!(tracker.pending, None);
        assert_eq!(tracker.active, None);
        tracker.note_input("x");
        tracker.mark_sent("x");
        assert!(tracker.take_clear_command());
        assert!(!tracker.take_clear_command());
    }

    #[test]
    fn save_gate_blocks_overlapping_saves_until_finished() {
        let mut gate = SaveGate::default();
        assert!(gate.try_start());
        assert!(!gate.try_start());
        gate.finish();
        assert!(gate.try_start());
        gate.finish();
        assert!(!gate.in_flight);
    }
}
