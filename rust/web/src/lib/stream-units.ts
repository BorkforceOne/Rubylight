// Display units belong at the edge of an editor. The configuration, presets,
// inherited layers and PATCH requests still use integer kbps and ASCII 'x'.
const dimensions = new Set(['dd_manual_resolution', 'max_stream_resolution', 'fallback_mode', 'display_mode']);

export function showField(key: string, value: string): string {
  if (!value) return value;
  if (key === 'max_bitrate' || key === 'packet_pacing') {
    const rate = Number(value);
    return Number.isFinite(rate) ? String(rate / 1000) : value;
  }
  if (!dimensions.has(key)) return value;
  return value.replace(/^(\d+)[xX](\d+)(?:[xX]([\d.]+))?$/, (_, w, h, hz) =>
    hz ? `${w} × ${h} × ${hz}` : `${w} × ${h}`);
}

export function storeField(key: string, text: string): string {
  if (dimensions.has(key)) return text.replace(/(\d)\s*[xX×]\s*(?=\d)/g, '$1x');
  if (text.trim() && (key === 'max_bitrate' || key === 'packet_pacing')) {
    const rate = Number(text);
    if (Number.isFinite(rate)) return String(Math.round(rate * 1000));
  }
  return text;
}

/** One thousandth of a Mbps is the smallest change the host can store. */
export function bitrateError(text: string): string {
  const rate = Number(text);
  if (!Number.isFinite(rate) || !Number.isSafeInteger(Math.round(rate * 1000))) return 'Enter a valid number.';
  if (rate < 0) return 'Enter 0 or more.';
  return Math.round(rate * 1000) / 1000 === rate ? '' : 'Enter at most three decimal places.';
}
