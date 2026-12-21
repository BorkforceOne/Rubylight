# Android touch preset transfer (Nightjar #433)

Players can move saved controls between Android installations without replacing settings or pairing keys. Backup and sync already owns the document picker, password dialogs and background I/O. Full restore replaces entire preference stores, including omitted sections. A partial schema-1 backup would therefore risk data loss.

## Boundaries and behavior

- Use the existing BackupCrypto envelope and a separate .njpresets document. Its only payload field, `touchPresetsV1`, holds rows of ID, name, update time, landscape and portrait. A missing orientation is null. Full restore requires schemaVersion and sections. Neither path accepts the other payload.
- Read only live PadNamedPresets metadata and exact orientation keys from osc_modern. The ordinary reader falls back to the other orientation and the broad key filter includes bindings, history and trash. Exclude active layouts, host and device identifiers, credentials and all other stores. Names and button labels are player text.
- Bound both directions to 8 MiB encrypted, 128 rows and 128 KiB per layout. Require canonical layouts, unique safe IDs and complete switch targets. Resolve both actions across the collection, including cycles, before offering any write.
- Preview additions and renamed conflicts. Allocate fresh IDs, reserve deleted IDs for Undo and recheck conflicts on approval. Commit additions together in one editor on the I/O worker. Report failures, including failed persistence. Android can expose in-memory changes even if the disk write fails. Cancellation or leaving the preview makes no changes.
- Manual Files transfer can carry this document to another device. No host, protocol, catalog, vault, sync or streaming changes. Reconnect and resume keep their current bindings. A direct PC action would be separate work.

## Verification and rollback

Run Android JVM tests for selection, both file types, passwords, bounds, malformed data, remapping, collisions, cancellation and store preservation. Check translations and architecture. Before release, exercise both pickers, cancellation and Files round-trip on Android. The integrator reviews the combined change. Reverting the Android actions, codec and translations leaves imported entries as ordinary editable presets. Players can delete them individually. Older versions cannot import the document.
