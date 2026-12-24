import { useUpdateDetails } from "@/components/updates/details";
import {
  requestErrorMessage,
  useCanWrite,
  useRead,
  useWrite,
} from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { useRunAndReport } from "@/lib/run-and-report";
import {
  ActionIcon,
  Button,
  Group,
  Stack,
  Switch,
  Table,
  Text,
  TextInput,
  UnstyledButton,
} from "@mantine/core";
import { Types } from "tegu_client";
import { fmtDateWithMinutes, StatusBadge } from "mogh_ui";
import { useState } from "react";
import { Link } from "react-router-dom";

const JOBS = {
  [Types.JobKind.RotateServerKeys]: {
    name: "Rotate server keys",
    about: "Gives every online server a new key.",
    execution: "RotateAllServerKeys",
  },
  [Types.JobKind.BackupDatabase]: {
    name: "Back up the database",
    about: "Saves Tegu's own data to its backup folder.",
    execution: "BackupCoreDatabase",
  },
} as const satisfies {
  [job in Types.JobKind]: {
    name: string;
    about: string;
    execution: Types.ExecuteRequest["type"];
  };
};

/** A date stays on one line. */
const NO_WRAP = { whiteSpace: "nowrap" } as const;

/** The fixed daily jobs. */
export default function JobSettings() {
  // The next run passes, and the last one changes, while this is open.
  const jobs = useRead("ListJobs", {}, { refetchInterval: 15_000 }).data;
  const timezone = useRead("GetCoreInfo", {}).data?.timezone;
  return (
    <Stack gap="xl">
      <Table.ScrollContainer
        minWidth={900}
        className="bordered-light"
        bdrs="md"
        px="lg"
        pb="sm"
      >
        <Table borderColor="accent-border" verticalSpacing="sm">
          <Table.Thead>
            <Table.Tr>
              <Table.Th>Job</Table.Th>
              <Table.Th>Runs</Table.Th>
              <Table.Th style={NO_WRAP}>Last run</Table.Th>
              <Table.Th>Result</Table.Th>
              <Table.Th style={NO_WRAP}>Next run</Table.Th>
              <Table.Th>On</Table.Th>
              <Table.Th />
            </Table.Tr>
          </Table.Thead>
          <Table.Tbody>
            {jobs?.map((job) => (
              <JobRow key={job.job} job={job} />
            ))}
          </Table.Tbody>
        </Table>
      </Table.ScrollContainer>
      <Text c="dimmed" size="sm">
        Every run is listed in{" "}
        <Text component={Link} to="/updates" td="underline" inherit>
          Updates
        </Text>
        . The jobs run in the time zone of Tegu's server
        {timezone ? ` (${timezone})` : ""}, the dates are in yours.
      </Text>
    </Stack>
  );
}

function JobRow({ job }: { job: Types.JobListItem }) {
  const { name, about } = JOBS[job.job];
  const canWrite = useCanWrite();
  const { open: openUpdate } = useUpdateDetails();
  const { mutate: update, isPending } = useWrite("UpdateJob");
  return (
    <Table.Tr>
      <Table.Td>
        <Text>{name}</Text>
        <Text c="dimmed" size="sm">
          {about}
        </Text>
      </Table.Td>
      <Table.Td>
        <JobTime job={job} name={name} />
      </Table.Td>
      <Table.Td style={NO_WRAP}>
        {job.last_run ? (
          fmtDateWithMinutes(new Date(job.last_run.ts))
        ) : (
          <Text c="dimmed">Not yet</Text>
        )}
      </Table.Td>
      <Table.Td>
        {job.last_run && (
          <UnstyledButton
            onClick={() => job.last_run && openUpdate(job.last_run.update_id)}
            title="Show its logs"
          >
            <StatusBadge
              text={job.last_run.success ? "Success" : "Failed"}
              intent={job.last_run.success ? "Good" : "Critical"}
            />
          </UnstyledButton>
        )}
      </Table.Td>
      <Table.Td style={NO_WRAP}>
        {job.next_run ? (
          fmtDateWithMinutes(new Date(job.next_run))
        ) : (
          <Text c="dimmed">Off</Text>
        )}
      </Table.Td>
      <Table.Td>
        <Switch
          checked={job.enabled}
          onChange={(e) =>
            update({
              job: job.job,
              enabled: e.currentTarget.checked,
              time: job.time,
            })
          }
          disabled={!canWrite || isPending}
          aria-label={`${name}, on`}
        />
      </Table.Td>
      <Table.Td>
        <RunButton job={job.job} />
      </Table.Td>
    </Table.Tr>
  );
}

/** The time of day a job runs at, to read and to change. */
function JobTime({ job, name }: { job: Types.JobListItem; name: string }) {
  const canWrite = useCanWrite();
  const [draft, setDraft] = useState<string>();
  const [error, setError] = useState<string>();
  const { mutateAsync, isPending } = useWrite("UpdateJob", {
    inlineError: true,
  });

  if (draft === undefined) {
    return (
      <Group gap="xs" wrap="nowrap">
        <Text style={{ textWrap: "nowrap" }}>Daily at {job.time}</Text>
        {canWrite && (
          <ActionIcon
            variant="subtle"
            onClick={() => setDraft(job.time)}
            aria-label={`Change the time of ${name}`}
          >
            <ICONS.Edit size="1rem" />
          </ActionIcon>
        )}
      </Group>
    );
  }

  const cancel = () => {
    setDraft(undefined);
    setError(undefined);
  };
  const save = async () => {
    setError(undefined);
    try {
      await mutateAsync({
        job: job.job,
        enabled: job.enabled,
        time: draft.trim(),
      });
      // Only now: until then the list has the old time.
      setDraft(undefined);
    } catch (e) {
      setError(requestErrorMessage(e));
    }
  };
  return (
    <Stack
      gap="xs"
      component="form"
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <Group gap="xs" wrap="nowrap">
        <TextInput
          value={draft}
          onChange={(e) => {
            setDraft(e.target.value);
            setError(undefined);
          }}
          onKeyDown={(e) => e.key === "Escape" && cancel()}
          placeholder="06:00"
          aria-label={`Time of ${name}`}
          error={!!error}
          w={80}
          autoFocus
        />
        <Button type="submit" size="xs" loading={isPending}>
          Save
        </Button>
        <Button size="xs" variant="outline" onClick={cancel}>
          Cancel
        </Button>
      </Group>
      {error && (
        <Text c="red" size="sm" role="alert">
          {error}
        </Text>
      )}
    </Stack>
  );
}

function RunButton({ job }: { job: Types.JobKind }) {
  const { run, running } = useRunAndReport(JOBS[job].execution);
  return (
    <Button size="xs" onClick={() => run({}).catch(() => {})} loading={running}>
      Run now
    </Button>
  );
}
