import { ICONS } from "@/lib/icons";
import { Section, SectionProps, ShowHideButton } from "mogh_ui";
import { useState } from "react";
import { Box } from "@mantine/core";
import { PlainText } from "@/components/plain-text";

export interface InspectSectionProps extends Omit<SectionProps, "children"> {
  json: unknown;
  /** Of the request for `json`, where the section shows without it. */
  isPending?: boolean;
  isError?: boolean;
  /** A button which shows and hides it. */
  showToggle?: boolean;
}

export default function InspectSection({
  json,
  isPending,
  isError,
  showToggle,
  ...props
}: InspectSectionProps) {
  const [show, setShow] = useState(true);
  return (
    <Section
      isPending={isPending}
      // An answer stays on show when asking again fails.
      error={
        json || isPending
          ? undefined
          : isError
            ? "There was an error fetching the information"
            : "Did not find requested information"
      }
      title={props.titleOther ? undefined : "Inspect"}
      icon={props.titleOther ? undefined : <ICONS.Inspect size="1.3rem" />}
      titleRight={
        showToggle && (
          <Box pl="md">
            <ShowHideButton show={show} setShow={setShow} />
          </Box>
        )
      }
      {...props}
    >
      {show && (
        <PlainText
          text={json ? JSON.stringify(json, null, 2) : "NO DATA"}
          label="inspect"
        />
      )}
    </Section>
  );
}
