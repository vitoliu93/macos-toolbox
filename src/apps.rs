use crate::logging;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningApp {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RunningProcess {
    localized_name: String,
    bundle_id: Option<String>,
    pid: i32,
    activation_policy: ActivationPolicy,
    bundle_path: Option<String>,
    executable_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AppGroup {
    identity: String,
    display_name: String,
    root_app_path: Option<String>,
    processes: Vec<RunningProcess>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ActivationPolicy {
    Regular,
    Accessory,
    Unknown,
}

const PRESERVED_APP_NAMES: &[&str] = &[
    "AccessibilityUIServer",
    "AirPlayUIAgent",
    "AppSSOAgent",
    "AquaAppearanceHelper",
    "BackgroundTaskManagementAgent",
    "ControlCenter",
    "coreautha",
    "CoreLocationAgent",
    "CoreServicesUIAgent",
    "Dock",
    "Keychain Circle Notification",
    "loginwindow",
    "NotificationCenter",
    "PowerChime",
    "SoftwareUpdateNotificationManager",
    "Spotlight",
    "SystemUIServer",
    "talagentd",
    "TextInputMenuAgent",
    "TextInputSwitcher",
    "UniversalControl",
    "UserNotificationCenter",
    "WallpaperAgent",
    "WiFiAgent",
    "WindowManager",
];

pub fn list_apps() -> Result<Vec<RunningApp>, String> {
    logging::info("apps.scan", "start");
    let processes = running_processes()?;
    let mut names = HashSet::new();
    let mut apps = Vec::new();

    for group in available_groups(processes) {
        if names.insert(group.display_name.clone()) {
            apps.push(RunningApp {
                name: group.display_name,
            });
        }
    }

    logging::info("apps.scan", &format!("success count={}", apps.len()));
    Ok(apps)
}

pub fn read_targets(args: &[String]) -> Result<Vec<String>, String> {
    let mut targets = Vec::new();
    let mut seen = HashSet::new();

    for arg in args {
        push_target(&mut targets, &mut seen, arg);
    }

    if !io::stdin().is_terminal() {
        let mut buffer = String::new();
        io::stdin()
            .read_to_string(&mut buffer)
            .map_err(|err| format!("Error: failed to read stdin: {err}"))?;

        for line in buffer.lines() {
            push_target(&mut targets, &mut seen, line);
        }
    }

    if targets.is_empty() {
        return Err("Error: no input. Provide app names as arguments or pipe data.".to_owned());
    }

    Ok(targets)
}

pub fn quit_apps(targets: &[String]) -> Result<(), String> {
    logging::info(
        "apps.quit.resolve",
        &format!("target_count={}", targets.len()),
    );
    let groups = available_groups(running_processes()?);
    let by_name = groups
        .into_iter()
        .map(|group| (group.display_name.clone(), group))
        .collect::<HashMap<_, _>>();

    let mut missing = Vec::new();
    let mut quit_targets = Vec::new();

    for target in targets {
        match by_name.get(target) {
            Some(group) => {
                if let Some(primary) = primary_process(group) {
                    quit_targets.push(primary.pid.to_string());
                } else {
                    for process in unique_group_processes(group) {
                        quit_targets.push(process.pid.to_string());
                    }
                }
            }
            None => missing.push(target.clone()),
        }
    }

    if !missing.is_empty() {
        return Err(missing
            .into_iter()
            .map(|target| format!("Error: app not found: {target}"))
            .collect::<Vec<_>>()
            .join("\n"));
    }

    swift_output("quit", &quit_targets).map(|_| ())
}

fn running_processes() -> Result<Vec<RunningProcess>, String> {
    let output = swift_output("list", &[])?;
    parse_running_processes(&output)
}

fn available_groups(processes: Vec<RunningProcess>) -> Vec<AppGroup> {
    group_processes(processes)
        .into_iter()
        .filter(|group| !is_preserved_app(&group.display_name))
        .collect()
}

fn group_processes(processes: Vec<RunningProcess>) -> Vec<AppGroup> {
    let mut grouped = HashMap::<String, Vec<RunningProcess>>::new();

    for process in processes {
        grouped
            .entry(process_identity(&process))
            .or_default()
            .push(process);
    }

    let mut groups = grouped
        .into_iter()
        .map(|(identity, processes)| build_group(identity, processes))
        .collect::<Vec<_>>();

    groups.sort_by(|lhs, rhs| {
        lhs.display_name
            .to_lowercase()
            .cmp(&rhs.display_name.to_lowercase())
            .then_with(|| lhs.display_name.cmp(&rhs.display_name))
    });
    groups
}

fn is_preserved_app(display_name: &str) -> bool {
    PRESERVED_APP_NAMES.contains(&display_name)
}

fn build_group(identity: String, mut processes: Vec<RunningProcess>) -> AppGroup {
    processes.sort_by(|lhs, rhs| process_priority(lhs).cmp(&process_priority(rhs)));

    let root_app_path = processes.iter().find_map(root_app_path);
    let display_name = group_display_name(&processes, root_app_path.as_deref());

    AppGroup {
        identity,
        display_name,
        root_app_path,
        processes,
    }
}

fn process_identity(process: &RunningProcess) -> String {
    if let Some(path) = root_app_path(process) {
        return path;
    }

    if let Some(bundle_id) = process.bundle_id.as_deref() {
        return bundle_id.to_owned();
    }

    process.localized_name.clone()
}

fn group_display_name(processes: &[RunningProcess], root_app_path: Option<&str>) -> String {
    if let Some(path) = root_app_path {
        if let Some(name) = app_name_from_path(path) {
            return name;
        }
    }

    processes
        .iter()
        .min_by_key(|process| process_priority(process))
        .map(|process| process.localized_name.clone())
        .unwrap_or_default()
}

fn primary_process(group: &AppGroup) -> Option<&RunningProcess> {
    if let Some(root_path) = group.root_app_path.as_deref() {
        if let Some(process) = group
            .processes
            .iter()
            .filter(|process| process.bundle_path.as_deref() == Some(root_path))
            .min_by_key(|process| process_priority(process))
        {
            return Some(process);
        }
    }

    group
        .processes
        .iter()
        .min_by_key(|process| process_priority(process))
}

fn unique_group_processes(group: &AppGroup) -> Vec<&RunningProcess> {
    let mut seen = HashSet::new();
    let mut processes = Vec::new();

    for process in &group.processes {
        if seen.insert(process.pid) {
            processes.push(process);
        }
    }

    processes
}

fn process_priority(process: &RunningProcess) -> (u8, usize, String, i32) {
    let policy_rank = match process.activation_policy {
        ActivationPolicy::Regular => 0,
        ActivationPolicy::Accessory => 1,
        ActivationPolicy::Unknown => 2,
    };

    (
        policy_rank,
        process.localized_name.chars().count(),
        process.localized_name.to_lowercase(),
        process.pid,
    )
}

fn root_app_path(process: &RunningProcess) -> Option<String> {
    process
        .bundle_path
        .as_deref()
        .and_then(outermost_app_path)
        .or_else(|| {
            process
                .executable_path
                .as_deref()
                .and_then(outermost_app_path)
        })
}

fn outermost_app_path(path: &str) -> Option<String> {
    let mut current = PathBuf::new();

    for component in Path::new(path).components() {
        current.push(component.as_os_str());
        if current
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".app"))
        {
            return Some(current.to_string_lossy().into_owned());
        }
    }

    None
}

fn app_name_from_path(path: &str) -> Option<String> {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.trim_end_matches(".app").to_owned())
        .filter(|name| !name.is_empty())
}

fn push_target(targets: &mut Vec<String>, seen: &mut HashSet<String>, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }

    if seen.insert(trimmed.to_owned()) {
        targets.push(trimmed.to_owned());
    }
}

fn swift_output(command: &str, args: &[String]) -> Result<String, String> {
    let operation = logging::operation(
        "external.swift",
        format!("command={command} arg_count={}", args.len()),
    );
    let swift_path = temp_swift_path();
    if let Err(err) = fs::write(&swift_path, swift_source()) {
        let message = format!("Error: failed to write app script: {err}");
        operation.failure(&message);
        return Err(message);
    }

    let mut swift = Command::new("swift");
    swift.arg(&swift_path).arg(command);
    for arg in args {
        swift.arg(arg);
    }

    let output = match swift.output() {
        Ok(output) => output,
        Err(err) => {
            let message = format!("Error: failed to run swift: {err}");
            operation.failure(&message);
            return Err(message);
        }
    };

    let _ = fs::remove_file(&swift_path);

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if !stderr.is_empty() {
            operation.failure(format!(
                "status={} {stderr}",
                output.status.code().unwrap_or(-1)
            ));
            return Err(stderr);
        }

        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !stdout.is_empty() {
            operation.failure(format!(
                "status={} {stdout}",
                output.status.code().unwrap_or(-1)
            ));
            return Err(stdout);
        }

        let message = "Error: app command failed".to_owned();
        operation.failure(format!(
            "status={} {message}",
            output.status.code().unwrap_or(-1)
        ));
        return Err(message);
    }

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    operation.success(format!(
        "status={} stdout_bytes={} stderr_bytes={}",
        output.status.code().unwrap_or(-1),
        stdout.len(),
        output.stderr.len()
    ));
    Ok(stdout)
}

fn parse_running_processes(output: &str) -> Result<Vec<RunningProcess>, String> {
    let value: Value =
        serde_json::from_str(output).map_err(|err| format!("Error: invalid app list: {err}"))?;
    let entries = value
        .as_array()
        .ok_or_else(|| "Error: invalid app list".to_owned())?;

    let mut processes = Vec::with_capacity(entries.len());
    for entry in entries {
        processes.push(parse_running_process(entry)?);
    }

    Ok(processes)
}

fn parse_running_process(value: &Value) -> Result<RunningProcess, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "Error: invalid app entry".to_owned())?;

    let localized_name = object
        .get("localized_name")
        .and_then(Value::as_str)
        .ok_or_else(|| "Error: app entry missing localized_name".to_owned())?;
    let bundle_id = object
        .get("bundle_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let pid = object
        .get("pid")
        .and_then(Value::as_i64)
        .ok_or_else(|| "Error: app entry missing pid".to_owned())?;
    let activation_policy = object
        .get("activation_policy")
        .and_then(Value::as_str)
        .ok_or_else(|| "Error: app entry missing activation_policy".to_owned())?;
    let bundle_path = object
        .get("bundle_path")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let executable_path = object
        .get("executable_path")
        .and_then(Value::as_str)
        .map(str::to_owned);

    Ok(RunningProcess {
        localized_name: localized_name.to_owned(),
        bundle_id,
        pid: i32::try_from(pid).map_err(|_| "Error: app entry has invalid pid".to_owned())?,
        activation_policy: ActivationPolicy::from_str(activation_policy)?,
        bundle_path,
        executable_path,
    })
}

impl ActivationPolicy {
    fn from_str(value: &str) -> Result<Self, String> {
        match value {
            "regular" => Ok(Self::Regular),
            "accessory" => Ok(Self::Accessory),
            "unknown" => Ok(Self::Unknown),
            _ => Err(format!("Error: invalid activation_policy: {value}")),
        }
    }
}

fn swift_source() -> &'static str {
    r#"import AppKit
import Foundation

func appName(_ app: NSRunningApplication) -> String {
    (app.localizedName ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
}

func policyName(_ policy: NSApplication.ActivationPolicy) -> String {
    switch policy {
    case .regular:
        return "regular"
    case .accessory:
        return "accessory"
    default:
        return "unknown"
    }
}

func jsonNull(_ value: String?) -> Any {
    value ?? NSNull()
}

let command = CommandLine.arguments.dropFirst().first ?? ""
let targets = Array(CommandLine.arguments.dropFirst(2))

let apps = NSWorkspace.shared.runningApplications
    .filter { app in
        !app.isTerminated && app.activationPolicy != .prohibited && !appName(app).isEmpty
    }
    .sorted { lhs, rhs in
        appName(lhs).localizedCaseInsensitiveCompare(appName(rhs)) == .orderedAscending
    }

switch command {
case "list":
    let rows: [[String: Any]] = apps.map { app in
        [
            "localized_name": appName(app),
            "bundle_id": jsonNull(app.bundleIdentifier),
            "pid": Int(app.processIdentifier),
            "activation_policy": policyName(app.activationPolicy),
            "bundle_path": jsonNull(app.bundleURL?.path),
            "executable_path": jsonNull(app.executableURL?.path),
        ]
    }

    let data = try JSONSerialization.data(withJSONObject: rows)
    FileHandle.standardOutput.write(data)
case "quit":
    var missing = [String]()
    var failures = [String]()

    for target in targets {
        guard let pid = Int32(target) else {
            missing.append(target)
            continue
        }

        guard let app = apps.first(where: { $0.processIdentifier == pid }) else {
            missing.append(target)
            continue
        }

        if !app.terminate() {
            failures.append(target)
        }
    }

    for target in missing {
        fputs("Error: app not found: \(target)\n", stderr)
    }

    for target in failures {
        fputs("Error: failed to quit app: \(target)\n", stderr)
    }

    if !missing.isEmpty || !failures.isEmpty {
        exit(1)
    }
default:
    fputs("Error: unknown command: \(command)\n", stderr)
    exit(2)
}
"#
}

fn temp_swift_path() -> PathBuf {
    env::temp_dir().join(format!("apps-{}-{}.swift", process::id(), unique_suffix()))
}

fn unique_suffix() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

#[cfg(test)]
mod tests {
    use super::{
        ActivationPolicy, RunningProcess, app_name_from_path, available_groups, group_processes,
        outermost_app_path, parse_running_processes, primary_process, push_target,
    };
    use std::collections::HashSet;

    #[test]
    fn parses_running_processes_json() {
        let processes = parse_running_processes(
            r#"[{"localized_name":"MonitorControl","bundle_id":"me.guillaumelaurent.MonitorControl","pid":42,"activation_policy":"accessory","bundle_path":"/Applications/MonitorControl.app","executable_path":"/Applications/MonitorControl.app/Contents/MacOS/MonitorControl"}]"#,
        )
        .unwrap();

        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].localized_name, "MonitorControl");
        assert_eq!(
            processes[0].bundle_id.as_deref(),
            Some("me.guillaumelaurent.MonitorControl")
        );
        assert_eq!(processes[0].pid, 42);
        assert_eq!(processes[0].activation_policy, ActivationPolicy::Accessory);
        assert_eq!(
            processes[0].bundle_path.as_deref(),
            Some("/Applications/MonitorControl.app")
        );
    }

    #[test]
    fn finds_outermost_app_path() {
        let path = "/Applications/WeChat.app/Contents/Frameworks/WeChatAppEx Helper.app/Contents/MacOS/Helper";
        assert_eq!(
            outermost_app_path(path).as_deref(),
            Some("/Applications/WeChat.app")
        );
    }

    #[test]
    fn reads_app_name_from_path() {
        assert_eq!(
            app_name_from_path("/Applications/QQ音乐.app").as_deref(),
            Some("QQ音乐")
        );
    }

    #[test]
    fn trims_and_deduplicates_targets() {
        let mut targets = Vec::new();
        let mut seen = HashSet::new();

        push_target(&mut targets, &mut seen, "  WeChat  ");
        push_target(&mut targets, &mut seen, "");
        push_target(&mut targets, &mut seen, "WeChat");
        push_target(&mut targets, &mut seen, "MonitorControl");

        assert_eq!(targets, vec!["WeChat", "MonitorControl"]);
    }

    #[test]
    fn groups_helper_processes_under_root_app() {
        let groups = group_processes(vec![
            process(
                "WeChat",
                101,
                ActivationPolicy::Regular,
                Some("/Applications/WeChat.app"),
                Some("/Applications/WeChat.app/Contents/MacOS/WeChat"),
            ),
            process(
                "WeChatAppEx Helper (Renderer)",
                102,
                ActivationPolicy::Accessory,
                Some("/Applications/WeChat.app"),
                Some(
                    "/Applications/WeChat.app/Contents/Frameworks/WeChatAppEx Helper.app/Contents/MacOS/WeChatAppEx Helper",
                ),
            ),
            process(
                "WeChatAppEx Helper (Renderer)",
                103,
                ActivationPolicy::Accessory,
                Some("/Applications/WeChat.app"),
                Some(
                    "/Applications/WeChat.app/Contents/Frameworks/WeChatAppEx Helper.app/Contents/MacOS/WeChatAppEx Helper",
                ),
            ),
        ]);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].display_name, "WeChat");
        assert_eq!(groups[0].processes.len(), 3);
        assert_eq!(
            primary_process(&groups[0]).map(|process| process.pid),
            Some(101)
        );
    }

    #[test]
    fn available_groups_hide_preserved_apps() {
        let groups = available_groups(vec![
            process(
                "WindowManager",
                301,
                ActivationPolicy::Regular,
                Some("/System/Applications/WindowManager.app"),
                Some("/System/Applications/WindowManager.app/Contents/MacOS/WindowManager"),
            ),
            process(
                "WiFiAgent",
                302,
                ActivationPolicy::Accessory,
                Some("/System/Library/CoreServices/WiFiAgent.app"),
                Some("/System/Library/CoreServices/WiFiAgent.app/Contents/MacOS/WiFiAgent"),
            ),
            process(
                "WeChat",
                303,
                ActivationPolicy::Regular,
                Some("/Applications/WeChat.app"),
                Some("/Applications/WeChat.app/Contents/MacOS/WeChat"),
            ),
        ]);

        let names = groups
            .iter()
            .map(|group| group.display_name.as_str())
            .collect::<Vec<_>>();

        assert_eq!(names, vec!["WeChat"]);
    }

    #[test]
    fn available_groups_keep_non_preserved_grouped_apps() {
        let groups = available_groups(vec![
            process(
                "WeChat",
                401,
                ActivationPolicy::Regular,
                Some("/Applications/WeChat.app"),
                Some("/Applications/WeChat.app/Contents/MacOS/WeChat"),
            ),
            process(
                "WeChatAppEx Helper (Renderer)",
                402,
                ActivationPolicy::Accessory,
                Some("/Applications/WeChat.app"),
                Some(
                    "/Applications/WeChat.app/Contents/Frameworks/WeChatAppEx Helper.app/Contents/MacOS/WeChatAppEx Helper",
                ),
            ),
            process(
                "Cursor",
                403,
                ActivationPolicy::Regular,
                Some("/Applications/Cursor.app"),
                Some("/Applications/Cursor.app/Contents/MacOS/Cursor"),
            ),
        ]);

        let names = groups
            .iter()
            .map(|group| group.display_name.as_str())
            .collect::<Vec<_>>();

        assert_eq!(names, vec!["Cursor", "WeChat"]);
    }

    #[test]
    fn available_groups_preserve_helper_grouping_for_regular_apps() {
        let groups = available_groups(vec![
            process(
                "Bob",
                501,
                ActivationPolicy::Regular,
                Some("/Applications/Bob.app"),
                Some("/Applications/Bob.app/Contents/MacOS/Bob"),
            ),
            process(
                "Bob Networking",
                502,
                ActivationPolicy::Accessory,
                Some("/Applications/Bob.app"),
                Some(
                    "/Applications/Bob.app/Contents/Frameworks/Bob Networking.app/Contents/MacOS/Bob Networking",
                ),
            ),
            process(
                "Bob Graphics and Media",
                503,
                ActivationPolicy::Accessory,
                Some("/Applications/Bob.app"),
                Some(
                    "/Applications/Bob.app/Contents/Frameworks/Bob Graphics and Media.app/Contents/MacOS/Bob Graphics and Media",
                ),
            ),
        ]);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].display_name, "Bob");
        assert_eq!(groups[0].processes.len(), 3);
        assert_eq!(
            primary_process(&groups[0]).map(|process| process.pid),
            Some(501)
        );
    }

    #[test]
    fn falls_back_to_bundle_id_when_no_app_path_exists() {
        let groups = group_processes(vec![
            RunningProcess {
                localized_name: "Cursor Helper (Plugin)".to_owned(),
                bundle_id: Some("com.todesktop.230313mzl4w4u92.helper".to_owned()),
                pid: 201,
                activation_policy: ActivationPolicy::Accessory,
                bundle_path: None,
                executable_path: None,
            },
            RunningProcess {
                localized_name: "Cursor Helper (Plugin)".to_owned(),
                bundle_id: Some("com.todesktop.230313mzl4w4u92.helper".to_owned()),
                pid: 202,
                activation_policy: ActivationPolicy::Accessory,
                bundle_path: None,
                executable_path: None,
            },
        ]);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].display_name, "Cursor Helper (Plugin)");
    }

    fn process(
        localized_name: &str,
        pid: i32,
        activation_policy: ActivationPolicy,
        bundle_path: Option<&str>,
        executable_path: Option<&str>,
    ) -> RunningProcess {
        RunningProcess {
            localized_name: localized_name.to_owned(),
            bundle_id: Some(format!("example.{localized_name}")),
            pid,
            activation_policy,
            bundle_path: bundle_path.map(str::to_owned),
            executable_path: executable_path.map(str::to_owned),
        }
    }
}
