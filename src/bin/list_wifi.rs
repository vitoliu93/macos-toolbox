fn main() -> std::process::ExitCode {
    vito_bin::logging::run("list_wifi", execute)
}

fn execute() -> i32 {
    let benchmark = matches!(
        vito_bin::logging::args().next().as_deref(),
        Some("--benchmark")
    );
    vito_bin::logging::info("wifi.run", &format!("benchmark={benchmark}"));

    let result = run(benchmark);
    if let Err(message) = result {
        vito_bin::logging::error("wifi.run", "failed; see stderr");
        eprintln!("{message}");
        return 1;
    }

    0
}

fn run(benchmark: bool) -> Result<(), String> {
    let device = vito_bin::wifi::wifi_device()?;
    let preferred = vito_bin::wifi::preferred_networks(&device)?;
    let available = vito_bin::wifi::available_networks()?;
    let known = vito_bin::wifi::available_known_networks(&preferred, &available)?;

    if !benchmark {
        vito_bin::logging::info("wifi.list", &format!("success count={}", known.len()));
        for network in known {
            println!("{}", network.ssid);
        }
        return Ok(());
    }

    println!(
        "{:<32} {:<6} {:<10} {:<8}",
        "SSID", "RSSI", "Ping(ms)", "Down(Mb)"
    );
    println!(
        "{:<32} {:<6} {:<10} {:<8}",
        "--------------------------------", "------", "----------", "--------"
    );

    for row in vito_bin::wifi::benchmark_networks(&device, &known)? {
        println!(
            "{:<32} {:<6} {:<10} {:<8}",
            row.ssid, row.rssi, row.ping_ms, row.download_mbps
        );
    }

    Ok(())
}
