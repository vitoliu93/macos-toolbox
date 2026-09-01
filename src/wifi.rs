use crate::logging;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{self, Command};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct NetworkSignal {
    pub ssid: String,
    pub rssi: i32,
}

#[derive(Clone, Debug)]
pub struct BenchmarkRow {
    pub ssid: String,
    pub rssi: i32,
    pub ping_ms: String,
    pub download_mbps: String,
}

pub fn wifi_device() -> Result<String, String> {
    logging::info("wifi.device", "detect start");
    let output = command_output(
        Command::new("system_profiler").arg("SPAirPortDataType"),
        "ERROR: Wi-Fi device not found",
    )?;

    output
        .lines()
        .map(str::trim)
        .filter_map(|line| line.strip_suffix(':'))
        .filter(|line| line.starts_with("en"))
        .map(str::to_owned)
        .next()
        .ok_or_else(|| "ERROR: Wi-Fi device not found".to_owned())
}

pub fn preferred_networks(device: &str) -> Result<Vec<String>, String> {
    logging::info("wifi.preferred", "read start");
    let output = command_output(
        Command::new("networksetup")
            .arg("-listpreferredwirelessnetworks")
            .arg(device),
        "ERROR: No known Wi-Fi networks found",
    )?;

    let networks = output
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();

    if networks.is_empty() {
        return Err("ERROR: No known Wi-Fi networks found".to_owned());
    }

    Ok(networks)
}

pub fn available_networks() -> Result<Vec<NetworkSignal>, String> {
    let operation = logging::operation("wifi.scan", "swift scan");
    let swift_path = temp_swift_path();
    if let Err(err) = fs::write(&swift_path, swift_source()) {
        let message = format!("ERROR: Failed to write Wi-Fi scan script - {err}");
        operation.failure(&message);
        return Err(message);
    }

    let output = match Command::new("swift").arg(&swift_path).output() {
        Ok(output) => output,
        Err(err) => {
            let message = format!("ERROR: Failed to run Wi-Fi scan - {err}");
            operation.failure(&message);
            return Err(message);
        }
    };

    let _ = fs::remove_file(&swift_path);

    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !message.is_empty() {
            operation.failure(&message);
            return Err(message);
        }

        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if !stderr.is_empty() {
            operation.failure(&stderr);
            return Err(stderr);
        }

        let message = "ERROR: Scan failed".to_owned();
        operation.failure(&message);
        return Err(message);
    }

    let signals = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (ssid, rssi) = line.split_once('\t')?;
            Some(NetworkSignal {
                ssid: ssid.to_owned(),
                rssi: rssi.parse().ok()?,
            })
        })
        .collect::<Vec<_>>();

    if signals.is_empty() {
        let message = "ERROR: No available Wi-Fi networks found".to_owned();
        operation.failure(&message);
        return Err(message);
    }

    operation.success(format!("network_count={}", signals.len()));
    Ok(signals)
}

pub fn available_known_networks(
    preferred: &[String],
    available: &[NetworkSignal],
) -> Result<Vec<NetworkSignal>, String> {
    let known = preferred.iter().collect::<std::collections::HashSet<_>>();
    let matches = available
        .iter()
        .filter(|network| known.contains(&network.ssid))
        .cloned()
        .collect::<Vec<_>>();

    if matches.is_empty() {
        return Err("ERROR: No available known Wi-Fi networks found".to_owned());
    }

    Ok(matches)
}

pub fn current_network(device: &str) -> Option<String> {
    let output = Command::new("networksetup")
        .arg("-getairportnetwork")
        .arg(device)
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let value = stdout
        .trim()
        .strip_prefix("Current Wi-Fi Network: ")
        .map(str::to_owned)?;

    if value.is_empty() { None } else { Some(value) }
}

pub fn benchmark_networks(
    device: &str,
    networks: &[NetworkSignal],
) -> Result<Vec<BenchmarkRow>, String> {
    let restore = WifiRestore::new(device.to_owned(), current_network(device));
    let mut rows = Vec::with_capacity(networks.len());

    for network in networks {
        connect(device, &network.ssid)?;
        thread::sleep(Duration::from_secs(5));

        rows.push(BenchmarkRow {
            ssid: network.ssid.clone(),
            rssi: network.rssi,
            ping_ms: ping_avg_ms(),
            download_mbps: download_speed_mbps(),
        });
    }

    drop(restore);
    Ok(rows)
}

fn connect(device: &str, ssid: &str) -> Result<(), String> {
    let operation = logging::operation("wifi.connect", "networksetup");
    let status = Command::new("networksetup")
        .arg("-setairportnetwork")
        .arg(device)
        .arg(ssid)
        .status();
    let status = match status {
        Ok(status) => status,
        Err(err) => {
            let message = format!("ERROR: Failed to switch Wi-Fi - {err}");
            operation.failure(&message);
            return Err(message);
        }
    };

    if status.success() {
        operation.success(format!("status={}", status.code().unwrap_or(-1)));
        Ok(())
    } else {
        let message = format!("ERROR: Failed to switch Wi-Fi - {ssid}");
        operation.failure(format!("status={}", status.code().unwrap_or(-1)));
        Err(message)
    }
}

fn ping_avg_ms() -> String {
    let output = Command::new("ping")
        .arg("-n")
        .arg("-c")
        .arg("5")
        .arg("1.1.1.1")
        .output();

    let Ok(output) = output else {
        return "nan".to_owned();
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .find(|line| line.contains("round-trip"))
        .and_then(|line| line.split('=').nth(1))
        .and_then(|metrics| metrics.trim().split('/').nth(1))
        .map(str::trim)
        .unwrap_or("nan")
        .to_owned()
}

fn download_speed_mbps() -> String {
    let output = Command::new("curl")
        .arg("-L")
        .arg("-o")
        .arg("/dev/null")
        .arg("-s")
        .arg("-w")
        .arg("%{speed_download}")
        .arg("https://speed.hetzner.de/10MB.bin")
        .output();

    let Ok(output) = output else {
        return "0.00".to_owned();
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let bps = stdout.trim().parse::<f64>().unwrap_or(0.0);
    format!("{:.2}", (bps * 8.0) / 1_000_000.0)
}

fn command_output(command: &mut Command, fallback: &str) -> Result<String, String> {
    let operation = logging::operation("external.command", fallback);
    let output = match command.output() {
        Ok(output) => output,
        Err(err) => {
            let message = format!("{fallback}: {err}");
            operation.failure(&message);
            return Err(message);
        }
    };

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
        operation.failure(format!(
            "status={} {fallback}",
            output.status.code().unwrap_or(-1)
        ));
        return Err(fallback.to_owned());
    }

    operation.success(format!(
        "status={} stdout_bytes={} stderr_bytes={}",
        output.status.code().unwrap_or(-1),
        output.stdout.len(),
        output.stderr.len()
    ));
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn swift_source() -> &'static str {
    r#"import Foundation
import CoreWLAN

let wifiClient = CWWiFiClient.shared()
guard let interface = wifiClient.interface() else {
    print("ERROR: No Wi-Fi interface found")
    exit(1)
}

do {
    let networks = try interface.scanForNetworks(withSSID: nil)
    var seen = Set<String>()

    for network in networks.sorted(by: { $0.rssiValue > $1.rssiValue }) {
        let ssid = (network.ssid ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if ssid.isEmpty || seen.contains(ssid) {
            continue
        }
        seen.insert(ssid)
        print("\(ssid)\t\(network.rssiValue)")
    }

    if seen.isEmpty {
        print("ERROR: No available Wi-Fi networks found")
        exit(1)
    }
} catch {
    print("ERROR: Scan failed - \(error)")
    exit(1)
}
"#
}

fn temp_swift_path() -> PathBuf {
    env::temp_dir().join(format!(
        "wifi-scan-{}-{}.swift",
        process::id(),
        unique_suffix()
    ))
}

fn unique_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

struct WifiRestore {
    device: String,
    ssid: Option<String>,
}

impl WifiRestore {
    fn new(device: String, ssid: Option<String>) -> Self {
        Self { device, ssid }
    }
}

impl Drop for WifiRestore {
    fn drop(&mut self) {
        if let Some(ssid) = &self.ssid {
            let _ = Command::new("networksetup")
                .arg("-setairportnetwork")
                .arg(&self.device)
                .arg(ssid)
                .status();
        }
    }
}
