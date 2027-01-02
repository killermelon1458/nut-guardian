//! Short, readable notification text. Full evidence stays in the local logs.
use crate::{config::Severity, policy::Pick};
use serde_json::Value;

pub struct Message {
    pub title: String,
    pub body: String,
}

pub fn duration(ms: u64) -> String {
    let secs = ms / 1000;
    match secs {
        0..=119 => format!("{secs} s"),
        120..=7199 => format!("{} min", secs / 60),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}

fn capability(name: &str) -> &str {
    match name {
        "host_shutdown" => "shutdown protection",
        "pushover" => "Pushover alerts",
        "email" => "email alerts",
        "notifications" => "notifications",
        "beeper" => "UPS alarm control",
        "preparation" => "shutdown preparation",
        "recovery" => "automatic recovery",
        "mitigation" => "load mitigation",
        "exec" => "custom commands",
        other => other,
    }
}

fn reason(name: &str, detail: &str) -> String {
    let text = match detail {
        "broker response unavailable" => "The shutdown helper did not answer in time.",
        "root broker socket unavailable" => "The shutdown helper cannot be reached.",
        "broker rejected peer or operation" => "The shutdown helper refused Guardian.",
        "" => return String::new(),
        _ if name == "host_shutdown" => "The shutdown helper check failed.",
        _ => "Its check failed.",
    };
    text.into()
}

/// One line with the power state and the main readings, omitting unknown values.
fn readings(context: &Value) -> String {
    let outage = context["outage_elapsed_ms"].as_u64();
    let power = match (context["power"].as_str(), outage) {
        (Some("online"), _) => "On utility power".to_owned(),
        (Some("battery"), Some(elapsed)) if elapsed >= 1000 => {
            format!("On battery for {}", duration(elapsed))
        }
        (Some("battery"), _) => "On battery".to_owned(),
        _ => match context["last_confirmed_power"].as_str() {
            Some("battery") => "No UPS data, last seen on battery".to_owned(),
            Some("online") => "No UPS data, last seen on utility power".to_owned(),
            _ => "No UPS data".to_owned(),
        },
    };
    let value = |key: &str| {
        let value = &context["readings"][key]["value"];
        value
            .as_f64()
            .or_else(|| value.as_str()?.parse::<f64>().ok())
    };
    let mut parts = Vec::new();
    if let Some(charge) = value("battery.charge") {
        parts.push(format!("charge {charge:.0}%"));
    }
    if let Some(load) = value("ups.load") {
        parts.push(format!("load {load:.0}%"));
    }
    if let Some(runtime) = value("battery.runtime").filter(|secs| *secs >= 0.0) {
        parts.push(format!(
            "about {} left",
            duration((runtime * 1000.0) as u64)
        ));
    }
    if parts.is_empty() {
        format!("{power}.")
    } else {
        format!("{power}: {}.", parts.join(", "))
    }
}

/// Title and explanation for events that Guardian itself defines.
fn built_in(rule: &str, context: &Value, simulated: bool) -> Option<(String, String)> {
    let mut parts = rule.split(':');
    let first = parts.next()?;
    let lifecycle = first == "lifecycle";
    let event = if lifecycle { parts.next()? } else { first };
    let detail = parts.next().unwrap_or_default();
    let notice = |name: &str| context["protection_notices"][name].clone();
    let text = |title: &str, body: &str| Some((title.to_owned(), body.to_owned()));
    if let Some(name) = first
        .strip_suffix("_unavailable")
        .filter(|name| capability(name) != *name || *name == "notifications")
    {
        let notice = notice(name);
        let label = capability(name);
        let lasted = duration(notice["duration_ms"].as_u64().unwrap_or(0));
        let why = reason(name, notice["detail"].as_str().unwrap_or_default());
        let effect = if name == "host_shutdown" {
            "Guardian cannot confirm that it can shut down this host."
        } else {
            "Guardian cannot use this function."
        };
        let state = match notice["kind"].as_str() {
            Some("recurring") => {
                let count = notice["failed_checks"].as_u64().unwrap_or(0);
                return text(
                    &format!("{label} unreliable"),
                    format!("Checks keep failing briefly and recovering ({count} failed). {why}")
                        .trim(),
                );
            }
            Some("outage") => "The host may be on battery. Be ready to shut it down by hand.",
            Some("reminder") => "This is a reminder.",
            _ => "Guardian keeps retrying.",
        };
        let title = match notice["kind"].as_str() {
            Some("outage") => format!("{label} UNAVAILABLE during outage"),
            Some("reminder") => format!("{label} still unavailable"),
            _ => format!("{label} unavailable"),
        };
        let time = match notice["kind"].as_str() {
            Some("sustained" | "reminder") => format!("Failing for {lasted}. "),
            _ => String::new(),
        };
        return Some((title, format!("{effect} {time}{why} {state}")));
    }
    if !lifecycle
        && !matches!(
            event,
            "shutdown_terminal_failure"
                | "shutdown_progress_unconfirmed"
                | "safety_state_uncertain"
        )
    {
        return None; // A rule from the profile, whatever its name.
    }
    match event {
        "protection_restored" => {
            let notice = notice(detail);
            let count = notice["failed_checks"].as_u64().unwrap_or(0);
            let lasted = duration(notice["duration_ms"].as_u64().unwrap_or(0));
            Some((
                format!("{} restored", capability(detail)),
                format!(
                    "Working normally again. The problem lasted {lasted} with {count} failed check{}.",
                    if count == 1 { "" } else { "s" }
                ),
            ))
        }
        "guardian_startup" => {
            let protection = match context["protection"]["effective"].as_str() {
                Some("live") => "Shutdown protection is active.",
                Some("simulated") => "Shutdown is simulated only.",
                _ if context["protection"]["requested"] == "live" => {
                    "Shutdown protection is still being checked."
                }
                _ => "Shutdown protection is off.",
            };
            text("Guardian started", protection)
        }
        "startup_after_commitment" => text(
            "started after an earlier shutdown",
            "Guardian had committed to a shutdown before this start.",
        ),
        "preparation_started" => text("preparing to shut down", "The outage is continuing."),
        "shutdown_committed" if simulated => text(
            "simulated shutdown",
            "Shutdown was simulated. The host stays on.",
        ),
        "shutdown_committed" => text(
            "shutting down now",
            "Guardian is shutting down this host to protect it.",
        ),
        "low_battery" => text("UPS battery low", ""),
        "utility_restored" => text("utility power restored", ""),
        "shutdown_terminal_failure" => text(
            "SHUTDOWN FAILED",
            "Guardian could not shut down this host. Shut it down by hand now.",
        ),
        "shutdown_progress_unconfirmed" => text(
            "SHUTDOWN STUCK",
            "The shutdown request was accepted but the host is still running. Check it now.",
        ),
        "safety_state_uncertain" => text(
            "saved state uncertain",
            "Guardian could not confirm its state from before a restart. Automatic recovery is paused until you review it.",
        ),
        _ => None,
    }
}

fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub fn render(
    template: &str,
    host: &str,
    ups: &str,
    pick: &Pick,
    context: &Value,
    simulated: bool,
) -> Message {
    let severity = match pick.severity {
        Severity::Critical => "critical",
        Severity::Warning => "warning",
        Severity::Info => "info",
        Severity::Debug => "debug",
    };
    let known = built_in(&pick.rule, context, simulated);
    let reading = readings(context);
    let summary = match &known {
        Some((_, text)) if !text.is_empty() => format!("{text}\n{reading}"),
        _ => reading,
    };
    let rule = sentence(&pick.rule.replace(['_', '-'], " "));
    let template = match (template.is_empty(), &known) {
        (false, _) => template.to_owned(),
        (true, Some(_)) => "{summary}".into(),
        (true, None) => format!("{rule}.\n{{summary}}"),
    };
    // Older templates ask for {snapshot}, which used to be raw JSON.
    let body = template
        .replace("{host}", host)
        .replace("{ups}", ups)
        .replace("{rule}", &pick.rule)
        .replace("{action}", &pick.action)
        .replace("{severity}", severity)
        .replace("{snapshot}", &summary)
        .replace("{summary}", &summary);
    let (title, body) = match known {
        Some((title, _)) => (title, body),
        // The first line of a longer policy message is its headline.
        None => match body.split_once('\n') {
            Some((line, rest)) if !rest.trim().is_empty() && line.chars().count() <= 80 => {
                (line.trim_end_matches('.').to_owned(), rest.to_owned())
            }
            _ => (rule, body),
        },
    };
    Message {
        title: format!("{host}: {title}"),
        body: body.trim().chars().take(1000).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn context() -> Value {
        json!({"power":"online","last_confirmed_power":"online","outage_elapsed_ms":null,
            "readings":{"battery.charge":{"value":100.0},"ups.load":{"value":60},
                "battery.runtime":{"value":464.0},"input.voltage":{"value":null}},
            "protection":{"effective":"live","requested":"live"},
            "previous_boot_evidence":{"boot_id":"SECRET-EVIDENCE"},
            "protection_notices":{"host_shutdown":{"kind":"sustained","duration_ms":75_000,
                "failed_checks":6,"detail":"broker response unavailable"}}})
    }
    fn pick(rule: &str) -> Pick {
        Pick {
            incident: "0123-boot".into(),
            rule: rule.into(),
            action: "page".into(),
            severity: Severity::Critical,
        }
    }
    fn show(template: &str, rule: &str, context: &Value) -> Message {
        render(template, "site", "ups1", &pick(rule), context, false)
    }

    #[test]
    fn protection_messages_are_readable_and_complete() {
        let message = show("{summary}", "host_shutdown_unavailable", &context());
        assert_eq!(message.title, "site: shutdown protection unavailable");
        assert_eq!(
            message.body,
            "Guardian cannot confirm that it can shut down this host. Failing for 75 s. \
             The shutdown helper did not answer in time. Guardian keeps retrying.\n\
             On utility power: charge 100%, load 60%, about 7 min left."
        );
        let mut outage = context();
        outage["power"] = json!("battery");
        outage["outage_elapsed_ms"] = json!(31_000);
        outage["protection_notices"]["host_shutdown"]["kind"] = json!("outage");
        let message = show("", "host_shutdown_unavailable:outage", &outage);
        assert!(message.title.contains("UNAVAILABLE during outage"));
        assert!(message.body.contains("by hand") && message.body.contains("On battery for 31 s"));
        let message = show(
            "",
            "lifecycle:protection_restored:host_shutdown",
            &context(),
        );
        assert_eq!(message.title, "site: shutdown protection restored");
        assert!(message.body.contains("lasted 75 s with 6 failed checks."));
    }

    #[test]
    fn every_built_in_event_is_short_and_free_of_raw_data() {
        for rule in [
            "host_shutdown_unavailable",
            "email_unavailable",
            "pushover_unavailable:outage",
            "safety_state_uncertain",
            "lifecycle:guardian_startup",
            "lifecycle:startup_after_commitment",
            "lifecycle:preparation_started:outage_prep",
            "lifecycle:shutdown_committed:sustained_outage",
            "lifecycle:low_battery:low_battery",
            "lifecycle:protection_restored:email",
            "shutdown_terminal_failure:low_battery:series-2",
            "shutdown_progress_unconfirmed:low_battery:series-1",
        ] {
            // Both the new placeholder and the one in existing profiles.
            for template in ["", "{summary}", "{snapshot}"] {
                for context in [context(), Value::Null] {
                    let message = show(template, rule, &context);
                    assert!(message.title.len() <= 70, "{}", message.title);
                    assert!(message.body.len() <= 320, "{}", message.body);
                    for raw in ["{", "}", "_", "null", "EVIDENCE", "0123-boot", "series"] {
                        assert!(
                            !message.title.contains(raw) && !message.body.contains(raw),
                            "{rule} contains {raw}: {} / {}",
                            message.title,
                            message.body
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn policy_messages_use_their_first_line_as_the_title() {
        let message = show("Utility power lost.\n{summary}", "utility_lost", &context());
        assert_eq!(message.title, "site: Utility power lost");
        assert!(message.body.starts_with("On utility power"));
        let message = show("", "room_too_hot", &context());
        assert_eq!(message.title, "site: Room too hot");
        let message = show("One line on {host}", "any_rule", &context());
        assert_eq!(message.title, "site: Any rule");
        assert_eq!(message.body, "One line on site");
    }

    #[test]
    fn simulated_commitment_never_claims_a_shutdown() {
        let rule = pick("lifecycle:shutdown_committed:outage");
        let message = render("{summary}", "site", "ups1", &rule, &context(), true);
        assert!(message.title.contains("simulated") && message.body.contains("stays on"));
    }
}
