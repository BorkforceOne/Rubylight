/** The fixed Quick Access RPCs. Session credentials stay in the Python backend. */
import { callable } from "@decky/api";

export type Answer<T = object> = ({ ok: true } & T) | { ok: false; error: string };
export type Action = "start" | "stop" | "restart";
export type Pending = {
  uniqueid: string;
  request_id: string;
  name: string;
  address: string;
  internet: boolean;
  webrtc: boolean;
};
export type Invitation = {
  codes: { address: string; size: number; path: string }[];
  seconds: number;
};
export type Stream = {
  uuid: string;
  device_name: string;
  width: number;
  height: number;
  fps: number;
  encoder_bitrate_kbps: number;
  video_format: number;
  hdr: boolean;
  encoder: string;
};
type Details = {
  auth: "signed";
  app: string;
  paused: boolean;
  encoderFailed: boolean;
  host: string;
  version: string;
  addresses: string[];
  streams: Stream[];
  devices: { uuid: string; name: string; connected: boolean; enabled: boolean }[];
  pending: Pending[];
};
export type State = { unit: string; port?: number; notice?: string; canLogout?: boolean } &
  (Details | { auth: "setup" | "login" | "offline" | "error" });

export const getState = callable<[], Answer<State>>("get_state");
export const control = callable<[Action], Answer>("control");
export const login = callable<[string, string], Answer>("login");
export const logout = callable<[], Answer>("logout");
export const disconnect = callable<[string], Answer>("disconnect");
export const approve = callable<[string, string, string], Answer>("approve");
export const pairingQr = callable<[], Answer<Invitation>>("pairing_qr");
