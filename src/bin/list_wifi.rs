use std::process::ExitCode;

fn main() -> ExitCode {
    let benchmark = matches!(std::env::args().nth(1).as_deref(), Some("--benchmark"));

    let result = run(benchmark);
    if let Err(message) = result {
        eprintln!("{message}");
        return ExitCode::from(1);
    }

    ExitCode::SUCCESS
}

fn run(benchmark: bool) -> Result<(), String> {
    let device = vito_bin::wifi::wifi_device()?;
    let preferred = vito_bin::wifi::preferred_networks(&device)?;
    let available = vito_bin::wifi::available_networks()?;
    let known = vito_bin::wifi::available_known_networks(&preferred, &available)?;

    if !benchmark {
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
