import { ButtonItem, Field, PanelSectionRow, TextField } from "@decky/ui";
import type { ReactNode } from "react";

export function Note({ label, children }: { label: ReactNode; children?: ReactNode }) {
  return (
    <PanelSectionRow>
      <Field label={label} description={children} bottomSeparator="none" />
    </PanelSectionRow>
  );
}

export function Button(props: { children: ReactNode; disabled?: boolean; onClick: () => void }) {
  return (
    <PanelSectionRow>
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
