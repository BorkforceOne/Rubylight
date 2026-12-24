// Paths chosen with the console's file picker.
import { linuxHost } from './platform';

/** A path from the Linux file picker must stay one literal argument to /bin/sh. */
export function commandFor(path: string): string {
  if (linuxHost) return /^[a-zA-Z0-9_./-]+$/.test(path) ? path : '"' + path.replace(/["$\x60\\]/g, '\\$&') + '"';
  return /\s/.test(path) ? `"${path}"` : path;
}

/**
 * Where browsing starts for a field's value: the program of a command, or
 * the path itself. Empty, which lists the drives, unless the value starts
 * with an absolute host path; the host lists the nearest folder that
 * exists, so arguments after the program do no harm.
 */
export function startPath(value: string): string {
  const text = value.trim();
  if (linuxHost) {
    const quoted = /^"((?:\\.|[^"\\])*)"/.exec(text)?.[1]?.replace(/\\(["$\x60\\])/g, '$1') ?? /^'([^']*)'/.exec(text)?.[1];
    const path = quoted ?? text;
    return path.startsWith('/') ? path : '';
  }
  const path = /^"([^"]*)"/.exec(text)?.[1] ?? text;
  return /^([a-z]:[\\/]|\\\\)/i.test(path) ? path : '';
}

/** Only local, absolute paths with no device, share or traversal components. */
export function localLinuxPath(path: string): boolean {
  return path.startsWith('/') && !path.startsWith('//') && !/[\\\p{Cc}]/u.test(path)
    && !path.split('/').some((part) => part === '.' || part === '..');
}

/** The key of a cover saved in the host's covers folder, else ''. */
export function coverKey(path: string): string {
  return /[\\/]covers[\\/]([A-Za-z0-9_-]{1,128})\.png$/i.exec(path)?.[1] ?? '';
}
