export * from './host-platform';

/** What a Mac host can't do yet. The host's own words where it has them. */
export const MAC_UNAVAILABLE = {
  updates: "Updates aren't available on macOS yet.",
  work: "Work isn't available on macOS yet.",
  power: "Power controls aren't available on macOS yet.",
  usb: "USB devices aren't available on macOS yet.",
} as const;
