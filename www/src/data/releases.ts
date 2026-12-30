/** What can be downloaded. The numbers come from GitHub: a copy made at build time (releases.json), and on the
 *  running site a fresher one the server itself fetches now and then, so a visitor's browser asks nobody else. */

import { client, host } from './links.ts'
import copy from './releases.json' with { type: 'json' }

export type Product = 'rubylight' | 'nightjar'

interface ReleaseFile {
  name: string
  /** bytes */
  size: number
}

export interface Release {
  /** 'v8.1.0' */
  tag: string
  /** ISO time of publication */
  date: string
  files: ReleaseFile[]
}

/** Newest first, finished releases only. */
export interface Releases {
  checked: string
  rubylight: Release[]
  nightjar: Release[]
}

export interface Found {
  release: Release
  file: ReleaseFile
  url: string
  /** False when a newer release exists that came without this file. */
  latest: boolean
}

/** The copy that was made when the site was built. */
export const releases: Releases = copy

/** Where the server keeps the fresher copy, in the same form. */
export const live = '/data/releases.json'

/** Where each of the two is published. */
const repositories: Record<Product, string> = { rubylight: host, nightjar: client }

export const version = (release: Release) => release.tag.replace(/^v/, '')
export const page = (product: Product, release: Release) => `${repositories[product]}/releases/tag/${release.tag}`
/** The source code a release was built from. */
export const source = (product: Product, release: Release) => `${repositories[product]}/tree/${release.tag}`
/** The list of checksums that lies beside a release's files. The packages for Apple devices follow a release some hours
 *  later and have a list of their own; up to 8.0.1 they came with the others. */
export function checksums(product: Product, release: Release, apple = false): string {
  const own = apple && !/^v(?:[0-7]\.|8\.0\.[01]$)/.test(release.tag)
  const name = product === 'rubylight' ? 'SHA256SUMS' : `SHA256SUMS-${version(release)}${own ? '-apple' : ''}.txt`
  return `${repositories[product]}/releases/download/${release.tag}/${name}`
}
export const megabytes = (size: number) => Math.max(1, Math.round(size / 1e6))

/** The newest release that has a file like this one. `name` may hold '{version}'. */
function find(from: Releases, product: Product, name: string): Found | undefined {
  for (const [i, release] of from[product].entries()) {
    const wanted = name.replace('{version}', version(release))
    const file = release.files.find((f) => f.name === wanted)
    if (file) return { release, file, url: `${repositories[product]}/releases/download/${release.tag}/${file.name}`, latest: i === 0 }
  }
  return undefined
}

/** The files people look for, by the name they have in every release. */
export const names = {
  macHost: 'rubylight-{version}-macos-arm64.dmg',
  setup: 'rubylight-setup-{version}.exe',
  portable: 'rubylight-{version}-windows-x64.zip',
  nvidia: 'rubylight-nvidia-component-{version}.zip',
  android: 'nightjar.apk',
  windows: 'nightjar-desktop-{version}-windows-x86_64-setup.exe',
  windowsZip: 'nightjar-desktop-{version}-windows-x86_64.zip',
  windowsArm: 'nightjar-desktop-{version}-windows-arm64-setup.exe',
  windowsArmZip: 'nightjar-desktop-{version}-windows-arm64.zip',
  flatpakref: 'nightjar.flatpakref',
  flatpak: 'nightjar-desktop-{version}-x86_64.flatpak',
  flatpakArm: 'nightjar-desktop-{version}-aarch64.flatpak',
  deb: 'nightjar-desktop-{version}-linux-x86_64.deb',
  debArm: 'nightjar-desktop-{version}-linux-aarch64.deb',
  rpm: 'nightjar-desktop-{version}-linux-x86_64.rpm',
  rpmArm: 'nightjar-desktop-{version}-linux-aarch64.rpm',
  appimage: 'nightjar-desktop-{version}-x86_64.AppImage',
  appimageArm: 'nightjar-desktop-{version}-aarch64.AppImage',
  tar: 'nightjar-desktop-{version}-linux-x86_64.tar.gz',
  tarArm: 'nightjar-desktop-{version}-linux-aarch64.tar.gz',
  mac: 'nightjar-desktop-{version}-macos-universal.dmg',
  ios: 'nightjar-ios-{version}-arm64.ipa',
  tvos: 'nightjar-tvos-{version}-arm64.ipa',
  webos: 'com.butterpollo.nightjar_{version}_arm.ipk',
  decky: 'nightjar-decky.zip',
} as const

export type FileKey = keyof typeof names

/** The packages that come from a Mac: a new release can be without them for a few hours. */
export const forApple = (key: FileKey) => key === 'mac' || key === 'ios' || key === 'tvos'

export const productOf = (key: FileKey): Product => (key === 'macHost' || key === 'setup' || key === 'portable' || key === 'nvidia' ? 'rubylight' : 'nightjar')

/** The newest release that has this file, whichever of the two it belongs to. */
export const pick = (from: Releases, key: FileKey): Found | undefined => find(from, productOf(key), names[key])

/** Only offer the checksum alongside the exact image it belongs to. */
export function checksum(found: Found): string | undefined {
  return found.release.files.some(({ name }) => name === found.file.name + '.sha256') ? found.url + '.sha256' : undefined
}
