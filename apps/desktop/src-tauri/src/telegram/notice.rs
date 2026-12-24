//! What a turn notice says and how often one may be sent.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use serde::Deserialize;

/// Same pane: at most one notice in this time.
const PANE_GAP: Duration = Duration::from_secs(10);
/// All panes: at most `BURST` notices per `WINDOW`.
const WINDOW: Duration = Duration::from_secs(60);
const BURST: usize = 20;
const MAX_FIELD_CHARS: usize = 60;

/// Sent by the window when an agent finishes its turn in one of its panes.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TurnInput {
    pub agent: String,
    pub pane_key: String,
    pub workspace: Option<String>,
    pub place: String,
}

fn agent_label(agent: &str) -> Option<&'static str> {
    Some(match agent {
        "claude" => "Claude",
        "codex" => "Codex",
        "kiro" => "Kiro",
        "muse" => "Muse",
        "antigravity" => "Antigravity",
        _ => return None,
    })
}

pub(crate) fn is_known_agent(agent: &str) -> bool {
    agent_label(agent).is_some()
}

/// One line, no control characters, bounded length.
fn clean(text: &str) -> String {
    let flat: String =
        text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX_FIELD_CHARS {
        return flat;
    }
    let mut cut: String = flat.chars().take(MAX_FIELD_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// The notice text, or `None` for an unknown agent.
pub fn turn_text(input: &TurnInput) -> Option<String> {
    let agent = agent_label(&input.agent)?;
    let place = clean(&input.place);
    let workspace = input.workspace.as_deref().map(clean).filter(|w| !w.is_empty());
    let location = match (workspace, place.is_empty()) {
        (Some(ws), false) => format!("{ws} · {place}"),
        (Some(ws), true) => ws,
        (None, false) => place,
        (None, true) => "Zu Term".to_owned(),
    };
    Some(format!("✅ {agent} terminó su turno\n{location}"))
}

#[derive(Default)]
pub struct Throttle {
    last_by_pane: HashMap<String, Instant>,
    recent: VecDeque<Instant>,
}

impl Throttle {
    /// Records and allows a notice unless it would flood the chat.
    pub fn allow(&mut self, pane: &str, now: Instant) -> bool {
        if self.last_by_pane.get(pane).is_some_and(|last| now.duration_since(*last) < PANE_GAP) {
            return false;
        }
        while self.recent.front().is_some_and(|first| now.duration_since(*first) >= WINDOW) {
            self.recent.pop_front();
        }
        if self.recent.len() >= BURST {
            return false;
        }
        self.recent.push_back(now);
        self.last_by_pane.retain(|_, last| now.duration_since(*last) < PANE_GAP);
        self.last_by_pane.insert(pane.to_owned(), now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(agent: &str, workspace: Option<&str>, place: &str) -> TurnInput {
        TurnInput {
            agent: agent.into(),
            pane_key: "p1".into(),
            workspace: workspace.map(str::to_owned),
            place: place.into(),
        }
    }

    #[test]
    fn names_the_agent_and_where_it_ran() {
        assert_eq!(
            turn_text(&input("claude", Some("zu-term"), "desktop")).as_deref(),
            Some("✅ Claude terminó su turno\nzu-term · desktop")
        );
        assert_eq!(
            turn_text(&input("antigravity", None, "api")).as_deref(),
            Some("✅ Antigravity terminó su turno\napi")
        );
        assert_eq!(
            turn_text(&input("kiro", Some("  "), "")).as_deref(),
            Some("✅ Kiro terminó su turno\nZu Term")
        );
        assert_eq!(turn_text(&input("rm -rf", None, "x")), None);
    }

    #[test]
    fn flattens_and_shortens_what_the_window_sends() {
        let text =
            turn_text(&input("codex", Some("a\nb\u{1b}[31m"), &"x".repeat(200))).expect("text");
        let location = text.lines().nth(1).expect("location");
        assert!(location.starts_with("a b [31m · "), "{location}");
        assert!(!text.contains('\u{1b}'));
        assert_eq!(location.split(" · ").nth(1).expect("place").chars().count(), MAX_FIELD_CHARS);
    }

    #[test]
    fn limits_notices_per_pane_and_overall() {
        let mut throttle = Throttle::default();
        let start = Instant::now();
        assert!(throttle.allow("a", start));
        assert!(!throttle.allow("a", start + Duration::from_secs(9)));
        assert!(throttle.allow("b", start + Duration::from_secs(1)));
        assert!(throttle.allow("a", start + Duration::from_secs(10)));

        let later = start + Duration::from_secs(120);
        for pane in 0..BURST {
            assert!(throttle.allow(&pane.to_string(), later), "{pane}");
        }
        assert!(!throttle.allow("extra", later));
        assert!(throttle.allow("extra", later + WINDOW));
    }
}
