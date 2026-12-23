import { NumberInput, SegmentedControl } from "@mantine/core";
import { Types } from "komodo_client";

export type DiskRuleMode = Types.DiskAlertRule["type"];

/** Limits while they are typed: an emptied input is no number yet. */
export interface LimitsDraft {
  warning: number | string;
  critical: number | string;
}

/** What to send. Core refuses what makes no sense, eg. an empty limit. */
export const draftLimits = (draft: LimitsDraft): Types.DiskLimits => ({
  warning: Number(draft.warning),
  critical: Number(draft.critical),
});

/** A disk limit. Anything can be typed: Core says what is wrong with it. */
export function Percent({
  label,
  ariaLabel,
  value,
  onChange,
  onEnter,
  disabled,
}: {
  label?: string;
  /** Without a visible label. */
  ariaLabel?: string;
  value: number | string;
  onChange: (value: number | string) => void;
  onEnter?: () => void;
  disabled?: boolean;
}) {
  return (
    <NumberInput
      label={label}
      aria-label={label ?? ariaLabel}
      value={value}
      onChange={onChange}
      onKeyDown={(e) => e.key === "Enter" && onEnter?.()}
      disabled={disabled}
      min={1}
      max={100}
      clampBehavior="none"
      suffix=" %"
      w={130}
    />
  );
}

/** Whether a server follows the global limits, its own, or none. */
export function DiskRuleModeControl({
  value,
  onChange,
  disabled,
}: {
  value: DiskRuleMode;
  onChange: (mode: DiskRuleMode) => void;
  disabled?: boolean;
}) {
  return (
    <SegmentedControl
      size="xs"
      value={value}
      onChange={(mode) => onChange(mode as DiskRuleMode)}
      disabled={disabled}
      data={["Global", "Custom", "Off"] satisfies DiskRuleMode[]}
    />
  );
}

/** The rule of a mode picked in the control: `Custom` starts as the
 * limits which applied until now. */
export function ruleOfMode(
  mode: DiskRuleMode,
  limits: Types.DiskLimits,
): Types.DiskAlertRule {
  return mode === "Custom"
    ? { type: "Custom", params: limits }
    : { type: mode };
}
