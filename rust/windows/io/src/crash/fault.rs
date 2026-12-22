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
    /// A panic of its own, or the dump doesn't say where it crashed.
    Unknown,
    /// The file name of the module whose code failed, such as `nvEncodeAPI64.dll`, then those of
    /// the modules that had called it, nearest first, up to the program itself. Read off the
    /// stack without unwinding it, so a value left there by an earlier call can name one too many.
    Modules(Vec<String>),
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
        .and_then(|mut dump| modules(&mut dump))
        .map_or(Fault::Unknown, Fault::Modules)
}

/// When `butterpollo.<pid>.<stamp>.dmp` was written, if `pid` wrote it.
fn stamp(name: &str, pid: u32) -> Option<u64> {
    let (written, stamp) = name
        .strip_prefix("butterpollo.")?
        .strip_suffix(".dmp")?
        .split_once('.')?;
    (written.parse() == Ok(pid)).then(|| stamp.parse().ok())?
}

const THREAD_LIST_STREAM: u32 = 3;
const MODULE_LIST_STREAM: u32 = 4;
const EXCEPTION_STREAM: u32 = 6;
/// `MINIDUMP_THREAD` and `MINIDUMP_MODULE` (minidumpapiset.h, packed to 4 bytes).
const THREAD_SIZE: usize = 48;
const MODULE_SIZE: usize = 108;
/// More than any dump holds; a damaged count must not ask for gigabytes.
const MOST: u32 = 4096;
/// How much of the stack is searched for callers, how many are named, and how much of a name is
/// kept: all of it goes into one line of the log.
const STACK: u32 = 256 * 1024;
const CALLERS: usize = 32;
const NAME: usize = 64;

fn modules<R: Read + Seek>(dump: &mut R) -> Option<Vec<String>> {
    let header = read(dump, 0, 16)?;
    if &header[..4] != b"MDMP" {
        return None;
    }
    let streams = u32_at(&header, 8)?.min(MOST);
    let directory = read(dump, u32_at(&header, 12)?, streams as usize * 12)?;
    let stream = |wanted: u32| {
        entries::<12>(&directory)
            .find(|entry| u32_at(*entry, 0) == Some(wanted))
            .and_then(|entry| u32_at(entry, 8))
    };
    // ThreadId and its alignment, EXCEPTION_RECORD64 (152 bytes) with the address at 16, then
    // where the thread's CONTEXT is.
    let exception = read(dump, stream(EXCEPTION_STREAM)?, 8 + 152 + 8)?;
    let address = u64_at(&exception, 8 + 16)?;
    let list = stream(MODULE_LIST_STREAM)?;
    let count = u32_at(&read(dump, list, 4)?, 0)?.min(MOST);
    let list = read(dump, list.checked_add(4)?, count as usize * MODULE_SIZE)?;
    let within = |address: u64| {
        entries::<MODULE_SIZE>(&list).position(|module| {
            u64_at(module, 0)
                .and_then(|base| address.checked_sub(base))
                .zip(u32_at(module, 8))
                .is_some_and(|(offset, size)| offset < u64::from(size))
        })
    };
    // In no module after a call through a bad pointer: its caller is the first on the stack.
    let mut found = Vec::from_iter(within(address));
    if let Some(stack) = stream(THREAD_LIST_STREAM)
        .and_then(|threads| stack(dump, threads, &exception))
        .filter(|_| found != [PROGRAM])
    {
        for value in entries::<8>(&stack).map(|value| u64::from_le_bytes(*value)) {
            match within(value) {
                Some(PROGRAM) => break,
                Some(module) if !found.contains(&module) => found.push(module),
                _ => {}
            }
            if found.len() == CALLERS {
                break;
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    found
        .into_iter()
        .map(|module| name(dump, u32_at(&list, module * MODULE_SIZE + 20)?))
        .collect()
}

/// Windows lists the program itself as the first of its modules.
const PROGRAM: usize = 0;

/// The failed thread's stack from where it stood at the fault.
fn stack<R: Read + Seek>(dump: &mut R, threads: u32, exception: &[u8]) -> Option<Vec<u8>> {
    // `CONTEXT::Rsp`. The dump's own idea of the stack can begin in the crash reporter's call.
    let context = u32_at(exception, 8 + 152 + 4)?;
    let top = u64_at(&read(dump, context.checked_add(0x98)?, 8)?, 0)?;
    let count = u32_at(&read(dump, threads, 4)?, 0)?.min(MOST);
    let threads = read(dump, threads.checked_add(4)?, count as usize * THREAD_SIZE)?;
    let thread = entries::<THREAD_SIZE>(&threads)
        .find(|thread| u32_at(*thread, 0) == u32_at(exception, 0))?;
    let (start, size, at) = (
        u64_at(thread, 24)?,
        u32_at(thread, 32)?,
        u32_at(thread, 36)?,
    );
    let skip = u32::try_from(top.checked_sub(start)?).ok()?;
    let size = size.checked_sub(skip)?.min(STACK);
    read(dump, at.checked_add(skip)?, size as usize)
}

fn name<R: Read + Seek>(dump: &mut R, at: u32) -> Option<String> {
    let length = u32_at(&read(dump, at, 4)?, 0)?.min(64 * 1024);
    let path = read(dump, at.checked_add(4)?, length as usize)?;
    let path = String::from_utf16_lossy(
        &entries::<2>(&path)
            .map(|unit| u16::from_le_bytes(*unit))
            .collect::<Vec<_>>(),
    );
    path.rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
        .map(|name| name.chars().take(NAME).collect())
}

fn entries<const N: usize>(bytes: &[u8]) -> impl Iterator<Item = &[u8; N]> {
    bytes.as_chunks::<N>().0.iter()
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

    const PATHS: [&str; 4] = [
        r"C:\Rubylight\butterpollo.exe",
        r"C:\Windows\nvEncodeAPI64.dll",
        r"C:\Windows\nvwgf2umx.dll",
        r"C:\Windows\ntdll.dll",
    ];
    fn paths() -> Vec<String> {
        PATHS.map(str::to_owned).into()
    }
    /// Where the module `index` of [`PATHS`] is loaded, 0x1000 bytes each.
    fn base(index: u64) -> u64 {
        0x1_0000 * (index + 1)
    }

    /// A dump of thread 5 with an exception at `address`. Its stack begins with a value of the
    /// crash reporter's own call and goes on with `stack` from where the fault happened.
    fn dump(address: u64, stack: &[u64]) -> Vec<u8> {
        dump_with(&paths(), address, stack)
    }
    /// [`dump`] with the modules `paths`.
    fn dump_with(paths: &[String], address: u64, stack: &[u64]) -> Vec<u8> {
        const STACK_AT: u64 = 0x9000;
        let exception = 32 + 3 * 12;
        let context = exception + 8 + 152 + 8;
        let threads = context + 0x98 + 8;
        let memory = threads + 4 + 2 * THREAD_SIZE as u32;
        let list = memory + 8 * (stack.len() as u32 + 1);
        let mut name = list + 4 + (paths.len() * MODULE_SIZE) as u32;
        let mut out = b"MDMP".to_vec();
        let mut put = |bytes: &[u8]| out.extend_from_slice(bytes);
        for value in [0u32, 3, 32, 0, 0, 0, 0] {
            put(&value.to_le_bytes());
        }
        for (kind, at) in [
            (THREAD_LIST_STREAM, threads),
            (EXCEPTION_STREAM, exception),
            (MODULE_LIST_STREAM, list),
        ] {
            for value in [kind, 0, at] {
                put(&value.to_le_bytes());
            }
        }
        put(&5u64.to_le_bytes());
        put(&[0; 16]);
        put(&address.to_le_bytes());
        put(&[0; 152 - 24]);
        for value in [0, context] {
            put(&value.to_le_bytes());
        }
        put(&[0; 0x98]);
        put(&(STACK_AT + 8).to_le_bytes());
        put(&2u32.to_le_bytes());
        for thread in [4u32, 5] {
            put(&thread.to_le_bytes());
            put(&[0; 20]);
            put(&STACK_AT.to_le_bytes());
            put(&(8 * (stack.len() as u32 + 1)).to_le_bytes());
            put(&memory.to_le_bytes());
            put(&[0; 8]);
        }
        put(&base(0).to_le_bytes());
        for value in stack {
            put(&value.to_le_bytes());
        }
        put(&(paths.len() as u32).to_le_bytes());
        for (index, path) in paths.iter().enumerate() {
            put(&base(index as u64).to_le_bytes());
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
    fn of(address: u64, stack: &[u64]) -> Option<Vec<String>> {
        modules(&mut Cursor::new(dump(address, stack)))
    }

    #[test]
    fn a_dump_names_the_module_whose_code_failed() {
        assert_eq!(of(base(1) + 0xd17, &[]).unwrap(), ["nvEncodeAPI64.dll"]);
        // The program's own fault has no callers of interest.
        assert_eq!(of(base(0), &[base(1)]).unwrap(), ["butterpollo.exe"]);
        // Between, before and after the modules, as after a call through a bad pointer: whoever
        // made it is next on the stack.
        for address in [base(0) + 0x1000, 0, u64::MAX] {
            assert_eq!(of(address, &[base(1)]).unwrap(), ["nvEncodeAPI64.dll"]);
            assert_eq!(of(address, &[base(0), base(1)]), None, "{address:#x}");
            assert_eq!(of(address, &[]), None, "{address:#x}");
        }
        // A dump cut short does not panic, and names nothing it can't.
        let whole = dump(base(1), &[base(3)]);
        for end in 0..whole.len() {
            assert_eq!(modules(&mut Cursor::new(&whole[..end])), None, "{end}");
        }
    }

    #[test]
    fn the_callers_follow_up_to_the_program_itself() {
        let (own, encoder, direct3d, windows) = (base(0) + 1, base(1) + 1, base(2) + 1, base(3));
        assert_eq!(
            of(windows, &[7, direct3d, windows, direct3d, encoder, own]).unwrap(),
            ["ntdll.dll", "nvwgf2umx.dll", "nvEncodeAPI64.dll"]
        );
        // The program called Direct3D itself; the encoder is an older call's.
        assert_eq!(of(direct3d, &[own, encoder]).unwrap(), ["nvwgf2umx.dll"]);
    }

    #[test]
    fn a_dump_cannot_fill_the_log() {
        let many: Vec<_> = (0..100)
            .map(|n| format!("{n:03}{}", "x".repeat(500)))
            .collect();
        let stack: Vec<_> = (1..100).map(base).collect();
        let found = modules(&mut Cursor::new(dump_with(&many, base(1), &stack))).unwrap();
        assert_eq!(found.len(), CALLERS);
        assert!(found.iter().all(|name| name.len() == NAME));
        assert!(found[0].starts_with("001"));
    }

    #[test]
    fn only_this_processs_dump_since_its_start_counts() {
        let folder = tempfile::tempdir().unwrap();
        let crashes = folder.path().join("crashes");
        assert_eq!(fault(folder.path(), 7, 0), Fault::NoReport);
        std::fs::create_dir_all(&crashes).unwrap();
        std::fs::write(crashes.join("butterpollo.7.500.dmp"), dump(base(1), &[])).unwrap();
        std::fs::write(crashes.join("butterpollo.8.900.dmp"), dump(base(0), &[])).unwrap();
        std::fs::write(crashes.join("butterpollo.7.950.error.txt"), "no").unwrap();
        let driver = Fault::Modules(vec!["nvEncodeAPI64.dll".into()]);
        assert_eq!(fault(folder.path(), 7, 400), driver);
        assert_eq!(fault(folder.path(), 7, 501), Fault::NoReport);
        std::fs::write(crashes.join("butterpollo.7.700.dmp"), "MDMP").unwrap();
        assert_eq!(fault(folder.path(), 7, 400), Fault::Unknown);
    }
}
