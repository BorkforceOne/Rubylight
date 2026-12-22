//! Compiles the HLSL a probe carries.
use anyhow::{Context, Result, bail};
use std::ffi::CStr;
use windows::{Win32::Graphics::Direct3D::Fxc::*, core::PCSTR};

/// The bytecode of `entry` in `source` for `target`. `name` is for the error text.
pub(crate) fn compile(name: &str, source: &str, entry: &CStr, target: &CStr) -> Result<Vec<u8>> {
    // SAFETY: the source is passed with its length, and the compiler's blobs are read within
    // their size while they live.
    unsafe {
        let mut code = None;
        let mut errors = None;
        let result = D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr().cast()),
            PCSTR(target.as_ptr().cast()),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        );
        if let Err(error) = result {
            let details = errors
                .map(|blob| {
                    String::from_utf8_lossy(std::slice::from_raw_parts(
                        blob.GetBufferPointer().cast(),
                        blob.GetBufferSize(),
                    ))
                    .into_owned()
                })
                .unwrap_or_default();
            bail!("{name} shader: {error}: {details}");
        }
        let code = code.context("shader compiler returned no bytecode")?;
        Ok(
            std::slice::from_raw_parts(code.GetBufferPointer().cast(), code.GetBufferSize())
                .to_vec(),
        )
    }
}
