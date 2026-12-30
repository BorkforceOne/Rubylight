//! RivaTuner Statistics Server is a Windows program.
pub fn worker(_name: &str, _parent: u32) -> anyhow::Result<()> {
    anyhow::bail!("RTSS does not run on macOS")
}
