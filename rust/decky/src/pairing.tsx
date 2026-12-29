/** The panel clears its fields when hidden. Decky handles IPC and its own debug logs. */
import { PanelSection, PanelSectionRow } from "@decky/ui";
import { useEffect, useState } from "react";
import { approve, login, pairingQr, type Answer, type Invitation, type Pending } from "./backend";
import { Button, Input, Note } from "./ui";

export type Work = { busy: boolean; run: (call: () => Promise<Answer>, success?: string) => void };

export function Login({ busy, run }: Work) {
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  return (
    <PanelSection title="Local console">
      <Input label="Username" value={user} change={setUser} />
      <Input label="Password" value={password} change={setPassword} secret />
      <Button disabled={busy || !user || !password} onClick={() => {
        setPassword("");
        run(() => login(user, password));
      }}>Sign in</Button>
    </PanelSection>
  );
}

function Request({ item, busy, run }: Work & { item: Pending }) {
  const [pin, setPin] = useState("");
  return (
    <>
      <Note label={<bdi>{item.name}</bdi>}>
        {item.webrtc ? "Browser" : "Device"} · {item.address}
        {item.internet && <strong> · Internet request. Only approve a connection you expect.</strong>}
      </Note>
      <Input label="PIN on that device" value={pin} change={setPin} secret pin />
      <Button disabled={busy || !/^[0-9]{4}$/.test(pin)} onClick={() => {
        setPin("");
        run(() => approve(item.uniqueid, item.request_id, pin), "PIN sent. Check the device.");
      }}>Approve pairing</Button>
    </>
  );
}

function Code({ invitation, hide }: { invitation: Invitation; hide: () => void }) {
  const [index, select] = useState(0);
  const { address, size, path } = invitation.codes[index];
  return (
    <>
      <Note label={address}>Scan in Nightjar. Anyone who sees this code can pair until it expires.</Note>
      <PanelSectionRow>
        <svg role="img" width="100%" viewBox={`0 0 ${size} ${size}`} shapeRendering="crispEdges" aria-label="Pairing code">
          <rect width="100%" height="100%" fill="white" />
          <path d={path} fill="black" />
        </svg>
      </PanelSectionRow>
      {invitation.codes.length > 1 &&
        <Button onClick={() => select((index + 1) % invitation.codes.length)}>Next address</Button>}
      <Button focusOnMount onClick={hide}>Hide code</Button>
    </>
  );
}

export function Pairing({ addresses, pending, ...work }: Work & { addresses: string[]; pending: Pending[] }) {
  const [invitation, setInvitation] = useState<Invitation | null>();
  useEffect(() => {
    if (!invitation) return;
    const timer = setTimeout(() => setInvitation(null), invitation.seconds * 1000);
    return () => clearTimeout(timer);
  }, [invitation]);
  return (
    <PanelSection title="Pair a device">
      <Note label="Add this PC in your client">
        {addresses.length ? addresses.map(a => <div key={a}>{a}</div>) : "Check the network connection."}
      </Note>
      <Note label="Pair only devices you trust">
        The first device gets full access. Later devices get view-only access. Change permissions in the console.
      </Note>
      {pending.map(item => <Request key={item.request_id} item={item} {...work} />)}
      {invitation ? <Code key="code" invitation={invitation} hide={() => setInvitation(null)} /> :
        <Button key="show" focusOnMount={invitation === null} disabled={work.busy} onClick={() => work.run(async () => {
          const result = await pairingQr();
          if (result.ok) setInvitation(result);
          return result;
        })}>Show pairing QR code</Button>}
    </PanelSection>
  );
}
