/** Rubylight in Decky's Quick Access menu. */
import { definePlugin } from "@decky/api";
import { PanelSection, useQuickAccessVisible } from "@decky/ui";
import { Fragment, useEffect, useRef, useState } from "react";
import { FaDesktop } from "react-icons/fa";
import { control, disconnect, getState, logout, type State, type Stream } from "./backend";
import { Login, Pairing, type Work } from "./pairing";
import { Button, Note } from "./ui";

function Service({ state, busy, run }: Work & { state: State }) {
  const [confirm, setConfirm] = useState<"stop" | "restart" | null>(null);
  const restore = useRef<typeof confirm>(null);
  const { unit, auth } = state;
  if (unit === "missing" && auth === "offline") {
    return <Note label="Install Rubylight in Desktop Mode">
      Follow the Linux installation guide at rubylight.de, then open Rubylight to set a console password.
    </Note>;
  }
  if (unit === "unknown" || unit === "missing") {
    return <Note label="User service unavailable">Check systemctl --user status rubylight.service in Desktop Mode.</Note>;
  }
  if (unit === "inactive" || unit === "failed") {
    return auth === "offline" ?
      <Button disabled={busy} onClick={() => run(() => control("start"))}>Start host</Button> :
      <Note label="Running outside the user service" />;
  }
  if (unit !== "active" && unit !== "activating") return <Note label={`Service · ${unit}`} />;
  if (confirm) {
    return <Fragment key={confirm}>
      <Note label="This ends all streams." />
      <Button focusOnMount onClick={() => {
        restore.current = confirm;
        setConfirm(null);
      }}>Cancel</Button>
      <Button disabled={busy} onClick={() => {
        restore.current = confirm;
        setConfirm(null);
        run(() => control(confirm));
      }}>{confirm === "stop" ? "Confirm stop" : "Confirm restart"}</Button>
    </Fragment>;
  }
  return <Fragment key="controls">
    {unit === "active" &&
      <Button focusOnMount={restore.current === "restart"} disabled={busy} onClick={() => setConfirm("restart")}>Restart host</Button>}
    <Button focusOnMount={restore.current === "stop"} disabled={busy} onClick={() => setConfirm("stop")}>Stop host</Button>
  </Fragment>;
}

function status(state: State) {
  if (state.auth === "signed" && state.streams.length) return "Streaming";
  if (state.auth !== "offline" || state.unit === "active") return "Running";
  if (state.unit === "missing") return "Host not installed";
  if (state.unit === "inactive") return "Stopped";
  if (state.unit === "failed") return "Service failed";
  return `Service · ${state.unit}`;
}

function mode(s: Stream) {
  const codec = ["H.264", "HEVC", "AV1", "PyroWave"][s.video_format] ?? "Unknown codec";
  return `${s.width}×${s.height} · ${s.fps} FPS · ${codec}${s.hdr ? " HDR" : ""} · ${s.encoder_bitrate_kbps / 1000} Mbps`;
}

function Panel() {
  const [state, setState] = useState<State>();
  const [pollError, setPollError] = useState("");
  const [message, tell] = useState("");
  const [busy, setBusy] = useState(false);
  const generation = useRef(0);

  // A slow poll must never put an old viewer or login back after an action.
  useEffect(() => {
    if (busy) return;
    const current = ++generation.current;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      const result = await getState().catch(() => null);
      if (current !== generation.current) return;
      setState(result?.ok ? result : undefined);
      setPollError(result?.ok ? "" : result?.error ?? "Decky could not reach the plugin.");
      timer = setTimeout(poll, 5000);
    }
    void poll();
    return () => { generation.current++; clearTimeout(timer); };
  }, [busy]);

  const run: Work["run"] = async (call, success = "") => {
    if (busy) return;
    generation.current++;
    setBusy(true);
    tell("");
    try {
      const result = await call();
      tell(result.ok ? success : result.error);
    } catch {
      tell("Decky could not complete the request.");
    } finally {
      setBusy(false);
    }
  };
  if (!state) return <PanelSection><Note label={pollError || "Checking Rubylight…"} /></PanelSection>;
  const work = { busy, run };
  return (
    <div style={{ overflowWrap: "anywhere" }}>
      <PanelSection>
        <Note label={<strong>{status(state)}</strong>}>
          {state.auth === "signed" && `${state.host} · ${state.version}`}
        </Note>
        {state.notice && <Note label={state.notice} />}
        {(busy || message) && <Note label={busy ? "Working…" : message} />}
        {state.auth === "signed" && <>
          {state.encoderFailed && <Note label="Encoder check failed. See the console for details." />}
          {state.app && <Note label={state.app}>{state.paused ? "Paused" : null}</Note>}
          {state.streams.map(s => (
            <Fragment key={s.uuid}>
              <Note label={<bdi>{s.device_name}</bdi>}>{mode(s)}<br />{s.encoder}</Note>
              <Button disabled={busy} onClick={() => run(() => disconnect(s.uuid))}>
                {state.streams.length > 1 ? <>Disconnect <bdi>{s.device_name}</bdi></> : "Disconnect viewer"}
              </Button>
            </Fragment>
          ))}
        </>}
        {state.auth === "setup" && <Note label="Set a password in the local console in Desktop Mode." />}
        {state.auth === "offline" && state.unit === "active" && !state.notice &&
          <Note label="Waiting for the local console. Check Rubylight in Desktop Mode if this persists." />}
      </PanelSection>
      {state.auth === "login" && <Login {...work} />}
      {state.auth === "signed" && <>
        <Pairing addresses={state.addresses} pending={state.pending} {...work} />
        <PanelSection title={`Paired devices · ${state.devices.length}`}>
          {state.devices.map(d => <Note key={d.uuid} label={<bdi>{d.name}</bdi>}>
            {!d.enabled ? "Disabled" : d.connected ? "Connected" : "Offline"}
          </Note>)}
        </PanelSection>
      </>}
      <PanelSection title="Host">
        <Service key={state.unit} state={state} {...work} />
        {state.port && <Note label="Local web console">{`https://localhost:${state.port}`}</Note>}
        {(state.auth === "signed" || state.auth === "error" || state.canLogout) &&
          <Button disabled={busy} onClick={() => run(logout)}>Sign out</Button>}
      </PanelSection>
    </div>
  );
}

function VisiblePanel() {
  return useQuickAccessVisible() ? <Panel /> : null;
}

export default definePlugin(() => ({
  name: "Rubylight",
  titleView: <div>Rubylight</div>,
  content: <VisiblePanel />,
  icon: <FaDesktop />,
}));
