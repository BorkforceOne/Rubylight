import { ButtonItem, Field, PanelSectionRow, TextField } from "@decky/ui";
import { type ReactNode, useLayoutEffect, useRef } from "react";

export function Note({ label, children }: { label: ReactNode; children?: ReactNode }) {
  return (
    <PanelSectionRow>
      <Field focusable label={label} description={children} bottomSeparator="none" />
    </PanelSectionRow>
  );
}

export function Button({ focusOnMount, ...props }: {
  children: ReactNode; disabled?: boolean; onClick: () => void; focusOnMount?: boolean;
}) {
  // ButtonItem exposes no ref. Focus the actual Steam control inside its row.
  const row = useRef<HTMLDivElement>(null);
  const pending = useRef(focusOnMount);
  useLayoutEffect(() => {
    if (pending.current && !props.disabled) {
      pending.current = false;
      row.current?.querySelector<HTMLElement>('button, [role="button"], [tabindex]')?.focus();
    }
  }, [props.disabled]);
  return (
    <PanelSectionRow ref={row}>
      <ButtonItem layout="below" {...props} />
    </PanelSectionRow>
  );
}

export function Input(props: {
  label: string;
  value: string;
  change: (value: string) => void;
  secret?: boolean;
  pin?: boolean;
}) {
  return (
    <PanelSectionRow>
      <TextField label={props.label} value={props.value} bIsPassword={props.secret}
        inputMode={props.pin ? "numeric" : "text"} bShowCopyAction={false}
        onChange={(e) => props.change(e.target.value)} />
    </PanelSectionRow>
  );
}
