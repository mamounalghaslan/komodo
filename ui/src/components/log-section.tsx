import { requestErrorMessage, useRead } from "@/lib/hooks";
import { type LogStream, shownLog } from "@/lib/shown-log";
import { ICONS } from "@/lib/icons";
import LogViewer from "@/components/log-viewer";
import { Section, SectionProps } from "mogh_ui";
import {
  ActionIcon,
  Button,
  Group,
  SegmentedControl,
  Select,
  Switch,
  Text,
  TextInput,
} from "@mantine/core";
import { useLocalStorage } from "@mantine/hooks";
import { notifications } from "@mantine/notifications";
import { Types } from "komodo_client";
import { useState } from "react";

export interface LogTarget {
  serverId: string;
  container: string;
}

export interface LogSectionProps extends Omit<SectionProps, "children"> {
  target: LogTarget;
  disabled?: boolean;
}

export default function LogSection({ disabled, ...props }: LogSectionProps) {
  if (disabled) {
    return (
      <Section {...props}>
        <Text>Logs are not available</Text>
      </Section>
    );
  }
  return <LogSectionInner {...props} />;
}

function LogSectionInner({ target, ...props }: LogSectionProps) {
  const [timestamps, setTimestamps] = useLocalStorage({
    key: "log-timestamps-v1",
    defaultValue: false,
  });
  const [poll, setPoll] = useLocalStorage({
    key: "log-poll-v1",
    defaultValue: false,
  });
  const [_stream, setStream] = useState<LogStream>("stdout");
  const [tail, setTail] = useState("100");
  const [terms, setTerms] = useState<string[]>([]);
  const [invert, setInvert] = useState(false);
  const [search, setSearch] = useState("");

  const {
    data: standardLog,
    refetch: standardRefetch,
    isFetching: standardLoading,
    error: standardError,
  } = useRead(
    "GetContainerLog",
    {
      server: target.serverId,
      container: target.container,
      timestamps,
      tail: Number(tail),
    },
    { enabled: !terms.length, refetchInterval: poll ? 10_000 : undefined },
  );

  const {
    data: searchLog,
    refetch: searchRefetch,
    isFetching: searchLoading,
    error: searchError,
  } = useRead(
    "SearchContainerLog",
    {
      server: target.serverId,
      container: target.container,
      terms,
      combinator: Types.SearchCombinator.And,
      invert,
      timestamps,
    },
    { enabled: !!terms.length, refetchInterval: poll ? 10_000 : undefined },
  );

  const [log, refetch, loading, error] = terms.length
    ? [searchLog, searchRefetch, searchLoading, searchError]
    : [standardLog, standardRefetch, standardLoading, standardError];

  const addTerm = () => {
    if (!search.length) return;
    if (terms.includes(search)) {
      notifications.show({ message: "Search term is already present" });
      setSearch("");
      return;
    }
    setTerms([...terms, search]);
    setSearch("");
  };

  const clearSearch = () => {
    setSearch("");
    setTerms([]);
  };

  const { stream, canSwitch, text, empty, note } = shownLog(
    log,
    _stream,
    !!terms.length,
    error ? requestErrorMessage(error) : undefined,
  );

  return (
    <Section
      actions={
        <Group gap="lg">
          <Switch
            label="Invert"
            checked={invert}
            onChange={(e) => setInvert(e.target.checked)}
          />

          {terms.map((term, index) => (
            <Button
              key={term}
              variant="filled"
              color="red"
              rightSection={<ICONS.Remove size="1rem" />}
              onClick={() => setTerms(terms.filter((_, i) => i !== index))}
            >
              {term}
            </Button>
          ))}

          <TextInput
            placeholder="Search Logs"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            onBlur={addTerm}
            onKeyDown={(e) => {
              if (e.key === "Enter") addTerm();
            }}
            w={{ base: 180, xl: 240 }}
            leftSection={<ICONS.Search size="1rem" />}
            rightSection={
              <ActionIcon
                onClick={clearSearch}
                color="red"
                disabled={!terms.length}
                aria-label="Clear the search"
              >
                <ICONS.Delete size="1rem" />
              </ActionIcon>
            }
          />

          <SegmentedControl
            value={stream}
            onChange={(stream) => setStream(stream as LogStream)}
            data={["stdout", "stderr"]}
            disabled={!canSwitch}
          />

          <ActionIcon
            size="lg"
            onClick={() => refetch()}
            loading={loading}
            aria-label="Refresh the log"
          >
            <ICONS.Refresh size="1rem" />
          </ActionIcon>

          <Switch
            label="Timestamps"
            checked={timestamps}
            onChange={(e) => setTimestamps(e.target.checked)}
          />

          <Switch
            label="Poll"
            checked={poll}
            onChange={(e) => setPoll(e.target.checked)}
          />

          <Select
            value={tail}
            onChange={(tail) => tail && setTail(tail)}
            data={["100", "500", "1000", "5000"].map((value) => ({
              value,
              label: `${value} lines`,
            }))}
            disabled={search.length > 0}
            w={130}
          />
        </Group>
      }
      {...props}
    >
      {note && (
        <Text
          c={note.failed ? "red" : "dimmed"}
          style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}
        >
          {note.text}
        </Text>
      )}
      <LogViewer log={text} empty={empty} />
    </Section>
  );
}
