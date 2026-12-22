/** A text's name in a language file: 32 bits of FNV-1a over its English, in base 36. `i18n/texts.mjs` refuses two texts with one name. */
export function textId(text: string): string {
  let hash = 0x811c9dc5;
  for (let at = 0; at < text.length; at++) hash = Math.imul(hash ^ text.charCodeAt(at), 0x01000193);
  return (hash >>> 0).toString(36);
}
