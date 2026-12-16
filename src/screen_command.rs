//! The compatibility daemon handles setup, metadata and enumeration itself.
//! None of those requests starts a display or acquires a control session.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Other,
    Discovery,
    Control,
}

pub(super) fn classify(command: &str) -> Kind {
    let gateway = command.contains("cua-driver") && command.contains("--socket");
    let helper = command.contains("lite-control");
    if !gateway && !helper {
        return Kind::Other;
    }
    let mut found = false;
    let mut words = command
        .split(|ch: char| {
            ch.is_ascii_whitespace() || matches!(ch, '\'' | '"' | ';' | '&' | '|' | '(' | ')')
        })
        .filter(|s| !s.is_empty());
    while let Some(word) = words.next() {
        let basename = word.rsplit(['/', '\\']).next().unwrap_or(word);
        let mut rest = words.clone();
        let discovery = match basename {
            "cua-driver" | "cua-driver.exe" if gateway => match rest.next() {
                Some("serve" | "status" | "stop" | "mcp") => true,
                Some("call") => matches!(
                    rest.next(),
                    Some(
                        "list_windows"
                            | "list_apps"
                            | "start_session"
                            | "end_session"
                            | "get_session"
                            | "get_config"
                            | "set_config"
                            | "set_agent_cursor_enabled"
                    )
                ),
                _ => false,
            },
            "lite-control" | "lite-control.exe" if helper => matches!(
                rest.next(),
                Some("windows" | "status" | "displays" | "peek" | "help" | "version" | "diagnose")
            ),
            _ => continue,
        };
        if !discovery {
            return Kind::Control;
        }
        found = true;
    }
    if found {
        Kind::Discovery
    } else {
        Kind::Control
    }
}

pub(super) fn interrupt(command: &str) -> bool {
    let mut words = command.split_whitespace();
    matches!(
        words.next().and_then(|s| s.rsplit(['/', '\\']).next()),
        Some("lite-control" | "lite-control.exe")
    ) && matches!(words.next(), Some("stop" | "pause" | "takeback"))
}

pub(super) fn safe_start(command: &str) -> bool {
    matches!(
        command.trim(),
        "lite-control start"
            | "lite-control start --virtual"
            | "lite-control.exe start"
            | "lite-control.exe start --virtual"
    )
}

pub(super) fn observation(command: &str) -> bool {
    safe_start(command)
        || command.split_whitespace().any(|word| {
            matches!(
                word.trim_matches(['\'', '"']),
                "get_window_state"
                    | "get_desktop_state"
                    | "capture"
                    | "inspect"
                    | "observe"
                    | "start"
            )
        })
}

pub(super) fn released(result: Option<&serde_json::Value>, acquiring: bool) -> bool {
    let Some(value) = result else {
        return acquiring;
    };
    if matches!(value["exit_code"].as_i64(), Some(124 | 130))
        || acquiring && value["exit_code"] != 0
    {
        return true;
    }
    value["output"]
        .as_str()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .is_some_and(|v| v["ok"] == true && v["stopped"] == true)
}
