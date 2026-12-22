//! Reads back, at the next start, which module an earlier host died in: the crash reporter's
//! minidump names it, and nothing but the dump survives the process.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

/// What the crash reporter left of one process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// No dump: the process was ended, the power went, or the fault bypassed the reporter.
    NoReport,
    /// It crashed outside any module, or the dump doesn't say where.
    Unknown,
    /// The file name of the module whose code failed, such as `nvEncodeAPI64.dll`.
    Module(String),
}

/// The crash of process `pid` reported at `since_ms` (Unix time) or later in the profile
/// `directory`. A process ID is used again, so an older dump is another process's.
pub fn fault(directory: &Path, pid: u32, since_ms: u64) -> Fault {
    let Ok(entries) = std::fs::read_dir(directory.join("crashes")) else {
        return Fault::NoReport;
    };
    let newest = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let stamp = stamp(name.to_str()?, pid)?;
            (stamp >= since_ms).then(|| (stamp, entry.path()))
        })
        .max();
    let Some((_, path)) = newest else {
        return Fault::NoReport;
    };
    File::open(path)
        .ok()
        .and_then(|mut dump| module(&mut dump))
        .map_or(Fault::Unknown, Fault::Module)
}

/// When `butterpollo.<pid>.<stamp>.dmp` was written, if `pid` wrote it.
fn stamp(name: &str, pid: u32) -> Option<u64> {
    let (written, stamp) = name
        .strip_prefix("butterpollo.")?
        .strip_suffix(".dmp")?
        .split_once('.')?;
    (written.parse() == Ok(pid)).then(|| stamp.parse().ok())?
}

const EXCEPTION_STREAM: u32 = 6;
const MODULE_LIST_STREAM: u32 = 4;
/// `MINIDUMP_MODULE` (minidumpapiset.h, packed to 4 bytes).
const MODULE_SIZE: usize = 108;
/// More than any dump holds; a damaged count must not ask for gigabytes.
const MOST: u32 = 4096;

fn module<R: Read + Seek>(dump: &mut R) -> Option<String> {
    let header = read(dump, 0, 16)?;
    if &header[..4] != b"MDMP" {
        return None;
    }
    let streams = u32_at(&header, 8)?.min(MOST);
    let directory = read(dump, u32_at(&header, 12)?, streams as usize * 12)?;
    let stream = |wanted: u32| {
        directory
            .chunks_exact(12)
            .find(|entry| u32_at(entry, 0) == Some(wanted))
            .and_then(|entry| u32_at(entry, 8))
    };
    // ThreadId and its alignment, then EXCEPTION_RECORD64 with the address at 16.
    let exception = read(dump, stream(EXCEPTION_STREAM)?, 32)?;
    let address = u64_at(&exception, 8 + 16)?;
    let list = stream(MODULE_LIST_STREAM)?;
    let count = u32_at(&read(dump, list, 4)?, 0)?.min(MOST);
    let modules = read(dump, list.checked_add(4)?, count as usize * MODULE_SIZE)?;
    let name = modules.chunks_exact(MODULE_SIZE).find_map(|module| {
        let (base, size) = (u64_at(module, 0)?, u32_at(module, 8)?);
        (address.checked_sub(base)? < u64::from(size)).then(|| u32_at(module, 20))?
    })?;
    let length = u32_at(&read(dump, name, 4)?, 0)?.min(64 * 1024);
    let path = read(dump, name.checked_add(4)?, length as usize)?;
    let path = String::from_utf16_lossy(
        &path
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect::<Vec<_>>(),
    );
    path.rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn read<R: Read + Seek>(dump: &mut R, at: u32, length: usize) -> Option<Vec<u8>> {
    dump.seek(SeekFrom::Start(at.into())).ok()?;
    let mut bytes = vec![0; length];
    dump.read_exact(&mut bytes).ok()?;
    Some(bytes)
}
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A dump with an exception at `address` and two modules of 0x1000 bytes each.
    fn dump(address: u64) -> Vec<u8> {
        let mut out = b"MDMP".to_vec();
        let mut put = |bytes: &[u8]| out.extend_from_slice(bytes);
        put(&0u32.to_le_bytes());
        put(&2u32.to_le_bytes());
        put(&32u32.to_le_bytes());
        put(&[0; 16]);
        let exception = 32 + 24;
        let list = exception + 32;
        let names = list + 4 + 2 * MODULE_SIZE as u32;
        for (kind, at) in [(EXCEPTION_STREAM, exception), (MODULE_LIST_STREAM, list)] {
            for value in [kind, 0, at] {
                put(&value.to_le_bytes());
            }
        }
        put(&[0; 24]);
        put(&address.to_le_bytes());
        put(&2u32.to_le_bytes());
        let paths = [
            r"C:\Rubylight\butterpollo.exe",
            r"C:\Windows\nvEncodeAPI64.dll",
        ];
        let mut name = names;
        for (index, path) in paths.iter().enumerate() {
            put(&(0x1_0000u64 * (index as u64 + 1)).to_le_bytes());
            put(&0x1000u32.to_le_bytes());
            put(&[0; 8]);
            put(&name.to_le_bytes());
            put(&[0; MODULE_SIZE - 24]);
            name += 4 + path.len() as u32 * 2;
        }
        for path in paths {
            put(&(path.len() as u32 * 2).to_le_bytes());
            for unit in path.encode_utf16() {
                put(&unit.to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn a_dump_names_the_module_whose_code_failed() {
        let of = |address| module(&mut Cursor::new(dump(address)));
        assert_eq!(of(0x2_0d17).as_deref(), Some("nvEncodeAPI64.dll"));
        assert_eq!(of(0x1_0000).as_deref(), Some("butterpollo.exe"));
        // Between, before and after the modules.
        for address in [0x1_1000, 0, u64::MAX] {
            assert_eq!(of(address), None, "{address:#x}");
        }
        // A dump cut short names nothing and does not panic.
        let whole = dump(0x2_0d17);
        for end in 0..whole.len() {
            assert_eq!(module(&mut Cursor::new(&whole[..end])), None, "{end}");
        }
    }

    #[test]
    fn only_this_processs_dump_since_its_start_counts() {
        let folder = tempfile::tempdir().unwrap();
        let crashes = folder.path().join("crashes");
        assert_eq!(fault(folder.path(), 7, 0), Fault::NoReport);
        std::fs::create_dir_all(&crashes).unwrap();
        std::fs::write(crashes.join("butterpollo.7.500.dmp"), dump(0x2_0000)).unwrap();
        std::fs::write(crashes.join("butterpollo.8.900.dmp"), dump(0x1_0000)).unwrap();
        std::fs::write(crashes.join("butterpollo.7.950.error.txt"), "no").unwrap();
        let driver = Fault::Module("nvEncodeAPI64.dll".into());
        assert_eq!(fault(folder.path(), 7, 400), driver);
        assert_eq!(fault(folder.path(), 7, 501), Fault::NoReport);
        std::fs::write(crashes.join("butterpollo.7.700.dmp"), "MDMP").unwrap();
        assert_eq!(fault(folder.path(), 7, 400), Fault::Unknown);
    }
}
