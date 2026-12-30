//! Local end-to-end microphone check. Only measurements go to stdout.
fn main() -> anyhow::Result<()> {
    let choice = match std::env::args().nth(1).as_deref() {
        Some("--usb") => "rubylight",
        Some("--steam") => "steam",
        None => "auto",
        _ => anyhow::bail!("usage: mic_probe [--usb | --steam]"),
    };
    let report = butterpollo_win_io::audio_route::mic_check::run(choice);
    println!("{}", serde_json::to_string(&report)?);
    anyhow::ensure!(report.error.is_none(), "Microphone test failed");
    anyhow::ensure!(!report.clipped, "Lower the recording level and test again");
    Ok(())
}
