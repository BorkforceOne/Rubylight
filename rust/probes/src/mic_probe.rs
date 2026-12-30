//! Local end-to-end microphone check. Only measurements go to stdout.
fn main() -> anyhow::Result<()> {
    let report = butterpollo_win_io::audio_route::mic_check::run();
    println!("{}", serde_json::to_string(&report)?);
    anyhow::ensure!(report.error.is_none(), "Microphone test failed");
    anyhow::ensure!(!report.clipped, "Lower the recording level and test again");
    Ok(())
}
