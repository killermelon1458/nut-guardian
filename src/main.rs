mod broker;
mod config;
mod execute;
mod health;
mod incidents;
mod logging;
mod messages;
mod notifier;
mod nut;
mod policy;
mod runtime;
mod store;

use serde_json::{json, Value};
use std::env;
use std::fs::File;
use std::io::{self, BufReader, Write};
use std::path::PathBuf;
use std::sync::Arc;

const HELP: &str = "nut-guardian [--config FILE] [--state DIR] [--runtime DIR] [--logs DIR] COMMAND
Commands: validate [--initial|--observation|--host-deployment], run, run-service SCOPE, status [--json], telemetry, capabilities,
          reset-lockout WORKLOAD, reset-latch RULE, reconcile-ownership WORKLOAD,
          acknowledge-state-loss, retry-shutdown, notify-test ACTION,
          simulate FILE|-, replay FILE|-, version, help";

fn main() -> std::process::ExitCode {
    match cli() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            // A closed standard error must not turn a clean failure into a panic.
            let _ = writeln!(io::stderr(), "nut-guardian: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn cli() -> Result<(), String> {
    let mut args = env::args().skip(1).peekable();
    let mut config = PathBuf::from("/etc/nut-guardian/guardian.toml");
    let mut fallback = PathBuf::from("/usr/local/libexec/nut-guardian/observation.toml");
    let mut paths = runtime::Paths {
        state: "/var/lib/nut-guardian".into(),
        runtime: "/run/nut-guardian".into(),
        logs: "/var/log/nut-guardian".into(),
    };
    while let Some(name) = args.peek() {
        let dest = match name.as_str() {
            "--config" => &mut config,
            "--fallback-config" => &mut fallback,
            "--state" => &mut paths.state,
            "--runtime" => &mut paths.runtime,
            "--logs" => &mut paths.logs,
            _ => break,
        };
        let option = args.next().unwrap();
        *dest = args
            .next()
            .ok_or_else(|| format!("{option} requires a path"))?
            .into();
    }
    let command = args.next().unwrap_or_else(|| "help".into());
    let operand = args.next();
    // Only the root-owned user broker unit supplies a second operand.
    let operator = args.next();
    if args.next().is_some() || (operator.is_some() && command != "broker-serve") {
        return Err("unexpected argument".into());
    }
    let require_none = || {
        if operand.is_none() {
            Ok(())
        } else {
            Err("unexpected argument".to_owned())
        }
    };
    if matches!(command.as_str(), "help" | "--help" | "-h") {
        require_none()?;
        println!("{HELP}");
        return Ok(());
    }
    if matches!(command.as_str(), "version" | "--version") {
        require_none()?;
        println!(
            "{}",
            json!({"version":env!("CARGO_PKG_VERSION"),"arch":env::consts::ARCH,
            "os":env::consts::OS,"binary":env::current_exe().ok(),"config":config,"state":paths.state,
            "runtime":paths.runtime,"logs":paths.logs})
        );
        return Ok(());
    }
    if command == "status" {
        if !matches!(operand.as_deref(), None | Some("--json")) {
            return Err("expected --json".into());
        }
        let mut status: Value =
            runtime::read_json(&paths.runtime.join("status.json")).map_err(|e| e.to_string())?;
        let now = runtime::clock();
        let uptime = status["boot_ms"].as_u64().unwrap_or_default();
        status["status_age_ms"] = json!(now.boot_ms.checked_sub(uptime));
        status["status_boot_matches"] =
            json!(std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
                .ok()
                .is_some_and(|id| Some(id.trim()) == status["state"]["boot_id"].as_str()));
        if operand.is_some() {
            println!("{status}");
        } else {
            println!(
                "{} / {} · {} · {} · communication {} · status age {} ms",
                status["host"],
                status["ups"],
                status["mode"],
                status["phase"],
                status["communication_healthy"],
                status["status_age_ms"]
            );
            if let Some(protection) = status.get("protection") {
                println!("Protection {protection}");
            }
            if let Some(capabilities) = status.get("capabilities") {
                println!("Capabilities {capabilities}");
            }
            if let Some(ms) = status["shutdown_countdown_ms"].as_u64() {
                println!("Shutdown countdown at last sample: {ms} ms");
            }
            if status["recovery_countdowns"]
                .as_object()
                .is_some_and(|value| !value.is_empty())
            {
                println!(
                    "Recovery countdowns at last sample
{}",
                    status["recovery_countdowns"]
                );
            }
            for (heading, key) in [
                ("Active rules", "rules"),
                ("Workloads and recovery", "workloads"),
            ] {
                if let Some(values) = status["state"][key].as_object() {
                    let listed: Vec<_> = values
                        .iter()
                        .filter(|(_, value)| key != "rules" || value["active"] == true)
                        .map(|(id, value)| format!("{id} {value}"))
                        .collect();
                    if !listed.is_empty() {
                        println!("{heading}\n{}", listed.join("\n"));
                    }
                }
            }
        }
        return Ok(());
    }
    if command == "run-service" {
        let scope = operand
            .as_deref()
            .ok_or("expected user or system service scope")?;
        let (profile, problem) = runtime::service_config(&config, &fallback, scope)?;
        return runtime::run_with_warning(Arc::new(profile), &paths, problem);
    }
    if command == "broker-serve" {
        return match (operand.as_deref(), operator.as_deref()) {
            (Some("host"), None) => broker::serve(false, None),
            (Some("trial"), None) => broker::serve(true, None),
            (Some("user-host"), Some(name)) => broker::serve(false, Some(name)),
            (Some("user-trial"), Some(name)) => broker::serve(true, Some(name)),
            (Some("user-host" | "user-trial"), None) => {
                Err("the user broker unit must name its operator account".into())
            }
            _ => Err("expected broker role".into()),
        };
    }
    if command == "broker-trial" {
        require_none()?;
        broker::protect_address_space().map_err(|error| error.to_string())?;
        for operation in [
            broker::Operation::Probe,
            broker::Operation::Request,
            broker::Operation::Request,
        ] {
            broker::request(operation, 2500, true).map_err(|(error, _)| error.to_owned())?;
        }
        println!("Harmless broker authenticated the main process and acknowledged both requests.");
        return Ok(());
    }
    let config = config::load(&config)?;
    match command.as_str() {
        "validate" => {
            match operand.as_deref() {
                Some("--initial") => runtime::dry_only(&config)?,
                Some("--observation") => runtime::observation_only(&config)?,
                Some("--host-deployment") => execute::validate_host_deployment(&config)?,
                None => {}
                _ => return Err("expected --initial, --observation, or --host-deployment".into()),
            }
            println!("Configuration valid ({:?})", config.mode);
        }
        "run" => {
            require_none()?;
            return runtime::run(Arc::new(config), &paths);
        }
        "telemetry" => {
            require_none()?;
            let sample = runtime::sample(&mut runtime::client(&config), config.retries);
            println!("{}", runtime::telemetry(&config, &sample));
            if sample.power().is_none() {
                return Err("NUT telemetry unavailable or invalid".into());
            }
        }
        "capabilities" => {
            require_none()?;
            let list = runtime::client(&config)
                .capabilities()
                .map_err(|e| e.to_string())?;
            println!(
                "{}",
                json!({"ups":config.ups,"beeper_commands":list.iter().filter(|cmd|
                matches!(cmd.as_str(),"beeper.enable"|"beeper.disable"|"beeper.mute")).collect::<Vec<_>>()})
            );
        }
        "notify-test" => {
            execute::test_notification(&config, operand.ok_or("expected notification action")?)?
        }
        "reset-lockout" | "reset-latch" | "reconcile-ownership" => runtime::reset(
            &paths,
            match command.as_str() {
                "reset-lockout" => "workload",
                "reconcile-ownership" => "ownership",
                _ => "rule",
            },
            &operand.ok_or("expected identifier")?,
        )?,
        "retry-shutdown" => {
            require_none()?;
            runtime::reset(&paths, "shutdown_retry", "confirmed")?;
        }
        "acknowledge-state-loss" => {
            require_none()?;
            runtime::reset(&paths, "state_uncertainty", "confirmed")?;
        }
        "replay" | "simulate" => {
            let file = operand.ok_or("expected JSONL path or -")?;
            if file == "-" {
                runtime::replay(&config, io::stdin().lock())?;
            } else {
                runtime::replay(
                    &config,
                    BufReader::new(File::open(file).map_err(|e| e.to_string())?),
                )?;
            }
        }
        _ => return Err("unknown command; see --help".into()),
    }
    Ok(())
}

#[cfg(test)]
mod policy_tests;
